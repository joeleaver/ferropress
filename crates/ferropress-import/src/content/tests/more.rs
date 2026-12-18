//! WordPress's read-more break, kept: `<!--more-->` in classic and block-editor HTML,
//! mid-paragraph too (the paragraph ends there), the `core/more` block, its own link
//! text; one in another block, a second one, or one in a comment removed and reported.

use super::*;
use crate::content::more::MORE_DROPPED;

fn paragraphs(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => text(runs),
            BlockKind::More { text: Some(t) } => format!("<more {t}>"),
            BlockKind::More { text: None } => "<more>".to_owned(),
            _ => kinds(std::slice::from_ref(b))[0].to_owned(),
        })
        .collect()
}

/// The text of every block with runs, at any depth.
fn texts(blocks: &[Block]) -> Vec<String> {
    let mut out = Vec::new();
    for b in blocks {
        match &b.kind {
            BlockKind::Paragraph { runs, .. }
            | BlockKind::Heading { runs, .. }
            | BlockKind::Quote { runs } => out.push(text(runs)),
            _ => {}
        }
        out.extend(texts(&b.children));
    }
    out
}

#[test]
fn a_classic_break_between_paragraphs_is_kept() {
    let fx = Fixture::new();
    let out = fx.convert_str("Teaser.\n\n<!--more-->\n\nThe rest.", 1);
    assert_eq!(
        paragraphs(&out.tree.blocks),
        ["Teaser.", "<more>", "The rest."]
    );
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn a_break_mid_paragraph_ends_the_paragraph_there() {
    let fx = Fixture::new();
    let out = fx.convert_str(
        "It began <em>one night<!--more Read the whole story--> in May</em>, late.",
        1,
    );
    assert_eq!(
        paragraphs(&out.tree.blocks),
        [
            "It began one night",
            "<more Read the whole story>",
            "in May, late."
        ]
    );
    // The text after the break keeps its marks.
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[2].kind else {
        panic!()
    };
    assert_eq!(runs[0].marks, ["italic"]);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);

    let block_editor = "<!-- wp:paragraph -->\n<p>Lead<!--more--> and rest.</p>\n\
                        <!-- /wp:paragraph -->";
    let out = fx.convert_str(block_editor, 1);
    assert_eq!(
        paragraphs(&out.tree.blocks),
        ["Lead", "<more>", "and rest."]
    );
}

#[test]
fn the_more_block_is_kept_with_its_text() {
    let fx = Fixture::new();
    let body = "<!-- wp:paragraph -->\n<p>Lead.</p>\n<!-- /wp:paragraph -->\n\n\
                <!-- wp:more {\"customText\":\"Keep  <em>reading</em>\"} -->\n<!--more Keep reading-->\n\
                <!-- /wp:more -->\n\n<!-- wp:paragraph -->\n<p>Rest.</p>\n<!-- /wp:paragraph -->";
    let out = fx.convert_str(body, 1);
    assert_eq!(
        paragraphs(&out.tree.blocks),
        ["Lead.", "<more Keep reading>", "Rest."]
    );
    assert!(out.issues.is_empty(), "{:#?}", out.issues);

    let no_teaser = "<!-- wp:more {\"noTeaser\":true} -->\n<!--more-->\n<!--noteaser-->\n\
                     <!-- /wp:more -->";
    let out = fx.convert_str(no_teaser, 1);
    assert_eq!(out.tree.more_at(), Some(0));
    assert_eq!(codes(&out), ["more_noteaser_dropped"]);
}

#[test]
fn link_text_a_break_cannot_keep_leaves_the_themes_words() {
    let fx = Fixture::new();
    let long = "word ".repeat(40);
    let out = fx.convert_str(&format!("A.<!--more {long}-->B."), 1);
    assert_eq!(paragraphs(&out.tree.blocks), ["A.", "<more>", "B."]);
    assert_eq!(codes(&out), ["more_text_dropped"]);
    // Tags in it are not words: WordPress strips them too.
    let out = fx.convert_str("A.<!--more <b>On</b>-->B.", 1);
    assert_eq!(paragraphs(&out.tree.blocks), ["A.", "<more On>", "B."]);
}

#[test]
fn a_second_break_or_one_inside_another_block_is_removed() {
    let fx = Fixture::new();
    let out = fx.convert_str("One.<!--more-->Two.<!--more-->Three.", 1);
    assert_eq!(
        paragraphs(&out.tree.blocks),
        ["One.", "<more>", "Two.", "Three."]
    );
    assert_eq!(codes(&out), [MORE_DROPPED]);

    // Each with the text the break was in, which stays whole: nothing split there.
    for (nested, whole) in [
        (
            "<ul><li>Item<!--more--> more</li></ul><p>After.</p>",
            "Item more",
        ),
        (
            "<blockquote><p>Said<!--more--> so.</p></blockquote>",
            "Said so.",
        ),
        ("<h2>Title<!--more--> here</h2>", "Title here"),
    ] {
        let out = fx.convert_str(nested, 1);
        assert_eq!(out.tree.more_at(), None, "{nested}: {:#?}", out.tree.blocks);
        assert!(
            codes(&out).contains(&MORE_DROPPED),
            "{nested}: {:?}",
            codes(&out)
        );
        let texts = texts(&out.tree.blocks);
        assert!(texts.iter().any(|t| t == whole), "{nested}: {texts:?}");
    }
    let caption = "[caption id=\"\" width=\"300\"]<img src=\"https://elsewhere.example/a.jpg\"> \
                   Caption<!--more-->[/caption]";
    let out = fx.convert_str(caption, 1);
    assert_eq!(out.tree.more_at(), None, "{:#?}", out.tree.blocks);
    assert!(codes(&out).contains(&MORE_DROPPED), "{:?}", codes(&out));

    let columns = "<!-- wp:columns -->\n<div class=\"wp-block-columns\"><!-- wp:column -->\n\
                   <div class=\"wp-block-column\"><!-- wp:more -->\n<!--more-->\n<!-- /wp:more -->\n\
                   <!-- wp:paragraph -->\n<p>In a column<!--more--> here.</p>\n<!-- /wp:paragraph -->\
                   </div>\n<!-- /wp:column --></div>\n<!-- /wp:columns -->";
    let out = fx.convert_str(columns, 1);
    assert_eq!(out.tree.more_at(), None, "{:#?}", out.tree.blocks);
    let dropped = codes(&out)
        .into_iter()
        .filter(|c| *c == MORE_DROPPED)
        .count();
    assert_eq!(dropped, 2, "{:?}", codes(&out));
}

#[test]
fn a_comments_break_is_removed() {
    let fx = Fixture::new();
    let ctx = Context {
        urls: &fx.urls,
        resolve: &Fake,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item: 10,
        footnotes: None,
        styles: &super::NoStyles,
    };
    let out = convert_classic("Nice.<!--more-->Really.", &ctx);
    assert_eq!(out.tree.more_at(), None);
    assert_eq!(paragraphs(&out.tree.blocks), ["Nice.Really."]);
    assert_eq!(codes(&out), [MORE_DROPPED]);
}
