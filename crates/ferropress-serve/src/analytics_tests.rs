//! The analytics snippet: what it holds, and where core puts it.

use base64::Engine;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::*;

fn ga4(id: &str) -> Analytics {
    let mut values = Map::new();
    values.insert("analytics.provider".into(), json!("ga4"));
    values.insert("analytics.id".into(), Value::String(id.to_owned()));
    Analytics::from_values(&values).expect("a valid GA4 setting")
}

const PAGE: &str = "<!doctype html><html><head><title>T</title></head><body>B</body></html>";

#[test]
fn the_ga4_snippet_loads_gtag_with_the_id_and_configures_it() {
    let snippet = head_snippet(&ga4("g-abc123"));
    assert_eq!(
        snippet,
        format!(
            "<script async src=\"https://www.googletagmanager.com/gtag/js?id=G-ABC123\"></script>\n\
             <script data-fp-analytics=\"ga4\" data-measurement-id=\"G-ABC123\">{GA4_INLINE_SCRIPT}</script>\n"
        )
    );
    // The id is never inside the script: its bytes are the same for every site.
    assert!(!GA4_INLINE_SCRIPT.contains("G-"));
}

#[test]
fn the_documented_csp_hash_is_the_inline_scripts() {
    let digest = Sha256::digest(GA4_INLINE_SCRIPT.as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD.encode(digest);
    assert_eq!(GA4_INLINE_SHA256, format!("'sha256-{b64}'"));
    let docs = include_str!("../../../docs/analytics.md");
    assert!(
        docs.contains(GA4_INLINE_SHA256),
        "docs/analytics.md must quote {GA4_INLINE_SHA256}"
    );
}

#[test]
fn the_snippet_goes_just_before_the_head_closes() {
    let html = with_analytics(PAGE.to_owned(), Some(&ga4("G-ABC123")));
    let snippet = head_snippet(&ga4("G-ABC123"));
    assert_eq!(
        html,
        PAGE.replace("</head>", &format!("{snippet}</head>")),
        "after the theme's own head, before </head>"
    );
}

#[test]
fn no_analytics_leaves_the_page_untouched() {
    assert_eq!(with_analytics(PAGE.to_owned(), None), PAGE);
}

#[test]
fn a_head_end_tag_inside_text_or_a_comment_is_not_the_head() {
    let snippet = "<!--X-->";
    for (page, expect_before) in [
        (
            "<head><script>var s = '</head>';</script></head><body>",
            "</head><body>",
        ),
        (
            "<head><!-- </head> --><style>/* </head> */</style></HEAD><body>",
            "</HEAD><body>",
        ),
        (
            "<head><title>About </head></title><noscript></head></noscript></head >x",
            "</head >x",
        ),
        // Case and an attribute on the script don't change what is skipped.
        (
            "<head><SCRIPT type=\"x\">'</head>'</Script></head>",
            "</head>",
        ),
    ] {
        let out = insert_in_head(page.to_owned(), snippet);
        assert!(
            out.ends_with(&format!("{snippet}{expect_before}")),
            "{page:?} became {out:?}"
        );
        assert_eq!(out.matches(snippet).count(), 1);
    }
}

#[test]
fn a_page_without_a_head_end_tag_gets_it_before_the_body() {
    let out = insert_in_head("<html><head><title>T</title><body>x".to_owned(), "<!--X-->");
    assert_eq!(out, "<html><head><title>T</title><!--X--><body>x");
    // `<header>` and `<bodyx>` are not the tags.
    let out = insert_in_head("<header></header><bodyx><body>".to_owned(), "<!--X-->");
    assert_eq!(out, "<header></header><bodyx><!--X--><body>");
}

#[test]
fn a_page_with_no_head_or_body_tag_is_left_alone() {
    for page in [
        "just text",
        "<p>a fragment</p>",
        "<head><script>never closed </head>",
        "<head><!-- never closed </head>",
    ] {
        assert_eq!(insert_in_head(page.to_owned(), "<!--X-->"), page);
    }
}
