//! What a link says besides its address: `target="_blank"` kept on a link in text, every
//! other `target`, and `rel`, reported once for the body.

use super::*;
use crate::content::version::{LINK_WINDOW_DROPPED, Summary, earlier_codes};
use crate::report::Level;

/// Each link in `b`'s text: its words, address, and whether it opens a new window.
fn links(b: &Block) -> Vec<(&str, &str, bool)> {
    let (BlockKind::Paragraph { runs, .. } | BlockKind::Heading { runs, .. }) = &b.kind else {
        panic!("not text: {b:#?}")
    };
    runs.iter()
        .filter_map(|r| Some((r.text.as_str(), r.href.as_deref()?, r.new_window)))
        .collect()
}

/// The issues reported under `code`.
fn under<'a>(out: &'a Converted, code: &str) -> Vec<&'a Issue> {
    out.issues.iter().filter(|i| i.code == code).collect()
}

#[test]
fn a_link_in_text_keeps_its_new_window() {
    let out = Fixture::new().convert_str(
        r#"<p>See <a href="https://example.com/a" target="_blank" rel="noopener">the <strong>map</strong></a>, <a href="/b" target=" _BLANK ">this</a> or <a href="/c" target="_self">that</a>.</p>"#,
        1,
    );
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    assert_eq!(
        links(&out.tree.blocks[0]),
        [
            ("the ", "https://example.com/a", true),
            ("map", "https://example.com/a", true),
            ("this", "/b", true),
            ("that", "/c", false),
        ]
    );
}

#[test]
fn other_targets_and_rel_values_are_reported_once_for_the_body() {
    let out = Fixture::new().convert_str(
        r#"<p><a href="https://example.com/a" target="_blank" rel="noreferrer noopener">A</a>
<a href="https://example.com/b" target="preview" rel="nofollow">B</a>
<a href="https://example.com/c" target="_top">C</a></p>"#,
        1,
    );
    let windows: Vec<bool> = links(&out.tree.blocks[0]).iter().map(|l| l.2).collect();
    assert_eq!(windows, [true, false, false]);

    let target = under(&out, "link_target_dropped");
    assert_eq!(target.len(), 1, "{:#?}", out.issues);
    assert_eq!(target[0].level, Level::Note);
    assert!(
        target[0].message.starts_with("2 links lost")
            && target[0].message.contains("_top, preview"),
        "{}",
        target[0].message
    );
    assert_eq!(
        target[0].detail.as_deref(),
        Some("https://example.com/b (preview), https://example.com/c (_top)")
    );

    let rel = under(&out, "link_rel_dropped");
    assert_eq!(rel.len(), 1, "{:#?}", out.issues);
    assert!(
        rel[0].message.contains("nofollow, noreferrer"),
        "{}",
        rel[0].message
    );
    assert_eq!(
        rel[0].detail.as_deref(),
        Some("https://example.com/a (noreferrer), https://example.com/b (nofollow)")
    );
    assert_eq!(out.issues.len(), 2, "{:#?}", out.issues);
}

#[test]
fn a_link_that_is_not_kept_loses_nothing_more() {
    let out = Fixture::new().convert_str(
        r#"<p><a href="javascript:x()" target="preview" rel="nofollow">A</a> <a name="b" target="preview">B</a></p>"#,
        1,
    );
    assert!(links(&out.tree.blocks[0]).is_empty());
    let codes: Vec<_> = out.issues.iter().map(|i| i.code).collect();
    assert_eq!(codes, ["unsafe_link_dropped"]);

    // Nor does a button that has no link to keep.
    let out = Fixture::new().convert_str(
        r#"<div class="wp-block-button"><a class="wp-block-button__link" target="preview" rel="nofollow">Go</a></div>"#,
        1,
    );
    let codes: Vec<_> = out.issues.iter().map(|i| i.code).collect();
    assert_eq!(codes, ["button_unlinked"]);
}

