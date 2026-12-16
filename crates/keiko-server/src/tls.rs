//! TLS policy (DESIGN §8): TLS 1.3 only, key exchange `X25519MLKEM768` only.

use std::sync::Arc;

use rustls::crypto::{CryptoProvider, SupportedKxGroup, aws_lc_rs};
use rustls::server::ResolvesServerCert;
use rustls::{ServerConfig, version::TLS13};

/// ALPN protocol of ACME TLS-ALPN-01 validation handshakes (RFC 8737).
pub const ACME_TLS_ALPN: &[u8] = b"acme-tls/1";

/// The only key-exchange groups the server offers. Tests assert on this.
pub fn server_kx_groups() -> Vec<&'static dyn SupportedKxGroup> {
    vec![aws_lc_rs::kx_group::X25519MLKEM768]
}

/// Groups for `acme-tls/1` handshakes when `ACME_CHALLENGE_ALLOW_CLASSICAL=true`.
/// Those handshakes carry no user data: the server closes them right after.
fn acme_classical_kx_groups() -> Vec<&'static dyn SupportedKxGroup> {
    vec![
        aws_lc_rs::kx_group::X25519MLKEM768,
        aws_lc_rs::kx_group::X25519,
    ]
}

fn provider(kx_groups: Vec<&'static dyn SupportedKxGroup>) -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        kx_groups,
        ..aws_lc_rs::default_provider()
    })
}

fn server_config(
    provider: Arc<CryptoProvider>,
    resolver: Arc<dyn ResolvesServerCert>,
    alpn: &[u8],
) -> Arc<ServerConfig> {
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])
        .expect("aws-lc-rs supports TLS 1.3")
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    config.alpn_protocols = vec![alpn.to_vec()];
    Arc::new(config)
}

/// How `acme-tls/1` handshakes are treated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcmeChallenge {
    /// No ACME (static certificate): every handshake gets the app config.
    Disabled,
    /// ACME validation handshakes are PQ-only too (the default).
    PqOnly,
    /// ACME validation handshakes may also use classical `X25519`.
    AllowClassical,
}

pub struct TlsConfigs {
    /// Every non-ACME handshake. Always PQ-only.
    pub app: Arc<ServerConfig>,
    /// Handshakes whose offered ALPN is exactly `[acme-tls/1]`.
    pub acme_challenge: Option<Arc<ServerConfig>>,
}

impl TlsConfigs {
    pub fn new(resolver: Arc<dyn ResolvesServerCert>, acme: AcmeChallenge) -> Self {
        let pq = provider(server_kx_groups());
        let acme_challenge = match acme {
            AcmeChallenge::Disabled => None,
            AcmeChallenge::PqOnly => Some(pq.clone()),
            AcmeChallenge::AllowClassical => Some(provider(acme_classical_kx_groups())),
        }
        .map(|p| server_config(p, resolver.clone(), ACME_TLS_ALPN));
        Self {
            app: server_config(pq, resolver, b"http/1.1"),
            acme_challenge,
        }
    }

    /// Pick the config for a ClientHello by its offered ALPN list.
    /// Returns the config and whether this is an ACME validation handshake.
    pub fn select<'a>(
        &self,
        alpn: Option<impl Iterator<Item = &'a [u8]>>,
    ) -> (Arc<ServerConfig>, bool) {
        let is_challenge =
            alpn.is_some_and(|mut a| a.next() == Some(ACME_TLS_ALPN) && a.next().is_none());
        match (&self.acme_challenge, is_challenge) {
            (Some(config), true) => (config.clone(), true),
            _ => (self.app.clone(), false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::NamedGroup;

    fn names(groups: &[&'static dyn SupportedKxGroup]) -> Vec<NamedGroup> {
        groups.iter().map(|g| g.name()).collect()
    }

    const CLASSICAL: &[NamedGroup] = &[
        NamedGroup::X25519,
        NamedGroup::X448,
        NamedGroup::secp256r1,
        NamedGroup::secp384r1,
        NamedGroup::secp521r1,
        NamedGroup::FFDHE2048,
        NamedGroup::FFDHE3072,
        NamedGroup::FFDHE4096,
        NamedGroup::FFDHE6144,
        NamedGroup::FFDHE8192,
    ];

    #[test]
    fn kx_groups_are_exactly_x25519mlkem768() {
        let groups = names(&server_kx_groups());
        assert_eq!(groups, [NamedGroup::X25519MLKEM768]);
        assert!(groups.iter().all(|g| !CLASSICAL.contains(g)));
    }

    fn configs(acme: AcmeChallenge) -> TlsConfigs {
        let key = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let ck = rustls::sign::CertifiedKey::from_der(
            vec![key.cert.der().clone()],
            rustls::pki_types::PrivateKeyDer::Pkcs8(key.key_pair.serialize_der().into()),
            &aws_lc_rs::default_provider(),
        )
        .unwrap();
        TlsConfigs::new(Arc::new(rustls::sign::SingleCertAndKey::from(ck)), acme)
    }

    fn kx_of(config: &ServerConfig) -> Vec<NamedGroup> {
        names(&config.crypto_provider().kx_groups)
    }

    #[test]
    fn app_config_is_pq_only_even_with_acme_flag_on() {
        let c = configs(AcmeChallenge::AllowClassical);
        assert_eq!(kx_of(&c.app), [NamedGroup::X25519MLKEM768]);
    }

    #[test]
    fn only_exact_acme_alpn_gets_classical_config() {
        let c = configs(AcmeChallenge::AllowClassical);
        let pick = |alpn: Option<&[&[u8]]>| c.select(alpn.map(|a| a.iter().copied()));
        for non_acme in [
            None,
            Some(&[][..]),
            Some(&[&b"http/1.1"[..]][..]),
            Some(&[&b"h2"[..], &b"http/1.1"[..]][..]),
            Some(&[ACME_TLS_ALPN, &b"http/1.1"[..]][..]),
            Some(&[&b"http/1.1"[..], ACME_TLS_ALPN][..]),
        ] {
            let (config, is_challenge) = pick(non_acme);
            assert!(!is_challenge, "{non_acme:?}");
            assert_eq!(kx_of(&config), [NamedGroup::X25519MLKEM768], "{non_acme:?}");
        }
        let (config, is_challenge) = pick(Some(&[ACME_TLS_ALPN]));
        assert!(is_challenge);
        assert_eq!(
            kx_of(&config),
            [NamedGroup::X25519MLKEM768, NamedGroup::X25519]
        );
    }

    #[test]
    fn acme_challenge_is_pq_only_by_default() {
        let c = configs(AcmeChallenge::PqOnly);
        let (config, is_challenge) = c.select(Some([ACME_TLS_ALPN].into_iter()));
        assert!(is_challenge);
        assert_eq!(kx_of(&config), [NamedGroup::X25519MLKEM768]);
    }
}
