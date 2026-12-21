//! A post with a read-more break: its listing row carries the body before the break
//! (`posts[].lead`), `has_more` and the break's own link text; its own page shows the
//! whole body, with the anchor "Continue reading" lands on.

use super::*;
use crate::{Chrome, Resolved, TaxonomySet, WidgetBoard};

/// A theme whose listing prints each row's break fields and both bodies between markers.
fn lead_theme(dir: &Path) -> ThemeEngine {
    let theme = dir.join("leader");
    std::fs::create_dir_all(&theme).unwrap();
    let files = [
        ("theme.toml", "id = \"leader\"\nname = \"Leader\"\n"),
        (
            "base.html",
            "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>",
        ),
        (
            "single.html",
            "{% extends \"base.html\" %}{% block main %}[{{ body | safe }}]{% endblock %}",
        ),
        (
            "page-wide.html",
            "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}",
        ),
        (
            "home.html",
            "{% extends \"base.html\" %}{% block main %}{% for post in posts %}\
             <row more=\"{{ post.has_more }}\" words=\"{{ post.more_text }}\">\
             <lead>{{ post.lead | safe }}</lead><body>{{ post.body | safe }}</body></row>\
             {% endfor %}{% endblock %}",
        ),
    ];
    for (name, source) in files {
        std::fs::write(theme.join(name), source).unwrap();
    }
    crate::themes::ThemeRegistry::load_dir(dir)
        .build("leader")
        .expect("the theme loads")
}

async fn serve(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    taxonomies: &TaxonomySet,
    path: &str,
) -> String {
    let (settings, index) = (SiteSettings::defaults(), crate::ContentIndex::default());
    serve_with(store, blobs, theme, taxonomies, &settings, &index, path).await
}

async fn serve_with(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    taxonomies: &TaxonomySet,
    settings: &SiteSettings,
    index: &crate::ContentIndex,
    path: &str,
) -> String {
    match serve_path(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index,
            comment_counts: &crate::CommentCounts::default(),
            taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
    {
        Resolved::Found(html) => html,
        other => panic!("{path}: expected Found, got {other:?}"),
    }
}

fn para(uid: &str, text: &str) -> serde_json::Value {
    serde_json::json!({"uid": uid, "kind": {"type": "paragraph", "runs": [
        {"text": text, "marks": ["italic"]}
    ]}})
}

#[tokio::test]
async fn a_listed_post_with_a_break_shows_its_lead_and_its_page_the_anchor() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let theme = lead_theme(&tmp.path().join("themes"));
    let tree = serde_json::json!({"schema_version": 1, "blocks": [
        para("a", "Lead one."),
        para("b", "Lead two."),
        {"uid": "m", "kind": {"type": "more", "text": "Keep reading"}},
        para("c", "The rest."),
    ]});
    let id = seed_post_with_block_tree(&store, "story", Status::Published, tree).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let home = serve(&store, &blobs, &theme, &taxonomies, "/").await;
    assert!(
        home.contains(
            "<row more=\"true\" words=\"Keep reading\">\
             <lead><p><em>Lead one.</em></p><p><em>Lead two.</em></p></lead>"
        ),
        "the lead is the whole blocks before the break: {home}"
    );
    let anchor = format!("<span id=\"{}-more\" class=\"fp-more\"></span>", id.0);
    assert!(
        home.contains(&format!(
            "<body><p><em>Lead one.</em></p><p><em>Lead two.</em></p>{anchor}\
             <p><em>The rest.</em></p></body>"
        )),
        "a listed body's anchor carries the row's prefix: {home}"
    );

    let page = serve(&store, &blobs, &theme, &taxonomies, "/story").await;
    assert!(
        page.contains(
            "[<p><em>Lead one.</em></p><p><em>Lead two.</em></p>\
             <span id=\"more\" class=\"fp-more\"></span><p><em>The rest.</em></p>]"
        ),
        "the post's page shows the whole body, nothing at the break but its anchor: {page}"
    );
}

#[tokio::test]
async fn a_post_without_a_break_has_no_lead() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let theme = lead_theme(&tmp.path().join("themes"));
    seed_post(&store, "plain", Status::Published).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let home = serve(&store, &blobs, &theme, &taxonomies, "/").await;
    assert!(
        home.contains("<row more=\"false\" words=\"none\"><lead></lead><body><p>"),
        "{home}"
    );
}

/// A listed post's link to the static front page's own address goes to `/`, in its lead and
/// its body, from the very envelope that was cached before the page became the front page.
#[tokio::test]
async fn a_listed_posts_links_to_the_static_front_page_go_to_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _) = boot(tmp.path());
    let theme = lead_theme(&tmp.path().join("themes"));
    let link = |uid: &str| {
        serde_json::json!({"uid": uid, "kind": {"type": "paragraph", "runs": [
            {"text": uid, "href": "/welcome"}
        ]}})
    };
    let tree = serde_json::json!({"schema_version": 1, "blocks": [
        link("before"),
        {"uid": "m", "kind": {"type": "more", "text": ""}},
        link("after"),
    ]});
    let post = seed_post_with_block_tree(&store, "story", Status::Published, tree).await;
    let term = super::terms::seed_term(&store, "category", "news", "News").await;
    super::terms::link_term(&store, post, term).await;
    let welcome = seed_page(&store, "welcome", Status::Published, "Come in.").await;
    let path = HashMap::from([("path".to_owned(), Value::String("welcome".to_owned()))]);
    store
        .update(&TypeName::from(PAGE_TYPE), welcome, path)
        .await
        .unwrap();
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let index = crate::load_content_index(&store).await.unwrap();

    for (front_page_id, href) in [(None, "/welcome"), (Some(welcome.0), "/")] {
        let settings = SiteSettings {
            front_page_id,
            ..SiteSettings::defaults()
        };
        let path = "/category/news";
        let html = serve_with(&store, &blobs, &theme, &taxonomies, &settings, &index, path).await;
        let lead = format!("<lead><p><a href=\"{href}\">before</a></p></lead>");
        let after = format!("<p><a href=\"{href}\">after</a></p></body>");
        assert!(html.contains(&lead) && html.contains(&after), "{html}");
    }
}
