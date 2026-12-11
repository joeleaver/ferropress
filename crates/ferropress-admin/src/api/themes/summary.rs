//! The theme list's shapes (`list_themes`), mirroring `ThemeSummary` in
//! `ferropress-http/src/admin/themes/wire.rs`.

use serde::Deserialize;

/// One theme in the list.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThemeSummary {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// `"built_in"`, `"files"` or `"store"`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub customized: bool,
    #[serde(default)]
    pub live_revision: Option<u64>,
    #[serde(default)]
    pub head: Option<u64>,
    #[serde(default)]
    pub forked_from: Option<String>,
    #[serde(default)]
    pub base: Option<BaseSummary>,
    #[serde(default)]
    pub pending_rebase: Option<PendingSummary>,
    #[serde(default)]
    pub draft: Option<DraftSummary>,
    /// `{revision, fallback, count, last: {path, error, at}}`.
    #[serde(default)]
    pub runtime_failures: Option<RuntimeFailures>,
    /// What the server answering serves for the theme, when it has a stored lineage.
    #[serde(default)]
    pub this_server: Option<ThisServer>,
}

impl ThemeSummary {
    /// Whether the theme is kept only in the site's store (a fork or a zip import), with no
    /// files on the server to compare it with.
    pub fn store_owned(&self) -> bool {
        self.kind == "store"
    }

    /// Whether a deploy is waiting and the draft doesn't hold its files yet: no
    /// draft, or one still on the older files. A draft that has been rebased onto
    /// the deploy, or one whose files a person chose, holds them, and publishing
    /// it ends the wait.
    pub fn deploy_outside_draft(&self) -> bool {
        let Some(pending) = &self.pending_rebase else {
            return false;
        };
        !self
            .draft
            .as_ref()
            .is_some_and(|d| d.chosen_base.is_some() || d.base == pending.onto)
    }
}

/// A file theme's base status.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct BaseSummary {
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub newest: String,
    /// `"current"`, `"behind"` or `"conflict"`.
    #[serde(default)]
    pub status: String,
    /// `"newest"`, `"older"`, `"missing"` or `"fails_to_load"`.
    #[serde(default)]
    pub this_server: String,
    #[serde(default)]
    pub this_server_base: Option<String>,
    #[serde(default)]
    pub this_server_error: Option<String>,
}

/// A deploy's rebase, waiting for a person.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct PendingSummary {
    #[serde(default)]
    pub onto: String,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub older_versions: Vec<String>,
}

/// A theme's draft, in brief.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DraftSummary {
    pub version: u64,
    #[serde(default)]
    pub from_revision: u64,
    /// The file base the draft sits on: a waiting deploy's `onto` once the draft
    /// has been rebased onto it.
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub changed_paths: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub chosen_base: Option<String>,
    #[serde(default)]
    pub revert: Option<DraftRevert>,
}

/// A revert brought into the draft.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DraftRevert {
    pub to: u64,
    #[serde(default)]
    pub mode: String,
}

/// The live revision's runtime failures, as the instances report them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RuntimeFailures {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub fallback: Option<u64>,
    #[serde(default)]
    pub count: u64,
    #[serde(default)]
    pub last: Option<RuntimeFailure>,
}

/// The newest runtime failure.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RuntimeFailure {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub at: i64,
}

/// What the server answering serves for a theme with a stored lineage.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThisServer {
    /// The live revision it has loaded.
    #[serde(default)]
    pub live: u64,
    /// The revision it serves: `live`, an earlier one when `live` doesn't load, or `None`
    /// when none loads.
    #[serde(default)]
    pub served: Option<u64>,
    #[serde(default)]
    pub fallback: Option<u64>,
    /// Why the live revision served has no fallback though it has a parent.
    #[serde(default)]
    pub fallback_error: Option<String>,
    /// Why `live` isn't served, when it isn't.
    #[serde(default)]
    pub load_error: Option<String>,
    /// What it waits for and tries again, while it keeps serving `served`.
    #[serde(default)]
    pub waiting: Option<String>,
}
