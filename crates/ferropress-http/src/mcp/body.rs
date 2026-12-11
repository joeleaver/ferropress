//! Reading an MCP request's body under the caller's limit. Every request may be
//! [`MAX_REQUEST_BYTES`](super::MAX_REQUEST_BYTES); only an `import_wordpress` call
//! from a caller who may import may be larger, up to
//! [`MAX_IMPORT_REQUEST_BYTES`](super::MAX_IMPORT_REQUEST_BYTES). Which tool a
//! request calls is read from the request itself ([`Envelope`]): as soon as a body
//! passes the ordinary limit, and again once it is whole, since JSON may put the
//! tool's name after its arguments.
//!
//! A body over the ordinary limit is read, parsed and handled one at a time
//! ([`LARGE`]): an import-sized request is buffered whole and then parsed by the MCP
//! transport, so only one such request is in memory at once. Another waits, the
//! rest of its body held back by its connection.

use std::fmt;

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use tokio::sync::{Semaphore, SemaphorePermit};

/// The one tool whose request may be larger than the ordinary limit.
pub(super) const IMPORT_TOOL: &str = "import_wordpress";

/// Held while a request over the ordinary limit is read and handled. Only an
/// Administrator's import may hold it, and the site runs one import at a time
/// anyway: an import whose upload is slow keeps another import-sized call waiting
/// until it is done, and no other request.
static LARGE: Semaphore = Semaphore::const_new(1);

/// How large a caller's request may be.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    /// Any request.
    pub ordinary: usize,
    /// An [`IMPORT_TOOL`] call, for a caller who may import (`None` for anyone else).
    pub import: Option<usize>,
}

/// A body read whole, and the turn it holds when it is over the ordinary limit
/// (kept until the request has been answered).
pub(super) struct Read {
    pub body: Body,
    pub turn: Option<SemaphorePermit<'static>>,
}

/// A refusal: its status, and its words.
pub(super) type Refusal = (StatusCode, String);

/// The body, read whole when `limits` allow it; otherwise the 413 (or the 400 of a
/// body that could not be read), with its words. A declared length over the most
/// any request of this caller may be is refused before anything is read, and a
/// body over the ordinary limit that is not an [`IMPORT_TOOL`] call as soon as that
/// shows.
pub(super) async fn read_body(
    headers: &HeaderMap,
    mut body: Body,
    limits: Limits,
) -> Result<Read, Refusal> {
    use http_body_util::BodyExt;

    let ceiling = limits
        .import
        .unwrap_or(limits.ordinary)
        .max(limits.ordinary);
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > ceiling as u64) {
        return Err(too_large(limits, ceiling));
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut turn = None;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                format!("the request body could not be read: {e}"),
            )
        })?;
        // Trailers carry nothing of the message.
        let Ok(data) = frame.into_data() else {
            continue;
        };
        if buf.len() + data.len() > ceiling {
            return Err(too_large(limits, ceiling));
        }
        let crossing = buf.len() <= limits.ordinary && buf.len() + data.len() > limits.ordinary;
        buf.extend_from_slice(&data);
        if crossing {
            // Only an import may go on; one whose tool isn't named yet may too, and
            // is looked at again once it is whole.
            if Envelope::read(&buf).verdict() == Verdict::Other {
                return Err(not_an_import(limits.ordinary));
            }
            turn = Some(
                LARGE
                    .acquire()
                    .await
                    .expect("the large-request semaphore is never closed"),
            );
        }
    }
    if buf.len() > limits.ordinary && Envelope::read_whole(&buf).verdict() != Verdict::Import {
        return Err(not_an_import(limits.ordinary));
    }
    Ok(Read {
        body: Body::from(buf),
        turn,
    })
}

/// 413: the request is larger than this caller may send at all.
fn too_large(limits: Limits, ceiling: usize) -> Refusal {
    let message = if limits.import.is_some() && ceiling > limits.ordinary {
        format!(
            "the request is larger than {} MiB, the most an {IMPORT_TOOL} call may be",
            ceiling >> 20
        )
    } else {
        format!(
            "the request is larger than {} MiB, the most this token's user may send",
            ceiling >> 20
        )
    };
    (StatusCode::PAYLOAD_TOO_LARGE, message)
}

/// 413: a request over the ordinary limit that is not an [`IMPORT_TOOL`] call.
fn not_an_import(ordinary: usize) -> Refusal {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "the request is larger than {} MiB, the most any request but an {IMPORT_TOOL} \
             call may be",
            ordinary >> 20
        ),
    )
}

/// What a body's JSON-RPC envelope says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// A `tools/call` of [`IMPORT_TOOL`].
    Import,
    /// Anything else.
    Other,
    /// Not known from what has been read.
    Unknown,
}

/// The JSON-RPC method and the tool a request names, as far as its bytes say. A key
/// given twice counts as it is read in the end (the last one); one given twice with
/// two values is taken as no import.
#[derive(Debug, Default)]
struct Envelope {
    method: Option<String>,
    tool: Option<String>,
    twice: bool,
}

impl Envelope {
    /// What `bytes`, the start of a body, say so far. Reading stops where they end
    /// (or where they stop being a JSON-RPC object); what was read by then counts.
    fn read(bytes: &[u8]) -> Self {
        let mut envelope = Envelope::default();
        let mut de = serde_json::Deserializer::from_slice(bytes);
        // The end of the bytes, or a body that is no JSON-RPC object: what was read
        // before it is the answer.
        let _ = EnvelopeSeed(&mut envelope).deserialize(&mut de);
        envelope
    }

