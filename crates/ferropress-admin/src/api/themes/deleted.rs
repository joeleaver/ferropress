//! Deleting and restoring a store-owned theme (surface sections 6.1 and 7.1, P3): the
//! deleted themes the list offers to restore, mirroring
//! `ferropress-http/src/admin/themes/wire_delete.rs`.

use serde::Deserialize;

use super::TokenRef;

/// `GET /admin/api/themes/deleted`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub(crate) struct DeletedThemeList {
    #[serde(default)]
    pub themes: Vec<DeletedTheme>,
}

/// One deleted theme, kept whole (its revisions, draft and options) so it can be
/// restored.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DeletedTheme {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// When it was deleted (epoch milliseconds).
    #[serde(default)]
    pub deleted_at: i64,
    /// Who deleted it, if the audit trail records it.
    #[serde(default)]
    pub deleted_by: Option<String>,
    #[serde(default)]
    pub via_token: Option<TokenRef>,
    /// The revision it serves again once restored.
    #[serde(default)]
    pub live_revision: u64,
    #[serde(default)]
    pub head: u64,
    /// For a fork, the theme it was forked from.
    #[serde(default)]
    pub forked_from: Option<String>,
}
