//! keiko-server PQC spike: a PQ-only TLS check-in endpoint for iOS Shortcuts.

pub mod app;
pub mod auth;
pub mod server;
pub mod tls;

use std::path::Path;
use std::sync::Arc;

use rustls::server::ResolvesServerCert;
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Where the server certificate comes from.
pub enum CertSource {
    /// Let's Encrypt via TLS-ALPN-01 (production).
    Acme(Arc<rustls_acme::ResolvesServerCertAcme>),
    /// A fixed certificate (tests and local runs).
    Static(CertifiedKey),
}

impl CertSource {
    pub fn resolver(self) -> Arc<dyn ResolvesServerCert> {
        match self {
            CertSource::Acme(resolver) => resolver,
            CertSource::Static(key) => Arc::new(SingleCertAndKey::from(key)),
        }
    }
}

/// Open (creating if needed) the SQLite database and run migrations.
pub async fn open_db(path: &Path) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new().connect_with(options).await?;
    migrate(&pool).await?;
    Ok(pool)
}

pub async fn migrate(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}
