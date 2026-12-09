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

/// Convert, within the crate's bound for a linear conversion: seconds when
/// linear, minutes when quadratic, with room for the other timed tests running
/// alongside in a debug build.
fn timed(fx: &Fixture, html: &str) -> Converted {
    let started = Instant::now();
    let out = fx.convert_str(html, 1);
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(20),
        "{took:?}: {}…",
        &html[..80.min(html.len())]
    );
    out
}

fn too_deep(out: &Converted) -> bool {
    codes(out).contains(&"nesting_too_deep")
}

#[test]
fn hostile_nesting_keeps_its_text_and_is_reported() {
    let fx = Fixture::new();
    let html = format!("{}text{}", deep(200_000), "</div>".repeat(200_000));
    let out = timed(&fx, &html);
    assert!(too_deep(&out));
    assert_eq!(all_text(&out.tree.blocks), "text");
    // Reported once, with the markup it is about.
    let issue = out.issues.iter().find(|i| i.code == "nesting_too_deep");
    assert!(
        issue
            .and_then(|i| i.detail.as_deref())
            .is_some_and(|d| d.starts_with("<div><div>"))
    );
    assert_eq!(
        codes(&out)
            .iter()
            .filter(|c| **c == "nesting_too_deep")
            .count(),
        1
    );

    let ems = "<em>".repeat(500);
    let out = timed(&fx, &format!("<p>{ems}x</p>"));
    assert!(too_deep(&out));
    assert_eq!(all_text(&out.tree.blocks), "x");

    let openers: String = (0..50_000).map(|i| format!("[a{i} x=1]")).collect();
    let closers: String = (0..50_000).rev().map(|i| format!("[/a{i}]")).collect();
    let out = timed(&fx, &format!("{openers}core{closers}"));
    assert!(too_deep(&out));
    assert!(all_text(&out.tree.blocks).contains("core"));

    let groups = "<!-- wp:group --><div>".repeat(20_000);
    let out = timed(&fx, &format!("{groups}<p>inside</p>"));
    assert_eq!(all_text(&out.tree.blocks), "inside");

    // Templates and forms, which the tree builder handles with stacks of their
    // own.
    for html in [
        "<template>".to_owned() + &"<form>".repeat(100_000) + "x",
        "<template>".to_owned() + &"<form><div>".repeat(50_000) + "x",
        "<template><tr>".repeat(50_000) + "x",
        "<template>".repeat(200_000) + "x",
    ] {
        let out = timed(&fx, &html);
        assert!(too_deep(&out), "{}", &html[..40]);
        assert_eq!(all_text(&out.tree.blocks), "x", "{}", &html[..40]);
    }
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
        assert_eq!(too_deep(&out), n >= MAX_NESTING, "{n} divs");
        let ems = "<em>".repeat(n * 4);
        let out = fx.convert_str(&format!("<p>{ems}x</p>"), 1);
        assert_eq!(all_text(&out.tree.blocks), "x", "{n} ems");
        let lists = "<ul><li>".repeat(n);
        let out = fx.convert_str(&format!("{lists}item"), 1);
        assert_eq!(all_text(&out.tree.blocks), "item", "{n} lists");
    }
    // Well within the limit, the post converts as ever.
    let html = format!("{}<p><b>deep</b></p>", deep(130));
    let out = fx.convert_str(&html, 1);
    assert!(!too_deep(&out));
    assert_eq!(runs(&out.tree.blocks)[0].marks, ["bold"]);
    // Content that only looks deep (unclosed paragraphs and items) is not
    // flattened.
    let out = fx.convert_str(&"<p>para ".repeat(1_000), 1);
    assert!(!too_deep(&out));
    assert_eq!(out.tree.blocks.len(), 1_000);
}

#[test]
fn past_the_limit_text_is_kept_in_order_as_paragraphs() {
    let fx = Fixture::new();
    let html = format!(
        "{}<p>one &amp; <b>two</b></p>three<br>four\nstill four\n\nfive\
         <script>if (a<b) {{}}</script><textarea>&lt;t&gt;</textarea><!-- gone -->six",
        deep(300)
    );
    let out = timed(&fx, &html);
    assert!(too_deep(&out));
    let paragraphs: Vec<_> = out
        .tree
        .blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Paragraph { runs } => text(runs),
            other => panic!("not a paragraph: {other:?}"),
        })
        .collect();
    assert_eq!(
        paragraphs,
        [
            "one & two",
            "three\nfour still four",
            "five",
            "if (a<b) {}",
            "<t>",
            "six"
        ]
    );
    // Formatting is dropped.
    assert!(runs(&out.tree.blocks).iter().all(|r| r.marks.is_empty()));
}

