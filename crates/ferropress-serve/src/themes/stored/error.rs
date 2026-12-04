//! The one error type of the stored-theme service, shaped like the surface's error codes
//! (`docs/design/theme-editing-surface.md`, section 7.2): `not_found`, `conflict` and
//! `invalid_input` (with a `problems` list for a refused validation), plus the store's own
//! failures, which the routes and tools above this layer report as server errors.

use std::fmt;

use ferropress_core::error::CoreError;

use crate::themes::gate::{GateReport, Issue};

/// Why a stored-theme operation did nothing (or, for [`Store`](Self::Store) with an
/// `Unavailable` cause, may have committed: see [`ferropress_core::txn`]).
#[derive(Debug)]
pub enum StoredThemeError {
    /// The theme, revision, draft or file does not exist.
    NotFound(String),
    /// The state the caller acted on moved: a stale `draft_version`, a live revision that
    /// moved under a draft, newer files, or another writer that won the race. Nothing was
    /// written; re-read and decide again.
    Conflict(String),
    /// The request itself is refused: a path, a size, a type, or a publish with nothing to
    /// publish. `field` names the offending argument or path where there is one; `problems`
    /// holds the limits' findings (section 4.5), each with its file.
    InvalidInput {
        message: String,
        field: Option<String>,
        problems: Vec<Issue>,
    },
    /// The validation gate refused the draft (section 4.2). `report` is the whole report:
    /// every step, each error with its file and line, the warnings and the pages it
    /// rendered, for the admin and MCP to show. Nothing was written.
    Rejected {
        message: String,
        report: Box<GateReport>,
    },
    /// The store or the blob store failed.
    Store(CoreError),
}

impl StoredThemeError {
    /// The surface's error code for this error (`not_found`, `conflict`, `invalid_input`),
    /// or `store` for a server-side failure.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "not_found",
            Self::Conflict(_) => "conflict",
            Self::InvalidInput { .. } | Self::Rejected { .. } => "invalid_input",
            Self::Store(_) => "store",
        }
    }

    /// An `invalid_input` with a message and no field or problems.
    pub(super) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidInput {
            message: message.into(),
            field: None,
            problems: Vec::new(),
        }
    }

    /// An `invalid_input` about one path.
    pub(super) fn invalid_path(path: &str, message: impl Into<String>) -> Self {
        Self::InvalidInput {
            message: message.into(),
            field: Some(path.to_owned()),
            problems: Vec::new(),
        }
    }

    /// A `Store` error for a record that breaks the service's own invariants (a malformed
    /// row, a reference count that would go negative): never the caller's fault.
    pub(super) fn corrupt(message: impl Into<String>) -> Self {
        Self::Store(CoreError::Store(message.into()))
    }
}

impl fmt::Display for StoredThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(m) | Self::Conflict(m) => f.write_str(m),
            Self::InvalidInput {
                message, problems, ..
            } => {
                f.write_str(message)?;
                for p in problems {
                    write!(f, "; {p}")?;
                }
                Ok(())
            }
            Self::Rejected { message, report } => {
                f.write_str(message)?;
                for (_, issue) in report.errors() {
                    write!(f, "; {issue}")?;
                }
                Ok(())
            }
            Self::Store(e) => write!(f, "store error: {e}"),
        }
    }
}

impl std::error::Error for StoredThemeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store(e) => Some(e),
            _ => None,
        }
    }
}

impl From<CoreError> for StoredThemeError {
    fn from(e: CoreError) -> Self {
        Self::Store(e)
    }
}

/// The service's result type.
pub type Result<T, E = StoredThemeError> = std::result::Result<T, E>;
