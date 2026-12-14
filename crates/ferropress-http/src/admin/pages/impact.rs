//! What moving a page to the trash would leave behind, so the admin can say so before
//! it asks to trash one: whether the page is the site's static homepage (the front page
//! falls back to the latest posts), whether it is the posts page (the post listing loses its
//! address until another is chosen or it is published again), and how many of its child
//! pages are live (they stay live at their `/parent/child` addresses, under a parent that has
//! left the site).

use std::collections::HashSet;

use serde::Serialize;

use ferropress_core::PAGE_TYPE;
use ferropress_core::status::Status;
use ferropress_core::value::{ObjectId, TypeName};

use super::hierarchy::children_of;
use crate::AppState;
use crate::admin::AdminError;
use crate::admin::trash::status_of;

/// What trashing one page would leave behind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TrashImpact {
    /// The page is the static homepage the site shows now (chosen, and published).
    pub is_front_page: bool,
    /// The page is the posts page the site shows now (`reading.page_for_posts`: chosen, beside
    /// a static homepage, and published): once it is gone the post listing has no address.
    pub is_posts_page: bool,
    /// How many of its child pages are published.
    pub live_children: u32,
}

/// The site-wide facts [`TrashImpact`] is worked out from, read once for a whole list.
pub(super) struct ImpactFacts {
    front_page: Option<u64>,
    posts_page: Option<u64>,
    published: HashSet<ObjectId>,
}

impl ImpactFacts {
    pub(super) async fn load(state: &AppState) -> Result<Self, AdminError> {
        let settings = ferropress_serve::load_site_settings(&state.store).await?;
        let published = state
            .store
            .scan(&TypeName::from(PAGE_TYPE))
            .await?
            .iter()
            .filter(|o| status_of(o) == Status::Published)
            .map(|o| o.id)
            .collect();
        Ok(Self {
            front_page: settings.front_page_id,
            posts_page: settings.posts_page_id,
            published,
        })
    }

    pub(super) async fn of(
        &self,
        state: &AppState,
        id: ObjectId,
    ) -> Result<TrashImpact, AdminError> {
        let live_children = children_of(state, id)
            .await?
            .iter()
            .filter(|child| self.published.contains(child))
            .count();
        Ok(TrashImpact {
            // An unpublished homepage choice already shows the latest posts.
            is_front_page: self.front_page == Some(id.0) && self.published.contains(&id),
            // Likewise an unpublished posts page already leaves the listing without an address.
            is_posts_page: self.posts_page == Some(id.0) && self.published.contains(&id),
            live_children: u32::try_from(live_children).unwrap_or(u32::MAX),
        })
    }
}
