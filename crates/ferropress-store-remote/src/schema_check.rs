//! Check that the server serves exactly Ferropress's schema: at connect, and
//! again whenever a connection is redialled after a transport failure (the
//! server may have been restarted with another schema; see
//! [`crate::reconnect`]).
//!
//! rhypedb's binary protocol has no schema request, so this reads the server's
//! HTTP introspection endpoint (`GET {http_base}/schema`, which returns
//! `{format, types, sdl}`) at an explicitly configured address, and compares the
//! `sdl` structurally against the canonical schema
//! ([`ferropress_schema_sdl::schema_mismatches`]).
//!
//! **Operator contract.** Nothing in the binary protocol identifies the server
//! behind it (no schema, no instance id), so the check cannot prove that the
//! HTTP address and the TCP address reach the same server. Both must name the
//! same `rhypedb-server` process (as jkbase's `JKBASE_DB_TCP_ADDR` /
//! `JKBASE_DB_HTTP_URL` do); the server's `--help` text for `--rhypedb-http`
//! says so too.
//!
//! The check is blocking (a plain HTTP GET), so the sync plugin ports can run
//! it in place; the async side runs it on the blocking pool.

use std::time::{Duration, Instant};

use ferropress_core::error::{CoreError, Result};

use crate::RemoteOptions;

/// Fetch the server's schema (retrying until `deadline`, as the server may still
/// be starting) and fail with a readable diff if it differs.
pub(crate) fn verify(http_base: &str, opts: &RemoteOptions, deadline: Instant) -> Result<()> {
    let url = schema_url(http_base)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(opts.connect_timeout))
        .timeout_global(Some(opts.request_timeout))
        // Statuses are classified below (5xx retried, others fatal).
        .http_status_as_error(false)
        .build()
        .into();
    let mut delay = opts.reconnect_initial;
    let sdl = loop {
        match fetch_sdl(&agent, &url) {
            Ok(sdl) => break sdl,
            Err(Fetch::Fatal(e)) => return Err(e),
            Err(Fetch::Transient(msg)) => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(CoreError::Unavailable(format!(
                        "could not read the rhypedb schema from {url} in time: {msg}"
                    )));
                }
                tracing::warn!(%url, error = %msg, "rhypedb schema not readable yet; retrying");
                std::thread::sleep(delay.min(deadline - now));
                delay = (delay * 2).min(opts.reconnect_max);
            }
        }
    };
    compare(&url, &sdl)
}

/// Compare a fetched SDL against the canonical schema.
fn compare(url: &str, sdl: &str) -> Result<()> {
    let diffs = ferropress_schema_sdl::schema_mismatches(sdl).map_err(|e| {
        CoreError::Store(format!(
            "the rhypedb schema served at {url} does not parse: {e}"
        ))
    })?;
    if diffs.is_empty() {
        Ok(())
    } else {
        Err(CoreError::Store(format!(
            "the rhypedb server at {url} serves a schema that differs from Ferropress's \
             (start the server with the output of `ferropress-schema print`):\n  - {}",
            diffs.join("\n  - ")
        )))
    }
}

/// `{base}/schema`, requiring an explicit http(s) base URL.
fn schema_url(http_base: &str) -> Result<String> {
    let base = http_base.trim_end_matches('/');
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err(CoreError::Validation(format!(
            "rhypedb HTTP address {http_base:?} must be an http:// or https:// URL"
        )));
    }
    Ok(format!("{base}/schema"))
}

enum Fetch {
    /// Worth retrying (server unreachable or not ready).
    Transient(String),
    /// Retrying cannot help (the server answered with something unusable).
    Fatal(CoreError),
}

/// The schema endpoint's body is small; anything far larger is not it.
const MAX_BODY: u64 = 16 * 1024 * 1024;

fn fetch_sdl(agent: &ureq::Agent, url: &str) -> std::result::Result<String, Fetch> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| Fetch::Transient(e.to_string()))?;
    let status = resp.status();
    if status.is_server_error() {
        return Err(Fetch::Transient(format!("HTTP {status}")));
    }
    if !status.is_success() {
        return Err(Fetch::Fatal(CoreError::Store(format!(
            "GET {url} answered HTTP {status}; is this a rhypedb server's HTTP address?"
        ))));
    }
    let text = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_string()
        .map_err(|e| Fetch::Transient(format!("reading the body: {e}")))?;
    let body: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        Fetch::Fatal(CoreError::Store(format!(
            "GET {url} returned invalid JSON: {e}"
        )))
    })?;
    match body.get("sdl").and_then(|v| v.as_str()) {
        Some(sdl) => Ok(sdl.to_owned()),
        None => Err(Fetch::Fatal(CoreError::Store(format!(
            "GET {url} returned no `sdl` field; is this a rhypedb server's HTTP address?"
        )))),
    }
}

/// [`verify`] on the blocking pool, for async callers.
pub(crate) async fn verify_async(
    http_base: &str,
    opts: &RemoteOptions,
    within: Duration,
) -> Result<()> {
    let (base, opts) = (http_base.to_owned(), opts.clone());
    let deadline = Instant::now() + within;
    tokio::task::spawn_blocking(move || verify(&base, &opts, deadline))
        .await
        .map_err(|e| CoreError::Store(format!("the schema check task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_url_requires_an_explicit_http_base() {
        assert_eq!(
            schema_url("http://db:7000/").expect("ok"),
            "http://db:7000/schema"
        );
        assert_eq!(
            schema_url("https://db.example").expect("ok"),
            "https://db.example/schema"
        );
        assert!(matches!(
            schema_url("db:7000"),
            Err(CoreError::Validation(_))
        ));
    }

    #[test]
    fn a_differing_schema_fails_with_a_diff() {
        assert!(compare("u", ferropress_schema_sdl::schema_sdl()).is_ok());
        let other = "type Other { name: String }";
        assert!(matches!(
            compare("u", other),
            Err(CoreError::Store(m)) if m.contains("differs") && m.contains("Other")
        ));
    }
}
