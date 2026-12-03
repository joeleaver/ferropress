//! **API tokens**: long-lived, per-user bearer credentials for machine clients (MCP
//! agents first), the Ferropress counterpart of WordPress application passwords.
//!
//! A token is `fpat_` followed by 43 base64url characters: 32 bytes (256 bits) from
//! the OS random generator. Only its SHA-256 digest is stored. A fast hash is the
//! right one here, unlike for passwords: a token carries its full 256 bits of entropy,
//! so no dictionary or brute-force attack on a leaked digest is feasible, and a
//! digest (not a salted, slow hash) is what lets a request find its token by an index
//! lookup instead of trying every row.
//!
//! The token is shown once, when it is minted; afterwards only its [`hint`](MintedToken::hint)
//! (the prefix plus the first few characters) identifies it in a list.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

/// Every API token starts with this, so a leaked one is recognisable (secret scanners,
/// logs) and can't be mistaken for a session token or a password.
pub const TOKEN_PREFIX: &str = "fpat_";

/// Random bytes per token.
const TOKEN_BYTES: usize = 32;

/// Length of the base64url (unpadded) encoding of [`TOKEN_BYTES`].
const ENCODED_LEN: usize = 43;

/// How many characters of the random part the hint shows.
const HINT_CHARS: usize = 6;

/// A freshly minted token: the secret to hand to the user ONCE, and what to store.
pub struct MintedToken {
    /// The bearer secret, e.g. `fpat_k3J…`. Never stored.
    pub secret: String,
    /// The SHA-256 digest of `secret`, lowercase hex: the stored lookup key.
    pub digest: String,
    /// A short, non-secret label for lists: the prefix and the first characters.
    pub hint: String,
}

/// Mint a new token from the OS random generator.
pub fn mint() -> MintedToken {
    let mut bytes = [0u8; TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    let secret = format!("{TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes));
    MintedToken {
        digest: digest(&secret),
        hint: hint(&secret),
        secret,
    }
}

/// The stored lookup key for `secret`: its SHA-256 digest as lowercase hex.
pub fn digest(secret: &str) -> String {
    let hash = Sha256::digest(secret.as_bytes());
    let mut out = String::with_capacity(hash.len() * 2);
    for byte in hash {
        out.push(hex_digit(byte >> 4));
        out.push(hex_digit(byte & 0x0f));
    }
    out
}

/// Whether `candidate` has the shape of a token this module mints. A request
/// presenting anything else is refused without a store lookup.
pub fn is_well_formed(candidate: &str) -> bool {
    candidate.strip_prefix(TOKEN_PREFIX).is_some_and(|rest| {
        rest.len() == ENCODED_LEN
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

fn hint(secret: &str) -> String {
    let end = TOKEN_PREFIX.len() + HINT_CHARS;
    format!("{}…", &secret[..end])
}

fn hex_digit(nibble: u8) -> char {
    char::from_digit(u32::from(nibble), 16).expect("a nibble is a hex digit")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minted_token_is_well_formed_and_its_digest_matches() {
        let t = mint();
        assert!(t.secret.starts_with(TOKEN_PREFIX));
        assert!(is_well_formed(&t.secret), "{}", t.secret);
        assert_eq!(t.digest, digest(&t.secret));
        assert_eq!(t.digest.len(), 64);
        assert!(
            t.hint
                .starts_with(&t.secret[..TOKEN_PREFIX.len() + HINT_CHARS])
        );
        assert!(
            !t.hint
                .contains(&t.secret[TOKEN_PREFIX.len() + HINT_CHARS..])
        );
    }

    #[test]
    fn two_tokens_differ() {
        assert_ne!(mint().secret, mint().secret);
    }

    #[test]
    fn the_digest_is_sha256_hex() {
        // SHA-256("abc"), the FIPS 180-2 test vector.
        assert_eq!(
            digest("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn malformed_candidates_are_refused() {
        let good = mint().secret;
        assert!(!is_well_formed(""));
        assert!(!is_well_formed(&good[TOKEN_PREFIX.len()..]));
        assert!(!is_well_formed(&format!("{good}x")));
        assert!(!is_well_formed(&good[..good.len() - 1]));
        assert!(!is_well_formed(&format!("{}+{}", &good[..10], &good[11..])));
        assert!(!is_well_formed(&good.replace(TOKEN_PREFIX, "fpst_")));
    }
}