#[test]
fn raw_text_elements_are_not_mistaken_for_markup() {
    let fx = Fixture::new();
    let script = format!(
        "<script>{}</script><p><a href=\"https://x.org/\">link</a> <strong>bold</strong></p>",
        "if(a<b&&c>d){} ".repeat(200)
    );
    let out = timed(&fx, &script);
    assert_eq!(all_text(&out.tree.blocks), "link bold");
    let r = runs(&out.tree.blocks);
    assert_eq!(r[0].href.as_deref(), Some("https://x.org/"));
    assert_eq!(r.last().unwrap().marks, ["bold"]);
    assert!(!too_deep(&out));

    let textarea = format!("<textarea>{}</textarea><p>link</p>", "<div>".repeat(200));
    let out = timed(&fx, &textarea);
    assert_eq!(all_text(&out.tree.blocks), "link");
    assert!(!too_deep(&out));

    // Raw text nested past the limit stays raw, and is kept as text.
    let html = format!(
        "{}<style>{}</style><p>after</p>",
        deep(300),
        "<div>".repeat(200)
    );
    let out = timed(&fx, &html);
    assert_eq!(
        all_text(&out.tree.blocks),
        format!("{} after", "<div>".repeat(200))
    );

    // Script in MathML and SVG integration points is raw text, a `<!--` in it
    // hides nothing, just under the limit and past it.
    for inner in [
        "<math><mi><script>var s='<!--';</script></mi></math>",
        "<svg><foreignObject><script>var s='<!--';</script></foreignObject></svg>",
        "<svg><desc><textarea><!-- x</textarea></desc></svg>",
        // Formatting closed around foreign content.
        "<em><svg></em><script>var s='<!--';</script>",
        "<b><math></b><script>var s='<!--';</script>",
        "<a href=x><svg></a><textarea><!-- x</textarea>",
    ] {
        for n in [MAX_NESTING - 8, MAX_NESTING + 1] {
            let html = format!("{}{inner}<p>real content</p><p>more</p>", deep(n));
            let out = timed(&fx, &html);
            let text = all_text(&out.tree.blocks);
            assert!(text.ends_with("real content more"), "{n}: {inner}: {text}");
            assert_eq!(too_deep(&out), n > MAX_NESTING, "{n}: {inner}");
        }
    }
    // An element that is a scope boundary between foreign content and the end
    // tag that would close it.
    let html = format!(
        "{}<object><svg></div><script>var s='<!--';</script><p>real content</p><p>more</p>",
        deep(MAX_NESTING + 1)
    );
    let out = timed(&fx, &html);
    assert!(all_text(&out.tree.blocks).contains("real content more"));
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

    // CDATA within the limit reads as the HTML parser reads it: a bogus comment
    // up to the first `>` outside SVG. Past the limit it is always a section,
    // so that its text is kept however the parser would have read it.
    let cdata = "<![CDATA[ a < b ]]><p>kept</p><![CDATA[ </div><p>shown</p> ]]>";
    let shallow = fx.convert_str(cdata, 1);
    assert_eq!(all_text(&shallow.tree.blocks), "kept shown ]]>");
    let out = fx.convert_str(&format!("{}{cdata}", deep(300)), 1);
    assert_eq!(all_text(&out.tree.blocks), "a < b kept </div><p>shown</p>");

    // Attribute values holding `<`, `>` and quotes: links within the limit are
    // kept whole; past it, their text is.
    let link = r#"<a title="a > b <div> 'q'" data-x='say "hi"' href="https://x.org/?a=1&amp;b=2">link</a>"#;
    let html = format!("{}<p>{link} and {link}</p>", deep(MAX_NESTING - 8));
    let out = fx.convert_str(&html, 1);
    assert_eq!(all_text(&out.tree.blocks), "link and link");
    let hrefs: Vec<_> = runs(&out.tree.blocks)
        .into_iter()
        .filter_map(|r| r.href)
        .collect();
    assert_eq!(hrefs, ["https://x.org/?a=1&b=2"; 2]);
    let html = format!("{html}{}<p>{link} too</p>", deep(300));
    let out = fx.convert_str(&html, 1);
    assert_eq!(all_text(&out.tree.blocks), "link and link link too");
}

#[test]
fn shortcodes_around_code_are_linear_and_still_expand() {
    let fx = Fixture::new();
    for body in [
        "<code>x</code> ".repeat(20_000),
        "<code>x ".repeat(20_000),
        "<PRE>x</PRE> ".repeat(20_000),
    ] {
        timed(&fx, &body);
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
