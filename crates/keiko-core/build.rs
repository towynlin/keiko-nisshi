//! Compiles `seed/glossary.toml` into a static `&[Term]` table, so the
//! runtime (native and wasm) has no TOML parser and no parse step.

use std::{env, fmt::Write as _, fs, path::Path};

fn main() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../seed/glossary.toml");
    println!("cargo::rerun-if-changed={}", src.display());
    let text = fs::read_to_string(&src).expect("read seed/glossary.toml");
    let table: toml::Table = text.parse().expect("parse seed/glossary.toml");
    let terms = table["term"].as_array().expect("[[term]] array");

    let mut out = String::from("&[\n");
    for t in terms {
        let t = t.as_table().expect("term is a table");
        if let Some(k) = t.keys().find(|k| !FIELDS.contains(&k.as_str())) {
            panic!("glossary: unknown field `{k}`");
        }
        let get = |f: &str| t.get(f).map(|v| v.as_str().expect("string field"));
        let req = |f: &str| get(f).unwrap_or_else(|| panic!("glossary: missing `{f}` in {t:?}"));
        writeln!(
            out,
            "    Term {{ key: {:?}, kanji: {:?}, kana: {:?}, romaji: {:?}, english: {:?}, notes: {:?} }},",
            req("key"),
            req("kanji"),
            req("kana"),
            req("romaji"),
            req("english"),
            get("notes"),
        )
        .unwrap();
    }
    out.push(']');
    let dst = Path::new(&env::var("OUT_DIR").unwrap()).join("glossary.rs");
    fs::write(dst, out).expect("write glossary.rs");
}

const FIELDS: &[&str] = &["key", "kanji", "kana", "romaji", "english", "notes"];
