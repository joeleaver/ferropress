//! A cached envelope whose body was baked in another body format (or before formats were
//! recorded, as 0.11.0's were) is a miss: the page is rendered again, never served stale.

use super::*;
use crate::{Chrome, WidgetBoard};

const STALE_BODY: &str = "<p>STALE BODY BAKED BY AN OLDER RELEASE</p>";

/// Serve `/SLUG` with a cached permalink envelope whose `body_format` is `format`
/// (`None`: the key is absent, as in 0.11.0) and return the page.
async fn serve_with_cached_format(format: Option<serde_json::Value>) -> String {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let path = format!("/{SLUG}");
    let envelope = crate::content::CachedPage {
        id: id.0,
        title: "Cached Title".to_owned(),
        excerpt: String::new(),
        published_at: None,
        author_id: None,
        featured: None,
        is_post: true,
        term_ids: Vec::new(),
        template: None,
        comments_open: true,
        summary: String::new(),
        seo: None,
        body: STALE_BODY.to_owned(),
        body_format: crate::content::BODY_FORMAT,
    };
    let mut json = serde_json::to_value(&envelope).unwrap();
    let fields = json.as_object_mut().unwrap();
    match format {
        Some(value) => fields.insert("body_format".to_owned(), value),
        None => fields.remove("body_format"),
    };
    blobs
        .put(&cache_key(&path), serde_json::to_vec(&json).unwrap())
        .await
        .expect("seeding the cache entry");

    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        &path,
    )
    .await
    {
        crate::Resolved::Found(html) => html,
        other => panic!("expected the post, got {other:?}"),
    }
}

#[tokio::test]
async fn an_envelope_without_a_body_format_is_rendered_again() {
    let html = serve_with_cached_format(None).await;
    assert!(
        !html.contains(STALE_BODY),
        "the 0.11.0 body must not be served:\n{html}"
    );
    assert!(
        html.contains(PARAGRAPH_TEXT),
        "the post is rendered again:\n{html}"
    );
}

#[tokio::test]
async fn an_envelope_with_another_body_format_is_rendered_again() {
    let other = serde_json::json!(crate::content::BODY_FORMAT + 1);
    let html = serve_with_cached_format(Some(other)).await;
    assert!(
        !html.contains(STALE_BODY),
        "a body of another format must not be served:\n{html}"
    );
    assert!(
        html.contains(PARAGRAPH_TEXT),
        "the post is rendered again:\n{html}"
    );
}

#[tokio::test]
async fn an_envelope_with_the_current_body_format_is_served() {
    let current = serde_json::json!(crate::content::BODY_FORMAT);
    let html = serve_with_cached_format(Some(current)).await;
    assert!(
        html.contains(STALE_BODY),
        "a current envelope is a hit:\n{html}"
    );
}
