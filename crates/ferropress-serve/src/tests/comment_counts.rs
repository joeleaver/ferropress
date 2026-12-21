//! `comment_count` on the way to the reader: approving, unapproving, spamming or deleting a
//! comment changes the count on the post's cached page and on the cached listing that shows
//! it, while both cached envelopes stay byte-for-byte as they were. The count is composed
//! live ([`crate::comment_counts`]); no page is rebuilt for a moderation decision.
//!
//! The pages are served through the example theme, which prints "N comments" on the post
//! and on its listing row.

use super::live_site::LiveSite;
use super::*;
use ferropress_core::CommentStatus;

/// A site served through the example theme.
fn site() -> LiveSite {
    let theme =
        crate::themes::ThemeRegistry::load_dir(&super::external_theme::example_themes_dir())
            .build("minimal")
            .expect("the example theme builds");
    LiveSite::new().with_theme(theme)
}

/// A comment in `status` on the entry `field` (`post` or `page`) names, linked in the same
/// write as every comment writer links it.
pub(super) async fn seed_comment(
    store: &Arc<dyn RhypeStore>,
    field: &str,
    on: ObjectId,
    status: CommentStatus,
) -> ObjectId {
    let mut c: HashMap<String, Value> = HashMap::new();
    c.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    c.insert("body".to_owned(), Value::String("<p>Hi.</p>".to_owned()));
    c.insert("plaintext".to_owned(), Value::String("Hi.".to_owned()));
    c.insert("author_name".to_owned(), Value::String("A".to_owned()));
    c.insert("created_at".to_owned(), Value::DateTime(1_767_225_600_000));
    c.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    c.insert(field.to_owned(), Value::U64(on.0));
    store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("seed comment")
}

/// What the example theme prints for `n` approved comments, on the post (`on_post`) or on
/// its listing row.
fn shown(n: u32, on_post: bool) -> String {
    let href = if on_post {
        "#fp-comments".to_owned()
    } else {
        format!("&#x2f;{SLUG}#fp-comments")
    };
    let s = if n == 1 { "" } else { "s" };
    format!("<a href=\"{href}\">{n} comment{s}</a>")
}

/// Whether `html` shows exactly `n` approved comments: the example theme prints no count
/// for none.
fn shows(html: &str, n: u32, on_post: bool) -> bool {
    match n {
        0 => !has_count(html),
        n => html.contains(&shown(n, on_post)),
    }
}

/// Whether `html` prints any count: a number just before " comment</a>" or " comments</a>".
fn has_count(html: &str) -> bool {
    [" comment</a>", " comments</a>"].iter().any(|tail| {
        html.match_indices(tail).any(|(at, _)| {
            html[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_digit())
        })
    })
}

/// The raw bytes cached at `path`.
async fn cached_bytes(site: &LiveSite, path: &str) -> Vec<u8> {
    site.blobs
        .get(&cache_key(path))
        .await
        .unwrap_or_else(|_| panic!("{path} is cached"))
}

/// Each moderation decision reaches the post's cached page and the cached front-page listing
/// on the next read, and neither cached envelope is rewritten or evicted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moderation_changes_the_count_on_cached_pages_without_rebuilding_them() {
    let mut site = site();
    let post = seed_post(&site.store, SLUG, Status::Published).await;
    let first = seed_comment(&site.store, "post", post, CommentStatus::Approved).await;
    let pending = seed_comment(&site.store, "post", post, CommentStatus::Pending).await;
    seed_comment(&site.store, "post", post, CommentStatus::Spam).await;
    site.start().await;
    let path = format!("/{SLUG}");

    // The boot seed counts the one approved comment; readers fill the cache.
    assert!(site.html(&path).await.contains(&shown(1, true)));
    assert!(site.html("/").await.contains(&shown(1, false)));
    let page_bytes = cached_bytes(&site, &path).await;
    let front_bytes = cached_bytes(&site, "/").await;

    let steps = [
        (
            pending,
            Some(CommentStatus::Approved),
            2,
            "approving the pending one",
        ),
        (pending, Some(CommentStatus::Pending), 1, "unapproving it"),
        (
            first,
            Some(CommentStatus::Spam),
            0,
            "marking the first spam",
        ),
        (
            first,
            Some(CommentStatus::Approved),
            1,
            "approving it again",
        ),
        (
            pending,
            Some(CommentStatus::Approved),
            2,
            "approving the other",
        ),
        (first, None, 1, "deleting the first"),
    ];
    for (id, status, want, what) in steps {
        match status {
            Some(status) => {
                site.update(
                    COMMENT_TYPE,
                    id,
                    vec![("status", Value::String(status.as_str().to_owned()))],
                )
                .await
            }
            None => site
                .store
                .delete(&TypeName::from(COMMENT_TYPE), id)
                .await
                .expect("delete"),
        }
        site.html_once(&path, what, |h| shows(h, want, true)).await;
        site.html_once("/", what, |h| shows(h, want, false)).await;
        assert_eq!(
            cached_bytes(&site, &path).await,
            page_bytes,
            "{what}: the post's cached envelope is untouched"
        );
        assert_eq!(
            cached_bytes(&site, "/").await,
            front_bytes,
            "{what}: the listing's cached envelope is untouched"
        );
    }

    // With none approved, the row asks for a comment again and the post shows no count.
    site.update(
        COMMENT_TYPE,
        pending,
        vec![("status", Value::String("trash".to_owned()))],
    )
    .await;
    let row_link = format!("href=\"&#x2f;{SLUG}#fp-comments\">Leave a comment</a>");
    site.html_once("/", "the row asks for a comment", |h| h.contains(&row_link))
        .await;
    assert!(shows(&site.html(&path).await, 0, true));
}

/// A page has its own count, apart from a post's (a post and a page sharing an id are
/// counted apart in `comment_counts::tests`), and a new
/// comment approved on arrival (as an admin reply or an import writes it) counts at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_counts_its_own_comments() {
    let mut site = site();
    let page = seed_page(&site.store, "about", Status::Published, "About us.").await;
    site.update(
        PAGE_TYPE,
        page,
        vec![("path", Value::String("about".to_owned()))],
    )
    .await;
    // A post's comment is the post's, whatever the two ids are.
    let post = seed_post(&site.store, SLUG, Status::Published).await;
    seed_comment(&site.store, "post", post, CommentStatus::Approved).await;
    site.start().await;
    assert!(shows(&site.html("/about").await, 0, true));

    for _ in 0..3 {
        seed_comment(&site.store, "page", page, CommentStatus::Approved).await;
    }
    site.html_once("/about", "the page counts three", |h| shows(h, 3, true))
        .await;
}
