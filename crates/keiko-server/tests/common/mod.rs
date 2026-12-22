//! Shared TLS test harness: a self-signed rcgen cert in place of ACME.
#![allow(dead_code)]

pub mod authenticator;

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::Router;
use keiko_server::app::{AppState, RateLimiter, router};
use keiko_server::auth::LinkKey;
use keiko_server::idle::Activity;
use keiko_server::push::{self, Pusher};
use keiko_server::tls::{AcmeChallenge, TlsConfigs};
use keiko_server::{CertSource, migrate, server, store};
use rustls::crypto::{CryptoProvider, SupportedKxGroup, aws_lc_rs};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use sqlx::sqlite::SqlitePoolOptions;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;

pub const LOGIN_TOKEN: &str = "test-login-token-not-a-secret";
/// Random per test process.
pub static LINK_KEY: LazyLock<[u8; 32]> = LazyLock::new(|| {
    let mut k = [0u8; 32];
    getrandom::fill(&mut k).unwrap();
    k
});
pub const ORIGIN: &str = "https://localhost";

pub const HOME_TZ: &str = "America/Los_Angeles";

pub const TOKEN: &str = "test-token-not-a-secret";

pub struct Server {
    pub addr: std::net::SocketAddr,
    pub cert: CertificateDer<'static>,
    pub db: SqlitePool,
    pub pusher: Arc<Pusher>,
}

pub async fn start(acme: AcmeChallenge) -> Server {
    start_with(acme, Router::new()).await
}

/// `extra` routes are merged in after the app's own layers.
pub async fn start_with(acme: AcmeChallenge, extra: Router<AppState>) -> Server {
    let key = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = key.cert.der().clone();
    let certified = rustls::sign::CertifiedKey::from_der(
        vec![cert.clone()],
        PrivateKeyDer::Pkcs8(key.key_pair.serialize_der().into()),
        &aws_lc_rs::default_provider(),
    )
    .unwrap();
    let tls = Arc::new(TlsConfigs::new(
        CertSource::Static(certified).resolver(),
        acme,
    ));

    // One connection that never expires, so the in-memory database persists.
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    migrate(&db).await.unwrap();
    let home_tz = store::home_timezone(HOME_TZ).unwrap();
    store::upsert_home_dojo(&db, "Test Dōjō", &home_tz)
        .await
        .unwrap();
    let seed = keiko_server::seed::embedded().unwrap();
    keiko_server::seed::load(&db, &seed).await.unwrap();

    // Trusts this server's own certificate, so tests can play the push service on it.
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.clone()).unwrap();
    let pusher = Pusher::load(&db, ORIGIN, push::client_config(roots))
        .await
        .unwrap();
    let pusher = Arc::new(pusher);

    let state = AppState {
        db: db.clone(),
        ingest_token_sha256: Sha256::digest(TOKEN).into(),
        limiter: Arc::new(RateLimiter::new(30, Duration::from_secs(60))),
        login_token_sha256: Sha256::digest(LOGIN_TOKEN).into(),
        login_limiter: Arc::new(RateLimiter::new(30, Duration::from_secs(60))),
        link_key: LinkKey::new(*LINK_KEY),
        origin: ORIGIN.into(),
        home_tz,
        passkey_strict: true,
        pusher: pusher.clone(),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(state.clone()).merge(extra.with_state(state));
    tokio::spawn(server::serve(
        listener,
        tls,
        app,
        db.clone(),
        Arc::new(Activity::default()),
    ));
    Server {
        addr,
        cert,
        db,
        pusher,
    }
}

pub async fn connect(
    s: &Server,
    groups: Vec<&'static dyn SupportedKxGroup>,
    alpn: &[&[u8]],
) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    let provider = CryptoProvider {
        kx_groups: groups,
        ..aws_lc_rs::default_provider()
    };
    let mut roots = rustls::RootCertStore::empty();
    roots.add(s.cert.clone()).unwrap();
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|a| a.to_vec()).collect();
    let tcp = TcpStream::connect(s.addr).await?;
    let name = ServerName::try_from("localhost").unwrap();
    let mut stream = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await?;
    // TLS 1.3 servers report most handshake errors only after the client's Finished,
    // so do a round trip to surface them.
    stream.flush().await?;
    Ok(stream)
}

/// Sends a raw HTTP/1.1 request over a PQ handshake. Returns (status, headers, body).
pub async fn request(s: &Server, head: &str, body: &str) -> (u16, String, String) {
    let mut stream = connect(s, vec![aws_lc_rs::kx_group::X25519MLKEM768], &[b"http/1.1"])
        .await
        .expect("PQ handshake");
    let req = format!(
        "{head}\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).await.unwrap();
    let status = resp[9..12].parse().unwrap();
    let (headers, body) = resp.split_once("\r\n\r\n").unwrap();
    (status, headers.to_string(), body.to_string())
}
