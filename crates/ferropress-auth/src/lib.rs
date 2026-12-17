//! # ferropress-auth
//!
//! Admin authentication primitives, kept deliberately small and transport-free so
//! they are pure and host-unit-testable:
//!
//! * [`password`] — Argon2id password hashing + constant-time verification against
//!   the `User.password_hash` column.
//! * [`token`] — HMAC-SHA256 signed session tokens. Ferropress's schema has no
//!   `Session` entity, so a login mints a self-describing, signed, expiring token
//!   carrying the user id and the user's session generation. Verifying the token
//!   needs only the signing key; the server then reads the user to check the
//!   generation (revocation) and take the current role. The token is carried in
//!   an HttpOnly cookie that `ferropress-http` sets/reads from raw headers (no
//!   cookie crate).
//! * [`preview_token`] — the theme preview frame's credential: one user, one theme,
//!   its draft or one revision, for 15 minutes, signed under a key of its own.
//! * [`sealed`] — secrets kept in the database (a plugin's `secret` settings, a form
//!   webhook's signing secret), encrypted under a key derived from the server secret.
//! * [`form_keys`] — form intake's time-to-submit ticket and the hash its rate limiter
//!   knows a client by, each under a key of its own.
//!
//! This crate knows nothing about HTTP, cookies, the store, rhypedb, or rinch.

pub mod api_token;
pub mod form_keys;
pub mod password;
pub mod preview_token;
pub mod sealed;
pub mod token;

pub use password::{hash_password, verify_dummy, verify_password};
pub use sealed::{OpenError, SealedSecret, Sealer};
pub use token::{SessionClaims, SigningKey, TokenError};
