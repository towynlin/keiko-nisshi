//! Configuration comes only from environment variables (see README).

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use keiko_server::app::{AppState, RateLimiter, router};
use keiko_server::auth::LinkKey;
use keiko_server::idle::{Activity, IDLE_AFTER};
use keiko_server::push::{self, Pusher};
use keiko_server::tls::{AcmeChallenge, TlsConfigs};
use keiko_server::{CertSource, open_db, seed, server, store};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls_acme::AcmeConfig;
use rustls_acme::caches::DirCache;

fn var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

fn flag(name: &str) -> bool {
    var(name).is_some_and(|v| v == "true" || v == "1")
}

fn required(name: &str) -> String {
    var(name).unwrap_or_else(|| panic!("environment variable {name} is required"))
}

/// A required 32-byte value given as 64 hex characters.
fn hex32(name: &str) -> [u8; 32] {
    hex::decode(required(name).trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .unwrap_or_else(|| panic!("{name} must be 64 hex characters"))
}

fn static_cert(cert: &str, key: &str) -> CertSource {
    let chain = CertificateDer::pem_file_iter(cert)
        .and_then(|i| i.collect::<Result<Vec<_>, _>>())
        .expect("read TLS_CERT_PEM");
    let key = PrivateKeyDer::from_pem_file(key).expect("read TLS_KEY_PEM");
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    CertSource::Static(
        rustls::sign::CertifiedKey::from_der(chain, key, &provider).expect("cert/key"),
    )
}

fn acme_cert() -> CertSource {
    let domain = required("DOMAIN");
    let prod = flag("ACME_PROD");
    let cache = var("ACME_CACHE_DIR").unwrap_or_else(|| "/data/acme".into());
    let contact = var("ACME_CONTACT").map(|c| {
        if c.starts_with("mailto:") {
            c
        } else {
            format!("mailto:{c}")
        }
    });
    tracing::info!(domain, prod, cache, "ACME enabled");
    let mut state = AcmeConfig::new([domain])
        .contact(contact)
        .cache(DirCache::new(cache))
        .directory_lets_encrypt(prod)
        .state();
    let resolver = state.resolver();
    tokio::spawn(async move {
        while let Some(event) = state.next().await {
            match event {
                Ok(ok) => tracing::info!(event = ?ok, "acme"),
                Err(err) => tracing::error!(error = ?err, "acme"),
            }
        }
    });
    CertSource::Acme(resolver)
}

/// uid/gid of the Chainguard runtime image's `nonroot` user.
const NONROOT: u32 = 65532;

/// The runtime image starts as root only because Fly mounts volumes root-owned.
/// Hand the data directories (and their direct entries) to `nonroot`, then drop
/// root for good before the async runtime starts any threads. No-op when not root.
fn drop_privileges(dirs: &[PathBuf]) {
    use nix::unistd::{Gid, Uid, chown, setgid, setgroups, setuid};
    if !Uid::current().is_root() {
        return;
    }
    let (uid, gid) = (Uid::from_raw(NONROOT), Gid::from_raw(NONROOT));
    for dir in dirs {
        std::fs::create_dir_all(dir).expect("create data dir");
        chown(dir, Some(uid), Some(gid)).expect("chown data dir");
        for entry in std::fs::read_dir(dir).expect("read data dir").flatten() {
            chown(&entry.path(), Some(uid), Some(gid)).expect("chown data file");
        }
    }
    setgroups(&[]).expect("setgroups");
    setgid(gid).expect("setgid");
    setuid(uid).expect("setuid");
    assert!(
        setuid(Uid::from_raw(0)).is_err(),
        "root must not be regainable"
    );
}

fn main() {
    let db_path = PathBuf::from(var("DB_PATH").unwrap_or_else(|| "/data/keiko.db".into()));
    let acme_cache = PathBuf::from(var("ACME_CACHE_DIR").unwrap_or_else(|| "/data/acme".into()));
    let db_dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    drop_privileges(&[db_dir, acme_cache]);
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(run(db_path));
}

async fn run(db_path: PathBuf) {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let ingest_token_sha256 = hex32("INGEST_TOKEN_SHA256");
    let login_token_sha256 = hex32("LOGIN_TOKEN_SHA256");
    assert!(
        ingest_token_sha256 != login_token_sha256,
        "LOGIN_TOKEN_SHA256 and INGEST_TOKEN_SHA256 must differ"
    );
    let link_key = LinkKey::new(hex32("LINK_KEY"));
    let origin = format!("https://{}", required("DOMAIN"));
    let listen = var("LISTEN_ADDR").unwrap_or_else(|| "[::]:8443".into());

    let (certs, acme) = match (var("TLS_CERT_PEM"), var("TLS_KEY_PEM")) {
        (Some(cert), Some(key)) => (static_cert(&cert, &key), AcmeChallenge::Disabled),
        _ if flag("ACME_CHALLENGE_ALLOW_CLASSICAL") => (acme_cert(), AcmeChallenge::AllowClassical),
        _ => (acme_cert(), AcmeChallenge::PqOnly),
    };
    tracing::info!(?acme, "acme-tls/1 handshake policy");
    let tls = Arc::new(TlsConfigs::new(certs.resolver(), acme));

    let home_name = required("HOME_DOJO_NAME");
    let home_tz_name = required("HOME_DOJO_TZ");
    let home_tz = store::home_timezone(&home_tz_name)
        .unwrap_or_else(|e| panic!("HOME_DOJO_TZ {home_tz_name:?} is not an IANA timezone: {e}"));

    let passkey_strict = match var("PASSKEY_STRICT").as_deref() {
        None | Some("true") => true,
        Some("false") => false,
        Some(v) => panic!("PASSKEY_STRICT must be true or false, not {v:?}"),
    };
    if !passkey_strict {
        tracing::warn!("PASSKEY_STRICT=false: classical ES256 passkeys are accepted");
    }

    let db = open_db(&db_path).await.expect("open database");
    store::upsert_home_dojo(&db, &home_name, &home_tz)
        .await
        .expect("upsert home dōjō");
    let seed = seed::embedded().unwrap_or_else(|e| panic!("bad seed: {e}"));
    seed::load(&db, &seed).await.expect("load seed");
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let pusher = Pusher::load(&db, &origin, push::client_config(roots))
        .await
        .expect("load push key");
    let pusher = Arc::new(pusher);
    let state = AppState {
        db: db.clone(),
        ingest_token_sha256,
        limiter: Arc::new(RateLimiter::new(30, Duration::from_secs(60))),
        login_token_sha256,
        login_limiter: Arc::new(RateLimiter::new(10, Duration::from_secs(60))),
        link_key,
        origin,
        home_tz,
        passkey_strict,
        pusher: pusher.clone(),
    };
    let listener = tokio::net::TcpListener::bind(&listen).await.expect("bind");
    tracing::info!(listen, "listening");
    let activity = Arc::new(Activity::default());
    tokio::select! {
        () = server::serve(listener, tls, router(state), db.clone(), activity.clone()) => {}
        () = housekeeping(db, pusher, activity, flag("IDLE_EXIT")) => {}
    }
}

/// Sends due pushes. With `idle_exit`, returns once the server is idle and none is pending.
async fn housekeeping(
    db: sqlx::SqlitePool,
    pusher: Arc<Pusher>,
    activity: Arc<Activity>,
    idle_exit: bool,
) {
    let mut every = tokio::time::interval(Duration::from_secs(30));
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        match push::send_due(&db, &pusher, jiff::Timestamp::now(), &push::RETRY_AFTER).await {
            // Stay up: the phone is about to fetch the question.
            Ok(true) => activity.touch(),
            Ok(false) => {}
            Err(e) => tracing::error!(error = %e, "send due pushes failed"),
        }
        // On a storage error, stay up rather than lose a push. Check idleness last, so
        // that a connection opened during the query counts.
        if idle_exit
            && matches!(push::pending(&db).await, Ok(false))
            && activity.idle_for(IDLE_AFTER)
        {
            tracing::info!("idle, exiting");
            return;
        }
    }
}
