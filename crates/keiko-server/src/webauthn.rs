//! Minimal server-side WebAuthn: registration with `none` attestation and assertion
//! verification. ML-DSA (COSE algs -48/-49/-50, RFC 9964) and, outside strict mode, ES256.
//! Signatures are verified with aws-lc-rs. No library verifies ML-DSA passkeys yet.

use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1, ML_DSA_44, ML_DSA_65, ML_DSA_87, UnparsedPublicKey,
    VerificationAlgorithm,
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ciborium::Value;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
const FLAG_AT: u8 = 0x40;
/// WebAuthn L3 §6.5.1: credential IDs are at most 1023 bytes.
const MAX_CREDENTIAL_ID: usize = 1023;

/// Accepted COSE signature algorithms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alg {
    MlDsa44,
    MlDsa65,
    MlDsa87,
    /// Classical. Only when `PASSKEY_STRICT=false`.
    Es256,
}

impl Alg {
    pub const PQ: [Alg; 3] = [Alg::MlDsa65, Alg::MlDsa44, Alg::MlDsa87];

    pub fn from_cose(alg: i64) -> Option<Self> {
        match alg {
            -48 => Some(Alg::MlDsa44),
            -49 => Some(Alg::MlDsa65),
            -50 => Some(Alg::MlDsa87),
            -7 => Some(Alg::Es256),
            _ => None,
        }
    }

    pub fn cose(self) -> i64 {
        match self {
            Alg::MlDsa44 => -48,
            Alg::MlDsa65 => -49,
            Alg::MlDsa87 => -50,
            Alg::Es256 => -7,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Alg::MlDsa44 => "ML-DSA-44",
            Alg::MlDsa65 => "ML-DSA-65",
            Alg::MlDsa87 => "ML-DSA-87",
            Alg::Es256 => "ES256",
        }
    }

    pub fn is_pq(self) -> bool {
        self != Alg::Es256
    }

    /// Length of the stored public key: raw ML-DSA key, or an uncompressed P-256 point.
    fn public_key_len(self) -> usize {
        match self {
            Alg::MlDsa44 => 1312,
            Alg::MlDsa65 => 1952,
            Alg::MlDsa87 => 2592,
            Alg::Es256 => 65,
        }
    }

    fn verifier(self) -> &'static dyn VerificationAlgorithm {
        match self {
            Alg::MlDsa44 => &ML_DSA_44,
            Alg::MlDsa65 => &ML_DSA_65,
            Alg::MlDsa87 => &ML_DSA_87,
            Alg::Es256 => &ECDSA_P256_SHA256_ASN1,
        }
    }
}

/// The relying party: `rp_id` is the host of `origin`.
#[derive(Clone, Debug)]
pub struct Rp {
    pub id: String,
    pub origin: String,
    /// Accept only ML-DSA (`PASSKEY_STRICT`, default `true`).
    pub strict: bool,
}

impl Rp {
    /// `origin` is `https://host[:port]`.
    pub fn new(origin: &str, strict: bool) -> Self {
        let host = origin.strip_prefix("https://").unwrap_or(origin);
        let id = host.rsplit_once(':').map_or(host, |(h, _)| h);
        Self {
            id: id.to_owned(),
            origin: origin.to_owned(),
            strict,
        }
    }

    /// Algorithms offered at registration, most preferred first.
    pub fn algs(&self) -> Vec<Alg> {
        let mut algs = Alg::PQ.to_vec();
        if !self.strict {
            algs.push(Alg::Es256);
        }
        algs
    }

    fn allows(&self, alg: Alg) -> bool {
        alg.is_pq() || !self.strict
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Encoding,
    Type,
    Challenge,
    Origin,
    RpId,
    Flags,
    Attestation,
    Key,
    /// Classical algorithm in strict mode, or unknown algorithm. Carries the COSE id, if any.
    Alg(Option<i64>),
    Signature,
    Counter,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

/// A verified new credential.
#[derive(Debug)]
pub struct NewCredential {
    pub id: Vec<u8>,
    pub alg: Alg,
    pub public_key: Vec<u8>,
    pub sign_count: u32,
}

/// A stored credential.
pub struct Stored<'a> {
    pub alg: Alg,
    pub public_key: &'a [u8],
    pub sign_count: u32,
}

/// The fields of an assertion response.
pub struct Assertion<'a> {
    pub client_data_json: &'a [u8],
    pub authenticator_data: &'a [u8],
    pub signature: &'a [u8],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: bool,
}

