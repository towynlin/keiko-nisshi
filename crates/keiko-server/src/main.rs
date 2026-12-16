//! Configuration comes only from environment variables (see README).

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use keiko_server::app::{AppState, RateLimiter, router};
use keiko_server::tls::{AcmeChallenge, TlsConfigs};
use keiko_server::{CertSource, open_db, server};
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

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let ingest_token_sha256: [u8; 32] = hex::decode(required("INGEST_TOKEN_SHA256").trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .expect("INGEST_TOKEN_SHA256 must be 64 hex characters");
    let db_path = PathBuf::from(var("DB_PATH").unwrap_or_else(|| "/data/keiko.db".into()));
    let listen = var("LISTEN_ADDR").unwrap_or_else(|| "[::]:8443".into());

    let (certs, acme) = match (var("TLS_CERT_PEM"), var("TLS_KEY_PEM")) {
        (Some(cert), Some(key)) => (static_cert(&cert, &key), AcmeChallenge::Disabled),
        _ if flag("ACME_CHALLENGE_ALLOW_CLASSICAL") => (acme_cert(), AcmeChallenge::AllowClassical),
        _ => (acme_cert(), AcmeChallenge::PqOnly),
    };
    tracing::info!(?acme, "acme-tls/1 handshake policy");
    let tls = Arc::new(TlsConfigs::new(certs.resolver(), acme));

    let db = open_db(&db_path).await.expect("open database");
    let state = AppState {
        db: db.clone(),
        ingest_token_sha256,
        limiter: Arc::new(RateLimiter::new(30, Duration::from_secs(60))),
    };
    let listener = tokio::net::TcpListener::bind(&listen).await.expect("bind");
    tracing::info!(listen, "listening");
    server::serve(listener, tls, router(state), db).await;
}
