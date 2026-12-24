//! Accept loop: TCP -> rustls (config chosen per ClientHello) -> hyper -> axum.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::{Extension, Router};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use rustls::server::{Acceptor, ClientHello};
use sqlx::SqlitePool;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::LazyConfigAcceptor;

use crate::app::ConnInfo;
use crate::idle::Activity;
use crate::tls::TlsConfigs;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// What the client offered, kept for diagnosing failed handshakes.
#[derive(Debug, Default)]
struct Offered {
    sni: Option<String>,
    alpn: Option<String>,
    cipher_suites: Option<String>,
    named_groups: Option<String>,
}

fn join<T: std::fmt::Debug>(items: &[T]) -> String {
    items
        .iter()
        .map(|i| format!("{i:?}"))
        .collect::<Vec<_>>()
        .join(",")
}

impl Offered {
    fn from_hello(hello: &ClientHello<'_>) -> Self {
        Self {
            sni: hello.server_name().map(str::to_owned),
            alpn: hello
                .alpn()
                .map(|a| a.map(String::from_utf8_lossy).collect::<Vec<_>>().join(",")),
            cipher_suites: Some(join(hello.cipher_suites())),
            named_groups: hello.named_groups().map(join),
        }
    }
}

pub async fn serve(
    listener: TcpListener,
    tls: Arc<TlsConfigs>,
    router: Router,
    db: SqlitePool,
    activity: Arc<Activity>,
) {
    loop {
        let (tcp, _peer) = match listener.accept().await {
            Ok(conn) => conn,
            Err(e) => {
                tracing::warn!(error = %e, "accept failed");
                continue;
            }
        };
        let (tls, router, db) = (tls.clone(), router.clone(), db.clone());
        let activity = activity.clone();
        // Counted from accept, so the idle exit can't cut off a slow handshake.
        let handshaking = activity.handshake();
        tokio::spawn(async move {
            match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake(tcp, &tls)).await {
                Ok(Ok(Some(stream))) => {
                    let _active = activity.begin();
                    drop(handshaking);
                    serve_connection(stream, router).await;
                }
                Ok(Ok(None)) => {}
                Ok(Err((offered, error))) => record_failure(&db, offered, error).await,
                Err(_) => tracing::debug!("handshake timed out"),
            }
        });
    }
}

type Stream = tokio_rustls::server::TlsStream<TcpStream>;

/// `Ok(None)`: nothing to serve (empty TCP probe, or an ACME validation handshake).
async fn handshake(tcp: TcpStream, tls: &TlsConfigs) -> Result<Option<Stream>, (Offered, String)> {
    let start = match LazyConfigAcceptor::new(Acceptor::default(), tcp).await {
        Ok(start) => start,
        // Health checks and port scanners connect and close without a ClientHello.
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err((Offered::default(), e.to_string())),
    };
    let hello = start.client_hello();
    let offered = Offered::from_hello(&hello);
    let (config, is_acme_challenge) = tls.select(hello.alpn());
    let mut stream = start
        .into_stream(config)
        .await
        .map_err(|e| (offered, e.to_string()))?;
    if is_acme_challenge {
        tracing::info!(kx_group = ?stream.get_ref().1.negotiated_key_exchange_group().map(|g| g.name()), "ACME TLS-ALPN-01 validation handshake");
        let _ = stream.shutdown().await;
        return Ok(None);
    }
    Ok(Some(stream))
}

async fn serve_connection(stream: Stream, router: Router) {
    let conn = stream.get_ref().1;
    let info = ConnInfo {
        kx_group: conn
            .negotiated_key_exchange_group()
            .map_or("none".into(), |g| format!("{:?}", g.name())),
        tls_version: conn
            .protocol_version()
            .map_or("none".into(), |v| format!("{v:?}")),
        cipher_suite: conn
            .negotiated_cipher_suite()
            .map_or("none".into(), |s| format!("{:?}", s.suite())),
        alpn: conn
            .alpn_protocol()
            .map(|a| String::from_utf8_lossy(a).into_owned()),
    };
    tracing::info!(
        kx_group = info.kx_group,
        tls_version = info.tls_version,
        cipher_suite = info.cipher_suite,
        alpn = info.alpn,
        "handshake ok"
    );
    let service = TowerToHyperService::new(router.layer(Extension(Arc::new(info))));
    if let Err(e) = hyper::server::conn::http1::Builder::new()
        // Activates hyper's default 30 s header read timeout.
        .timer(TokioTimer::new())
        .serve_connection(TokioIo::new(stream), service)
        .await
    {
        tracing::debug!(error = %e, "connection error");
    }
}

async fn record_failure(db: &SqlitePool, offered: Offered, error: String) {
    tracing::warn!(
        sni = offered.sni,
        alpn = offered.alpn,
        cipher_suites = offered.cipher_suites,
        offered_groups = offered.named_groups,
        error,
        "handshake failed"
    );
    let result = sqlx::query(
        "INSERT INTO handshake_failures (id, at, sni, alpn, offered_groups, error) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(crate::now_rfc3339())
    .bind(&offered.sni)
    .bind(&offered.alpn)
    .bind(&offered.named_groups)
    .bind(&error)
    .execute(db)
    .await;
    if let Err(e) = result {
        tracing::error!(error = %e, "insert handshake_failures failed");
    }
}
