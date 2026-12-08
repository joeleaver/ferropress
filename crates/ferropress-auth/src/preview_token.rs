//! Theme **preview tokens** (`docs/design/theme-editing.md` section 4.3).
//!
//! A preview token lets the sandboxed preview frame render one theme's draft, or one of its
//! revisions, without the session cookie: the frame runs in an opaque origin, so the browser
//! never sends it the cookie, and it must not have it. The token is the frame's whole
//! credential, so it carries exactly what it grants: one user, one theme, the draft or one
//! revision, for [`PREVIEW_TTL_MS`], and the credential it was minted with
//! ([`PreviewBinding`]).
//!
//! It is the session token's format (`base64url(payload) "." base64url(mac)`), signed under
//! a key derived for this purpose alone ([`SigningKey::for_purpose`]), so a preview token is
//! never a session cookie and a session cookie never a preview token. Verifying the MAC and
//! the expiry is not the whole check: the server also reads the user on each request, and
//! refuses the token when the user is gone or no longer holds `ManageThemes`, or when the
//! credential that minted it no longer stands: for a session, the user has logged out since
//! (the session generation signed into it moved), exactly as for a session; for an API
//! token (MCP's `preview_theme`), that token was revoked.

use serde::{Deserialize, Serialize};

use crate::SigningKey;
use crate::token::{TokenError, open, seal};

/// How long a preview token is valid: 15 minutes (section 4.3).
pub const PREVIEW_TTL_MS: i64 = 15 * 60 * 1000;

/// The purpose preview tokens are signed for ([`SigningKey::for_purpose`]).
const PURPOSE: &str = "theme-preview";

/// What a preview token shows: the theme's draft as it is at each request, or one revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewTarget {
    Draft,
    Revision(u64),
}

/// The credential a preview token was minted with, which it lives no longer than.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewBinding {
    /// Minted in the admin, with the session cookie: the user's session generation then, so
    /// a logout or a password change revokes the preview with the session.
    Session { session_gen: u64 },
    /// Minted over MCP, with an API token: that token's row id, so revoking the token
    /// revokes the preview.
    ApiToken { id: u64 },
}

/// The signed payload of a preview token. `iat`/`exp` are epoch millis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewClaims {
    /// The user the token was minted for.
    pub sub: u64,
    /// The credential it was minted with.
    pub bound: PreviewBinding,
    /// The theme previewed.
    pub theme: String,
    /// The draft or a revision.
    pub target: PreviewTarget,
    pub iat: i64,
    pub exp: i64,
}

impl PreviewClaims {
    /// Claims issued at `issued_ms`, valid for [`PREVIEW_TTL_MS`].
    pub fn new(
        user_id: u64,
        bound: PreviewBinding,
        theme: impl Into<String>,
        target: PreviewTarget,
        issued_ms: i64,
    ) -> Self {
        Self {
            sub: user_id,
            bound,
            theme: theme.into(),
            target,
            iat: issued_ms,
            exp: issued_ms.saturating_add(PREVIEW_TTL_MS),
        }
    }
}

/// Mint a preview token for `claims` under the server's signing key `key`. The token is
/// URL-safe (base64url and one `.`), so it can stand as a path segment.
pub fn mint(claims: &PreviewClaims, key: &SigningKey) -> String {
    // Serializing a struct of strings and integers can't fail; encode defensively.
    seal(
        &serde_json::to_vec(claims).unwrap_or_default(),
        &key.for_purpose(PURPOSE),
    )
}

/// Verify a preview token against the server's signing key `key` and check it hasn't
/// expired at `now_ms`. The MAC is checked before the payload is parsed.
pub fn verify(token: &str, key: &SigningKey, now_ms: i64) -> Result<PreviewClaims, TokenError> {
    let payload = open(token, &key.for_purpose(PURPOSE))?;
    let claims: PreviewClaims =
        serde_json::from_slice(&payload).map_err(|_| TokenError::Payload)?;
    if now_ms >= claims.exp {
        return Err(TokenError::Expired);
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::{self, SessionClaims};

    fn key() -> SigningKey {
        SigningKey::derive_from_secret("test-secret")
    }

    fn claims(target: PreviewTarget) -> PreviewClaims {
        PreviewClaims::new(
            42,
            PreviewBinding::Session { session_gen: 7 },
            "minimal",
            target,
            1_000,
        )
    }

    #[test]
    fn mint_then_verify_roundtrips_for_the_draft_and_a_revision() {
        for target in [PreviewTarget::Draft, PreviewTarget::Revision(32)] {
            let token = mint(&claims(target), &key());
            assert_eq!(verify(&token, &key(), 1_001), Ok(claims(target)));
        }
        let by_token = PreviewClaims {
            bound: PreviewBinding::ApiToken { id: 9 },
            ..claims(PreviewTarget::Draft)
        };
        assert_eq!(
            verify(&mint(&by_token, &key()), &key(), 1_001),
            Ok(by_token)
        );
    }

    #[test]
    fn a_token_is_one_path_segment() {
        let token = mint(&claims(PreviewTarget::Revision(3)), &key());
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
            "{token}"
        );
    }

    #[test]
    fn it_expires_after_fifteen_minutes() {
        let token = mint(&claims(PreviewTarget::Draft), &key());
        let exp = 1_000 + PREVIEW_TTL_MS;
        assert!(verify(&token, &key(), exp - 1).is_ok());
        assert_eq!(verify(&token, &key(), exp), Err(TokenError::Expired));
    }

    #[test]
    fn a_tampered_or_foreign_token_is_refused() {
        let token = mint(&claims(PreviewTarget::Revision(3)), &key());
        let other = SigningKey::derive_from_secret("another-site");
        assert_eq!(verify(&token, &other, 1_500), Err(TokenError::BadSignature));

        // Retarget the token at another theme, keeping its signature.
        let (_, sig) = token.split_once('.').unwrap();
        let mut forged = claims(PreviewTarget::Revision(3));
        forged.theme = "other".to_owned();
        let forged = format!(
            "{}.{sig}",
            base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                serde_json::to_vec(&forged).unwrap()
            )
        );
        assert_eq!(
            verify(&forged, &key(), 1_500),
            Err(TokenError::BadSignature)
        );
    }

    /// A preview token holds `sub`, `iat` and `exp`, fields a session token has, so the
    /// purpose key is what keeps it from passing as a session cookie.
    #[test]
    fn preview_and_session_tokens_never_verify_as_each_other() {
        let preview = mint(&claims(PreviewTarget::Draft), &key());
        assert_eq!(
            token::verify(&preview, &key(), 1_500),
            Err(TokenError::BadSignature)
        );
        let session = token::mint(&SessionClaims::new(42, 7, 1_000, 1_000_000), &key());
        assert_eq!(
            verify(&session, &key(), 1_500),
            Err(TokenError::BadSignature)
        );
    }
}