#[test]
fn an_images_link_has_no_new_window_so_it_is_reported() {
    let fx = Fixture::new();
    let img = r#"<img src="https://example.org/wp-content/uploads/2026/01/nothing.png" alt="x">"#;
    for body in [
        format!(r#"<p><a href="/big" target="_blank" rel="attachment wp-att-7">{img}</a></p>"#),
        format!(
            r#"<!-- wp:image --><figure class="wp-block-image"><a href="/big" target="_blank">{img}</a></figure><!-- /wp:image -->"#
        ),
        format!(r#"[caption width="300"]<a href="/big" target="_blank">{img}</a> Big[/caption]"#),
    ] {
        let out = fx.convert_str(&body, 1);
        let target = under(&out, "link_target_dropped");
        assert_eq!(target.len(), 1, "{body}: {:#?}", out.issues);
        assert_eq!(
            target[0].detail.as_deref(),
            Some("/big (_blank on an image)"),
            "{body}"
        );
        // WordPress's own note of the attachment page says nothing to a reader.
        assert!(under(&out, "link_rel_dropped").is_empty(), "{body}");
    }
}

#[test]
fn a_divi_blurbs_title_keeps_its_new_window() {
    let body = r#"[et_pb_section][et_pb_row][et_pb_column type="4_4"][et_pb_blurb title="Maps" url="https://example.com/maps" url_new_window="on" use_icon="on"]<p>All of them.</p>[/et_pb_blurb][/et_pb_column][/et_pb_row][/et_pb_section]"#;
    let out = Fixture::new().convert_str(body, 1);
    assert_eq!(
        links(&out.tree.blocks[0]),
        [("Maps", "https://example.com/maps", true)]
    );
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
}

#[test]
fn a_converter_before_9_dropped_what_is_now_a_new_window() {
    let summary = |html: &str| Summary::of(&Fixture::new().convert_str(html, 1));
    for body in [
        r#"<p><a href="/a" target="_blank">A</a></p>"#,
        r#"<ul><li>One <a href="/a" target="_blank">A</a></li></ul>"#,
    ] {
        let now = summary(body);
        assert!(now.holds_window_link, "{body}");
        assert!(now.codes.is_empty(), "{:?}", now.codes);
        for version in 0..9 {
            assert!(
                earlier_codes(version, &now, None).contains(LINK_WINDOW_DROPPED),
                "{version}"
            );
        }
        assert_eq!(earlier_codes(9, &now, None), now.codes);
    }
    // A body with no such link is not converted again for it.
    let plain = summary(r#"<p><a href="/a">A</a></p>"#);
    assert!(!plain.holds_window_link);
    assert!(!earlier_codes(8, &plain, None).contains(LINK_WINDOW_DROPPED));
}

/// A site that serves the old `/files/guide.pdf` and `/files/map.svg` itself.
struct Serves;

impl Resolve for Serves {
    fn media(&self, _attachment: u64) -> Option<String> {
        None
    }
    fn upload(&self, _file: &str) -> Option<String> {
        None
    }
    fn item_path(&self, _item: u64) -> Option<String> {
        None
    }
    fn file(&self, _target: Option<&LinkTarget>, href: &str) -> Option<String> {
        let at = href.find("/files/")?;
        Some(href[at..].to_owned())
    }
}

#[test]
fn a_link_to_a_file_this_site_serves_is_local_however_it_was_made() {
    let fixture = Fixture::new();
    let ctx = Context {
        urls: &fixture.urls,
        resolve: &Serves,
        attachments: &fixture.attachments,
        reusable: &fixture.reusable,
        item: 1,
        footnotes: None,
        styles: &crate::content::NoStyles,
    };
    let old = "https://www.example.org/files";
    let out = convert(
        &format!(
            "<p><a href=\"{old}/guide.pdf#page=3\">Guide</a></p>\
             <object data=\"{old}/guide.pdf\"></object>\
             <img src=\"{old}/map.svg\" alt=\"Map\">\
             <p><a href=\"https://www.example.org/else.pdf\">Else</a></p>"
        ),
        &ctx,
    );
    let all: Vec<_> = out.tree.blocks.iter().flat_map(links).collect();
    assert_eq!(
        all,
        [
            ("Guide", "/files/guide.pdf#page=3", false),
            ("guide.pdf", "/files/guide.pdf", false),
            ("Map", "/files/map.svg", false),
            ("Else", "https://www.example.org/else.pdf", false),
        ]
    );
    let object = under(&out, "non_image_media");
    assert_eq!(object[0].level, Level::Note, "nothing is left to do");
    assert!(object[0].message.contains("this site serves"));
}
