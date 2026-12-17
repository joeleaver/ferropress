//! Starting the form back end: the delivery worker (webhook actions, with the operator's
//! SSRF policy) and the hourly retention sweep (`docs/design/forms.md` section 4).

use std::sync::Arc;

use anyhow::{Context, Result};
use ferropress_auth::{Sealer, SigningKey};
use ferropress_core::ports::Scheduler;
use ferropress_core::store::RhypeStore;
use ferropress_serve::Clock;
use ferropress_serve::forms::delivery::{DeliveryWaker, DeliveryWorker};
use ferropress_serve::forms::retention;
use ferropress_serve::forms::webhook::{WebhookPolicy, WebhookRunner};

use crate::config::ServerConfig;

/// The operator's webhook policy, from `--form-webhook-allow-private` and
/// `--form-webhook-http-host`.
pub fn webhook_policy(cfg: &ServerConfig) -> WebhookPolicy {
    WebhookPolicy {
        allow_private: cfg.form_webhook_allow_private,
        http_hosts: cfg
            .form_webhook_http_host
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect(),
    }
}

/// Sweep old submissions now, then every hour. Needs no secret: it only deletes.
pub async fn start_retention(scheduler: &dyn Scheduler, store: Arc<dyn RhypeStore>) -> Result<()> {
    let clock = Clock::system();
    retention::run_logged(store.as_ref(), clock.now_millis()).await;
    retention::schedule_sweep(scheduler, store, clock)
        .await
        .context("scheduling the form retention sweep")?;
    Ok(())
}

/// Start the delivery worker. Webhook secrets are sealed under a key derived from the
/// server secret, so with none set (`signing_key` is `None`) nothing can be delivered:
/// the worker isn't started and the reason is logged. Answers the worker's waker.
pub fn start_delivery(
    cfg: &ServerConfig,
    store: Arc<dyn RhypeStore>,
    signing_key: Option<&SigningKey>,
) -> Option<DeliveryWaker> {
    let Some(key) = signing_key else {
        tracing::warn!(
            "{} is not set: forms are shown closed and take no posts, and form actions \
             (webhooks) are not delivered",
            crate::ADMIN_SECRET_KEY
        );
        return None;
    };
    let policy = webhook_policy(cfg);
    if policy.allow_private {
        tracing::warn!(
            "form webhooks may reach loopback and private addresses (--form-webhook-allow-private)"
        );
    }
    let runner = WebhookRunner::new(Sealer::new(key), policy);
    let worker = Arc::new(DeliveryWorker::new(
        store,
        Clock::system(),
        Arc::new(runner),
    ));
    let waker = worker.waker();
    tokio::spawn(worker.run());
    Some(waker)
}
