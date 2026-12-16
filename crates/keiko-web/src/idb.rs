//! IndexedDB adapter for the replica: load it, and apply [`Op`]s in one
//! transaction. Database `keiko`, version 1: one object store per synced
//! table (rows keyed by `id`), `outbox` (`Pending`, keyed `table/id`) and
//! `meta` (`cursor`). Values are plain JSON objects, readable in DevTools.

use std::future::Future;

use js_sys::{Array, JSON, Promise};
use keiko_core::sync::replica::{Op, Pending, Replica};
use keiko_core::sync::{Change, Cursor, Table};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    IdbDatabase, IdbObjectStoreParameters, IdbRequest, IdbTransaction, IdbTransactionMode,
};

const NAME: &str = "keiko";
const VERSION: u32 = 1;
const OUTBOX: &str = "outbox";
const META: &str = "meta";

pub struct Idb(IdbDatabase);

fn err(e: JsValue) -> String {
    e.dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| e.dyn_ref::<web_sys::DomException>().map(|e| e.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| "IndexedDB error".into())
}

fn stores() -> Array {
    Table::ALL
        .iter()
        .map(|t| JsValue::from_str(t.as_str()))
        .chain([JsValue::from_str(OUTBOX), JsValue::from_str(META)])
        .collect()
}

/// Resolves with `req.result` on success. Listens from the call, not the
/// first poll, so several requests can be issued before awaiting.
fn request(req: &IdbRequest) -> impl Future<Output = Result<JsValue, String>> + use<> {
    let p = Promise::new(&mut |resolve, reject| {
        req.set_onsuccess(Some(&resolve));
        req.set_onerror(Some(&reject));
    });
    let req = req.clone();
    async move {
        JsFuture::from(p).await.map_err(err)?;
        req.result().map_err(err)
    }
}

/// Resolves when `tx` commits.
fn committed(tx: &IdbTransaction) -> impl Future<Output = Result<(), String>> + use<> {
    let p = Promise::new(&mut |resolve, reject| {
        tx.set_oncomplete(Some(&resolve));
        tx.set_onerror(Some(&reject));
        tx.set_onabort(Some(&reject));
    });
    let tx = tx.clone();
    async move {
        JsFuture::from(p).await.map(|_| ()).map_err(|_| {
            tx.error()
                .map_or_else(|| "transaction aborted".into(), |e| e.message())
        })
    }
}

fn to_js<T: serde::Serialize>(v: &T) -> Result<JsValue, String> {
    let s = serde_json::to_string(v).map_err(|e| e.to_string())?;
    JSON::parse(&s).map_err(err)
}

fn from_js<T: serde::de::DeserializeOwned>(v: &JsValue) -> Result<T, String> {
    let s: String = JSON::stringify(v).map_err(err)?.into();
    serde_json::from_str(&s).map_err(|e| e.to_string())
}

fn outbox_key(t: Table, id: &str) -> JsValue {
    JsValue::from_str(&format!("{t}/{id}"))
}

impl Idb {
    pub async fn open() -> Result<Idb, String> {
        let factory = web_sys::window()
            .and_then(|w| w.indexed_db().ok().flatten())
            .ok_or("IndexedDB unavailable")?;
        let req = factory.open_with_u32(NAME, VERSION).map_err(err)?;
        let upgrade = Closure::<dyn FnMut(web_sys::Event)>::new({
            let req = req.clone();
            move |_| {
                let Ok(db) = req.result().map(JsCast::unchecked_into::<IdbDatabase>) else {
                    return;
                };
                let names = db.object_store_names();
                for t in Table::ALL {
                    if !names.contains(t.as_str()) {
                        let p = IdbObjectStoreParameters::new();
                        p.set_key_path(&JsValue::from_str("id"));
                        _ = db.create_object_store_with_optional_parameters(t.as_str(), &p);
                    }
                }
                for s in [OUTBOX, META] {
                    if !names.contains(s) {
                        _ = db.create_object_store(s);
                    }
                }
            }
        });
        req.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
        let db = request(&req).await?;
        drop(upgrade);
        Ok(Idb(db.unchecked_into()))
    }

    fn tx(&self, mode: IdbTransactionMode) -> Result<IdbTransaction, String> {
        self.0
            .transaction_with_str_sequence_and_mode(&stores(), mode)
            .map_err(err)
    }

    pub async fn load(&self) -> Result<Replica, String> {
        let tx = self.tx(IdbTransactionMode::Readonly)?;
        let store = |name: &str| tx.object_store(name).map_err(err);
        // Issue every request before awaiting any, so the transaction stays active.
        let tables = Table::ALL
            .iter()
            .map(|t| Ok((*t, request(&store(t.as_str())?.get_all().map_err(err)?))))
            .collect::<Result<Vec<_>, String>>()?;
        let outbox = request(&store(OUTBOX)?.get_all().map_err(err)?);
        let cursor = request(&store(META)?.get(&"cursor".into()).map_err(err)?);
        let mut rows = Vec::new();
        for (t, req) in tables {
            let all: Array = req.await?.unchecked_into();
            for v in all.iter() {
                let wrapped = js_sys::Object::new();
                js_sys::Reflect::set(&wrapped, &"table".into(), &t.as_str().into()).map_err(err)?;
                js_sys::Reflect::set(&wrapped, &"row".into(), &v).map_err(err)?;
                rows.push(from_js::<Change>(&wrapped)?);
            }
        }
        let all: Array = outbox.await?.unchecked_into();
        let outbox = all
            .iter()
            .map(|v| from_js::<Pending>(&v))
            .collect::<Result<Vec<_>, _>>()?;
        let cursor = cursor.await?.as_string().map(Cursor);
        Ok(Replica::load(rows, outbox, cursor))
    }

    /// Queue `ops` in one read-write transaction now; the future resolves
    /// when it commits. Transactions commit in the order they are created.
    pub fn apply(&self, ops: &[Op]) -> impl Future<Output = Result<(), String>> + use<> {
        let queued = self.queue(ops);
        async move { queued?.await }
    }

    fn queue(
        &self,
        ops: &[Op],
    ) -> Result<impl Future<Output = Result<(), String>> + use<>, String> {
        let tx = self.tx(IdbTransactionMode::Readwrite)?;
        let store = |name: &str| tx.object_store(name).map_err(err);
        for op in ops {
            match op {
                Op::PutRow(c) => {
                    let row = js_sys::Reflect::get(&to_js(c)?, &"row".into()).map_err(err)?;
                    store(c.table().as_str())?.put(&row).map_err(err)?;
                }
                Op::PutPending(p) => {
                    store(OUTBOX)?
                        .put_with_key(&to_js(p)?, &outbox_key(p.change.table(), p.change.id()))
                        .map_err(err)?;
                }
                Op::DeletePending(t, id) => {
                    store(OUTBOX)?.delete(&outbox_key(*t, id)).map_err(err)?;
                }
                Op::SetCursor(Some(Cursor(c))) => {
                    store(META)?
                        .put_with_key(&c.into(), &"cursor".into())
                        .map_err(err)?;
                }
                Op::SetCursor(None) => {
                    store(META)?.delete(&"cursor".into()).map_err(err)?;
                }
            }
        }
        Ok(committed(&tx))
    }
}
