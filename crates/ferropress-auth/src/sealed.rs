//! Secrets kept in the database, sealed (`docs/design/forms.md`, 4.6).
//!
//! Two kinds of secret live in the store: a plugin's `secret` settings (an API key an
//! owner pasted in the admin) and each form webhook's signing secret. Neither may be
//! readable from a database dump, so each is sealed with XChaCha20-Poly1305 under a key
//! derived from the server secret Ferropress already loads, through the same
//! purpose-separated derivation tickets and sessions use
//! ([`SigningKey::for_purpose`]`("stored secrets")`).
//!
//! - **Bound to its slot.** Every seal names the slot it is stored in (`plugin:<id>:<key>`,
//!   `webhook:<form uuid>:<action id>`) as associated data, so a sealed value copied into
//!   another slot does not open there: one plugin can't be handed another's key by moving
//!   rows around.
//! - **A new nonce per seal.** 24 random bytes (XChaCha's nonce is long enough that random
//!   nonces never collide in practice), so sealing the same value twice gives two unrelated
//!   strings.
//! - **A changed server secret.** Values sealed under the old one no longer open:
//!   [`Sealer::open`] answers [`OpenError::DoesNotOpen`], which callers show as "needs
//!   re-entry" and treat as absent. It can't be told apart from tampering, and needs none:
//!   either way the value is unusable and has to be entered again.
//!
//! A sealed value is `fps1.` followed by the unpadded base64url of nonce and ciphertext.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

use crate::SigningKey;

/// The derivation purpose of the sealing key.
const PURPOSE: &str = "stored secrets";
/// The prefix of a sealed value: the format's version.
const PREFIX: &str = "fps1.";
/// XChaCha20's nonce length.
const NONCE_LEN: usize = 24;
/// Poly1305's tag length.
const TAG_LEN: usize = 16;

/// A sealed secret as it is stored. It reveals nothing but the secret's length.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct SealedSecret(String);

impl SealedSecret {
    /// A stored value, read back. Whether it opens is [`Sealer::open`]'s answer.
    pub fn from_stored(value: String) -> Self {
        Self(value)
    }

    /// The value to store.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a sealed value gave nothing back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    /// Not a sealed value at all (wrong prefix, bad base64, too short).
    #[error("not a sealed secret")]
    Malformed,
    /// Sealed under another server secret, for another slot, or altered.
    #[error("the secret does not open with this server's key; enter it again")]
    DoesNotOpen,
}

/// Seals and opens stored secrets under the key derived from the server secret.
#[derive(Clone)]
pub struct Sealer {
    cipher: XChaCha20Poly1305,
}

// Never print key material.
impl std::fmt::Debug for Sealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sealer(<redacted>)")
    }
}

impl Sealer {
    /// The sealer of the server whose secret derives `server_key`.
    pub fn new(server_key: &SigningKey) -> Self {
        let key = server_key.for_purpose(PURPOSE);
        Self {
            cipher: XChaCha20Poly1305::new(key.bytes().into()),
        }
    }

    /// Seal `plaintext` for `slot`, the place it will be stored.
    pub fn seal(&self, slot: &str, plaintext: &[u8]) -> SealedSecret {
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: slot.as_bytes(),
                },
            )
            .expect("XChaCha20-Poly1305 encrypts any message that fits in memory");
        let mut raw = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        raw.extend_from_slice(&nonce);
        raw.extend_from_slice(&ciphertext);
        SealedSecret(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(raw)))
    }

    /// Open `sealed`, which must have been sealed for `slot` under this server's key.
    pub fn open(&self, slot: &str, sealed: &SealedSecret) -> Result<Vec<u8>, OpenError> {
        let encoded = sealed.0.strip_prefix(PREFIX).ok_or(OpenError::Malformed)?;
        let raw = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| OpenError::Malformed)?;
        if raw.len() < NONCE_LEN + TAG_LEN {
            return Err(OpenError::Malformed);
        }
        let (nonce, ciphertext) = raw.split_at(NONCE_LEN);
        self.cipher
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ciphertext,
                    aad: slot.as_bytes(),
                },
            )
            .map_err(|_| OpenError::DoesNotOpen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealer(secret: &str) -> Sealer {
        Sealer::new(&SigningKey::derive_from_secret(secret))
    }

    #[test]
    fn a_sealed_value_opens_in_its_slot_and_hides_the_plaintext() {
        let s = sealer("server secret");
        let sealed = s.seal("plugin:list-sync:api_key", b"sk_live_123");
        assert!(sealed.as_str().starts_with("fps1."));
        assert!(!sealed.as_str().contains("sk_live_123"));
        assert_eq!(
            s.open("plugin:list-sync:api_key", &sealed).unwrap(),
            b"sk_live_123"
        );
    }

    #[test]
    fn sealing_twice_gives_unrelated_values() {
        let s = sealer("server secret");
        assert_ne!(s.seal("slot", b"same"), s.seal("slot", b"same"));
    }

    #[test]
    fn another_slot_or_server_secret_does_not_open_it() {
        let s = sealer("server secret");
        let sealed = s.seal("plugin:a:key", b"value");
        assert_eq!(s.open("plugin:b:key", &sealed), Err(OpenError::DoesNotOpen));
        assert_eq!(
            sealer("rotated secret").open("plugin:a:key", &sealed),
            Err(OpenError::DoesNotOpen)
        );
    }

    #[test]
    fn an_altered_or_malformed_value_does_not_open() {
        let s = sealer("server secret");
        let sealed = s.seal("slot", b"value");
        let mut altered = sealed.as_str().to_owned();
        let last = altered.pop().unwrap();
        altered.push(if last == 'A' { 'B' } else { 'A' });
        assert_eq!(
            s.open("slot", &SealedSecret::from_stored(altered)),
            Err(OpenError::DoesNotOpen)
        );
        for bad in ["", "fps1.", "fps1.!!", "fps2.AAAA", "value"] {
            assert_eq!(
                s.open("slot", &SealedSecret::from_stored(bad.to_owned())),
                Err(OpenError::Malformed),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_key_is_not_the_session_key() {
        // A sealed value must not be openable by a cipher keyed with the session key
        // itself: the derivation separates them.
        let server = SigningKey::derive_from_secret("server secret");
        let sealed = Sealer::new(&server).seal("slot", b"value");
        let session_keyed = Sealer {
            cipher: XChaCha20Poly1305::new(server.bytes().into()),
        };
        assert_eq!(
            session_keyed.open("slot", &sealed),
            Err(OpenError::DoesNotOpen)
        );
    }
}
