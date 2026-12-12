//! Adapter error mapping. Every rhypedb error type is converted into
//! `ferropress_core::CoreError` here, so the port never surfaces an upstream
//! error type to callers. `AdapterError` is an internal convenience that
//! `From`-converts both ways.
//!
//! The `EngineError -> CoreError` mapping below matches the ACTUAL rhypedb
//! `EngineError` variants at the pinned rev: there is no `EngineError::NotFound`.
//! The "not found" cases are `ObjectNotFound { type_name, object_id }` and
//! `TypeNotFound(String)`; uniqueness is `UniqueViolation { type_name, field,
//! value }`; shape errors are `TypeMismatch { field, expected, got }`; an
//! `@on_delete(deny)` refusal is `DeleteDenied`. Anything
//! we don't model precisely is collapsed to `CoreError::Store` carrying the
//! upstream *message* only (the upstream error *type* never crosses the
//! boundary — that is the whole point of the port).

use ferropress_core::CoreError;
use rhypedb_engine::error::EngineError;
use rhypedb_schema::SchemaError;
use thiserror::Error;

/// Internal adapter error. Crate-private in spirit; immediately mapped to
/// `CoreError` at the port boundary.
#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("engine error: {0}")]
    Engine(#[from] EngineError),

    #[error("schema error: {0}")]
    Schema(#[from] SchemaError),

    /// A value coming back from the engine had a shape core can't represent
    /// (should be impossible given our schema, but mapped rather than panicked).
    #[error("value conversion: {0}")]
    Conversion(String),
}

impl From<AdapterError> for CoreError {
    fn from(e: AdapterError) -> Self {
        match e {
            AdapterError::Engine(inner) => map_engine_error(inner),
            // Schema errors only surface at open/reconcile time; there is no
            // finer core variant for them, so carry the message.
            AdapterError::Schema(inner) => CoreError::Store(inner.to_string()),
            AdapterError::Conversion(msg) => CoreError::Store(msg),
        }
    }
}

/// Map the real `EngineError` variants onto core's vocabulary. Only the cases
/// core models precisely are lifted; the long tail (catalog/migration/storage
/// internals) collapses to `CoreError::Store(message)`.
fn map_engine_error(err: EngineError) -> CoreError {
    match err {
        // "Not found" is two distinct engine variants — both become NotFound.
        EngineError::ObjectNotFound {
            type_name,
            object_id,
        } => CoreError::NotFound {
            type_name,
            id: object_id,
        },
        EngineError::TypeNotFound(type_name) => CoreError::NotFound {
            type_name,
            // No object id for a missing *type*; 0 is the sentinel.
            id: 0,
        },
        // Engine's TypeMismatch carries `{ field, expected, got }` (no type
        // name); fold expected/got into core's `detail` and leave the type name
        // empty (the engine does not provide it on this variant).
        EngineError::TypeMismatch {
            field,
            expected,
            got,
        } => CoreError::TypeMismatch {
            type_name: String::new(),
            field,
            detail: format!("expected {expected}, got {got}"),
        },
        EngineError::UniqueViolation {
            type_name, field, ..
        } => CoreError::UniqueViolation { type_name, field },
        // An `@on_delete(deny)` link still in place.
        EngineError::DeleteDenied {
            type_name,
            object_id,
            referencing_type,
            referencing_field,
        } => CoreError::DeleteDenied {
            type_name,
            id: object_id,
            by_type: referencing_type,
            by_field: referencing_field,
        },
        // The embedding model is missing or still loading. This store never
        // embeds (it refuses semantic search before reaching the engine), so the
        // engine should not raise it here; if it ever does, it is an
        // availability state, not a data fault.
        EngineError::ModelUnavailable(msg) => CoreError::Unavailable(msg),
        // Everything else: keep the message, drop the type.
        other => CoreError::Store(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_unavailable_maps_to_core_unavailable() {
        let mapped = map_engine_error(EngineError::ModelUnavailable("loading".into()));
        assert!(
            matches!(&mapped, CoreError::Unavailable(msg) if msg == "loading"),
            "got {mapped:?}"
        );
    }

    #[test]
    fn delete_denied_maps_to_core_delete_denied() {
        let mapped = map_engine_error(EngineError::DeleteDenied {
            type_name: "Media".into(),
            object_id: 7,
            referencing_type: "Post".into(),
            referencing_field: "featured_media".into(),
        });
        assert!(
            matches!(&mapped, CoreError::DeleteDenied { type_name, id: 7, by_type, by_field }
                if type_name == "Media" && by_type == "Post" && by_field == "featured_media"),
            "got {mapped:?}"
        );
    }

    #[test]
    fn type_not_found_maps_to_not_found_with_sentinel_id() {
        let mapped = map_engine_error(EngineError::TypeNotFound("Post".into()));
        assert!(matches!(mapped, CoreError::NotFound { id: 0, .. }));
    }
}
