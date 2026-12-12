//! Mapping rhypedb-client errors onto core's vocabulary, identically to the
//! embedded adapter.
//!
//! A server-side failure reaches the client only as its Display string
//! (`Error::Server(String)`), the `QueryError` text: an engine failure renders as
//! `engine error: <EngineError>`. The engine messages the embedded adapter lifts
//! into precise `CoreError` variants are parsed back here:
//!
//! | server text (after `engine error: `)                 | CoreError                     |
//! |------------------------------------------------------|-------------------------------|
//! | `object not found: T:ID`                             | `NotFound { T, ID }`          |
//! | `type not found: T`                                  | `NotFound { T, 0 }`           |
//! | `unique constraint violated: T.f = v`                | `UniqueViolation { T, f }`    |
//! | `type mismatch for field 'f': expected X, got Y`     | `TypeMismatch { "", f, .. }`  |
//! | `embedding model unavailable: m`                     | `Unavailable(m)`              |
//! | `delete denied: T:ID is referenced by R.f`           | `DeleteDenied { T, ID, R, f }`|
//! | `transaction aborted: the guard of operation N …`    | `Conflict(Guard { op: N })`   |
//! | `write conflict`                                     | retried, then `Store`         |
//! | any other engine message                             | `Store(<engine message>)`     |
//!
//! Anything that is not an engine error (a parse/type/governor error) becomes
//! `Store(<server text>)`. A server that predates write transactions
//! (`TransactionsUnsupported`) is `Unavailable`, saying which server this build
//! needs: it is a deployment fault, and nothing was written. Transport failures (connect, I/O, a latched-dead
//! connection) become `Unavailable` naming the server address.

use ferropress_core::error::CoreError;
use ferropress_core::txn::Conflict;
use rhypedb_client::Error as ClientError;

/// How one request failed, before it is turned into a `CoreError`. The
/// connection layer needs more than the final error to decide on a retry.
#[derive(Debug)]
pub(crate) enum Failure {
    /// The server answered with an error that maps to this `CoreError`.
    Core(CoreError),
    /// The engine reported a write-write conflict: nothing was committed, so the
    /// request may be re-run (the port's writes are blind, last-writer-wins).
    WriteConflict,
    /// The connection failed. `sent` = the request may have reached the server
    /// (an I/O error mid-flight); `false` = it certainly did not (connect failure,
    /// or a connection already latched dead).
    Transport { message: String, sent: bool },
}

impl Failure {
    /// Classify a client error.
    pub(crate) fn from_client(e: ClientError) -> Self {
        match e {
            ClientError::Connect(_) | ClientError::Closed => Failure::Transport {
                message: e.to_string(),
                sent: false,
            },
            ClientError::Io(_) => Failure::Transport {
                message: e.to_string(),
                sent: true,
            },
            ClientError::Server(msg) => match map_server_message(&msg) {
                Some(core) => Failure::Core(core),
                None => Failure::WriteConflict,
            },
            ClientError::TransactionsUnsupported => {
                Failure::Core(CoreError::Unavailable(TRANSACTIONS_UNSUPPORTED.to_owned()))
            }
            other => Failure::Core(CoreError::Store(other.to_string())),
        }
    }

    /// The final `CoreError` (after any retries were spent).
    pub(crate) fn into_core(self, addr: &str) -> CoreError {
        match self {
            Failure::Core(e) => e,
            Failure::WriteConflict => {
                CoreError::Store("write conflict (retries exhausted)".to_owned())
            }
            Failure::Transport { message, sent } => CoreError::Unavailable(if sent {
                format!(
                    "rhypedb at {addr}: connection lost mid-request ({message}); a write's \
                     outcome is unknown"
                )
            } else {
                format!("rhypedb at {addr}: {message}")
            }),
        }
    }
}

/// The error for a rhypedb server that predates write transactions.
pub(crate) const TRANSACTIONS_UNSUPPORTED: &str = "the server predates write transactions (it answered \
     the Transaction request as unknown); this build of Ferropress needs rhypedb-server \
     0.3.0 or later. Nothing was written. Upgrade the server (docs/remote-store.md)";

