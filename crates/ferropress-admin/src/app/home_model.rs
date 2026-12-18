//! The Home screen's model: which posts it lists (the drafts to keep writing,
//! what is scheduled), the site summary, a comment's excerpt, and the Quick
//! draft's request. Pure, so it is unit tested here; the screen is `home`.

use super::content_rows::{date_cell, pill_class};
use crate::api::{self, CreateRequest, PostSummary};

/// How many entries each Home list shows before "All drafts" / "All scheduled".
pub(super) const LIST_LEN: usize = 5;

/// One entry in a Home list.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct HomeItem {
    pub(super) id: u64,
    pub(super) title: String,
    /// The line under the title: when it was edited, or when it goes out.
    pub(super) sub: String,
    pub(super) pill_class: &'static str,
    pub(super) status_label: String,
}

fn item(post: &PostSummary, sub: String) -> HomeItem {
    HomeItem {
        id: post.id,
        title: if post.title.trim().is_empty() {
            "(no title)".to_owned()
        } else {
            post.title.clone()
        },
        sub,
        pill_class: pill_class(&post.status),
        status_label: api::status_label(&post.status),
    }
}

/// The drafts to keep writing: the most recently edited first (the list's own
/// order), at most [`LIST_LEN`].
pub(super) fn drafts(posts: &[PostSummary], now: i64) -> Vec<HomeItem> {
    posts
        .iter()
        .filter(|p| p.status == "draft")
        .take(LIST_LEN)
        .map(|p| item(p, date_cell(&p.status, None, p.updated_at, now).main))
        .collect()
}

/// What goes out next: scheduled posts, soonest first, at most [`LIST_LEN`].
/// The dates are site wall-clocks (`YYYY-MM-DDTHH:MM:SS`), which sort as text.
pub(super) fn upcoming(posts: &[PostSummary]) -> Vec<HomeItem> {
    let mut scheduled: Vec<&PostSummary> =
        posts.iter().filter(|p| p.status == "scheduled").collect();
    scheduled.sort_by(|a, b| a.publish_date.cmp(&b.publish_date));
    scheduled
        .into_iter()
        .take(LIST_LEN)
        .map(|p| {
            let cell = date_cell(&p.status, p.publish_date.as_deref(), p.updated_at, 0);
            let sub = if cell.sub.is_empty() {
                cell.main
            } else {
                format!("{}, {}", cell.main, cell.sub)
            };
            item(p, sub)
        })
        .collect()
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The "Your site" lines: what is published, in draft and scheduled.
/// `pages` is the published page count, `None` until it has loaded.
pub(super) fn site_lines(
    posts: &[PostSummary],
    pages: Option<usize>,
) -> Vec<(&'static str, String)> {
    let of = |status: &str| posts.iter().filter(|p| p.status == status).count();
    let published = match pages {
        Some(pages) => format!(
            "{}, {}",
            count(of("published"), "post", "posts"),
            count(pages, "page", "pages")
        ),
        None => count(of("published"), "post", "posts"),
    };
    vec![
        ("Published", published),
        ("Drafts", count(of("draft"), "post", "posts")),
        ("Scheduled", count(of("scheduled"), "post", "posts")),
    ]
}

/// A comment body cut to about `max` characters at a word break, with an ellipsis
/// when anything was cut. Line breaks read as spaces.
pub(super) fn excerpt(body: &str, max: usize) -> String {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    let cut = match cut.rfind(' ') {
        Some(space) if space > max / 2 => &cut[..space],
        _ => cut.as_str(),
    };
    format!(
        "{}\u{2026}",
        cut.trim_end_matches([',', '.', ';', ':', ' '])
    )
}

/// Why a Quick draft can't be saved yet, if it can't.
pub(super) fn quick_draft_problem(title: &str) -> Option<&'static str> {
    title.trim().is_empty().then_some("Give the draft a title.")
}

/// The create request a Quick draft sends: a draft whose address is made from
/// its title (an empty slug), its body as typed, with no terms or image. `Err`
/// carries the message if the body's block tree couldn't be serialized.
pub(super) fn quick_draft_request(title: &str, body: &str) -> Result<CreateRequest, String> {
    let block_tree = ferropress_editor_bridge::plain_text_to_block_tree(body)
        .to_json_value()
        .map_err(|e| format!("The draft couldn't be prepared: {e}"))?;
    Ok(CreateRequest {
        title: title.trim().to_owned(),
        slug: String::new(),
        status: "draft".to_owned(),
        block_tree,
        featured_media: None,
        excerpt: None,
        terms: None,
        new_terms: None,
        publish_date: None,
        // A quick draft takes comments, as a new post does.
        comments_open: None,
    })
}

#[cfg(test)]
#[path = "home_model_tests.rs"]
mod tests;
