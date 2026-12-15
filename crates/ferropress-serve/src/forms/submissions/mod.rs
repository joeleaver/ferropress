//! The submissions inbox (`docs/design/forms.md`, 3.3): reading, marking, deleting and
//! exporting what visitors posted, for the admin's inbox and the MCP tools alike.
//!
//! - [`list_submissions`] answers one page of a [`SubmissionQuery`] (a form or all, a
//!   verdict, read or unread, a date range, and a value to find for an access or
//!   erasure request), newest first, with a cursor for the next page.
//! - [`mark_submissions`] marks them read, unread, spam or not spam. Not spam turns their
//!   `held` deliveries `pending`, so the actions skipped for them run.
//! - [`delete_submissions`] and [`delete_matching`] delete for good, with their deliveries:
//!   this is personal data, so there is no trash.
//! - [`export_submissions`] writes a query's submissions as CSV or JSON, a page at a
//!   time ([`export`]).
//! - [`form_columns`] says which columns a form's list and export show: its current
//!   fields in order, then every field only older versions had ("earlier fields"),
//!   labelled with its last label.
//!
//! Each submission is shown against its **own** definition (labels as the visitor saw
//! them): [`get_submission`] answers it with that definition.
//!
//! Nothing here writes a submission: intake does. Capabilities (`ManageForms`) are the
//! admin and MCP layers' to check.

mod deliveries;
mod export;
mod query;
mod record;
#[cfg(any(test, feature = "test-support"))]
mod seed;
#[cfg(test)]
mod tests;

pub use deliveries::DeliveryRecord;
pub use export::{ExportFormat, ExportPage, export_submissions};
pub use query::{
    Column, SubmissionCounts, SubmissionDetail, SubmissionFilter, SubmissionPage, SubmissionQuery,
    delete_matching, delete_submissions, form_columns, get_submission, list_submissions,
    mark_submissions, submission_counts,
};
pub use record::{Mark, SubmissionRecord, Verdict};
#[cfg(any(test, feature = "test-support"))]
pub use seed::{SeedSubmission, seed_submission};

/// The most submissions one page lists.
pub const SUBMISSIONS_PAGE_MAX: usize = 200;
/// How many one page lists when the caller doesn't say.
pub const SUBMISSIONS_PAGE_DEFAULT: usize = 50;
/// The most submissions one mark or delete call names.
pub const SUBMISSIONS_BATCH_MAX: usize = 500;
/// The longest a value to find may be, in characters.
pub const SEARCH_MAX: usize = 320;