pub fn b64(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

pub fn unb64(s: &str) -> Result<Vec<u8>, Error> {
    URL_SAFE_NO_PAD.decode(s).map_err(|_| Error::Encoding)
}

/// The challenge in `clientDataJSON`, base64url as sent. Used to look up the stored challenge.
pub fn client_challenge(client_data_json: &[u8]) -> Result<String, Error> {
    let cd: ClientData = serde_json::from_slice(client_data_json).map_err(|_| Error::Encoding)?;
    Ok(cd.challenge)
}

fn check_client_data(rp: &Rp, json: &[u8], kind: &str, challenge: &[u8]) -> Result<(), Error> {
    let cd: ClientData = serde_json::from_slice(json).map_err(|_| Error::Encoding)?;
    if cd.kind != kind {
        return Err(Error::Type);
    }
    let got = unb64(&cd.challenge).map_err(|_| Error::Challenge)?;
    if !bool::from(got.ct_eq(challenge)) {
        return Err(Error::Challenge);
    }
    if cd.origin != rp.origin || cd.cross_origin {
        return Err(Error::Origin);
    }
    Ok(())
}

struct AuthData<'a> {
    flags: u8,
    sign_count: u32,
    /// Attested credential data and extensions, if any.
    rest: &'a [u8],
}

fn parse_auth_data<'a>(rp: &Rp, data: &'a [u8]) -> Result<AuthData<'a>, Error> {
    if data.len() < 37 {
        return Err(Error::Encoding);
    }
    let rp_hash: [u8; 32] = Sha256::digest(rp.id.as_bytes()).into();
    if !bool::from(data[..32].ct_eq(&rp_hash)) {
        return Err(Error::RpId);
    }
    let flags = data[32];
    if flags & (FLAG_UP | FLAG_UV) != FLAG_UP | FLAG_UV {
        return Err(Error::Flags);
    }
    Ok(AuthData {
        flags,
        sign_count: u32::from_be_bytes(data[33..37].try_into().unwrap()),
        rest: &data[37..],
    })
}

fn int(v: &Value) -> Option<i128> {
    v.as_integer().map(i128::from)
}

fn get(map: &[(Value, Value)], key: i128) -> Option<&Value> {
    map.iter()
        .find(|(k, _)| int(k) == Some(key))
        .map(|(_, v)| v)
}

/// Parse a COSE_Key into its algorithm and stored public key bytes.
fn parse_cose_key(key: &Value) -> Result<(Alg, Vec<u8>), Error> {
    let map = key.as_map().ok_or(Error::Key)?;
    let cose = get(map, 3)
        .and_then(int)
        .and_then(|a| i64::try_from(a).ok());
    let alg = cose.and_then(Alg::from_cose).ok_or(Error::Alg(cose))?;
    let kty = get(map, 1).and_then(int).ok_or(Error::Key)?;
    let bytes = |label| get(map, label).and_then(Value::as_bytes).ok_or(Error::Key);
    let public_key = if alg.is_pq() {
        // AKP key type (RFC 9964): `pub` (-1) is the raw public key.
        if kty != 7 {
            return Err(Error::Key);
        }
        bytes(-1)?.clone()
    } else {
        // EC2, P-256 (crv 1).
        if kty != 2 || get(map, -1).and_then(int) != Some(1) {
            return Err(Error::Key);
        }
        let (x, y) = (bytes(-2)?, bytes(-3)?);
        if x.len() != 32 || y.len() != 32 {
            return Err(Error::Key);
        }
        [&[0x04][..], x, y].concat()
    };
    if public_key.len() != alg.public_key_len() {
        return Err(Error::Key);
    }
    Ok((alg, public_key))
}

