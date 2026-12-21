//! The widget board contract: placed widgets → each area's rendered HTML, per kind, read
//! from a real store; what never renders (the parking area, unknown kinds, empty bodies);
//! sanitization; and the built-in theme framing the areas.

use super::*;
use crate::widgets::{INACTIVE_AREA, WidgetBoard, WidgetCtx, load_widget_board};
use ferropress_core::{MENU_ITEM_TYPE, MENU_TYPE, WIDGET_TYPE};

/// Place one widget, as the admin API stores it.
pub(super) async fn seed_widget(
    store: &Arc<dyn RhypeStore>,
    area: &str,
    order: i32,
    kind: &str,
    title: &str,
    config: serde_json::Value,
) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("area".to_owned(), Value::String(area.to_owned()));
    fields.insert("widget_order".to_owned(), Value::I32(order));
    fields.insert("kind".to_owned(), Value::String(kind.to_owned()));
    fields.insert("title".to_owned(), Value::String(title.to_owned()));
    fields.insert("config".to_owned(), Value::Json(config));
    fields.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    store
        .create(&TypeName::from(WIDGET_TYPE), fields)
        .await
        .expect("seeding a widget must succeed")
}

/// Link `from.field` to `to`.
pub(super) async fn link(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    from: ObjectId,
    field: &str,
    to: ObjectId,
) {
    let edge = Edge {
        type_name: TypeName::from(type_name),
        id: from,
        field: field.to_owned(),
    };
    store
        .link(&edge, to, HashMap::new())
        .await
        .expect("linking must succeed");
}

/// A menu named `name` holding one custom link.
async fn seed_menu(store: &Arc<dyn RhypeStore>, name: &str, label: &str, url: &str) -> ObjectId {
    let mut m: HashMap<String, Value> = HashMap::new();
    m.insert("slug".to_owned(), Value::String(name.to_lowercase()));
    m.insert("name".to_owned(), Value::String(name.to_owned()));
    m.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let menu = store
        .create(&TypeName::from(MENU_TYPE), m)
        .await
        .expect("seed menu");
    let mut i: HashMap<String, Value> = HashMap::new();
    i.insert("label".to_owned(), Value::String(label.to_owned()));
    i.insert(
        "target".to_owned(),
        Value::String(serde_json::json!({"kind": "custom", "url": url}).to_string()),
    );
    i.insert("item_order".to_owned(), Value::I32(0));
    i.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let item = store
        .create(&TypeName::from(MENU_ITEM_TYPE), i)
        .await
        .expect("seed menu item");
    link(store, MENU_ITEM_TYPE, item, "menu", menu).await;
    menu
}

/// An approved comment by `author` on `post`.
pub(super) async fn seed_comment(
    store: &Arc<dyn RhypeStore>,
    post: ObjectId,
    author: &str,
    status: &str,
) {
    let mut c: HashMap<String, Value> = HashMap::new();
    c.insert("status".to_owned(), Value::String(status.to_owned()));
    c.insert("body".to_owned(), Value::String("<p>Nice.</p>".to_owned()));
    c.insert("plaintext".to_owned(), Value::String("Nice.".to_owned()));
    c.insert("author_name".to_owned(), Value::String(author.to_owned()));
    c.insert("created_at".to_owned(), Value::DateTime(1_767_225_600_000));
    c.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("seed comment");
    link(store, COMMENT_TYPE, id, "post", post).await;
}

/// The one widget in `area` (panics unless there is exactly one).
fn only<'a>(board: &'a WidgetBoard, area: &str) -> &'a WidgetCtx {
    match board.areas().get(area).map(Vec::as_slice) {
        Some([w]) => w,
        other => panic!("expected exactly one widget in {area:?}, got {other:?}"),
    }
}

