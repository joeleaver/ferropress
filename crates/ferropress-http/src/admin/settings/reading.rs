//! The reading settings' rules the schema alone can't check, because they need the store:
//! the posts page (`reading.page_for_posts`, WordPress's `page_for_posts`) must be a published
//! page, and must not also be the homepage (`reading.page_on_front`).
//!
//! Only a value the save CHANGES is checked against the store. The posts page may later be
//! unpublished or trashed (the trash confirm says what that does, see `pages::impact`), and a
//! save of other settings must not then be refused for a choice it didn't make: the stored id
//! stays, the post listing simply has no address until the page is published again or another
//! is chosen. The pair rule is checked whenever either side changes.

use serde_json::{Map, Value as JsonValue};

use ferropress_core::status::Status;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{CoreError, PAGE_TYPE};

use super::super::AdminError;
use super::super::trash::status_of;
use crate::AppState;

const POSTS_PAGE: &str = "reading.page_for_posts";
const FRONT_PAGE: &str = "reading.page_on_front";

/// Check the reading rules for saving `clean` (validated, coerced values) over `current`
/// (the values stored now, defaults overlaid).
pub(super) async fn check(
    state: &AppState,
    current: &Map<String, JsonValue>,
    clean: &Map<String, JsonValue>,
) -> Result<(), AdminError> {
    let changed = |key: &str| clean.get(key).is_some_and(|v| current.get(key) != Some(v));
    let after = |key: &str| {
        clean
            .get(key)
            .or_else(|| current.get(key))
            .and_then(JsonValue::as_u64)
    };

    let posts_page = after(POSTS_PAGE);
    if changed(POSTS_PAGE)
        && let Some(id) = posts_page
    {
        check_posts_page(state, id)
            .await
            .map_err(|e| e.on_field(POSTS_PAGE))?;
    }
    if (changed(POSTS_PAGE) || changed(FRONT_PAGE))
        && posts_page.is_some()
        && posts_page == after(FRONT_PAGE)
    {
        // Attributed to the side this save changed (the posts page when both did).
        let field = if changed(POSTS_PAGE) {
            POSTS_PAGE
        } else {
            FRONT_PAGE
        };
        return Err(AdminError::BadRequest(
            "the posts page and the homepage must be different pages".to_owned(),
        )
        .on_field(field));
    }
    Ok(())
}

/// The posts page `id` must be a page, and published.
async fn check_posts_page(state: &AppState, id: u64) -> Result<(), AdminError> {
    let page = match state
        .store
        .get(&TypeName::from(PAGE_TYPE), ObjectId(id))
        .await
    {
        Ok(page) => page,
        Err(CoreError::NotFound { .. }) => {
            return Err(AdminError::BadRequest(format!(
                "the posts page must be a page; there is no page {id}"
            )));
        }
        Err(e) => return Err(e.into()),
    };
    match status_of(&page) {
        Status::Published => Ok(()),
        status => Err(AdminError::BadRequest(format!(
            "the posts page must be published; page {id} is {}",
            status.as_str()
        ))),
    }
}
