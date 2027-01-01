//! Web push message encryption: RFC 8291 over the `aes128gcm` coding (RFC 8188).
//!
//! The RFC allows only P-256, which a quantum computer breaks, so nothing private may
//! go in a push (ADR 0005).

use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{ECDH_P256, ParsedPublicKey, PrivateKey, UnparsedPublicKey, agree};
use aws_lc_rs::error::Unspecified;
use aws_lc_rs::hmac;

pub const PUBLIC_KEY_LEN: usize = 65;
pub const AUTH_LEN: usize = 16;
const SALT_LEN: usize = 16;
/// One record holds the whole message: push services accept at most 4096 bytes.
const RECORD_SIZE: u32 = 4096;
const TAG_LEN: usize = 16;

/// Whether these can be a subscription's keys: an uncompressed P-256 point on the curve,
/// and a 16-byte secret.
pub fn valid_keys(p256dh: &[u8], auth: &[u8]) -> bool {
    p256dh.len() == PUBLIC_KEY_LEN
        && p256dh[0] == 4
        && ParsedPublicKey::try_from(UnparsedPublicKey::new(&ECDH_P256, p256dh)).is_ok()
        && auth.len() == AUTH_LEN
}

/// The `aes128gcm` body for `plaintext`, with a new key and salt.
pub fn encrypt(p256dh: &[u8], auth: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, Unspecified> {
    let mut salt = [0; SALT_LEN];
    getrandom::fill(&mut salt).map_err(|_| Unspecified)?;
    seal(
        &PrivateKey::generate(&ECDH_P256)?,
        &salt,
        p256dh,
        auth,
        plaintext,
    )
}

/// HKDF-SHA-256 for outputs up to 32 bytes: one expand block.
fn hkdf(salt: &[u8], ikm: &[u8], info: &[&[u8]]) -> [u8; 32] {
    let prk = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, salt), ikm);
    let mut ctx = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, prk.as_ref()));
    for part in info {
        ctx.update(part);
    }
    ctx.update(&[1]);
    ctx.sign().as_ref().try_into().expect("SHA-256 is 32 bytes")
}

fn seal(
    private: &PrivateKey,
    salt: &[u8; SALT_LEN],
    p256dh: &[u8],
    auth: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, Unspecified> {
    // The record also holds a delimiter byte and the tag.
    if plaintext.len() + 1 + TAG_LEN > RECORD_SIZE as usize {
        return Err(Unspecified);
    }
    let public = private.compute_public_key()?;
    let public = public.as_ref();
    let peer = UnparsedPublicKey::new(&ECDH_P256, p256dh);
    let ikm = agree(private, peer, Unspecified, |secret| {
        Ok(hkdf(auth, secret, &[b"WebPush: info\0", p256dh, public]))
    })?;
    let key = hkdf(salt, &ikm, &[b"Content-Encoding: aes128gcm\0"]);
    let nonce = hkdf(salt, &ikm, &[b"Content-Encoding: nonce\0"]);

    let mut record = plaintext.to_vec();
    record.push(2); // Delimiter of the last record.
    LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key[..16])?).seal_in_place_append_tag(
        Nonce::try_assume_unique_for_key(&nonce[..12])?,
        Aad::empty(),
        &mut record,
    )?;

    let mut body = salt.to_vec();
    body.extend(RECORD_SIZE.to_be_bytes());
    body.push(public.len() as u8);
    body.extend(public);
    body.extend(record);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
    use serde_json::Value;

    use super::*;

    #[test]
    fn matches_the_rfc_8291_example() {
        let v: Value =
            serde_json::from_str(include_str!("../tests/fixtures/rfc8291.json")).unwrap();
        let b = |k: &str| B64.decode(v[k].as_str().unwrap()).unwrap();
        let private = PrivateKey::from_private_key(&ECDH_P256, &b("as_private")).unwrap();
        let salt = b("salt").try_into().unwrap();
        let plaintext = v["plaintext"].as_str().unwrap().as_bytes();
        let body = seal(
            &private,
            &salt,
            &b("ua_public"),
            &b("auth_secret"),
            plaintext,
        )
        .unwrap();
        assert_eq!(B64.encode(body), v["message"]);
    }

    #[test]
    fn rejects_bad_keys() {
        let key = PrivateKey::generate(&ECDH_P256).unwrap();
        let public = key.compute_public_key().unwrap();
        let public = public.as_ref();
        let auth = [0; AUTH_LEN];
        assert!(valid_keys(public, &auth));
        assert!(!valid_keys(public, &auth[1..]));
        assert!(!valid_keys(&public[1..], &auth));
        assert!(!valid_keys(&[], &auth));
        let mut off_curve = public.to_vec();
        off_curve[64] ^= 1;
        assert!(!valid_keys(&off_curve, &auth));
    }
}
