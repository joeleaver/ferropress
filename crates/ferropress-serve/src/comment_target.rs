//! Which page the comments at `/` belong to.
//!
//! The comments island names an entry to the comments API by its URL's path. At `/` the path
//! names nothing: which page is shown there is a setting. So the static front page's head
//! carries the id of the page it shows ([`COMMENTS_PAGE_META`]), and the island lists and posts
//! by that id. It travels with the page the visitor is reading, so a front page setting changed
//! after the page loaded can't move their comment to another entry.
//!
//! Core adds it to the page the theme rendered, as it does the analytics snippet
//! ([`crate::analytics`]), so it works with every theme and a theme has nothing to add. It is
//! composed on every request, never cached. `/` with no static front page carries none, and has
//! no thread.

use crate::analytics::insert_in_head;

/// The `name` of the `<meta>` whose `content` is the front page's id. The comments island reads
/// it (`ferropress-islands` `api.rs` mirrors it): change both together.
pub const COMMENTS_PAGE_META: &str = "fp-comments-page";

/// `html`, the static front page showing the page `id`, with that id in its head.
pub(crate) fn with_comments_page(html: String, id: u64) -> String {
    insert_in_head(
        html,
        &format!("<meta name=\"{COMMENTS_PAGE_META}\" content=\"{id}\">\n"),
    )
}
