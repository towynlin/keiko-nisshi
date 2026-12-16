//! Embeds the keiko-web bundle (`crates/keiko-web/dist`, from `trunk build`) as
//! `$OUT_DIR/web_assets.rs`, so the server stays a single binary.
//!
//! Without `dist/`, release builds fail. Debug builds embed `keiko-web/public`
//! plus a stub `index.html` that says how to build the bundle.
//!
//! Also embeds `seed/requirements/*.toml` as `$OUT_DIR/seed_requirements.rs`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let web = manifest.join("../keiko-web");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Watches src/ and public/ too, but a missing dist/ path would rerun every build.
    println!("cargo::rerun-if-changed={}", web.display());

    let dist = web.join("dist");
    let mut files = Vec::new();
    let built = dist.join("index.html").is_file();
    if built {
        collect(&dist, &dist, &mut files);
    } else if env::var("PROFILE").as_deref() == Ok("release") {
        panic!(
            "{} is missing: run `trunk build --release` in crates/keiko-web first",
            dist.display()
        );
    } else {
        println!(
            "cargo::warning=keiko-web/dist not built; /app/ serves a stub (run `trunk build` in crates/keiko-web)"
        );
        let public = web.join("public");
        collect(&public, &public, &mut files);
        let stub = out.join("web-stub-index.html");
        fs::write(&stub, STUB).unwrap();
        files.push(("index.html".to_owned(), stub));
    }
    files.sort();

    let mut code = format!("/// Whether `dist/` was built.\npub const BUILT: bool = {built};\n");
    code.push_str("/// `(path under /app/, bytes)`.\npub static ASSETS: &[(&str, &[u8])] = &[\n");
    for (name, path) in &files {
        writeln!(
            code,
            "    ({name:?}, include_bytes!({:?})),",
            path.display()
        )
        .unwrap();
    }
    code.push_str("];\n");
    fs::write(out.join("web_assets.rs"), code).unwrap();
    seed_requirements(&manifest, &out);
}

fn seed_requirements(manifest: &Path, out: &Path) {
    let dir = manifest.join("../../seed/requirements");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("read seed/requirements")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    let mut code =
        String::from("/// `(file name, contents)`.\npub static FILES: &[(&str, &str)] = &[\n");
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy();
        let path = fs::canonicalize(path).unwrap();
        writeln!(code, "    ({name:?}, include_str!({:?})),", path.display()).unwrap();
    }
    code.push_str("];\n");
    fs::write(out.join("seed_requirements.rs"), code).unwrap();
}

/// Adds every file under `dir`, skipping dotfiles (e.g. trunk's `.trunk-lock`, `.stage/`).
fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect(root, &path, files);
        } else {
            let rel = path.strip_prefix(root).unwrap();
            let name = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.push((name, fs::canonicalize(&path).unwrap()));
        }
    }
}

const STUB: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>keiko-web not built</title></head><body><p>The keiko-web bundle isn't built. \
Run <code>trunk build</code> in <code>crates/keiko-web</code> and rebuild the server.</p>\
</body></html>";
