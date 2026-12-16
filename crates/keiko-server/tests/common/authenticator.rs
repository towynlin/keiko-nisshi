//! A software WebAuthn authenticator for tests. Keys are generated at runtime.
//! Also compiled into `keiko_server::webauthn`'s unit tests.
#![allow(dead_code)]

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair, ML_DSA_44_SIGNING, ML_DSA_65_SIGNING,
    ML_DSA_87_SIGNING, PqdsaKeyPair,
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ciborium::Value;
use sha2::{Digest, Sha256};

pub const ML_DSA_44: i64 = -48;
pub const ML_DSA_65: i64 = -49;
pub const ML_DSA_87: i64 = -50;
pub const ES256: i64 = -7;

enum Key {
    MlDsa(PqdsaKeyPair),
    Es256(EcdsaKeyPair),
}

pub struct Authenticator {
    pub alg: i64,
    key: Key,
    pub credential_id: Vec<u8>,
    pub rp_id: String,
    pub flags: u8,
    /// The last count sent. Incremented before each assertion if `counts`.
    pub sign_count: u32,
    pub counts: bool,
    pub fmt: &'static str,
}

/// UP | UV.
pub const FLAGS: u8 = 0x05;

impl Authenticator {
    pub fn new(alg: i64, rp_id: &str) -> Self {
        let key = match alg {
            ML_DSA_44 => Key::MlDsa(PqdsaKeyPair::generate(&ML_DSA_44_SIGNING).unwrap()),
            ML_DSA_65 => Key::MlDsa(PqdsaKeyPair::generate(&ML_DSA_65_SIGNING).unwrap()),
            ML_DSA_87 => Key::MlDsa(PqdsaKeyPair::generate(&ML_DSA_87_SIGNING).unwrap()),
            ES256 => Key::Es256(EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap()),
            _ => panic!("unsupported alg {alg}"),
        };
        let mut credential_id = vec![0u8; 16];
        getrandom::fill(&mut credential_id).unwrap();
        Self {
            alg,
            key,
            credential_id,
            rp_id: rp_id.into(),
            flags: FLAGS,
            sign_count: 0,
            counts: true,
            fmt: "none",
        }
    }

    pub fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "type": kind,
            "challenge": URL_SAFE_NO_PAD.encode(challenge),
            "origin": origin,
            "crossOrigin": false,
        }))
        .unwrap()
    }

    pub fn cose_key(&self) -> Vec<u8> {
        let i = |n: i64| Value::Integer(n.into());
        let map = match &self.key {
            Key::MlDsa(k) => vec![
                (i(1), i(7)),
                (i(3), i(self.alg)),
                (i(-1), Value::Bytes(k.public_key().as_ref().to_vec())),
            ],
            Key::Es256(k) => {
                let point = k.public_key().as_ref();
                vec![
                    (i(1), i(2)),
                    (i(3), i(ES256)),
                    (i(-1), i(1)),
                    (i(-2), Value::Bytes(point[1..33].to_vec())),
                    (i(-3), Value::Bytes(point[33..65].to_vec())),
                ]
            }
        };
        let mut out = Vec::new();
        ciborium::into_writer(&Value::Map(map), &mut out).unwrap();
        out
    }

    fn auth_data(&self, count: u32, attested: bool) -> Vec<u8> {
        let mut d = Sha256::digest(self.rp_id.as_bytes()).to_vec();
        d.push(self.flags | if attested { 0x40 } else { 0 });
        d.extend_from_slice(&count.to_be_bytes());
        if attested {
            d.extend_from_slice(&[0u8; 16]); // AAGUID
            d.extend_from_slice(&(self.credential_id.len() as u16).to_be_bytes());
            d.extend_from_slice(&self.credential_id);
            d.extend_from_slice(&self.cose_key());
        }
        d
    }

    fn sign(&self, msg: &[u8]) -> Vec<u8> {
        match &self.key {
            Key::MlDsa(k) => {
                let mut sig = vec![0u8; k.algorithm().signature_len()];
                let n = k.sign(msg, &mut sig).unwrap();
                sig.truncate(n);
                sig
            }
            Key::Es256(k) => k.sign(&SystemRandom::new(), msg).unwrap().as_ref().to_vec(),
        }
    }

    /// `(clientDataJSON, attestationObject)` for `navigator.credentials.create()`.
    pub fn register(&self, challenge: &[u8], origin: &str) -> (Vec<u8>, Vec<u8>) {
        let cd = Self::client_data("webauthn.create", challenge, origin);
        let count = if self.counts { self.sign_count } else { 0 };
        let att = Value::Map(vec![
            (Value::Text("fmt".into()), Value::Text(self.fmt.into())),
            (Value::Text("attStmt".into()), Value::Map(vec![])),
            (
                Value::Text("authData".into()),
                Value::Bytes(self.auth_data(count, true)),
            ),
        ]);
        let mut out = Vec::new();
        ciborium::into_writer(&att, &mut out).unwrap();
        (cd, out)
    }

    /// `(clientDataJSON, authenticatorData, signature)` for `navigator.credentials.get()`.
    pub fn assert(&mut self, challenge: &[u8], origin: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let count = if self.counts {
            self.sign_count += 1;
            self.sign_count
        } else {
            0
        };
        let cd = Self::client_data("webauthn.get", challenge, origin);
        let ad = self.auth_data(count, false);
        let mut msg = ad.clone();
        msg.extend_from_slice(&Sha256::digest(&cd));
        let sig = self.sign(&msg);
        (cd, ad, sig)
    }
}
