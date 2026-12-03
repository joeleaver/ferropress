//! Small term field helpers: slug resolution and validation (with the reserved set),
//! the `plaintext` derived, the `Term` relation edges, and scalar readers.

use ferropress_core::TERM_TYPE;
use ferropress_core::query::Edge;
use ferropress_core::status::Status;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};

use crate::AppState;
use crate::admin::{AdminError, content_ops};

/// Slugs a term may never use, at ANY level. `page` because the archive URL grammar
/// strips a trailing `/page/{N}` as the pagination token — a term slugged `page`
/// would make `/category/page/2` ambiguous between "term `page`, page 2" and
/// "the bare base, page 2". `feed` is reserved for future per-archive feeds.
const RESERVED_TERM_SLUGS: &[&str] = &["page", "feed"];

/// Resolve the effective slug for a term: an explicit one is validated as-is; absent
/// → derived from the name via [`ferropress_core::slugify`]. Both paths land in
/// [`validate_term_slug`] (shape + the reserved set). `pub(super)` for the post
/// save's inline tag creation (its reuse-by-name lookup needs the same slug the
/// create would mint, or reuse and create could disagree).
pub(in crate::admin) fn resolve_term_slug(
    slug: Option<&str>,
    name: &str,
) -> Result<String, AdminError> {
    match slug.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => validate_term_slug(s),
        None => {
            let derived = ferropress_core::slugify(name).ok_or_else(|| {
                AdminError::BadRequest(format!("cannot derive a slug from the name {name:?}"))
            })?;
            validate_term_slug(&derived)
        }
    }
}

/// Validate a term slug: the shared single-segment shape rules PLUS the reserved
/// set (`page`, `feed` — see [`RESERVED_TERM_SLUGS`]). Case-NORMALIZES first
/// (lowercase — WP's `sanitize_title` discipline): the inline tag-create path's
/// reuse-by-slug compares byte-exactly against slugify-derived (lowercase) slugs,
/// so a mixed-case explicit slug would mint an unreachable near-duplicate the
/// reuse machinery can never match — and `Page`/`Feed` would dodge the reserved
/// set.
pub(super) fn validate_term_slug(slug: &str) -> Result<String, AdminError> {
    let s = content_ops::validate_slug(&slug.to_lowercase())?;
    if RESERVED_TERM_SLUGS.contains(&s.as_str()) {
        return Err(AdminError::BadRequest(format!(
            "the slug {s:?} is reserved (archive pagination / feeds)"
        )));
    }
    Ok(s)
}

/// The `@vectorize` source text for a term: name + description (see the core
/// `Term.plaintext` doc).
pub(super) fn term_plaintext(name: &str, description: &str) -> String {
    if description.trim().is_empty() {
        name.trim().to_owned()
    } else {
        format!("{} {}", name.trim(), description.trim())
    }
}

/// A `Term.{field}` relation edge.
pub(super) fn term_edge(id: ObjectId, field: &str) -> Edge {
    Edge {
        type_name: TypeName::from(TERM_TYPE),
        id,
        field: field.to_owned(),
    }
}

/// The single target of a to-one link, or `None`. `pub(super)` for the post save's
/// term-plan validation (resolving each assigned term's taxonomy).
pub(in crate::admin) async fn single_link(
    state: &AppState,
    type_name: &str,
    id: ObjectId,
    field: &str,
) -> Result<Option<ObjectId>, AdminError> {
    Ok(state
        .store
        .get_links(&Edge {
            type_name: TypeName::from(type_name),
            id,
            field: field.to_owned(),
        })
        .await?
        .into_iter()
        .next()
        .map(|(target, _)| target))
}

/// Read a `Bool` field, defaulting to `false`.
pub(super) fn bool_field(obj: &Object, field: &str) -> bool {
    matches!(obj.get(field), Some(Value::Bool(true)))
}

/// Whether an object's `status` is exactly `"published"` (the publish gate the
/// live counts apply — mirrors the serve read path's).
pub(super) fn is_published(obj: &Object) -> bool {
    matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Published.as_str())
}
