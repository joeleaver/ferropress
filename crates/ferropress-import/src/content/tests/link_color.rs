//! What a link's words are drawn in (`content::text_color`): a colour set on the link or in
//! it, else its block's *Link* colour, never one merely around it.

use super::text_color::{THEME, colored, convert, lost_note, pair};
use super::*;
use crate::content::version::{LINK_COLOR_FORCED, Summary, earlier_codes};

/// Whether a re-run converts again an entry with this body that converter 18 made.
fn converted_again(out: &Converted) -> bool {
    earlier_codes(18, &Summary::of(out), None).contains(LINK_COLOR_FORCED)
}

/// Block attributes that set only the *Link* colour `value`.
fn links_in(value: &str) -> String {
    format!(r#""style":{{"elements":{{"link":{{"color":{{"text":"{value}"}}}}}}}}"#)
}

fn block(name: &str, attrs: &str, html: &str) -> String {
    format!("<!-- wp:{name} {{{attrs}}} -->{html}<!-- /wp:{name} -->")
}

#[test]
fn a_link_keeps_no_colour_from_outside_it() {
    for (open, close) in [
        ("<p><span style=\"color:#555\">", "</span></p>"),
        ("<p><font color=\"#555555\">", "</font></p>"),
        (
            "<p><mark style=\"background-color:rgba(0, 0, 0, 0);color:#555\" \
             class=\"has-inline-color\">",
            "</mark></p>",
        ),
        ("<p style=\"color:#555\">", "</p>"),
        ("<h2 style=\"color:#555\">", "</h2>"),
        ("<blockquote><p style=\"color:#555\">", "</p></blockquote>"),
    ] {
        let out = convert(&format!(
            "{open}see <a href=\"/x\"><em>this</em></a> now{close}"
        ));
        assert_eq!(
            colored(&out.tree.blocks),
            [
                pair("see", Some("#555555")),
                pair("this", None),
                pair("now", Some("#555555")),
            ],
            "{open}"
        );
        assert_eq!(lost_note(&out), None, "{open}: {:?}", out.issues);
    }
    // Theme colour classes, on words and on a block.
    let out = convert(
        "<p><span class=\"has-inline-color has-accent-color\">a <a href=\"/x\">b</a></span></p>\
         <h2 class=\"has-accent-color has-text-color\">c <a href=\"/x\">d</a></h2>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("a", Some("accent")),
            pair("b", None),
            pair("c", Some("accent")),
            pair("d", None),
        ]
    );
}

#[test]
fn a_link_keeps_a_colour_set_on_it_or_inside_it() {
    let out = convert(
        "<p style=\"color:#555\"><a href=\"/a\" style=\"color:#f00\">on</a> \
         <a href=\"/b\">x <span style=\"color:#0f0\">inside</span> y</a> \
         <a href=\"/c\" class=\"has-accent-color\">class</a> \
         <a href=\"/d\" style=\"color:inherit\">asked</a> \
         <a href=\"/e\"><span style=\"color:inherit\">the link's</span></a></p>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("on", Some("#ff0000")),
            pair("x", None),
            pair("inside", Some("#00ff00")),
            pair("y", None),
            pair("class", Some("accent")),
            // The link itself asks for the colour around it.
            pair("asked", Some("#555555")),
            pair("the link's", None),
        ]
    );
}

#[test]
fn words_that_become_no_link_keep_the_colour_around_them() {
    let out = convert(
        "<p style=\"color:#555\"><a name=\"here\">anchor</a> and \
         <a href=\"javascript:x()\">unsafe</a></p>",
    );
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("anchor and unsafe", Some("#555555"))]
    );
}

#[test]
fn a_colour_only_a_link_was_under_is_no_loss() {
    // Neither could be kept, but the link was drawn in neither.
    let out = convert("<p><span style=\"color:var(--brand)\"><a href=\"/x\">go</a></span></p>");
    assert_eq!(lost_note(&out), None, "{:?}", out.issues);
    // The background around it is still reported, and still drops the link's own colour.
    let out = convert(
        "<p><span style=\"background-color:#000\"><a href=\"/x\" style=\"color:#fff\">go</a>\
         </span></p>",
    );
    assert_eq!(colored(&out.tree.blocks), [pair("go", None)]);
    let note = lost_note(&out).expect("reported");
    assert!(
        note.contains("text colour in 1 place (#fff)")
            && note.contains("background colour in 1 place (#000)"),
        "{note}"
    );
}

