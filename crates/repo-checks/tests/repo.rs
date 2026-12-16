//! The repo's own docs and fly.toml must pass.

use std::path::Path;

fn repo() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[test]
fn docs_bundle_conforms() {
    let findings = repo_checks::okf::check_bundle(&repo().join("docs"));
    let report: Vec<String> = findings.iter().map(ToString::to_string).collect();
    assert!(report.is_empty(), "\n{}", report.join("\n"));
}

#[test]
fn fly_toml_passes_tls_through() {
    let text = std::fs::read_to_string(repo().join("fly.toml")).unwrap();
    let errors = repo_checks::fly::check(&text);
    assert!(errors.is_empty(), "fly.toml: {}", errors.join("; "));
}

#[test]
fn server_env_vars_are_documented() {
    let src = std::fs::read_to_string(repo().join("crates/keiko-server/src/main.rs")).unwrap();
    let readme = std::fs::read_to_string(repo().join("crates/keiko-server/README.md")).unwrap();
    let missing = repo_checks::env::undocumented(&src, &readme);
    assert!(
        missing.is_empty(),
        "add to the keiko-server README config table: {}",
        missing.join(", ")
    );
}
