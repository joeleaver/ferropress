//! Every server answers keyword search, so `features.search` is true on every store and the
//! theme's masthead box and the Search widget are always offered; `features.search` false
//! (a theme's own preview, or a contract probe) still means no box at all.
//! `features.semantic_search` says only whether the store also ranks by meaning.

use super::*;
use crate::widgets::load_widget_board;
use crate::{Chrome, Features, WidgetBoard};

/// Serve `path` from the built-in theme with `features`, expecting a page.
async fn page(dir: &Path, path: &str, features: Features) -> String {
    let (store, blobs, theme) = boot(dir);
    seed_post(&store, SLUG, Status::Published).await;
    let resolved = serve_path(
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
            features,
        },
        path,
    )
    .await;
    match resolved {
        crate::Resolved::Found(html) => html,
        other => panic!("{path}: expected a page, got {other:?}"),
    }
}

/// The masthead mounts `#fp-search` on every page shape exactly when `features.search` is true.
#[tokio::test]
async fn the_builtin_masthead_offers_search_only_when_the_server_has_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let single = format!("/{SLUG}");
    for path in ["/", single.as_str()] {
        let on = page(
            &tmp.path().join("on"),
            path,
            Features {
                search: true,
                semantic_search: false,
            },
        )
        .await;
        assert!(
            on.contains(r#"<div id="fp-search"></div>"#),
            "{path}: search available, so the masthead mounts it; was:\n{on}"
        );
        let off = page(
            &tmp.path().join("off"),
            path,
            Features {
                search: false,
                semantic_search: false,
            },
        )
        .await;
        assert!(
            !off.contains(r#"id="fp-search""#),
            "{path}: no search backend, so no search box; was:\n{off}"
        );
    }

    // The themed 404 shares the chrome, and follows the same fact.
    let theme = content::default_theme().expect("default theme builds");
    for search in [true, false] {
        let html = crate::render_not_found(
            &theme,
            &Chrome {
                now: 0,
                settings: &SiteSettings::defaults(),
                authors: &AuthorDirectory::default(),
                menus: &crate::MenuSet::default(),
                index: &crate::ContentIndex::default(),
                comment_counts: &crate::CommentCounts::default(),
                taxonomies: &crate::TaxonomySet::default(),
                widgets: &WidgetBoard::default(),
                features: Features {
                    search,
                    semantic_search: false,
                },
            },
            "/missing",
        )
        .await;
        assert_eq!(
            html.contains(r#"id="fp-search""#),
            search,
            "404 with search={search}; was:\n{html}"
        );
    }
}

/// A placed Search widget is a plain GET form to the results page on every store, the
/// embedded one included: it needs neither a vectorizer nor script.
#[tokio::test]
async fn the_search_widget_is_a_form_to_the_results_page_on_every_store() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (embedded, _blobs, _theme) = boot(tmp.path());
    assert!(
        !embedded.semantic_search(),
        "the embedded store has no vectorizer"
    );
    super::widgets::seed_widget(
        &embedded,
        "sidebar",
        0,
        "search",
        "Find",
        serde_json::json!({}),
    )
    .await;

    let board = load_widget_board(&embedded).await.expect("board loads");
    let sidebar = board.areas().get("sidebar").expect("the widget renders");
    assert_eq!(sidebar.len(), 1);
    let html = &sidebar[0].html;
    for needle in [
        r#"action="/""#,
        r#"method="get""#,
        r#"name="s""#,
        r#"type="submit""#,
    ] {
        assert!(
            html.contains(needle),
            "the widget form has {needle}; was {html}"
        );
    }
    assert!(
        !html.contains("data-fp-island"),
        "the widget needs no island; was {html}"
    );
}

/// The Search widget's field shows its `placeholder` setting, HTML-escaped. A widget saved
/// before the setting existed (no key) shows the default "Search"; an empty or blank value
/// shows none.
#[tokio::test]
async fn the_search_widget_field_shows_its_placeholder() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    let configs = [
        serde_json::json!({}),
        serde_json::json!({ "placeholder": r#"Find <it> & "go""# }),
        serde_json::json!({ "placeholder": "" }),
        serde_json::json!({ "placeholder": "  " }),
    ];
    for (order, config) in (0..).zip(configs) {
        super::widgets::seed_widget(&store, "sidebar", order, "search", "", config).await;
    }

    let board = load_widget_board(&store).await.expect("board loads");
    let sidebar = board.areas().get("sidebar").expect("the widgets render");
    let inputs: Vec<&str> = sidebar
        .iter()
        .map(|w| {
            let html = w.html.as_str();
            let start = html.find("<input").expect("a field");
            &html[start..start + html[start..].find('>').expect("closed") + 1]
        })
        .collect();
    let base =
        r#"<input class="fp-widget-search__input" type="search" name="s" aria-label="Search""#;
    assert_eq!(
        inputs,
        [
            format!(r#"{base} placeholder="Search">"#),
            format!(r#"{base} placeholder="Find &lt;it&gt; &amp; &quot;go&quot;">"#),
            format!("{base}>"),
            format!("{base}>"),
        ]
    );
}