#[test]
fn a_body_whose_link_took_the_texts_colour_is_converted_again_after_an_upgrade() {
    let now = Summary::of(&convert(
        "<p style=\"color:#555\">see <a href=\"/x\">this</a></p>",
    ));
    assert!(now.codes.is_empty(), "{:?}", now.codes);
    for version in 15..19 {
        assert!(
            earlier_codes(version, &now, None).contains(LINK_COLOR_FORCED),
            "{version}"
        );
    }
    // Converters before 15 put no colour on anything, and this one does it right.
    assert!(!earlier_codes(14, &now, None).contains(LINK_COLOR_FORCED));
    assert!(!earlier_codes(CONVERTER_VERSION, &now, None).contains(LINK_COLOR_FORCED));
    for same in [
        "<p style=\"color:#555\">no link</p>",
        "<p>see <a href=\"/x\" style=\"color:#f00\">this</a></p>",
        "<p>see <a href=\"/x\">this</a></p>",
    ] {
        let now = Summary::of(&convert(same));
        assert!(
            !earlier_codes(18, &now, None).contains(LINK_COLOR_FORCED),
            "{same}"
        );
    }
}

/// A paragraph with these colour attributes, saved with `class`, holding `html`.
fn block_p(attrs: &str, class: &str, html: &str) -> String {
    format!(
        "<!-- wp:paragraph {{{attrs}}} --><p class=\"{class}\">{html}</p><!-- /wp:paragraph -->"
    )
}

const ACCENT_LINKS: &str = r#""elements":{"link":{"color":{"text":"var:preset|color|accent"}}}"#;

#[test]
fn a_blocks_own_link_colour_is_on_its_links() {
    // As the editor writes it when a text colour is picked while the two are the same.
    let out = convert(&block_p(
        &format!(r#""textColor":"accent","style":{{{ACCENT_LINKS}}}"#),
        "has-accent-color has-text-color has-link-color",
        "see <a href=\"/x\">this</a> and <a href=\"/y\" style=\"color:#0f0\">that</a>",
    ));
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("see", Some("accent")),
            pair("this", Some("accent")),
            pair("and", Some("accent")),
            pair("that", Some("#00ff00")),
        ]
    );
    assert_eq!(lost_note(&out), None, "{:?}", out.issues);
    // Converters 15 to 18 did the same with it, so there is nothing to convert again.
    assert!(!earlier_codes(18, &Summary::of(&out), None).contains(LINK_COLOR_FORCED));

    // A colour of the links' own, and nothing on the words around them.
    let out = convert(&block_p(
        r##""style":{"elements":{"link":{"color":{"text":"#f00"}}}}"##,
        "has-link-color",
        "see <a href=\"/x\">this</a>",
    ));
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("see", None), pair("this", Some("#ff0000"))]
    );
    // They dropped that one.
    assert!(earlier_codes(18, &Summary::of(&out), None).contains(LINK_COLOR_FORCED));
}

#[test]
fn a_link_colour_reaches_the_links_of_a_block_inside_another() {
    let inner = block_p(
        r##""style":{"elements":{"link":{"color":{"text":"#f00"}}}}"##,
        "has-link-color",
        "<a href=\"/x\">inner</a>",
    );
    let out = convert(&format!(
        "<!-- wp:quote {{\"style\":{{{ACCENT_LINKS}}}}} --><blockquote class=\"wp-block-quote\">{inner}\
         <!-- wp:paragraph --><p><a href=\"/y\">outer</a></p><!-- /wp:paragraph --></blockquote>\
         <!-- /wp:quote --><!-- wp:paragraph --><p><a href=\"/z\">after</a></p><!-- /wp:paragraph -->"
    ));
    assert_eq!(
        colored(&out.tree.blocks),
        [
            pair("inner", Some("#ff0000")),
            pair("outer", Some("accent")),
            pair("after", None),
        ]
    );
}