/// Verify a `navigator.credentials.create()` response against the single-use `challenge`.
pub fn verify_registration(
    rp: &Rp,
    challenge: &[u8],
    client_data_json: &[u8],
    attestation_object: &[u8],
) -> Result<NewCredential, Error> {
    check_client_data(rp, client_data_json, "webauthn.create", challenge)?;
    let att: Value = ciborium::from_reader(attestation_object).map_err(|_| Error::Encoding)?;
    let att = att.as_map().ok_or(Error::Encoding)?;
    let field = |name: &str| {
        att.iter()
            .find(|(k, _)| k.as_text() == Some(name))
            .map(|(_, v)| v)
    };
    // Attestation `none` only: we don't trust any authenticator vendor's attestation.
    let none = field("fmt").and_then(Value::as_text) == Some("none")
        && field("attStmt")
            .and_then(Value::as_map)
            .is_some_and(Vec::is_empty);
    if !none {
        return Err(Error::Attestation);
    }
    let auth_data = field("authData")
        .and_then(Value::as_bytes)
        .ok_or(Error::Encoding)?;
    let ad = parse_auth_data(rp, auth_data)?;
    if ad.flags & FLAG_AT == 0 || ad.rest.len() < 18 {
        return Err(Error::Flags);
    }
    let id_len = u16::from_be_bytes([ad.rest[16], ad.rest[17]]) as usize;
    let rest = &ad.rest[18..];
    if id_len == 0 || id_len > MAX_CREDENTIAL_ID || rest.len() < id_len {
        return Err(Error::Encoding);
    }
    let (id, mut key_bytes) = rest.split_at(id_len);
    // Any extensions after the key are ignored.
    let key: Value = ciborium::from_reader(&mut key_bytes).map_err(|_| Error::Key)?;
    let (alg, public_key) = parse_cose_key(&key)?;
    if !rp.allows(alg) {
        return Err(Error::Alg(Some(alg.cose())));
    }
    Ok(NewCredential {
        id: id.to_vec(),
        alg,
        public_key,
        sign_count: ad.sign_count,
    })
}

/// Verify a `navigator.credentials.get()` response. Returns the new sign count.
pub fn verify_assertion(
    rp: &Rp,
    challenge: &[u8],
    stored: &Stored<'_>,
    a: &Assertion<'_>,
) -> Result<u32, Error> {
    if !rp.allows(stored.alg) {
        return Err(Error::Alg(Some(stored.alg.cose())));
    }
    check_client_data(rp, a.client_data_json, "webauthn.get", challenge)?;
    let ad = parse_auth_data(rp, a.authenticator_data)?;
    let mut msg = a.authenticator_data.to_vec();
    msg.extend_from_slice(&Sha256::digest(a.client_data_json));
    UnparsedPublicKey::new(stored.alg.verifier(), stored.public_key)
        .verify(&msg, a.signature)
        .map_err(|_| Error::Signature)?;
    // Authenticators that don't count report 0 every time.
    if (ad.sign_count != 0 || stored.sign_count != 0) && ad.sign_count <= stored.sign_count {
        return Err(Error::Counter);
    }
    Ok(ad.sign_count)
}

#[cfg(test)]
#[path = "../tests/common/authenticator.rs"]
mod authenticator;

#[cfg(test)]
mod tests {
    use super::authenticator::{Authenticator, ES256, ML_DSA_44, ML_DSA_65, ML_DSA_87};
    use super::*;

    const ORIGIN: &str = "https://keiko.example:8443";

    fn rp(strict: bool) -> Rp {
        Rp::new(ORIGIN, strict)
    }

    fn challenge() -> Vec<u8> {
        let mut c = vec![0u8; 32];
        getrandom::fill(&mut c).unwrap();
        c
    }

    fn register(rp: &Rp, a: &Authenticator) -> Result<NewCredential, Error> {
        let c = challenge();
        let (cd, att) = a.register(&c, &rp.origin);
        verify_registration(rp, &c, &cd, &att)
    }

    fn login(
        rp: &Rp,
        a: &mut Authenticator,
        cred: &NewCredential,
        count: u32,
    ) -> Result<u32, Error> {
        let c = challenge();
        let (cd, ad, sig) = a.assert(&c, &rp.origin);
        let stored = Stored {
            alg: cred.alg,
            public_key: &cred.public_key,
            sign_count: count,
        };
        verify_assertion(
            rp,
            &c,
            &stored,
            &Assertion {
                client_data_json: &cd,
                authenticator_data: &ad,
                signature: &sig,
            },
        )
    }

    #[test]
    fn rp_id_is_host_without_port() {
        assert_eq!(rp(true).id, "keiko.example");
        assert_eq!(Rp::new("https://localhost", true).id, "localhost");
    }