    /// What a whole body says: nothing unless it is one JSON value, read to its end.
    fn read_whole(bytes: &[u8]) -> Self {
        let mut envelope = Envelope::default();
        let mut de = serde_json::Deserializer::from_slice(bytes);
        let whole = EnvelopeSeed(&mut envelope)
            .deserialize(&mut de)
            .and_then(|()| de.end());
        match whole {
            Ok(()) => envelope,
            Err(_) => Envelope::default(),
        }
    }

    fn note(slot: &mut Option<String>, twice: &mut bool, value: String) {
        if slot.as_ref().is_some_and(|was| *was != value) {
            *twice = true;
        }
        *slot = Some(value);
    }

    fn verdict(&self) -> Verdict {
        if self.twice {
            return Verdict::Other;
        }
        match (self.method.as_deref(), self.tool.as_deref()) {
            (Some(m), _) if m != "tools/call" => Verdict::Other,
            (_, Some(t)) if t != IMPORT_TOOL => Verdict::Other,
            (Some(_), Some(_)) => Verdict::Import,
            _ => Verdict::Unknown,
        }
    }
}

/// Reads the envelope's `method` and `params`, skipping every other value without
/// keeping it (an export's text is passed over, not copied).
struct EnvelopeSeed<'a>(&'a mut Envelope);

impl<'de> DeserializeSeed<'de> for EnvelopeSeed<'_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for EnvelopeSeed<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON-RPC message")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "method" => {
                    let method = map.next_value::<String>()?;
                    Envelope::note(&mut self.0.method, &mut self.0.twice, method);
                }
                "params" => map.next_value_seed(ParamsSeed(&mut *self.0))?,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

/// Reads `params.name`, skipping the rest (the arguments).
struct ParamsSeed<'a>(&'a mut Envelope);

impl<'de> DeserializeSeed<'de> for ParamsSeed<'_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for ParamsSeed<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON-RPC message's params")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            if key == "name" {
                let tool = map.next_value::<String>()?;
                Envelope::note(&mut self.0.tool, &mut self.0.twice, tool);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict_of(json: &str) -> (Verdict, Verdict) {
        (
            Envelope::read(json.as_bytes()).verdict(),
            Envelope::read_whole(json.as_bytes()).verdict(),
        )
    }

    #[test]
    fn an_import_call_is_known_wherever_its_name_is() {
        let first = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"import_wordpress","arguments":{"content":"x"}}}"#;
        assert_eq!(verdict_of(first), (Verdict::Import, Verdict::Import));
        let last = r#"{"params":{"arguments":{"content":"x"},"name":"import_wordpress"},"id":1,"method":"tools/call","jsonrpc":"2.0"}"#;
        assert_eq!(verdict_of(last), (Verdict::Import, Verdict::Import));
        // Escaped keys and values read as what they say.
        let escaped =
            r#"{"m\u0065thod":"tools/call","params":{"na\u006de":"import\u005fwordpress"}}"#;
        assert_eq!(verdict_of(escaped), (Verdict::Import, Verdict::Import));
    }

    #[test]
    fn anything_else_is_not_an_import() {
        for json in [
            r#"{"method":"tools/call","params":{"name":"upload_media","arguments":{}}}"#,
            r#"{"method":"tools/list","params":{"name":"import_wordpress"}}"#,
            // The same key twice, with two values: the server reads the last one.
            r#"{"method":"tools/call","params":{"name":"import_wordpress","arguments":{},"name":"upload_media"}}"#,
            r#"{"method":"tools/call","params":{"name":"import_wordpress"},"params":{"name":"upload_media"}}"#,
        ] {
            assert_eq!(
                Envelope::read_whole(json.as_bytes()).verdict(),
                Verdict::Other,
                "{json}"
            );
        }
        // Not a JSON-RPC object at all.
        for json in [
            r#"[{"method":"tools/call","params":{"name":"import_wordpress"}}]"#,
            "nonsense",
        ] {
            assert_eq!(
                verdict_of(json),
                (Verdict::Unknown, Verdict::Unknown),
                "{json}"
            );
        }
    }

    #[test]
    fn the_start_of_a_body_says_what_it_has_read() {
        let call = r#"{"jsonrpc":"2.0","method":"tools/call","params":{"arguments":{"content":"a long export"#;
        // The name may come after the arguments: not known yet, and not whole.
        assert_eq!(verdict_of(call), (Verdict::Unknown, Verdict::Unknown));
        let other = r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"upload_media","arguments":{"data":"AAAA"#;
        assert_eq!(Envelope::read(other.as_bytes()).verdict(), Verdict::Other);
        let import = r#"{"method":"tools/call","params":{"name":"import_wordpress","arguments":{"content":"<rss"#;
        assert_eq!(Envelope::read(import.as_bytes()).verdict(), Verdict::Import);
        // A whole body that ends in garbage is no message: nothing is known of it.
        let trailing = r#"{"method":"tools/call","params":{"name":"import_wordpress"}} extra"#;
        assert_eq!(
            Envelope::read_whole(trailing.as_bytes()).verdict(),
            Verdict::Unknown
        );
    }
}
