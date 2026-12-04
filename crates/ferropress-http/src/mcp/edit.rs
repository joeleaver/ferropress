//! Arguments shared by the post and page tools: publish dates, statuses, and
//! partial-update merging.

use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;

use crate::admin::AdminError;
use crate::admin::publish_date::DateEdit;

/// A post's or page's publish date as a tool takes it. A date AND the clear flag
/// contradict each other and are refused.
pub(super) fn date_edit(publish_date: Option<String>, clear: bool) -> Result<DateEdit, AdminError> {
    match (clear, publish_date) {
        (true, Some(_)) => Err(both("publish_date", "clear_publish_date")),
        (true, None) => Ok(DateEdit::Immediately),
        (false, Some(at)) => Ok(DateEdit::At(at)),
        (false, None) => Ok(DateEdit::Keep),
    }
}

/// The featured image after an update: cleared, replaced by `given`, or kept as
/// `current`. An id AND the clear flag contradict each other and are refused.
pub(super) fn featured_edit(
    given: Option<u64>,
    clear: bool,
    current: Option<u64>,
) -> Result<Option<u64>, AdminError> {
    match (clear, given) {
        (true, Some(_)) => Err(both("featured_media", "clear_featured_media")),
        (true, None) => Ok(None),
        (false, given) => Ok(given.or(current)),
    }
}

/// The refusal of two arguments that contradict each other.
pub(super) fn both(field: &'static str, other: &str) -> AdminError {
    AdminError::BadRequest(format!("give {field} OR {other}, not both")).on_field(field)
}

/// An inline new tag for a post (create or reuse by slug, then assign).
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct NewTerm {
    /// The flat taxonomy's key, e.g. "tag" (see list_taxonomies). Hierarchical
    /// taxonomies (categories) take existing term ids in `terms` instead (see
    /// list_terms; an Editor makes new ones with create_term).
    pub taxonomy: String,
    /// The tag's name.
    pub name: String,
}

impl From<NewTerm> for crate::admin::posts::NewTermRequest {
    fn from(t: NewTerm) -> Self {
        Self {
            taxonomy: t.taxonomy,
            name: t.name,
        }
    }
}

/// Just an id.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ById {
    /// The item's id.
    pub id: u64,
}

/// A publish request: now (or at its existing date), or at a given date.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct PublishArgs {
    /// The item's id.
    pub id: u64,
    /// When to publish, a wall-clock time in the site's time zone
    /// (YYYY-MM-DDTHH:MM:SS). A future date schedules it; a past date backdates it.
    /// Absent: publish now, or at the date it already has.
    #[serde(default)]
    pub publish_date: Option<String>,
}

/// A schedule request.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ScheduleArgs {
    /// The item's id.
    pub id: u64,
    /// When it goes live, a wall-clock time in the site's time zone
    /// (YYYY-MM-DDTHH:MM:SS). The answer's `status` is `scheduled` for a future
    /// date (a past one publishes it at once, backdated).
    pub publish_date: String,
}