    #[test]
    fn ml_dsa_register_and_login() {
        let rp = rp(true);
        for alg in [ML_DSA_44, ML_DSA_65, ML_DSA_87] {
            let mut a = Authenticator::new(alg, &rp.id);
            let cred = register(&rp, &a).unwrap();
            assert_eq!(cred.alg.cose(), alg);
            assert_eq!(cred.id, a.credential_id);
            assert_eq!(login(&rp, &mut a, &cred, 0), Ok(1));
            assert_eq!(login(&rp, &mut a, &cred, 1), Ok(2));
        }
    }

    #[test]
    fn es256_only_outside_strict_mode() {
        let mut a = Authenticator::new(ES256, "keiko.example");
        assert_eq!(register(&rp(true), &a).unwrap_err(), Error::Alg(Some(-7)));
        let cred = register(&rp(false), &a).unwrap();
        assert_eq!(cred.alg, Alg::Es256);
        assert_eq!(login(&rp(false), &mut a, &cred, 0), Ok(1));
        // A classical credential registered earlier stops working when strict is back on.
        assert_eq!(
            login(&rp(true), &mut a, &cred, 1),
            Err(Error::Alg(Some(-7)))
        );
        assert!(!rp(true).algs().contains(&Alg::Es256));
        assert!(rp(false).algs().contains(&Alg::Es256));
    }

    #[test]
    fn wrong_origin_rejected() {
        let rp = rp(true);
        let mut a = Authenticator::new(ML_DSA_65, &rp.id);
        let c = challenge();
        let (cd, att) = a.register(&c, "https://evil.example");
        assert_eq!(
            verify_registration(&rp, &c, &cd, &att).unwrap_err(),
            Error::Origin
        );

        let cred = register(&rp, &a).unwrap();
        let (cd, ad, sig) = a.assert(&c, "https://keiko.example");
        let stored = Stored {
            alg: cred.alg,
            public_key: &cred.public_key,
            sign_count: 0,
        };
        let r = verify_assertion(
            &rp,
            &c,
            &stored,
            &Assertion {
                client_data_json: &cd,
                authenticator_data: &ad,
                signature: &sig,
            },
        );
        assert_eq!(r, Err(Error::Origin));
    }

    #[test]
    fn wrong_challenge_rejected() {
        let rp = rp(true);
        let a = Authenticator::new(ML_DSA_65, &rp.id);
        let (cd, att) = a.register(&challenge(), &rp.origin);
        assert_eq!(
            verify_registration(&rp, &challenge(), &cd, &att).unwrap_err(),
            Error::Challenge
        );
    }

    #[test]
    fn wrong_rp_id_rejected() {
        let rp = rp(true);
        let a = Authenticator::new(ML_DSA_65, "evil.example");
        assert_eq!(register(&rp, &a).unwrap_err(), Error::RpId);
    }

    #[test]
    fn missing_user_verification_rejected() {
        let rp = rp(true);
        let mut a = Authenticator::new(ML_DSA_65, &rp.id);
        a.flags = FLAG_UP;
        assert_eq!(register(&rp, &a).unwrap_err(), Error::Flags);
    }

    #[test]
    fn counter_regression_rejected() {
        let rp = rp(true);
        let mut a = Authenticator::new(ML_DSA_65, &rp.id);
        let cred = register(&rp, &a).unwrap();
        // The authenticator sends its count + 1.
        a.sign_count = 4;
        assert_eq!(login(&rp, &mut a, &cred, 9), Err(Error::Counter));
        a.sign_count = 8;
        assert_eq!(login(&rp, &mut a, &cred, 9), Err(Error::Counter));
        a.sign_count = 9;
        assert_eq!(login(&rp, &mut a, &cred, 9), Ok(10));
        // Counterless authenticators always send 0.
        a.counts = false;
        let cred0 = register(&rp, &a).unwrap();
        assert_eq!(login(&rp, &mut a, &cred0, 0), Ok(0));
    }

    #[test]
    fn bad_signature_and_other_key_rejected() {
        let rp = rp(true);
        let mut a = Authenticator::new(ML_DSA_65, &rp.id);
        let other = Authenticator::new(ML_DSA_65, &rp.id);
        let cred = register(&rp, &other).unwrap();
        assert_eq!(login(&rp, &mut a, &cred, 0), Err(Error::Signature));
    }

    #[test]
    fn attestation_other_than_none_rejected() {
        let rp = rp(true);
        let mut a = Authenticator::new(ML_DSA_65, &rp.id);
        a.fmt = "packed";
        assert_eq!(register(&rp, &a).unwrap_err(), Error::Attestation);
    }
}