/// Every kind renders its body from live data, carrying its `data-fp-widget` hook. Each
/// widget gets its own area so its output is checked in isolation.
#[tokio::test]
async fn every_kind_renders_its_body_from_live_data() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());

    let alpha = seed_titled_post(&store, "alpha", "Alpha Dispatch", Status::Published).await;
    let draft = seed_titled_post(&store, "secret", "Secret Draft", Status::Draft).await;
    let news = seed_term(&store, "category", "news", "News").await;
    seed_child_term(&store, news, "empty", "Empty Shelf").await;
    let rust = seed_term(&store, "tag", "rust", "Rustacea").await;
    link_term(&store, alpha, news).await;
    link_term(&store, alpha, rust).await;
    link_term(&store, draft, news).await;
    let about = seed_page(&store, "about", Status::Published, "About text").await;
    // The page's public path, as the backfill/admin save sets it.
    let path = HashMap::from([("path".to_owned(), Value::String("about".to_owned()))]);
    store
        .update(&TypeName::from(PAGE_TYPE), about, path)
        .await
        .expect("setting the page path");
    seed_comment(&store, alpha, "Ada", "approved").await;
    seed_comment(&store, alpha, "Spammer", "pending").await;
    seed_comment(&store, draft, "Hidden", "approved").await;
    let menu = seed_menu(&store, "Friends", "Neighbour Press", "https://example.org/").await;
    let uuid = "0192abcd-0000-7000-8000-0000000000aa";
    let media = seed_media(&store, uuid).await;

    let placed = [
        (
            "a_text",
            "text",
            serde_json::json!({"content": "Line one\nLine <b>two</b>"}),
        ),
        (
            "b_html",
            "custom_html",
            serde_json::json!({"html": "<strong>Bold</strong>"}),
        ),
        (
            "c_news",
            "newsletter",
            serde_json::json!({"headline": "Letters", "button_label": "Join"}),
        ),
        (
            "d_recent",
            "recent_posts",
            serde_json::json!({"count": 5, "show_date": false}),
        ),
        (
            "e_comments",
            "recent_comments",
            serde_json::json!({"count": 5}),
        ),
        (
            "f_cats",
            "categories",
            serde_json::json!({"show_counts": true}),
        ),
        ("g_tags", "tag_cloud", serde_json::json!({"max_tags": 10})),
        ("h_menu", "nav_menu", serde_json::json!({"menu": menu.0})),
        ("i_pages", "pages", serde_json::json!({})),
        // The Search widget renders only on a store that searches: `search_feature.rs`.
        ("k_meta", "meta", serde_json::json!({})),
        (
            "l_image",
            "image",
            serde_json::json!({"media": media.0, "caption": "A plate"}),
        ),
    ];
    for (area, kind, config) in &placed {
        seed_widget(&store, area, 0, kind, "", config.clone()).await;
    }
    let board = load_widget_board(&store).await.expect("board loads");

    for (area, kind, _) in &placed {
        let html = &only(&board, area).html;
        assert!(
            html.contains(&format!(r#"data-fp-widget="{kind}""#)),
            "{kind}: body carries its hook; was {html}"
        );
    }
    let html = |area: &str| only(&board, area).html.clone();

    assert!(html("a_text").contains("<p>Line one<br>Line &lt;b&gt;two&lt;/b&gt;</p>"));
    assert!(html("b_html").contains("<strong>Bold</strong>"));
    let news_html = html("c_news");
    assert!(news_html.contains("Letters") && news_html.contains("Join"));
    assert!(
        news_html.contains("disabled") && !news_html.contains("action="),
        "the newsletter form accepts nothing yet: {news_html}"
    );
    let recent = html("d_recent");
    assert!(recent.contains(r#"href="/alpha""#) && recent.contains("Alpha Dispatch"));
    assert!(
        !recent.contains("Secret Draft"),
        "drafts never list: {recent}"
    );
    let comments = html("e_comments");
    assert!(comments.contains("Ada") && comments.contains("/alpha#fp-comments"));
    assert!(
        !comments.contains("Spammer") && !comments.contains("Hidden"),
        "only approved comments on published content: {comments}"
    );
    let cats = html("f_cats");
    assert!(
        cats.contains("News") && cats.contains("(1)"),
        "published count only: {cats}"
    );
    assert!(
        !cats.contains("Empty Shelf"),
        "an empty category is hidden: {cats}"
    );
    assert!(html("g_tags").contains("Rustacea"));
    let menu_html = html("h_menu");
    assert!(menu_html.contains("Neighbour Press") && menu_html.contains("https://example.org/"));
    assert!(html("i_pages").contains("About the Press"));
    let meta = html("k_meta");
    assert!(meta.contains(r#"href="/admin""#) && meta.contains(r#"href="/feed.xml""#));
    let image = html("l_image");
    assert!(image.contains(&ferropress_core::media_url(uuid)) && image.contains("A plate"));
}

/// An untitled post gets "(no title)" as its link text in Recent Posts and Recent Comments,
/// never an empty link.
#[tokio::test]
async fn an_untitled_post_is_linked_as_no_title() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    let post = seed_titled_post(&store, "185", "", Status::Published).await;
    seed_comment(&store, post, "Ada", "approved").await;
    seed_widget(
        &store,
        "posts",
        0,
        "recent_posts",
        "",
        serde_json::json!({}),
    )
    .await;
    seed_widget(
        &store,
        "comments",
        0,
        "recent_comments",
        "",
        serde_json::json!({}),
    )
    .await;
    let board = load_widget_board(&store).await.expect("board loads");

    let posts = &only(&board, "posts").html;
    assert!(
        posts.contains(r#"<li><a href="/185">(no title)</a></li>"#),
        "{posts}"
    );
    let comments = &only(&board, "comments").html;
    assert!(
        comments.contains(r##"<a href="/185#fp-comments">(no title)</a>"##),
        "{comments}"
    );
}

/// The Tag Cloud sizes tags between 0.8em and 1.8em by use; when every tag has the same
/// count, all take the smallest size.
#[tokio::test]
async fn tag_cloud_sizes_equal_counts_smallest() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    let one = seed_titled_post(&store, "one", "One", Status::Published).await;
    let two = seed_titled_post(&store, "two", "Two", Status::Published).await;
    let rust = seed_term(&store, "tag", "rust", "Rust").await;
    let wasm = seed_term_beside(&store, rust, "wasm", "Wasm").await;
    link_term(&store, one, rust).await;
    link_term(&store, two, wasm).await;
    seed_widget(&store, "sidebar", 0, "tag_cloud", "", serde_json::json!({})).await;

    let size = |html: &str, name: &str| {
        let at = html
            .find(&format!(">{name}</a>"))
            .unwrap_or_else(|| panic!("{name} is in the cloud: {html}"));
        let tag = &html[html[..at].rfind("<a ").expect("its link")..at];
        let start = tag.find("font-size:").expect("a size") + "font-size:".len();
        tag[start..tag[start..].find('"').expect("closing quote") + start].to_owned()
    };
    let board = load_widget_board(&store).await.expect("board loads");
    let html = &only(&board, "sidebar").html;
    assert_eq!(size(html, "Rust"), "0.80em", "{html}");
    assert_eq!(size(html, "Wasm"), "0.80em", "{html}");

    // Wasm on both posts now: the range spreads from smallest to largest.
    link_term(&store, one, wasm).await;
    let board = load_widget_board(&store).await.expect("board loads");
    let html = &only(&board, "sidebar").html;
    assert_eq!(size(html, "Rust"), "0.80em", "{html}");
    assert_eq!(size(html, "Wasm"), "1.80em", "{html}");
}

/// "Top level only" lists root categories alone, each shown and counted by what its archive
/// lists (its own posts and its subcategories', each post once); the default lists every
/// category with posts directly in it.
#[tokio::test]
async fn categories_top_level_only_lists_roots_counted_by_their_archive() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());

    let one = seed_titled_post(&store, "one", "One", Status::Published).await;
    let two = seed_titled_post(&store, "two", "Two", Status::Published).await;
    let draft = seed_titled_post(&store, "draft", "Draft", Status::Draft).await;
    let news = seed_term(&store, "category", "news", "News").await;
    let local = seed_child_term(&store, news, "local", "Local").await;
    let arts = seed_term_beside(&store, news, "arts", "Arts").await;
    let painting = seed_child_term(&store, arts, "painting", "Painting").await;
    seed_term_beside(&store, news, "empty", "Empty").await;
    // News holds One directly and Two through Local, and One again through Local: two posts.
    link_term(&store, one, news).await;
    link_term(&store, one, local).await;
    link_term(&store, two, local).await;
    // Arts holds nothing directly; its only published post is filed under Painting.
    link_term(&store, one, painting).await;
    link_term(&store, draft, arts).await;

    let config = |top: bool| serde_json::json!({"show_counts": true, "top_level_only": top});
    seed_widget(&store, "top", 0, "categories", "", config(true)).await;
    seed_widget(&store, "all", 0, "categories", "", config(false)).await;
    let board = load_widget_board(&store).await.expect("board loads");

    let top = &only(&board, "top").html;
    assert!(
        top.contains(r#"href="/category/news">News</a> <span class="fp-widget-count">(2)</span>"#),
        "a root counts its subcategories' posts once each: {top}"
    );
    assert!(
        top.contains(r#"href="/category/arts">Arts</a> <span class="fp-widget-count">(1)</span>"#),
        "a root with posts only under its subcategories still shows: {top}"
    );
    for hidden in ["Local", "Painting", "Empty"] {
        assert!(
            !top.contains(&format!(">{hidden}</a>")),
            "{hidden} is not listed: {top}"
        );
    }

    let all = &only(&board, "all").html;
    for (name, count) in [("News", 1), ("Local", 2), ("Painting", 1)] {
        assert!(
            all.contains(&format!(
                "{name}</a> <span class=\"fp-widget-count\">({count})</span>"
            )),
            "{name} lists with its direct count {count}: {all}"
        );
    }
    assert!(
        !all.contains(">Arts</a>") && !all.contains(">Empty</a>"),
        "a category with no posts directly in it is hidden by default: {all}"
    );
}

/// Custom HTML is sanitized at render even when the stored row was never sanitized (an
/// older build, a direct store write): script, event handlers and `javascript:` URLs go.
#[tokio::test]
async fn custom_html_is_sanitized_at_render() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    let raw = r#"<p onclick="steal()">Hi <a href="javascript:alert(1)">x</a></p><script>alert(1)</script>"#;
    seed_widget(
        &store,
        "sidebar",
        0,
        "custom_html",
        "",
        serde_json::json!({"html": raw}),
    )
    .await;

    let board = load_widget_board(&store).await.expect("board loads");
    let html = &only(&board, "sidebar").html;
    assert!(html.contains("Hi"), "the safe text survives: {html}");
    for bad in ["<script", "onclick", "javascript:"] {
        assert!(!html.contains(bad), "{bad} must be stripped: {html}");
    }
}

/// Areas are ordered by `widget_order`; the parking area, unknown kinds and widgets with
/// nothing to show never render, and an area left with nothing is absent altogether.
#[tokio::test]
async fn board_orders_areas_and_drops_what_never_renders() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    let text = |s: &str| serde_json::json!({ "content": s });
    seed_widget(&store, "sidebar", 2, "text", "Third", text("three")).await;
    seed_widget(&store, "sidebar", 0, "text", "First", text("one")).await;
    seed_widget(
        &store,
        "sidebar",
        1,
        "from_the_future",
        "Unknown",
        text("?"),
    )
    .await;
    seed_widget(&store, "sidebar", 1, "text", "Second", text("two")).await;
    seed_widget(&store, INACTIVE_AREA, 0, "text", "Parked", text("parked")).await;
    seed_widget(&store, "footer", 0, "text", "Blank", text("   ")).await;
    seed_widget(
        &store,
        "footer",
        1,
        "recent_posts",
        "None yet",
        serde_json::json!({}),
    )
    .await;

    let board = load_widget_board(&store).await.expect("board loads");
    let titles: Vec<&str> = board.areas()["sidebar"]
        .iter()
        .map(|w| w.title.as_str())
        .collect();
    assert_eq!(titles, ["First", "Second", "Third"]);
    assert_eq!(
        board.areas().keys().collect::<Vec<_>>(),
        ["sidebar"],
        "the parking area and an area with nothing to show are absent"
    );
}

/// What the board rebuilds on: always a `Widget`, and otherwise only the types the placed
/// kinds read.
#[tokio::test]
async fn board_depends_only_on_what_its_widgets_read() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    let empty = load_widget_board(&store).await.expect("board loads");
    assert!(empty.depends_on(WIDGET_TYPE));
    assert!(!empty.depends_on(POST_TYPE), "no widget reads posts yet");

    seed_widget(
        &store,
        "sidebar",
        0,
        "recent_posts",
        "",
        serde_json::json!({}),
    )
    .await;
    let board = load_widget_board(&store).await.expect("board loads");
    assert!(board.depends_on(POST_TYPE));
    assert!(!board.depends_on("Media"), "nothing placed reads media");
    assert!(!board.depends_on(MENU_TYPE), "nothing placed reads menus");
}

/// The built-in theme frames the `sidebar` area as a rail beside the reading column and the
/// `footer` area above the colophon, escaping titles and emitting bodies as-is; the
/// full-width page template drops the rail.
#[tokio::test]
async fn builtin_theme_frames_the_sidebar_and_footer_areas() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, theme) = boot(tmp.path());
    seed_widget(
        &store,
        "sidebar",
        0,
        "text",
        "Odds & <Ends>",
        serde_json::json!({"content": "Side"}),
    )
    .await;
    seed_widget(&store, "footer", 0, "meta", "Meta", serde_json::json!({})).await;
    let board = load_widget_board(&store).await.expect("board loads");
    let ctx = |template_wide: bool| {
        let mut ctx = crate::themes::sample_context(false, serde_json::json!([]));
        ctx["widgets"] = serde_json::to_value(board.areas()).expect("areas serialize");
        (
            if template_wide {
                crate::templates::PAGE_WIDE_TEMPLATE
            } else {
                crate::templates::SINGLE_TEMPLATE
            },
            ctx,
        )
    };

    let (template, single_ctx) = ctx(false);
    let single = theme.render(template, &single_ctx).expect("single renders");
    let rail = single
        .split(r#"<aside class="rail" aria-label="Sidebar" data-fp-area="sidebar">"#)
        .nth(1)
        .expect("the sidebar rail renders");
    assert!(
        rail.contains("Odds &amp; &lt;Ends&gt;"),
        "the title is escaped: {rail}"
    );
    assert!(
        rail.contains(r#"<div class="fp-widget-text" data-fp-widget="text"><p>Side</p></div>"#)
    );
    assert!(single.contains(r#"<div class="gauge gauge--rail">"#));
    assert!(
        single.contains(r#"data-fp-area="footer""#) && single.contains(r#"data-fp-widget="meta""#)
    );

    let (template, wide_ctx) = ctx(true);
    let wide = theme
        .render(template, &wide_ctx)
        .expect("page-wide renders");
    assert!(
        !wide.contains(r#"data-fp-area="sidebar""#),
        "page-wide has no rail"
    );
    assert!(!wide.contains(r#"<div class="gauge gauge--rail">"#));
    assert!(
        wide.contains(r#"data-fp-area="footer""#),
        "the footer area still renders"
    );
}

/// The built-in theme and the example theme give an untitled post's listing link "(no title)"
/// as its text; a titled one keeps its title.
#[test]
fn listing_links_of_untitled_posts_read_no_title() {
    let posts = serde_json::json!([
        {"title": "  ", "url": "/185", "excerpt": "", "body": "", "terms": []},
        {"title": "Named", "url": "/named", "excerpt": "", "body": "", "terms": []},
    ]);
    let ctx = crate::themes::sample_context(true, posts);
    let example =
        crate::themes::ThemeRegistry::load_dir(&super::external_theme::example_themes_dir())
            .build("minimal")
            .expect("the example theme builds");
    let builtin = crate::content::default_theme().expect("the built-in theme builds");
    for (name, theme) in [("built-in", builtin), ("example", example)] {
        let html = theme
            .render(crate::templates::HOME_TEMPLATE, &ctx)
            .expect("home renders");
        assert!(
            html.contains(r#"href="&#x2f;185">(no title)</a>"#),
            "{name}: {html}"
        );
        assert!(html.contains(r#"href="&#x2f;named">Named</a>"#), "{name}");
    }
}
