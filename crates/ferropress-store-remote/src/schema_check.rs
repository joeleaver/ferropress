//! Connect-time check that the server serves exactly Ferropress's schema.
//!
//! rhypedb's binary protocol has no schema request, so this reads the server's
//! HTTP introspection endpoint (`GET {http_base}/schema`, which returns
//! `{format, types, sdl}`) at an explicitly configured address, and compares the
//! `sdl` structurally against the canonical schema
//! ([`ferropress_schema_sdl::schema_mismatches`]).

use std::time::Instant;

use ferropress_core::error::{CoreError, Result};

use crate::RemoteOptions;

/// Fetch the server's schema (retrying until `deadline`, as the server may still
/// be starting) and fail with a readable diff if it differs.
pub(crate) async fn verify(http_base: &str, opts: &RemoteOptions, deadline: Instant) -> Result<()> {
    let url = schema_url(http_base)?;
    let client = reqwest::Client::builder()
        .connect_timeout(opts.connect_timeout)
        .timeout(opts.request_timeout)
        .build()
        .map_err(|e| CoreError::Store(format!("building the HTTP client: {e}")))?;
    let mut delay = opts.reconnect_initial;
    let sdl = loop {
        match fetch_sdl(&client, &url).await {
            Ok(sdl) => break sdl,
            Err(Fetch::Fatal(e)) => return Err(e),
            Err(Fetch::Transient(msg)) => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(CoreError::Unavailable(format!(
                        "could not read the rhypedb schema from {url} within {:?}: {msg}",
                        opts.connect_deadline
                    )));
                }
                tracing::warn!(%url, error = %msg, "rhypedb schema not readable yet; retrying");
                tokio::time::sleep(delay.min(deadline - now)).await;
                delay = (delay * 2).min(opts.reconnect_max);
            }
        }
    };
    let diffs = ferropress_schema_sdl::schema_mismatches(&sdl).map_err(|e| {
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

async fn fetch_sdl(client: &reqwest::Client, url: &str) -> std::result::Result<String, Fetch> {
    let resp = client
        .get(url)
        .send()
        .await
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
    let body: serde_json::Value = resp.json().await.map_err(|e| {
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
}
