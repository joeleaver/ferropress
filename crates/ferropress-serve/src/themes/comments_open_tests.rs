//! Themes read an entry's `comments_open`: the bundled example theme links its listing
//! rows to the comments only where they are open.

use super::samples::sample_context;
use super::*;

/// The bundled example themes dir (`examples/themes`).
fn example_themes_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes")
}

/// The example theme's listing rows link to the comments only where they are open.
#[test]
fn the_example_theme_links_to_open_comments_only() {
    let registry = ThemeRegistry::load_dir(&example_themes_dir());
    let engine = registry.build("minimal").expect("the example theme builds");
    let row = |slug: &str, open: bool| {
        serde_json::json!({
            "title": slug, "url": format!("/{slug}"), "excerpt": "An excerpt.", "body": "",
            "dateline": "January 1, 2026", "author": "A. Writer", "terms": [],
            "featured_image": null, "featured_image_srcset": null,
            "featured_image_width": null, "featured_image_height": null,
            "comments_open": open,
        })
    };
    // MiniJinja escapes the `/` of a URL as `&#x2f;`.
    let html = engine
        .render(
            "home.html",
            &sample_context(
                true,
                serde_json::json!([row("open-one", true), row("closed-one", false)]),
            ),
        )
        .expect("home renders");
    assert!(
        html.contains("href=\"&#x2f;open-one#fp-comments\">Leave a comment</a>"),
        "the open row links to its comments:\n{html}"
    );
    assert!(
        !html.contains("closed-one#fp-comments"),
        "the closed row has no comment link:\n{html}"
    );
}
