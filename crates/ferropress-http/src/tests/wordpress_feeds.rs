//! WordPress's plain feed addresses (`/?feed=rss2`) end to end on a live site: an export
//! applied through the importer, then each address as a feed reader asks for it.

use ferropress_core::PAGE_TYPE;

use super::live_site::LiveSite;
use super::redirect_admin::until_answers;
use super::wordpress_links::{MOVED, apply, live, made, sample, save_settings, set, text};
use super::*;

const RSS: &str = "application/rss+xml; charset=utf-8";
const ATOM: &str = "application/atom+xml; charset=utf-8";

/// `link` answers one 301 to `to`, never stored, and `to` itself is a feed of type `kind`.
async fn lands_on(site: &LiveSite, link: &str, to: &str, kind: &str) {
    until_answers(site, link, (MOVED, Some(to))).await;
    let answer = async |path: &str| {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        router(site.state.clone()).oneshot(request).await.unwrap()
    };
    let moved = answer(link).await;
    assert_eq!(moved.headers()[header::CACHE_CONTROL], "no-store", "{link}");
    let feed = answer(to).await;
    assert_eq!(feed.status(), StatusCode::OK, "{link} -> {to}");
    assert_eq!(feed.headers()[header::CONTENT_TYPE], kind, "{link} -> {to}");
}

#[tokio::test]
async fn each_address_lands_on_its_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, _) = live(tmp.path()).await;
    let front = site.visit("/").await;
    assert_eq!(front.0, StatusCode::OK);
    for link in ["/?feed=rss2", "/?feed=comments-atom", "/?feed=rss2&p=10"] {
        assert_eq!(site.visit(link).await, front, "nothing imported: {link}");
    }

    let source = apply(&site, &who, &sample()).await.source;
    let (_, post) = made(&site, &source, "post", "10").await;
    let (_, page) = made(&site, &source, "page", "11").await;
    let post_url = format!("/{}", text(&site, POST_TYPE, post, "slug").await);
    let page_url = format!("/{}", text(&site, PAGE_TYPE, page, "path").await);
    let of_post = format!("{post_url}/feed");
    let of_page = format!("{page_url}/feed");
    let of_post_atom = format!("{of_post}/atom");
    for (link, to, kind) in [
        ("/?feed=rss2", "/feed.xml", RSS),
        ("/?feed=rss", "/feed.xml", RSS),
        ("/?feed=rdf", "/feed.xml", RSS),
        ("/?feed=feed", "/feed.xml", RSS),
        ("/?feed=atom", "/feed.atom", ATOM),
        ("/?feed=comments-rss2", "/comments/feed", RSS),
        ("/?feed=comments-atom", "/comments/feed/atom", ATOM),
        ("/?feed=rss2&withcomments=1", "/comments/feed", RSS),
        ("/?feed=rss2&p=10", &of_post, RSS),
        ("/?feed=atom&p=10", &of_post_atom, ATOM),
        ("/?feed=comments-rss2&p=10", &of_post, RSS),
        ("/?feed=rss2&p=10&withoutcomments=1", &of_post, RSS),
        ("/?feed=rss2&page_id=11", &of_page, RSS),
        ("/?feed=rss2&cat=4", "/category/travel/trains/feed", RSS),
        ("/?cat=3&feed=atom", "/category/travel/feed/atom", ATOM),
        ("/?feed=rss2&author=1", "/author/ada-example/feed", RSS),
        ("/?feed=atom&author=2", "/author/bo-sample/feed/atom", ATOM),
        ("/?feed=rss2&utm_source=x", "/feed.xml?utm_source=x", RSS),
    ] {
        lands_on(&site, link, to, kind).await;
    }

    // What names no feed is what it was: the front page, or the ID link's own answer.
    let front = site.visit("/").await;
    for link in ["/?feed=", "/?feed=xml", "/?feed=rss2&tag=trains"] {
        assert_eq!(site.visit(link).await, front, "{link}");
    }
    let to = format!("{post_url}?feed=xml");
    until_answers(&site, "/?p=10&feed=xml", (MOVED, Some(&to))).await;
    let (status, _, body) = site.visit("/?s=trains&feed=rss2").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<html"), "a search stays a search");
}

