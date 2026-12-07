//! Web Push message encryption (RFC 8291 over the RFC 8188 `aes128gcm` content coding) and the VAPID JWT (RFC 8292).
//!
//! The functions are pure apart from the ephemeral key and salt of [`encrypt`], which come from the OS generator. The
//! RFC 8291 Appendix A vector is checked in the tests with [`encrypt_with`], so the derivation is verified without a
//! push service.

use aes_gcm::Aes128Gcm;
use aes_gcm::aead::{Aead, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use sha2::Sha256;

use super::PushError;

/// Record size written into the content coding header. A single record holds the whole payload (RFC 8291 section 4).
pub const RECORD_SIZE: u32 = 4096;

/// Encrypts `plaintext` for the subscriber with a fresh ephemeral key and a random salt.
///
/// # Errors
///
/// [`PushError::Encryption`] if the subscriber key is not a valid P-256 point or the random source fails.
pub fn encrypt(ua_public: &[u8], auth: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, PushError> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| PushError::Encryption(e.to_string()))?;
    let as_private = ephemeral_private()?;
    encrypt_with(ua_public, auth, &as_private, &salt, plaintext)
}

/// Encrypts with the given application-server private key and salt. Exposed for the RFC 8291 test vector.
///
/// # Errors
///
/// [`PushError::Encryption`] for an invalid key or a failed AEAD operation.
pub fn encrypt_with(
    ua_public: &[u8],
    auth: &[u8],
    as_private: &[u8; 32],
    salt: &[u8; 16],
    plaintext: &[u8],
) -> Result<Vec<u8>, PushError> {
    let enc = |e: &dyn std::fmt::Display| PushError::Encryption(e.to_string());
    let ua = p256::PublicKey::from_sec1_bytes(ua_public).map_err(|e| enc(&e))?;
    let as_secret = p256::SecretKey::from_slice(as_private).map_err(|e| enc(&e))?;
    let as_public = as_secret.public_key().to_sec1_bytes();
    let shared = p256::ecdh::diffie_hellman(as_secret.to_nonzero_scalar(), ua.as_affine());

    // RFC 8291 section 3.3: IKM = HKDF(salt = auth, ikm = ecdh, info = "WebPush: info" || 0 || ua || as, 32 bytes).
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(&as_public);
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes())
        .expand(&key_info, &mut ikm)
        .map_err(|e| enc(&e))?;

    // RFC 8188 section 2.2: CEK and nonce from the salt and IKM.
    let hk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    hk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).map_err(|e| enc(&e))?;
    let mut nonce = [0u8; 12];
    hk.expand(b"Content-Encoding: nonce\0", &mut nonce).map_err(|e| enc(&e))?;

    // One record: plaintext, the padding delimiter 0x02, then AES-128-GCM with the tag appended.
    let mut record = plaintext.to_vec();
    record.push(0x02);
    let cipher = Aes128Gcm::new(&cek.into());
    let sealed = cipher.encrypt(&nonce.into(), record.as_slice()).map_err(|e| enc(&e))?;

    // Header: salt (16) || record size (4, big endian) || key id length (1) || key id (the as public key, 65 bytes).
    let mut body = Vec::with_capacity(86 + sealed.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(u8::try_from(as_public.len()).map_err(|e| enc(&e))?);
    body.extend_from_slice(&as_public);
    body.extend_from_slice(&sealed);
    Ok(body)
}

/// A fresh P-256 private scalar for one message. Retries on the (negligible) out-of-range draws.
pub(crate) fn ephemeral_private() -> Result<[u8; 32], PushError> {
    loop {
        let mut candidate = [0u8; 32];
        getrandom::fill(&mut candidate).map_err(|e| PushError::Encryption(e.to_string()))?;
        if p256::SecretKey::from_slice(&candidate).is_ok() {
            return Ok(candidate);
        }
    }
}

/// Builds the `Authorization` value of a push request: `vapid t=<jwt>, k=<public key>` (RFC 8292 section 3).
///
/// The JWT is signed ES256 over `header.claims`. `aud` is the origin of the push endpoint, `exp` is `exp_unix`.
///
/// # Errors
///
/// [`PushError::Encryption`] if the private key is invalid or the claims cannot be encoded.
pub fn vapid_authorization(
    private: &[u8; 32],
    public_b64: &str,
    audience: &str,
    exp_unix: i64,
) -> Result<String, PushError> {
    let key = SigningKey::from_slice(private).map_err(|e| PushError::Encryption(e.to_string()))?;
    let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims_json = serde_json::json!({ "aud": audience, "exp": exp_unix }).to_string();
    let claims = URL_SAFE_NO_PAD.encode(claims_json.as_bytes());
    let signing_input = format!("{header}.{claims}");
    let signature: Signature = key.sign(signing_input.as_bytes());
    let jwt = format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
    Ok(format!("vapid t={jwt}, k={public_b64}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(text: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(text.replace(char::is_whitespace, "")).expect("test vector decodes")
    }

    /// RFC 8291 Appendix A and Section 5 (the example body is the three base64url lines, joined).
    #[test]
    fn matches_rfc_8291_test_vector() {
        let as_private: [u8; 32] =
            b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").try_into().expect("32 bytes");
        let salt: [u8; 16] = b64("DGv6ra1nlYgDCS1FRnbzlw").try_into().expect("16 bytes");
        let ua_public =
            b64("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4");
        let auth = b64("BTBZMqHH6r4Tts7J_aSIgg");
        let plaintext = b"When I grow up, I want to be a watermelon";
        let expected = b64(concat!(
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml",
            "mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT",
            "pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
        ));
        let body = encrypt_with(&ua_public, &auth, &as_private, &salt, plaintext).expect("encrypt");
        assert_eq!(body, expected);
    }

    #[test]
    fn rejects_invalid_subscriber_key() {
        let as_private = [7u8; 32];
        let salt = [1u8; 16];
        let result = encrypt_with(&[4u8; 65], b"0123456789abcdef", &as_private, &salt, b"x");
        assert!(matches!(result, Err(PushError::Encryption(_))));
    }

    #[test]
    fn vapid_authorization_has_three_jwt_parts() {
        let private = [9u8; 32];
        let value =
            vapid_authorization(&private, "PUB", "https://push.example.test", 1_900_000_000).expect("sign");
        let jwt = value.trim_start_matches("vapid t=").split(',').next().expect("jwt");
        assert_eq!(jwt.split('.').count(), 3);
        assert!(value.ends_with(", k=PUB"));
    }
}
