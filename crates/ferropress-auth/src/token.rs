//! HMAC-SHA256 signed session tokens, revocable through the user's stored session generation.
//!
//! A token is `base64url(payload_json) "." base64url(hmac_sha256(key, payload))`.
//! The payload ([`SessionClaims`]) carries the user id, the user's session
//! generation, and an expiry. Verification recomputes the MAC in constant time,
//! then checks expiry. A verified token is NOT the whole check: the server reads
//! the user on each request and rejects a token whose `session_gen` differs from
//! the stored one (that is how logout and a password change revoke tokens), and
//! takes the user's role from that read, never from the token. Rotating the
//! signing key invalidates every outstanding token (an effective global logout).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// The 32-byte HMAC signing key. Derive it from an operator secret (any length)
/// via [`SigningKey::derive_from_secret`], or supply raw bytes. Keep it secret;
/// anyone with it can mint valid tokens.
#[derive(Clone)]
pub struct SigningKey([u8; 32]);

impl SigningKey {
    /// Use raw 32 key bytes directly.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Derive a key by SHA-256 of an operator-supplied secret string (so a secret
    /// of any length/shape from the `SecretStore` yields a fixed 32-byte key).
    pub fn derive_from_secret(secret: &str) -> Self {
        Self(Sha256::digest(secret.as_bytes()).into())
    }

    /// The key for one kind of token other than the session token, derived from this one:
    /// `HMAC-SHA256(self, "ferropress token purpose: " + purpose)`. Each kind signs under
    /// its own key, so a token minted for one purpose can never verify as another (a
    /// preview token is no session cookie, whatever its payload holds), while the server
    /// keeps one secret. Session tokens use the key itself, so existing cookies stay valid.
    pub fn for_purpose(&self, purpose: &str) -> Self {
        let mut mac = HmacSha256::new_from_slice(&self.0).expect("HMAC accepts a 32-byte key");
        mac.update(b"ferropress token purpose: ");
        mac.update(purpose.as_bytes());
        Self(mac.finalize().into_bytes().into())
    }

    /// The key bytes, for the crate's other primitives (sealing, [`crate::sealed`]).
    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

// Never print key material.
impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigningKey(<redacted>)")
    }
}

/// The signed, self-describing session payload. `exp`/`iat` are epoch **millis**
/// (UTC), matching `ferropress_core::value::now_millis`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionClaims {
    /// The authenticated user's object id.
    pub sub: u64,
    /// The user's session generation at login (`User.session_gen`). Required: a
    /// payload without it (a token from before revocation existed) fails to
    /// decode, so such a token is rejected rather than trusted.
    pub session_gen: u64,
    /// Issued-at (epoch millis).
    pub iat: i64,
    /// Expiry (epoch millis); the token is invalid at/after this instant.
    pub exp: i64,
}

impl SessionClaims {
    /// Build claims issued at `issued_ms` that expire `ttl_ms` later.
    pub fn new(user_id: u64, session_gen: u64, issued_ms: i64, ttl_ms: i64) -> Self {
        Self {
            sub: user_id,
            session_gen,
            iat: issued_ms,
            exp: issued_ms.saturating_add(ttl_ms),
        }
    }
}

/// Why a token failed verification. All variants are treated the same by callers
/// (reject → 401); the distinction exists for logging/tests.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TokenError {
    /// Not `payload.signature`, or a part wasn't valid base64url.
    #[error("malformed token")]
    Malformed,
    /// The signature did not match (forged/tampered/wrong key).
    #[error("bad token signature")]
    BadSignature,
    /// The payload decoded but wasn't valid claims JSON (including a payload
    /// missing a required claim, such as a legacy token without `session_gen`).
    #[error("invalid token payload")]
    Payload,
    /// `now >= exp`.
    #[error("token expired")]
    Expired,
}

/// Mint a signed token for `claims`.
pub fn mint(claims: &SessionClaims, key: &SigningKey) -> String {
    // `to_vec` on a plain struct of scalars/enum can't fail; encode defensively.
    seal(&serde_json::to_vec(claims).unwrap_or_default(), key)
}

/// Verify a token against `key` and check it hasn't expired at `now_ms`. On
/// success returns the decoded claims; otherwise a [`TokenError`]. The MAC is
/// verified in constant time BEFORE the payload is trusted/parsed.
pub fn verify(token: &str, key: &SigningKey, now_ms: i64) -> Result<SessionClaims, TokenError> {
    let payload = open(token, key)?;
    let claims: SessionClaims =
        serde_json::from_slice(&payload).map_err(|_| TokenError::Payload)?;

    if now_ms >= claims.exp {
        return Err(TokenError::Expired);
    }
    Ok(claims)
}

