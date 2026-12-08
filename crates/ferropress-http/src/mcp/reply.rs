//! Turning a service's answer into an MCP tool result, and reading the caller.

use axum::http::StatusCode;
use axum::http::request::Parts;
use rmcp::ErrorData;
use rmcp::model::CallToolResult;
use serde::Serialize;
use serde_json::{Value, json};

use crate::admin::{AdminError, AuthedUser};

/// The caller the bearer-token middleware ([`super::require_token`]) authenticated.
/// Its absence is a wiring fault, never a client error: no request reaches a tool
/// without passing that middleware.
pub(super) fn caller(parts: &Parts) -> Result<AuthedUser, ErrorData> {
    parts
        .extensions
        .get::<AuthedUser>()
        .cloned()
        .ok_or_else(|| ErrorData::internal_error("no authenticated caller", None))
}

/// A service result as a tool result. Success is the answer as structured content
/// (always a JSON object, as MCP requires). A refusal (bad input, no permission,
/// not found, conflict) is a tool error the model can read and act on:
/// `{ "error": "<kind>", "message": "…", "field": "…"?, "problems": […]? }`. An internal fault is logged
/// and answered with a generic message, as the admin API does.
pub(super) fn reply<T: Serialize>(
    result: Result<T, AdminError>,
) -> Result<CallToolResult, ErrorData> {
    match result {
        Ok(answer) => match serde_json::to_value(answer) {
            Ok(value @ Value::Object(_)) => Ok(CallToolResult::structured(value)),
            Ok(_) => Err(ErrorData::internal_error(
                "a tool's answer was not a JSON object",
                None,
            )),
            Err(e) => Err(ErrorData::internal_error(
                format!("encoding the answer: {e}"),
                None,
            )),
        },
        Err(refusal) => Ok(refused(refusal)),
    }
}

/// An [`AdminError`] as a tool error result.
pub(super) fn refused(error: AdminError) -> CallToolResult {
    let (field, problems, error) = error.into_parts();
    let (status, message) = error.status_and_message();
    let kind = match status {
        StatusCode::BAD_REQUEST => "invalid_input",
        StatusCode::UNAUTHORIZED => "unauthorized",
        StatusCode::FORBIDDEN => "forbidden",
        StatusCode::NOT_FOUND => "not_found",
        StatusCode::CONFLICT => "conflict",
        _ => "internal",
    };
    let mut body = json!({ "error": kind, "message": message });
    if let Some(field) = field {
        body["field"] = json!(field);
    }
    if !problems.is_empty() {
        body["problems"] = json!(problems);
    }
    CallToolResult::structured_error(body)
}

/// Whether `answer`, encoded as JSON, is at most `limit` bytes. The encoding stops as soon
/// as it passes the limit, so an answer far over it costs no more than the limit to measure.
/// An answer that fails to encode counts as fitting: [`reply`] then reports that fault.
pub(super) fn fits_in<T: Serialize>(answer: &T, limit: usize) -> bool {
    /// Counts what is written, refusing the write that passes the limit.
    struct Counter {
        bytes: usize,
        limit: usize,
    }
    impl std::io::Write for Counter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.bytes += buf.len();
            if self.bytes > self.limit {
                return Err(std::io::Error::other("over the limit"));
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter { bytes: 0, limit };
    // The only error that matters here is the limit's, which `bytes` already says.
    let _ = serde_json::to_writer(&mut counter, answer);
    counter.bytes <= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_fits_up_to_its_encoded_length_and_not_past_it() {
        let answer = json!({ "patch": "a\"b" });
        let encoded = serde_json::to_vec(&answer).unwrap().len();
        assert_eq!(encoded, r#"{"patch":"a\"b"}"#.len());
        assert!(fits_in(&answer, encoded));
        assert!(!fits_in(&answer, encoded - 1));
        assert!(!fits_in(&answer, 0));
    }
}
