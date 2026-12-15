//! Core's signed webhook action (`docs/design/forms.md`, 4.4; the receiver's side is
//! `docs/form-webhooks.md`).
//!
//! `kind: "webhook"`, config `{url}`. Each attempt `POST`s the delivery's payload as
//! JSON, with a 10-second timeout and no redirect followed, carrying:
//!
//! - `Ferropress-Delivery: <delivery key>`, the idempotency key;
//! - `Ferropress-Signature: t=<unix seconds>,v1=<hex HMAC-SHA256(secret, "<t>.<body>")>`
//!   ([`signature`]). The HMAC key is the secret exactly as it was shown (its UTF-8
//!   bytes).
//!
//! `2xx` is `done`; `408`, `429` (its `Retry-After` honoured), `5xx`, timeouts and
//! connection errors are `retry`; any other answer, a redirect included, is `failed`.
//! A target the SSRF guard ([`guard`]) refuses is `failed` too: the URL needs changing.
//!
//! The secret is generated here ([`new_secret`]: 32 random bytes, shown once as 64 hex
//! characters) and stored sealed inside the action ([`seal_secret`]), bound to its form
//! and action. If the server secret changed since, it no longer opens: the attempt is
//! retried with a message saying the secret needs rotating.

mod client;
pub mod guard;

pub use guard::{GuardError, WebhookPolicy, check_url};

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use ferropress_auth::{SealedSecret, Sealer};
use ferropress_core::forms::{WebhookConfig, webhook_secret_slot};
use hmac::{Hmac, Mac};
use sha2::Sha256;

use super::delivery::{ActionRunner, AttemptResult, DeliveryJob, Outcome};

/// How long one attempt may take, connection and TLS included.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// The idempotency header.
pub const DELIVERY_HEADER: &str = "ferropress-delivery";
/// The signature header.
pub const SIGNATURE_HEADER: &str = "ferropress-signature";
/// The most of a receiver's body a log message quotes, in characters.
const QUOTE_MAX: usize = 200;

/// A new webhook signing secret: 32 random bytes as 64 lower-case hex characters. Show
/// it once; store it only through [`seal_secret`].
pub fn new_secret() -> String {
    use rand_core::RngCore;
    let mut bytes = [0u8; 32];
    rand_core::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `secret` sealed for action `action_id` of form `form_uuid`: the value of the
/// action's `secret`.
pub fn seal_secret(sealer: &Sealer, form_uuid: &str, action_id: &str, secret: &str) -> String {
    sealer
        .seal(
            &webhook_secret_slot(form_uuid, action_id),
            secret.as_bytes(),
        )
        .as_str()
        .to_owned()
}

/// The `Ferropress-Signature` value for `body` sent at `t` (unix seconds) under
/// `secret`.
pub fn signature(secret: &str, t: i64, body: &[u8]) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(t.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    let hex: String = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("t={t},v1={hex}")
}

/// Runs webhook actions.
pub struct WebhookRunner {
    sealer: Sealer,
    policy: WebhookPolicy,
    tls: Arc<rustls::ClientConfig>,
}

impl WebhookRunner {
    /// A runner opening secrets with `sealer`, sending where `policy` allows, trusting the
    /// Mozilla root certificates.
    pub fn new(sealer: Sealer, policy: WebhookPolicy) -> Self {
        Self {
            sealer,
            policy,
            tls: client::default_tls(),
        }
    }

    /// The same, trusting only `roots` (a test's own certificate authority).
    #[cfg(test)]
    pub(crate) fn with_roots(mut self, roots: rustls::RootCertStore) -> Self {
        self.tls = client::tls_with_roots(roots);
        self
    }

    async fn send(&self, job: &DeliveryJob) -> AttemptResult {
        let retry =
            |message: String| AttemptResult::new(Outcome::Retry { after: None }, None, message);
        let failed = |message: String| AttemptResult::new(Outcome::Failed, None, message);
        let config: WebhookConfig = match serde_json::from_value(job.action.config.clone()) {
            Ok(config) => config,
            Err(e) => return failed(format!("the webhook's config is invalid: {e}")),
        };
        let slot = webhook_secret_slot(&job.form_uuid, &job.action.id);
        let secret = job
            .action
            .secret
            .as_ref()
            .and_then(|sealed| {
                self.sealer
                    .open(&slot, &SealedSecret::from_stored(sealed.clone()))
                    .ok()
            })
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let Some(secret) = secret else {
            return retry(
                "the webhook's signing secret can't be read (the server secret changed?): \
                 rotate it"
                    .to_owned(),
            );
        };
        // One deadline covers the lookup and the request together.
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        let too_slow = || retry(format!("no answer within {} s", TIMEOUT.as_secs()));
        let target = match tokio::time::timeout_at(
            deadline,
            guard::resolve(&self.policy, &config.url),
        )
        .await
        {
            Ok(Ok(target)) => target,
            Ok(Err(e @ GuardError::Resolve { .. })) => return retry(e.to_string()),
            Ok(Err(e)) => return failed(e.to_string()),
            Err(_) => return too_slow(),
        };
        let body = match serde_json::to_vec(&job.payload) {
            Ok(body) => body,
            Err(e) => return failed(format!("the payload could not be written: {e}")),
        };
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let headers = [
            (DELIVERY_HEADER, job.key.clone()),
            (SIGNATURE_HEADER, signature(&secret, t, &body)),
        ];
        let answer = match tokio::time::timeout_at(
            deadline,
            client::post(&target, &self.tls, &headers, body),
        )
        .await
        {
            Ok(Ok(answer)) => answer,
            Ok(Err(e)) => return retry(e.to_string()),
            Err(_) => return too_slow(),
        };
        let status = answer.status;
        let quote: String = answer
            .snippet
            .chars()
            .filter(|c| !c.is_control())
            .take(QUOTE_MAX)
            .collect();
        let message = if quote.trim().is_empty() {
            format!("HTTP {status}")
        } else {
            format!("HTTP {status}: {}", quote.trim())
        };
        let outcome = match status {
            200..=299 => Outcome::Done,
            408 | 429 | 500..=599 => Outcome::Retry {
                after: if status == 429 || status == 503 {
                    answer.retry_after
                } else {
                    None
                },
            },
            _ => Outcome::Failed,
        };
        let message = if (300..400).contains(&status) {
            format!("{message} (redirects are not followed: point the webhook at the final URL)")
        } else {
            message
        };
        AttemptResult::new(outcome, Some(status), message)
    }
}

#[async_trait]
impl ActionRunner for WebhookRunner {
    async fn run(&self, job: &DeliveryJob) -> AttemptResult {
        self.send(job).await
    }
}

#[cfg(test)]
mod tests;