/// `base64url(payload) "." base64url(hmac_sha256(key, base64url(payload)))`: the token
/// format every signed token of this crate shares (each kind under its own key; see
/// [`SigningKey::for_purpose`]).
pub(crate) fn seal(payload: &[u8], key: &SigningKey) -> String {
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload);

    let mut mac = HmacSha256::new_from_slice(&key.0).expect("HMAC accepts a 32-byte key");
    mac.update(payload_b64.as_bytes());
    let sig = mac.finalize().into_bytes();
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig);

    format!("{payload_b64}.{sig_b64}")
}

/// The payload bytes of a [`seal`]ed token, once its MAC has been verified against `key` in
/// constant time. Nothing about the payload is trusted before that check.
pub(crate) fn open(token: &str, key: &SigningKey) -> Result<Vec<u8>, TokenError> {
    let (payload_b64, sig_b64) = token.split_once('.').ok_or(TokenError::Malformed)?;

    let sig = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| TokenError::Malformed)?;

    // Constant-time MAC check over the exact base64 payload bytes.
    let mut mac = HmacSha256::new_from_slice(&key.0).expect("HMAC accepts a 32-byte key");
    mac.update(payload_b64.as_bytes());
    mac.verify_slice(&sig)
        .map_err(|_| TokenError::BadSignature)?;

    // Signature is good — now the payload is trusted enough to decode.
    URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|_| TokenError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SigningKey {
        SigningKey::derive_from_secret("test-secret")
    }

    fn claims() -> SessionClaims {
        // issued at t=1000, valid for 1000ms (expires at 2000).
        SessionClaims::new(42, 7, 1_000, 1_000)
    }

    #[test]
    fn mint_then_verify_roundtrips() {
        let token = mint(&claims(), &key());
        let got = verify(&token, &key(), 1_500).expect("valid before expiry");
        assert_eq!(got, claims());
        assert_eq!(got.sub, 42);
        assert_eq!(got.session_gen, 7);
    }

    #[test]
    fn expired_token_is_rejected() {
        let token = mint(&claims(), &key());
        assert_eq!(verify(&token, &key(), 2_000), Err(TokenError::Expired));
        assert_eq!(verify(&token, &key(), 9_999), Err(TokenError::Expired));
    }

    #[test]
    fn wrong_key_is_bad_signature() {
        let token = mint(&claims(), &key());
        let other = SigningKey::derive_from_secret("different-secret");
        assert_eq!(verify(&token, &other, 1_500), Err(TokenError::BadSignature));
    }

    #[test]
    fn tampered_payload_is_bad_signature() {
        let token = mint(&claims(), &key());
        let (_payload, sig) = token.split_once('.').unwrap();
        // Forge a payload for another user; keep the old signature.
        let forged_claims = SessionClaims::new(1, 7, 1_000, 1_000);
        let forged_payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&forged_claims).unwrap());
        let forged = format!("{forged_payload}.{sig}");
        assert_eq!(
            verify(&forged, &key(), 1_500),
            Err(TokenError::BadSignature)
        );
    }

    /// Sign an arbitrary payload JSON the way [`mint`] does.
    fn sign_payload(payload: &serde_json::Value, key: &SigningKey) -> String {
        let payload_b64 = URL_SAFE_NO_PAD.encode(payload.to_string());
        let mut mac = HmacSha256::new_from_slice(&key.0).unwrap();
        mac.update(payload_b64.as_bytes());
        let sig_b64 = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!("{payload_b64}.{sig_b64}")
    }

    #[test]
    fn a_correctly_signed_legacy_token_without_session_gen_is_rejected() {
        // The token shape before revocation existed: a role, no generation.
        let legacy = serde_json::json!({"sub": 42, "role": "editor", "iat": 1_000, "exp": 2_000});
        assert_eq!(
            verify(&sign_payload(&legacy, &key()), &key(), 1_500),
            Err(TokenError::Payload)
        );
        // The same hand-signing with the generation added verifies, so the
        // rejection above is the missing claim.
        let current = serde_json::json!({"sub": 42, "session_gen": 7, "iat": 1_000, "exp": 2_000});
        assert_eq!(
            verify(&sign_payload(&current, &key()), &key(), 1_500),
            Ok(claims())
        );
    }

    #[test]
    fn malformed_tokens_are_rejected() {
        let k = key();
        assert_eq!(verify("no-dot", &k, 1_500), Err(TokenError::Malformed));
        assert!(verify("a.b.c", &k, 1_500).is_err());
        assert_eq!(verify("!!!.???", &k, 1_500), Err(TokenError::Malformed));
    }

    #[test]
    fn signing_key_debug_is_redacted() {
        assert_eq!(format!("{:?}", key()), "SigningKey(<redacted>)");
    }
}
