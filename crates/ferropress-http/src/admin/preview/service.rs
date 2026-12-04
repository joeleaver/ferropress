//! The preview service: render one post or page (any status) through the public theme
//! in preview mode, as the caller, callable by any admin surface (the HTTP routes in
//! [`super`] and the MCP `preview_*` tools) with the caller's [`AuthedUser`].
//!
//! Authorization mirrors the editor's single-item read: Editor+ may preview anything,
//! a lower role only their own. A denial is masked as [`AdminError::NotFound`] (not
//! `Forbidden`) so preview can't tell another author's draft from a missing id.
//! Preview does NOT backfill a null author: it is a read, not "open to edit".

use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_serve::Resolved;

use super::super::{AdminError, AuthedUser, pages, posts};
use crate::AppState;

/// Which kind of item to preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Post,
    Page,
}

impl Kind {
    /// The store type this kind lives in.
    pub fn type_name(self) -> &'static str {
        match self {
            Kind::Post => POST_TYPE,
            Kind::Page => PAGE_TYPE,
        }
    }
}

/// The full HTML document the preview shows for item `id` of `kind`: the exact public
/// render (same block renderer, media rewrite, live chrome) plus the preview banner
/// and a forced `noindex`. It skips the publish gate and never touches the prerender
/// cache. A missing item, or one the caller may not see, is
/// [`AdminError::NotFound`].
pub async fn render(
    state: &AppState,
    who: &AuthedUser,
    kind: Kind,
    id: u64,
) -> Result<String, AdminError> {
    // Load first (a missing item is 404 regardless of who asks), then authorize
    // against its author.
    let type_name = kind.type_name();
    let obj = state
        .store
        .get(&TypeName::from(type_name), ObjectId(id))
        .await?;
    let author = match kind {
        Kind::Post => posts::author_of(state, ObjectId(id)).await?,
        Kind::Page => pages::author_of(state, ObjectId(id)).await?,
    };
    who.require_post_access(author)?;
    match ferropress_serve::render_preview(
        &state.store,
        &state.theme.current(),
        state.custom.as_ref(),
        &state.chrome().chrome(),
        type_name,
        &obj,
    )
    .await
    {
        Resolved::Found(html) => Ok(html),
        // We already hold the object, so `render_preview` never reports it missing; a
        // `NotFound` here would be a render-layer surprise, so surface it as 404.
        Resolved::NotFound => Err(AdminError::NotFound),
        Resolved::Error(e) => Err(AdminError::Internal(e.into_core())),
    }
}