#[tokio::test]
async fn a_feed_that_is_not_there_is_the_id_links_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, _) = live(tmp.path()).await;
    let source = apply(&site, &who, &sample()).await.source;
    let (_, post) = made(&site, &source, "post", "10").await;
    let (_, page) = made(&site, &source, "page", "11").await;
    let (_, packing) = made(&site, &source, "post", "12").await;
    for link in [
        "/?p=10",
        "/?page_id=11",
        "/?attachment_id=20",
        "/?author=1",
        "/?author=2",
        "/?m=202403",
    ] {
        site.visit_until(link, "its redirect", |s, _| s == MOVED)
            .await;
    }
    let unknown = site.visit("/?p=99999").await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    for link in [
        "/?feed=rss2&p=99999",
        "/?feed=rss2&cat=77",
        "/?feed=rss2&author=9",
        // Imported as a draft; an image; a month with posts, but no feed of them.
        "/?feed=rss2&p=50",
        "/?feed=rss2&attachment_id=20",
        "/?feed=rss2&m=202403",
        "/?feed=comments-rss2&m=2024",
    ] {
        assert_eq!(site.visit(link).await, unknown, "{link}");
    }

    // Unpublished since, and with it an author's last post.
    for id in [post, packing] {
        let draft = Value::String("draft".into());
        set(&site, POST_TYPE, id, "status", draft).await;
    }
    for link in ["/?feed=rss2&p=10", "/?feed=rss2&author=2"] {
        site.visit_until(link, "not found", |s, _| s == StatusCode::NOT_FOUND)
            .await;
        assert_eq!(site.visit(link).await, unknown, "{link}");
    }

    let author = "/?feed=rss2&author=1";
    let again = Value::String("published".into());
    set(&site, POST_TYPE, post, "status", again).await;
    until_answers(&site, author, (MOVED, Some("/author/ada-example/feed"))).await;

    // A page at the feed's own address is served there instead, so there is no feed; the Atom
    // one's address is free.
    let path = async |to: &str| {
        let to = Value::String(to.into());
        set(&site, PAGE_TYPE, page, "path", to).await;
    };
    path("author/ada-example/feed").await;
    site.visit_until(author, "not found", |s, _| s == StatusCode::NOT_FOUND)
        .await;
    let atom = "/author/ada-example/feed/atom";
    lands_on(&site, "/?feed=atom&author=1", atom, ATOM).await;

    path("elsewhere").await;
    until_answers(&site, author, (MOVED, Some("/author/ada-example/feed"))).await;

    // A page at the archive's address takes its place, and has a feed of its own there: not
    // the author's posts.
    path("author/ada-example").await;
    site.visit_until(author, "not found", |s, _| s == StatusCode::NOT_FOUND)
        .await;
}

/// The address is sent encoded, and a redirect recorded at an author feed's address is
/// followed here, so the reader still takes one hop.
#[tokio::test]
async fn one_hop_to_an_encoded_or_a_redirected_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, cookie) = live(tmp.path()).await;
    let source = apply(&site, &who, &sample()).await.source;
    let (_, post) = made(&site, &source, "post", "10").await;
    let slug = Value::String("caf\u{e9}".into());
    set(&site, POST_TYPE, post, "slug", slug).await;
    lands_on(&site, "/?feed=rss2&p=10", "/caf%C3%A9/feed", RSS).await;

    let author = "/?feed=rss2&author=1&x=1";
    lands_on(&site, author, "/author/ada-example/feed?x=1", RSS).await;
    let moved =
        serde_json::json!({ "from_path": "/author/ada-example/feed", "to_path": "/feed.xml" });
    let (code, body) = site
        .admin("POST", "/admin/api/redirects", &cookie, moved)
        .await;
    assert!(code.is_success(), "{code} {body}");
    lands_on(&site, author, "/feed.xml?x=1", RSS).await;
}

/// A static front page is shown at `/`, but the site's feed is still its posts, and the page's
/// comments feed sits at the page's own address. The posts page's feed is the site's.
#[tokio::test]
async fn a_static_front_page_and_a_posts_page() {
    let tmp = tempfile::tempdir().unwrap();
    let (site, who, cookie) = live(tmp.path()).await;
    let source = apply(&site, &who, &sample()).await.source;
    let (_, page) = made(&site, &source, "page", "11").await;
    let own = format!("/{}", text(&site, PAGE_TYPE, page, "path").await);
    save_settings(
        &site,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "page", "reading.page_on_front": page }),
    )
    .await;
    until_answers(&site, "/?page_id=11", (MOVED, Some("/"))).await;
    lands_on(&site, "/?feed=rss2", "/feed.xml", RSS).await;
    lands_on(&site, "/?feed=comments-rss2", "/comments/feed", RSS).await;
    lands_on(&site, "/?feed=rss2&page_id=11", &format!("{own}/feed"), RSS).await;

    save_settings(
        &site,
        &cookie,
        serde_json::json!({ "reading.page_on_front": null, "reading.page_for_posts": page }),
    )
    .await;
    lands_on(&site, "/?feed=atom&page_id=11", "/feed.atom", ATOM).await;
    let comments = "/?feed=rss2&page_id=11&withcomments=1";
    lands_on(&site, comments, "/comments/feed", RSS).await;
}
