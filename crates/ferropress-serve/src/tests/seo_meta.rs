//! The page meta contract on RENDERED output: `<meta name="description">`, the canonical link,
//! and the Open Graph / Twitter tags — plus the galley row's derived excerpt and featured-image
//! thumbnail. Every page is rendered through `serve_path` over an in-memory store.

use super::*;
use crate::content::Chrome;
use crate::{MenuSet, WidgetBoard};

const MEDIA_UUID: &str = "11111111-2222-4333-8444-555555555555";

/// The theme autoescapes `/` in attribute values as `&#x2f;`.
pub(super) fn esc(s: &str) -> String {
    s.replace('/', "&#x2f;")
}

fn meta(attr: &str, name: &str, content: &str) -> String {
    format!("<meta {attr}=\"{name}\" content=\"{}\">", esc(content))
}

pub(super) async fn render(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    settings: &SiteSettings,
    path: &str,
) -> String {
    let taxonomies = crate::load_taxonomies(store).await.expect("taxonomies");
    let index = crate::load_content_index(store)
        .await
        .expect("content index");
    match serve_path(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings,
            authors: &AuthorDirectory::default(),
            menus: &MenuSet::default(),
            index: &index,
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
    {
        crate::Resolved::Found(html) => html,
        other => panic!("expected {path} to be found, got {other:?}"),
    }
}

pub(super) async fn link_featured(store: &Arc<dyn RhypeStore>, post: ObjectId, media: ObjectId) {
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post,
        field: "featured_media".to_owned(),
    };
    store
        .link(&edge, media, HashMap::new())
        .await
        .expect("link the featured image");
}

fn with_site_url(url: &str) -> SiteSettings {
    let mut s = SiteSettings::defaults();
    s.url = url.to_owned();
    s.tagline = "Notes from the press.".to_owned();
    s
}

/// A post with no excerpt and a featured image, on a site with "Site address" set: the
/// description falls back to the body's summary, and every URL is absolute.
#[tokio::test]
async fn a_post_carries_its_summary_canonical_and_absolute_open_graph_image() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let post = seed_post(&store, SLUG, Status::Published).await;
    let media = seed_media(&store, MEDIA_UUID).await;
    link_featured(&store, post, media).await;

    let settings = with_site_url("https://e.com/");
    let html = render(&store, &blobs, &theme, &settings, &format!("/{SLUG}")).await;
    let url = format!("https://e.com/{SLUG}");
    let image = format!("https://e.com/media/{MEDIA_UUID}");
    for expected in [
        meta("name", "description", PARAGRAPH_TEXT),
        format!("<link rel=\"canonical\" href=\"{}\">", esc(&url)),
        meta("property", "og:type", "article"),
        meta("property", "og:title", "Hello World"),
        meta("property", "og:description", PARAGRAPH_TEXT),
        meta("property", "og:url", &url),
        meta("property", "og:image", &image),
        meta("name", "twitter:card", "summary_large_image"),
        meta("name", "twitter:image", &image),
    ] {
        assert!(html.contains(&expected), "missing {expected}:\n{html}");
    }
}

/// With "Site address" unset the canonical is root-relative and the Open Graph fields that
/// must be absolute are omitted rather than guessed from the request host.
#[tokio::test]
async fn without_a_site_address_the_canonical_is_relative_and_og_urls_are_omitted() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let post = seed_post(&store, SLUG, Status::Published).await;
    let media = seed_media(&store, MEDIA_UUID).await;
    link_featured(&store, post, media).await;

    let html = render(
        &store,
        &blobs,
        &theme,
        &SiteSettings::defaults(),
        &format!("/{SLUG}"),
    )
    .await;
    assert!(
        html.contains(&format!(
            "<link rel=\"canonical\" href=\"{}\">",
            esc(&format!("/{SLUG}"))
        )),
        "{html}"
    );
    assert!(
        !html.contains("og:url") && !html.contains("og:image"),
        "{html}"
    );
    assert!(
        html.contains(&meta("name", "twitter:card", "summary")),
        "{html}"
    );
}

/// The static front page's own permalink names `/` as its canonical (one URL, not two).
#[tokio::test]
async fn the_static_front_page_canonicalizes_to_root() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let page = seed_page_with_block_tree(
        &store,
        "welcome",
        Status::Published,
        paragraph_block_tree_json(),
    )
    .await;
    let mut settings = with_site_url("https://e.com");
    settings.front_page_id = Some(page.0);

    for path in ["/", "/welcome"] {
        let html = render(&store, &blobs, &theme, &settings, path).await;
        assert!(
            html.contains(&format!(
                "<link rel=\"canonical\" href=\"{}\">",
                esc("https://e.com/")
            )),
            "{path}:\n{html}"
        );
        assert!(
            html.contains(&meta("property", "og:type", "website")),
            "{path}:\n{html}"
        );
    }
}

/// The galley: the site tagline describes it, and each row shows its excerpt — derived from
/// the body when the author wrote none — and its featured image as a thumbnail.
#[tokio::test]
async fn the_galley_describes_the_site_and_rows_show_summary_and_thumbnail() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let post = seed_post(&store, SLUG, Status::Published).await;
    let media = seed_media(&store, MEDIA_UUID).await;
    link_featured(&store, post, media).await;

    let settings = with_site_url("https://e.com");
    let html = render(&store, &blobs, &theme, &settings, "/").await;
    assert!(
        html.contains(&meta("name", "description", "Notes from the press.")),
        "{html}"
    );
    assert!(
        html.contains(&meta("property", "og:type", "website")),
        "{html}"
    );
    assert!(html.contains("class=\"proof proof--figure\""), "{html}");
    assert!(
        html.contains(&format!(
            "<img src=\"{}\"",
            esc(&format!("/media/{MEDIA_UUID}"))
        )),
        "the row's thumbnail:\n{html}"
    );
    assert!(
        html.contains(PARAGRAPH_TEXT),
        "the derived excerpt:\n{html}"
    );
}
