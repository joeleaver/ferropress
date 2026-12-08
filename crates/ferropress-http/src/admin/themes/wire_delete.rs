//! The wire shapes of deleting and restoring a theme (`docs/design/theme-editing-surface.md`,
//! sections 6.1 and 7.1: `delete_theme`, `restore_theme`, and the deleted themes the admin
//! lists with Restore), re-exported from [`super::wire`].

use serde::Serialize;

use super::wire::TokenDto;

/// The deleted themes (`list_deleted_themes`; `GET /admin/api/themes/deleted`).
#[derive(Debug, Clone, Serialize)]
pub struct DeletedThemeList {
    /// The most recently deleted first.
    pub themes: Vec<DeletedThemeDto>,
}

/// One deleted store-owned theme, kept whole so it can be restored.
#[derive(Debug, Clone, Serialize)]
pub struct DeletedThemeDto {
    pub id: String,
    pub name: String,
    /// When it was deleted (epoch milliseconds).
    pub deleted_at: i64,
    /// Who deleted it, from the audit trail; `None` if the trail records no delete of it.
    pub deleted_by: Option<String>,
    /// The token they used, or `None` for an admin session.
    pub via_token: Option<TokenDto>,
    /// The live revision it serves again once restored.
    pub live_revision: u64,
    /// The highest revision number.
    pub head: u64,
    /// For a fork, the theme it was forked from.
    pub forked_from: Option<String>,
}
