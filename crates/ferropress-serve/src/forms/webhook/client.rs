//! The webhook's HTTP/1.1 client: one `POST` to a [`Target`] the guard checked, over a
//! TCP connection it opens to one of the checked addresses itself (never a second
//! lookup), with TLS verified against the host the URL names.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper::header::{CONTENT_LENGTH, CONTENT_TYPE, HOST, RETRY_AFTER, USER_AGENT};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use super::guard::Target;

/// How much of a response body is kept for the log.
const SNIPPET_BYTES: usize = 1_024;

/// What the receiver answered.
#[derive(Debug)]
pub(super) struct Answer {
    pub status: u16,
    /// Its `Retry-After`, if any.
    pub retry_after: Option<Duration>,
    /// The start of its body, as text.
    pub snippet: String,
}

/// Why nothing was answered.
#[derive(Debug, thiserror::Error)]
pub(super) enum SendError {
    #[error("could not connect: {0}")]
    Connect(String),
    #[error("TLS failed: {0}")]
    Tls(String),
    #[error("the request failed: {0}")]
    Http(String),
}

/// The TLS settings: the Mozilla roots, TLS 1.2 and 1.3, ring.
pub(super) fn default_tls() -> Arc<rustls::ClientConfig> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    tls_with_roots(roots)
}

/// TLS settings trusting `roots`.
pub(super) fn tls_with_roots(roots: rustls::RootCertStore) -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

/// `POST` `body` to `target` with `headers`, following no redirect.
pub(super) async fn post(
    target: &Target,
    tls: &Arc<rustls::ClientConfig>,
    headers: &[(&'static str, String)],
    body: Vec<u8>,
) -> Result<Answer, SendError> {
    let tcp = connect(target).await?;
    if target.tls {
        let name = ServerName::try_from(target.host.clone())
            .map_err(|e| SendError::Tls(format!("{}: {e}", target.host)))?;
        let stream = tokio_rustls::TlsConnector::from(Arc::clone(tls))
            .connect(name, tcp)
            .await
            .map_err(|e| SendError::Tls(e.to_string()))?;
        exchange(stream, target, headers, body).await
    } else {
        exchange(tcp, target, headers, body).await
    }
}

/// Connect to the first checked address that answers.
async fn connect(target: &Target) -> Result<TcpStream, SendError> {
    let mut last = None;
    for addr in &target.addrs {
        match TcpStream::connect(addr).await {
            Ok(tcp) => {
                let _ = tcp.set_nodelay(true);
                return Ok(tcp);
            }
            Err(e) => last = Some(format!("{addr}: {e}")),
        }
    }
    Err(SendError::Connect(
        last.unwrap_or_else(|| "no address".to_owned()),
    ))
}

async fn exchange<S>(
    stream: S,
    target: &Target,
    headers: &[(&'static str, String)],
    body: Vec<u8>,
) -> Result<Answer, SendError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| SendError::Http(e.to_string()))?;
    let connection = tokio::spawn(async move {
        let _ = conn.await;
    });
    let path = match target.url.query() {
        Some(q) => format!("{}?{q}", target.url.path()),
        None => target.url.path().to_owned(),
    };
    let default_port = if target.tls { 443 } else { 80 };
    let host = match (target.url.host_str(), target.port) {
        (Some(h), port) if port == default_port => h.to_owned(),
        (Some(h), port) => format!("{h}:{port}"),
        (None, _) => target.host.clone(),
    };
    let mut request = Request::post(path)
        .header(HOST, host)
        .header(CONTENT_TYPE, "application/json")
        .header(CONTENT_LENGTH, body.len())
        .header(
            USER_AGENT,
            concat!("Ferropress/", env!("CARGO_PKG_VERSION"), " (form webhook)"),
        );
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let request = request
        .body(Full::new(Bytes::from(body)))
        .map_err(|e| SendError::Http(e.to_string()))?;
    let response = sender
        .send_request(request)
        .await
        .map_err(|e| SendError::Http(e.to_string()))?;
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_retry_after);
    let mut body = response.into_body();
    let mut kept = Vec::new();
    while kept.len() < SNIPPET_BYTES {
        match body.frame().await {
            Some(Ok(frame)) => {
                if let Some(data) = frame.data_ref() {
                    let room = SNIPPET_BYTES - kept.len();
                    kept.extend_from_slice(&data[..data.len().min(room)]);
                }
            }
            // The status is the answer; a body cut short doesn't change it.
            Some(Err(_)) | None => break,
        }
    }
    connection.abort();
    Ok(Answer {
        status,
        retry_after,
        snippet: String::from_utf8_lossy(&kept).into_owned(),
    })
}

/// A `Retry-After` value: seconds, or an HTTP date.
pub(super) fn parse_retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if let Ok(secs) = value.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let at = httpdate::parse_http_date(value).ok()?;
    Some(
        at.duration_since(std::time::SystemTime::now())
            .unwrap_or(Duration::ZERO),
    )
}