/// Map a server error string. `None` means "write conflict" (retryable).
pub(crate) fn map_server_message(msg: &str) -> Option<CoreError> {
    let Some(engine) = msg.strip_prefix("engine error: ") else {
        return Some(CoreError::Store(msg.to_owned()));
    };
    if engine == "write conflict" {
        return None;
    }
    if let Some(rest) = engine.strip_prefix("object not found: ")
        && let Some((type_name, id)) = rest.rsplit_once(':')
        && let Ok(id) = id.parse::<u64>()
    {
        return Some(CoreError::NotFound {
            type_name: type_name.to_owned(),
            id,
        });
    }
    if let Some(type_name) = engine.strip_prefix("type not found: ") {
        return Some(CoreError::NotFound {
            type_name: type_name.to_owned(),
            id: 0,
        });
    }
    if let Some(rest) = engine.strip_prefix("unique constraint violated: ")
        && let Some((path, _value)) = rest.split_once(" = ")
        && let Some((type_name, field)) = path.split_once('.')
    {
        return Some(CoreError::UniqueViolation {
            type_name: type_name.to_owned(),
            field: field.to_owned(),
        });
    }
    if let Some(rest) = engine.strip_prefix("type mismatch for field '")
        && let Some((field, detail)) = rest.split_once("': ")
    {
        return Some(CoreError::TypeMismatch {
            type_name: String::new(),
            field: field.to_owned(),
            detail: detail.to_owned(),
        });
    }
    if let Some(rest) = engine.strip_prefix("transaction aborted: the guard of operation ")
        && let Some((op, _)) = rest.split_once(' ')
        && let Ok(op) = op.parse::<usize>()
    {
        return Some(CoreError::Conflict(Conflict::Guard { op }));
    }
    if let Some(m) = engine.strip_prefix("embedding model unavailable: ") {
        return Some(CoreError::Unavailable(m.to_owned()));
    }
    if let Some(rest) = engine.strip_prefix("delete denied: ")
        && let Some((object, by)) = rest.split_once(" is referenced by ")
        && let Some((type_name, id)) = object.rsplit_once(':')
        && let Ok(id) = id.parse::<u64>()
        && let Some((by_type, by_field)) = by.split_once('.')
    {
        return Some(CoreError::DeleteDenied {
            type_name: type_name.to_owned(),
            id,
            by_type: by_type.to_owned(),
            by_field: by_field.to_owned(),
        });
    }
    Some(CoreError::Store(engine.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(msg: &str) -> CoreError {
        map_server_message(msg).expect("not a conflict")
    }

    #[test]
    fn engine_messages_map_like_the_embedded_adapter() {
        assert!(matches!(
            map("engine error: object not found: Post:42"),
            CoreError::NotFound { type_name, id: 42 } if type_name == "Post"
        ));
        assert!(matches!(
            map("engine error: type not found: Nope"),
            CoreError::NotFound { type_name, id: 0 } if type_name == "Nope"
        ));
        // The value may itself contain " = " or dots; only the path is parsed.
        assert!(matches!(
            map("engine error: unique constraint violated: Setting.key = \"a = b.c\""),
            CoreError::UniqueViolation { type_name, field }
                if type_name == "Setting" && field == "key"
        ));
        assert!(matches!(
            map("engine error: type mismatch for field 'slug': expected String, got u32"),
            CoreError::TypeMismatch { type_name, field, detail }
                if type_name.is_empty() && field == "slug" && detail == "expected String, got u32"
        ));
        assert!(matches!(
            map("engine error: embedding model unavailable: loading"),
            CoreError::Unavailable(m) if m == "loading"
        ));
        assert!(matches!(
            map("engine error: transaction aborted: the guard of operation 2 rejected its object"),
            CoreError::Conflict(Conflict::Guard { op: 2 })
        ));
        assert!(matches!(
            map("engine error: delete denied: Media:7 is referenced by MediaUsage.media"),
            CoreError::DeleteDenied { type_name, id: 7, by_type, by_field }
                if type_name == "Media" && by_type == "MediaUsage" && by_field == "media"
        ));
        assert!(map_server_message("engine error: write conflict").is_none());
        assert!(matches!(
            map("engine error: field not found: 'x' on type 'Post'"),
            CoreError::Store(m) if m == "field not found: 'x' on type 'Post'"
        ));
        assert!(matches!(
            map("parse error at position 3: expected literal value"),
            CoreError::Store(m) if m.starts_with("parse error")
        ));
    }

    #[test]
    fn a_server_without_transactions_is_unavailable_and_says_what_to_run() {
        let f = Failure::from_client(ClientError::TransactionsUnsupported);
        assert!(matches!(
            f.into_core("db:7001"),
            CoreError::Unavailable(m) if m.contains("rhypedb-server 0.3.0 or later")
                && m.contains("Nothing was written")
        ));
    }

    #[test]
    fn transport_failures_are_unavailable_and_name_the_address() {
        let io = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "reset");
        let f = Failure::from_client(ClientError::Io(io));
        assert!(matches!(f, Failure::Transport { sent: true, .. }));
        assert!(matches!(
            f.into_core("db:7001"),
            CoreError::Unavailable(m) if m.contains("db:7001") && m.contains("outcome is unknown")
        ));
        assert!(matches!(
            Failure::from_client(ClientError::Closed),
            Failure::Transport { sent: false, .. }
        ));
    }
}
