//! Bounding nesting and markup scans: hostile input finishes quickly, and no
//! content — text, links, comments, CDATA, attribute values — is lost to the
//! bound.

use std::time::{Duration, Instant};

use super::*;

/// Every word of text in the blocks, depth first, one space apart (flattening may
/// turn paragraphs into lines of one; their words are what must survive).
fn all_text(blocks: &[Block]) -> String {
    words(blocks)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(blocks: &[Block]) -> String {
    let mut out = Vec::new();
    for b in blocks {
        match &b.kind {
            BlockKind::Paragraph { runs }
            | BlockKind::Heading { runs, .. }
            | BlockKind::Quote { runs } => out.push(text(runs)),
            BlockKind::Code { source, .. } => out.push(source.clone()),
            _ => {}
        }
        out.push(words(&b.children));
    }
    out.retain(|t| !t.is_empty());
    out.join(" ")
}

/// The runs of the paragraphs, flattened.
fn runs(blocks: &[Block]) -> Vec<InlineRun> {
    blocks
        .iter()
        .flat_map(|b| match &b.kind {
            BlockKind::Paragraph { runs } => runs.clone(),
            _ => runs(&b.children),
        })
        .collect()
}

fn deep(n: usize) -> String {
    "<div>".repeat(n)
}

#[test]
fn hostile_nesting_keeps_its_text_and_is_reported() {
    let fx = Fixture::new();
    let html = format!("{}text{}", deep(50_000), "</div>".repeat(50_000));
    let out = fx.convert_str(&html, 1);
    assert!(codes(&out).contains(&"nesting_too_deep"));
    assert_eq!(all_text(&out.tree.blocks), "text");

    let ems = "<em>".repeat(50_000);
    let out = fx.convert_str(&format!("<p>{ems}x</p>"), 1);
    assert!(codes(&out).contains(&"nesting_too_deep"));
    assert_eq!(all_text(&out.tree.blocks), "x");

    let openers: String = (0..50_000).map(|i| format!("[a{i} x=1]")).collect();
    let closers: String = (0..50_000).rev().map(|i| format!("[/a{i}]")).collect();
    let out = fx.convert_str(&format!("{openers}core{closers}"), 1);
    assert!(codes(&out).contains(&"nesting_too_deep"));
    assert!(all_text(&out.tree.blocks).contains("core"));

    let groups = "<!-- wp:group --><div>".repeat(20_000);
    let out = fx.convert_str(&format!("{groups}<p>inside</p>"), 1);
    assert_eq!(all_text(&out.tree.blocks), "inside");
}

#[test]
fn just_past_the_limit_text_is_kept() {
    let fx = Fixture::new();
    for n in [
        MAX_NESTING - 2,
        MAX_NESTING,
        MAX_NESTING + 2,
        MAX_NESTING * 3,
    ] {
        let out = fx.convert_str(&format!("{}<p>deep</p>", deep(n)), 1);
        assert_eq!(all_text(&out.tree.blocks), "deep", "{n} divs");
        let ems = "<em>".repeat(n * 4);
        let out = fx.convert_str(&format!("<p>{ems}x</p>"), 1);
        assert_eq!(all_text(&out.tree.blocks), "x", "{n} ems");
        let lists = "<ul><li>".repeat(n);
        let out = fx.convert_str(&format!("{lists}item"), 1);
        assert_eq!(all_text(&out.tree.blocks), "item", "{n} lists");
    }
    // Content that only looks deep (unclosed paragraphs and items) is not
    // flattened.
    let out = fx.convert_str(&"<p>para ".repeat(1_000), 1);
    assert!(!codes(&out).contains(&"nesting_too_deep"));
    assert_eq!(out.tree.blocks.len(), 1_000);
}

#[test]
fn raw_text_elements_are_not_mistaken_for_markup() {
    let fx = Fixture::new();
    let script = format!(
        "<script>{}</script><p><a href=\"https://x.org/\">link</a> <strong>bold</strong></p>",
        "if(a<b&&c>d){} ".repeat(200)
    );
    let out = fx.convert_str(&script, 1);
    assert_eq!(all_text(&out.tree.blocks), "link bold");
    let r = runs(&out.tree.blocks);
    assert_eq!(r[0].href.as_deref(), Some("https://x.org/"));
    assert_eq!(r.last().unwrap().marks, ["bold"]);
    assert!(!codes(&out).contains(&"nesting_too_deep"));

    let textarea = format!("<textarea>{}</textarea><p>link</p>", "<div>".repeat(200));
    let out = fx.convert_str(&textarea, 1);
    assert_eq!(all_text(&out.tree.blocks), "link");
    assert!(!codes(&out).contains(&"nesting_too_deep"));

    // Raw text nested past the limit stays raw.
    let html = format!(
        "{}<style>{}</style><p>after</p>",
        deep(300),
        "<div>".repeat(200)
    );
    let out = fx.convert_str(&html, 1);
    assert_eq!(all_text(&out.tree.blocks), "after");
}

#[test]
fn comments_cdata_and_attributes_survive_the_bound() {
    let fx = Fixture::new();
    // A comment holding tags, past the limit: neither its tags nor its end are
    // touched, and WordPress's own comments still work there.
    let html = format!(
        "{}<!-- </div></div><p>not content</p> --><p>after</p><!--more-->",
        deep(300)
    );
    let out = fx.convert_str(&html, 1);
    assert_eq!(all_text(&out.tree.blocks), "after");
    assert!(codes(&out).contains(&"more_tag"));

    // CDATA reads as the HTML parser reads it, nested or not: a bogus comment up
    // to the first `>` in HTML (in SVG, text: see `depth`'s tests).
    let cdata = "<![CDATA[ a < b ]]><p>kept</p><![CDATA[ </div><p>shown</p> ]]>";
    let shallow = fx.convert_str(cdata, 1);
    assert_eq!(all_text(&shallow.tree.blocks), "kept shown ]]>");
    let out = fx.convert_str(&format!("{}{cdata}", deep(300)), 1);
    assert_eq!(all_text(&out.tree.blocks), all_text(&shallow.tree.blocks));

    // Attribute values holding `<`, `>` and quotes, on links at the limit (kept
    // whole) and past it (their text kept; the parsed attributes are checked in
    // `depth`'s tests).
    let link = r#"<a title="a > b <div> 'q'" data-x='say "hi"' href="https://x.org/?a=1&amp;b=2">link</a>"#;
    let html = format!(
        "{}<p>{link} and {link}</p>{}<p>{link} too</p>",
        deep(MAX_NESTING - 2),
        deep(300)
    );
    let out = fx.convert_str(&html, 1);
    assert_eq!(all_text(&out.tree.blocks), "link and link link too");
    let hrefs: Vec<_> = runs(&out.tree.blocks)
        .into_iter()
        .filter_map(|r| r.href)
        .collect();
    assert_eq!(hrefs, ["https://x.org/?a=1&b=2"; 2]);
}

#[test]
fn shortcodes_around_code_are_linear_and_still_expand() {
    let fx = Fixture::new();
    for body in [
        "<code>x</code> ".repeat(20_000),
        "<code>x ".repeat(20_000),
        "<PRE>x</PRE> ".repeat(20_000),
    ] {
        // Seconds when linear, minutes when quadratic; the bound allows for the
        // other timed tests running alongside, as the crate's other bounds do.
        let started = Instant::now();
        fx.convert_str(&body, 1);
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    // An unclosed `<code>` hides no later shortcode.
    let out = fx.convert_str("<p>use <code>foo</p>[gallery ids=\"20,21\"]", 1);
    assert_eq!(kinds(&out.tree.blocks), ["p", "gallery"]);
    // `</prefix>` does not end a `<pre>`.
    let out = fx.convert_str("<pre>[gallery ids=\"20\"]</prefix></pre>", 1);
    assert_eq!(kinds(&out.tree.blocks), ["code"]);
    // An apostrophe in an unquoted attribute value opens no quote.
    let out = fx.convert_str("<p title=Joe's>hi</p>[gallery ids=\"20\"]", 1);
    assert_eq!(kinds(&out.tree.blocks), ["p", "gallery"]);
    // A shortcode in an attribute value is left as written.
    let out = fx.convert_str(r#"<p><a title="x > [gallery]" href="/a">hi</a></p>"#, 1);
    assert_eq!(kinds(&out.tree.blocks), ["p"]);
}

#[test]
fn markup_ends_where_the_html_tokenizer_ends_it() {
    let fx = Fixture::new();
    // A shortcode right after a comment, CDATA outside SVG (a bogus comment to the
    // first `>`) or an end tag whose quoted attribute holds `>` is expanded.
    for html in [
        "<!-->[gallery ids=\"20\"]",
        "<!--->[gallery ids=\"20\"]",
        "<!-- x --!>[gallery ids=\"20\"]",
        "<![CDATA[ x >[gallery ids=\"20\"] ]]>",
        "<p>a</p title=\"x>y\">[gallery ids=\"20\"]",
    ] {
        let out = fx.convert_str(html, 1);
        assert!(kinds(&out.tree.blocks).contains(&"gallery"), "{html}");
    }
    // Inside SVG, CDATA is a section, which keeps its shortcodes as written.
    let out = fx.convert_str("<svg><![CDATA[ x >[gallery ids=\"20\"] ]]></svg>", 1);
    assert!(!kinds(&out.tree.blocks).contains(&"gallery"));
}
