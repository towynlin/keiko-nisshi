//! keiko-nisshi server: PQ-only TLS (`X25519MLKEM768`), check-ins from iOS
//! Shortcuts that become training sessions, login and passkey pages, the APIs
//! behind the keiko-web PWA, over SQLite.

pub mod app;
pub mod auth;
pub mod idle;
pub mod push;
mod push_crypto;
pub mod ranks;
pub mod seed;
pub mod server;
pub mod store;
pub mod sync;
pub mod tls;
pub mod web;
pub mod web_app;
pub mod webauthn;
pub mod write;

use std::path::Path;
use std::sync::Arc;

use rustls::server::ResolvesServerCert;
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

/// The stored time format: RFC 3339 UTC, milliseconds, `Z` suffix.
/// Fixed width, so stored values sort and compare as strings.
pub fn rfc3339(t: jiff::Timestamp) -> String {
    format!("{t:.3}")
}

pub fn now_rfc3339() -> String {
    rfc3339(jiff::Timestamp::now())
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

#[cfg(test)]
mod tests {
    #[test]
    fn stored_time_format_is_pinned() {
        let t: jiff::Timestamp = "2026-12-16T18:00:00Z".parse().unwrap();
        assert_eq!(super::rfc3339(t), "2026-12-16T18:00:00.000Z");
        let t: jiff::Timestamp = "2026-12-16T18:00:00.123456+09:00".parse().unwrap();
        assert_eq!(super::rfc3339(t), "2026-12-16T09:00:00.123Z");
        assert_eq!(super::now_rfc3339().len(), 24);
    }
}