#[test]
fn a_link_colour_that_cant_be_kept_is_reported() {
    // An unknown one, one that would break out of its attribute, and one on a background.
    for (value, class) in [
        ("var:preset|color|brand", "has-link-color"),
        (r#"red\" onclick=\"x"#, "has-link-color"),
        ("#fff", "has-black-background-color has-background"),
    ] {
        let out = convert(&block_p(
            &format!(r#""style":{{"elements":{{"link":{{"color":{{"text":"{value}"}}}}}}}}"#),
            class,
            "see <a href=\"/x\">this</a>",
        ));
        assert_eq!(
            colored(&out.tree.blocks).last(),
            Some(&pair("this", None)),
            "{value}"
        );
        let note = lost_note(&out).expect("reported");
        assert!(note.contains("text colour in 1 place"), "{value}: {note}");
        let details = format!("{:?}", out.issues);
        assert!(!details.contains("data-fp"), "{details}");
    }
    // With no link in it, nothing was drawn in it.
    let out = convert(&block_p(
        r#""style":{"elements":{"link":{"color":{"text":"var:preset|color|brand"}}}}"#,
        "has-link-color",
        "no link",
    ));
    assert_eq!(lost_note(&out), None);
}

#[test]
fn a_containers_link_colour_is_reported_when_it_holds_a_link() {
    let group = |style: &str, html: &str| {
        convert(&format!(
            "<!-- wp:group {{{style}}} --><div class=\"wp-block-group\"><!-- wp:paragraph -->\
             <p>{html}</p><!-- /wp:paragraph --></div><!-- /wp:group -->"
        ))
    };
    let links = format!(r#""style":{{{ACCENT_LINKS}}}"#);
    let out = group(&links, "see <a href=\"/x\">this</a>");
    assert_eq!(
        colored(&out.tree.blocks),
        [pair("see", None), pair("this", None)]
    );
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place"), "{note}");
    assert_eq!(lost_note(&group(&links, "no link")), None);
    // The same as its text colour: one loss, not two.
    let both = format!(r#""textColor":"accent",{links}"#);
    let out = group(&both, "see <a href=\"/x\">this</a>");
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place (accent)"), "{note}");
}

#[test]
fn a_link_colour_that_is_the_colour_around_the_link_is_that_one() {
    for value in ["currentColor", "inherit", "unset"] {
        let attrs = format!(r#""textColor":"accent",{}"#, links_in(value));
        let out = convert(&block_p(
            &attrs,
            "has-accent-color has-text-color has-link-color",
            "see <a href=\"/x\">this</a> <b style=\"color:#f00\"><a href=\"/y\">that</a></b>",
        ));
        assert_eq!(
            colored(&out.tree.blocks),
            [
                pair("see", Some("accent")),
                pair("this", Some("accent")),
                // The nearest one, not the block's.
                pair("that", Some("#ff0000")),
            ],
            "{value}"
        );
        assert_eq!(lost_note(&out), None, "{value}");
        // Converters 15 to 18 had it right.
        assert!(!converted_again(&out), "{value}");

        // One that can't be kept is lost on the link as on the words.
        let out = convert(&block_p(
            &links_in(value),
            "has-brand-color",
            "<a href=\"/x\">this</a>",
        ));
        let note = lost_note(&out).expect("reported");
        assert!(note.contains("text colour in 1 place (brand)"), "{note}");
    }
}

#[test]
fn an_inner_blocks_link_colour_overrides_the_outer_ones_whatever_it_is() {
    let nested = |value: &str, class: &str| {
        let inner = block_p(&links_in(value), class, "a <a href=\"/x\">b</a>");
        convert(&block(
            "quote",
            &links_in("#f00"),
            &format!("<blockquote class=\"wp-block-quote\">{inner}</blockquote>"),
        ))
    };
    for value in ["inherit", "currentColor", "unset"] {
        let out = nested(value, "has-accent-color");
        assert_eq!(
            colored(&out.tree.blocks),
            [pair("a", Some("accent")), pair("b", Some("accent"))],
            "{value}"
        );
        // With no colour around it, it is the text's, which is the theme's.
        let out = nested(value, "x");
        assert!(
            colored(&out.tree.blocks).iter().all(|(_, c)| c.is_none()),
            "{value}"
        );
        assert_eq!(lost_note(&out), None, "{value}");
    }
    // The browser's own colour, which nothing here can say.
    for value in ["initial", "revert"] {
        let out = nested(value, "has-accent-color");
        assert_eq!(
            colored(&out.tree.blocks),
            [pair("a", Some("accent")), pair("b", None)],
            "{value}"
        );
        let note = lost_note(&out).expect("reported");
        assert!(
            note.contains(&format!("text colour in 1 place ({value})")),
            "{note}"
        );
    }
}

#[test]
fn a_links_own_value_is_read_as_css_reads_it() {
    let link = |style: &str| {
        convert(&format!(
            "<p style=\"color:#555\">a <a href=\"/x\" style=\"{style}\">b</a></p>"
        ))
    };
    for around in [
        "color:inherit",
        "color:unset",
        "color:currentColor",
        "color:red;color:unset",
        "color:red;color:inherit !important",
    ] {
        let out = link(around);
        assert_eq!(
            colored(&out.tree.blocks),
            [pair("a", Some("#555555")), pair("b", Some("#555555"))],
            "{around}"
        );
        assert_eq!(lost_note(&out), None, "{around}");
    }
    let last = link("color:unset;color:red;color:");
    assert_eq!(colored(&last.tree.blocks)[1], pair("b", Some("#ff0000")));
    // 18 took the colour off a link with `unset`, and kept one that `inherit` took off.
    assert!(converted_again(&link("color:unset")));
    assert!(converted_again(&link("color:red;color:inherit")));
    assert!(!converted_again(&link("color:inherit")));
    assert!(!converted_again(&link("color:red")));
    // The browser's colour, on a link and on plain words, which show the theme's as before.
    let out = link("color:initial");
    assert_eq!(colored(&out.tree.blocks)[1], pair("b", None));
    assert!(lost_note(&out).expect("reported").contains("(initial)"));
    assert!(!converted_again(&out));
    let out = convert("<p style=\"color:#555\">a <b style=\"color:initial\">b</b></p>");
    assert_eq!(colored(&out.tree.blocks)[1], pair("b", None));
    assert_eq!(lost_note(&out), None);
    // Without the page's rules, only a link has a colour that is not the one around it.
    let out = convert("<p style=\"color:#555\">a <b style=\"color:revert\">b</b></p>");
    assert_eq!(colored(&out.tree.blocks)[1], pair("b", Some("#555555")));
    // A colour class is `!important` in WordPress.
    let out =
        convert("<p><a class=\"has-accent-color\" style=\"color:unset\" href=\"/x\">b</a></p>");
    assert_eq!(colored(&out.tree.blocks), [pair("b", Some("accent"))]);
}

#[test]
fn words_that_lose_their_link_keep_the_colour_they_were_drawn_in() {
    for (html, link, plain) in [
        ("<a href=\"\">go</a>", "#f00", Some("#ff0000")),
        ("<a href=\"javascript:x()\">go</a>", "#f00", Some("#ff0000")),
        ("<a href=\"javascript:x()\">go</a>", "initial", None),
        (
            "<a href=\"javascript:x()\" style=\"color:#0f0\">go</a>",
            "#f00",
            Some("#00ff00"),
        ),
    ] {
        let out = convert(&block_p(&links_in(link), "x", html));
        assert_eq!(colored(&out.tree.blocks), [pair("go", plain)], "{html}");
        // Kept, or the browser's own on what are plain words now: nothing is lost.
        assert_eq!(lost_note(&out), None, "{html}");
    }
    // A link around a whole block, in a plugin's block.
    let card = |attrs: &str| {
        convert(&block(
            "x/card",
            attrs,
            "<div style=\"color:#555\"><a href=\"/x\"><h3>Title</h3></a></div>",
        ))
    };
    let out = card(&links_in("#f00"));
    assert_eq!(colored(&out.tree.blocks), [pair("Title", Some("#ff0000"))]);
    assert_eq!(lost_note(&out), None);
    let out = card(&links_in("var:preset|color|brand"));
    assert_eq!(colored(&out.tree.blocks), [pair("Title", None)]);
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place (brand)"), "{note}");
    // Drawn in the theme's link colour, which is gone with the link.
    let out = card("");
    assert_eq!(colored(&out.tree.blocks), [pair("Title", Some("#555555"))]);
    assert_eq!(lost_note(&out), None);
}

#[test]
fn words_kept_as_something_without_colours_report_their_link_colour() {
    let out = convert(&block(
        "code",
        &links_in("#f00"),
        "<pre class=\"wp-block-code\"><code>a <a href=\"/x\">b</a></code></pre>",
    ));
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place (#f00)"), "{note}");
    assert!(!converted_again(&out), "no words of it are in runs");
}

#[test]
fn a_button_takes_no_link_colour() {
    for class in ["wp-element-button", "wp-block-button__link"] {
        let button = format!("a <a class=\"{class}\" href=\"/x\">b</a>");
        let out = convert(&block_p(&links_in("#f00"), "x", &button));
        assert_eq!(
            colored(&out.tree.blocks),
            [pair("a", None), pair("b", None)],
            "{class}"
        );
        assert_eq!(lost_note(&out), None, "{class}");
        assert_eq!(
            lost_note(&group(&links_in("#f00"), &button)),
            None,
            "{class}"
        );
    }
}

/// A group with these attributes, holding a paragraph of `html`.
fn group(attrs: &str, html: &str) -> Converted {
    let inner = format!("<!-- wp:paragraph --><p>{html}</p><!-- /wp:paragraph -->");
    convert(&block(
        "group",
        attrs,
        &format!("<div class=\"wp-block-group\">{inner}</div>"),
    ))
}

#[test]
fn a_containers_link_colour_is_lost_only_on_a_link_drawn_in_it() {
    let red = links_in("#f00");
    let own = "<a href=\"/x\" style=\"color:#0f0\">own</a>";
    assert_eq!(lost_note(&group(&red, own)), None);
    assert_eq!(lost_note(&group(&red, "<a name=\"x\"></a>none")), None);
    let out = group(
        &red,
        &format!("{own} <a href=\"/y\">a</a> <a href=\"/z\">b</a>"),
    );
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place (#f00)"), "{note}");

    // An inner block's own, of a paragraph or of another container.
    let inner = block_p(&links_in("#00f"), "x", "<a href=\"/x\">a</a>");
    let out = convert(&block("group", &red, &format!("<div>{inner}</div>")));
    assert_eq!(colored(&out.tree.blocks), [pair("a", Some("#0000ff"))]);
    assert_eq!(lost_note(&out), None);
    let plain = "<!-- wp:paragraph --><p><a href=\"/x\">a</a></p><!-- /wp:paragraph -->";
    let inner = block("group", &links_in("#00f"), &format!("<div>{plain}</div>"));
    let out = convert(&block("group", &red, &format!("<div>{inner}</div>{plain}")));
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("2 places (#00f, #f00)"), "{note}");
    // After the group, it is over.
    let out = convert(&format!("{}{plain}", block("group", &red, "<div></div>")));
    assert_eq!(lost_note(&out), None);

    // The colour around the link is what the link keeps.
    let out = group(
        &links_in("currentColor"),
        "<span style=\"color:#555\"><a href=\"/x\">a</a></span>",
    );
    assert_eq!(colored(&out.tree.blocks), [pair("a", Some("#555555"))]);
    assert_eq!(lost_note(&out), None);
}

#[test]
fn a_column_reports_its_link_colour() {
    let plain = "<!-- wp:paragraph --><p><a href=\"/x\">a</a></p><!-- /wp:paragraph -->";
    let column = block("column", &links_in("#f00"), &format!("<div>{plain}</div>"));
    let columns = block(
        "columns",
        &links_in("#00f"),
        &format!("<div>{column}</div>"),
    );
    let note = convert(&columns);
    let note = lost_note(&note).expect("reported");
    assert!(note.contains("text colour in 1 place (#f00)"), "{note}");
}

#[test]
fn footnotes_keep_their_blocks_link_colour() {
    let notes = r#"[{"content":"see <a href=\"/x\">a</a>","id":"1"},{"content":"<a href=\"/y\">b</a>","id":"2"}]"#;
    let of = |notes: &str, attrs: &str| {
        let fixture = Fixture::new();
        let ctx = Context {
            urls: &fixture.urls,
            resolve: &Fake,
            attachments: &fixture.attachments,
            reusable: &fixture.reusable,
            item: 1,
            footnotes: Some(notes),
            styles: &THEME,
        };
        crate::content::convert(&format!("<!-- wp:footnotes {{{attrs}}} /-->"), &ctx)
    };
    let with = |attrs: &str| of(notes, attrs);
    let out = with(&links_in("#f00"));
    let kept = [
        pair("see", None),
        pair("a", Some("#ff0000")),
        pair("b", Some("#ff0000")),
    ];
    assert_eq!(colored(&out.tree.blocks), kept);
    assert_eq!(lost_note(&out), None);
    assert!(converted_again(&out));
    // Only the words after a note's last block are imported: the rest is not made again.
    let heading = r#"[{"content":"<h2><a href=\"/x\">a</a></h2>b","id":"1"}]"#;
    let out = of(heading, &links_in("#f00"));
    assert_eq!(colored(&out.tree.blocks), [pair("b", None)]);
    assert!(lost_note(&out).is_some() && !converted_again(&out));
    // One it can't keep, one on a background, and its text colour are reported, once each.
    for (attrs, lost) in [
        (links_in("var:preset|color|brand"), "1 place (brand)"),
        (
            format!(r#""backgroundColor":"black",{}"#, links_in("#fff")),
            "1 place (#fff)",
        ),
        (r#""textColor":"accent""#.to_owned(), "1 place (accent)"),
    ] {
        let out = with(&attrs);
        assert!(colored(&out.tree.blocks).iter().all(|(_, c)| c.is_none()));
        let note = lost_note(&out).expect("reported");
        assert!(note.contains(&format!("text colour in {lost}")), "{note}");
    }
}

#[test]
fn a_text_and_link_colour_that_are_the_same_are_lost_once() {
    // As the editor writes them, on a background.
    let html = "see <a href=\"/x\">this</a>";
    let class = "has-accent-color has-black-background-color has-background";
    let out = convert(&block_p(&links_in("var:preset|color|accent"), class, html));
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place (accent)"), "{note}");
    // Also where a colour between the two shows no words of its own.
    let between = "see <b style=\"color:#f00\"><a href=\"/x\">this</a></b>";
    let out = convert(&block_p(
        &links_in("var:preset|color|accent"),
        class,
        between,
    ));
    let note = lost_note(&out).expect("reported");
    assert!(note.contains("text colour in 1 place (accent)"), "{note}");
    // Another one is another place.
    let out = convert(&block_p(&links_in("#fff"), class, html));
    let note = lost_note(&out).expect("reported");
    assert!(
        note.contains("text colour in 2 places (#fff, accent)"),
        "{note}"
    );
}

#[test]
fn no_report_shows_the_attribute_a_link_colour_travels_in() {
    // Everything a report quotes markup for: an element removed, one too deep, a font size.
    let deep = format!("<div>{}x</div>", "<i>".repeat(400));
    for html in [
        "<script>x</script>",
        "<form><input></form>",
        "<p style=\"font-size:22px;font-family:a\">x</p>",
        deep.as_str(),
    ] {
        let out = convert(&block("x/y", &links_in("#f00"), html));
        assert!(out.issues.iter().any(|i| i.detail.is_some()), "{html}");
        let shown = format!("{:?}", out.issues);
        assert!(!shown.contains("data-fp"), "{shown}");
    }
}
