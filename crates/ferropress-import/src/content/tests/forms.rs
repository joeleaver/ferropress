//! Forms in a body: each reported once as `form_found`, nothing left behind.

use super::*;
use crate::content::version::{FORM_CODES_BEFORE_2, Summary, renamed_codes};

fn forms(c: &Converted) -> Vec<&str> {
    c.issues
        .iter()
        .filter(|i| i.code == "form_found")
        .map(|i| i.message.as_str())
        .collect()
}

#[test]
fn classic_form_shortcodes_and_html_forms_are_reported_once_each() {
    let body = "Write to us.\n\n\
        [contact-form-7 id=\"a1b2c3d\" title=\"Contact form 1\"]\n\n\
        [contact-form subject=\"Hello\"][contact-field label=\"Name\" type=\"name\" required=\"1\"/]\
        [contact-field label=\"Message\" type=\"textarea\"/][/contact-form]\n\n\
        [contact-form]\n\n\
        <form id=\"signup\" action=\"/subscribe\"><input name=\"email\"><button>Join</button></form>\n\n\
        Thanks.";
    let out = Fixture::new().convert_str(body, 1);
    assert_eq!(codes(&out), vec!["form_found"; 4], "{:?}", out.issues);
    let found = forms(&out);
    assert!(found[0].starts_with("a form made by Contact Form 7 (id \"a1b2c3d\", \"Contact form 1\"), form 1 of this body"), "{found:?}");
    assert!(
        found[1].starts_with("a form made by Jetpack, form 2 of this body"),
        "{found:?}"
    );
    assert!(
        found[2].starts_with("a form made by Jetpack, form 3 of this body"),
        "{found:?}"
    );
    assert!(
        found[3]
            .starts_with("an HTML form, its plugin unknown (id \"signup\"), form 4 of this body"),
        "{found:?}"
    );
    // The enclosing Jetpack form is reported with its fields; the HTML form whole.
    assert!(
        out.issues[1]
            .detail
            .as_deref()
            .unwrap()
            .contains("[contact-field label=\"Message\"")
    );
    assert!(
        out.issues[3]
            .detail
            .as_deref()
            .unwrap()
            .contains("<button>Join</button></form>"),
        "{:?}",
        out.issues[3]
    );
    // Nothing of any form is left: only the text around them.
    let paragraphs: Vec<String> = out
        .tree
        .blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => text(runs),
            other => panic!("only paragraphs expected, got {other:?}"),
        })
        .collect();
    assert_eq!(paragraphs, ["Write to us.", "Thanks."]);
}

#[test]
fn form_blocks_and_their_fields_are_one_finding_each() {
    let body = "<!-- wp:paragraph --><p>Before</p><!-- /wp:paragraph -->\
        <!-- wp:group --><div class=\"wp-block-group\">\
        <!-- wp:jetpack/contact-form {\"subject\":\"Hi\",\"to\":\"owner@example.com\"} -->\
        <div class=\"wp-block-jetpack-contact-form\"><!-- wp:jetpack/field-name {\"required\":true} /-->\
        <!-- wp:jetpack/field-email {\"required\":true} /-->\
        <!-- wp:jetpack/button {\"element\":\"button\",\"text\":\"Send\"} /--></div>\
        <!-- /wp:jetpack/contact-form --></div><!-- /wp:group -->\
        <!-- wp:contact-form-7/contact-form-selector {\"id\":42,\"hash\":\"a1b2c3d\",\"title\":\"Contact form 1\"} -->\
        <div class=\"wp-block-contact-form-7-contact-form-selector\">[contact-form-7 id=\"a1b2c3d\" title=\"Contact form 1\"]</div>\
        <!-- /wp:contact-form-7/contact-form-selector -->\
        <!-- wp:wpforms/form-selector {\"formId\":\"7\"} /-->\
        <!-- wp:acme/form-builder {\"formTitle\":\"Quote\"} --><div class=\"acme-form\"><p>Ask us</p></div><!-- /wp:acme/form-builder -->\
        <!-- wp:html --><form><input name=\"q\"></form><!-- /wp:html -->\
        <!-- wp:paragraph --><p>After</p><!-- /wp:paragraph -->";
    let out = Fixture::new().convert_str(body, 1);
    let mut got = codes(&out);
    got.sort_unstable();
    got.dedup();
    // The group's own note and the Custom HTML block's note; every form a form.
    assert_eq!(
        got,
        ["custom_html_converted", "form_found", "layout_flattened"],
        "{:?}",
        out.issues
    );
    let found = forms(&out);
    assert_eq!(found.len(), 5, "{found:?}");
    assert!(
        found[0].starts_with("a form made by Jetpack, form 1"),
        "{found:?}"
    );
    assert!(
        found[1]
            .starts_with("a form made by Contact Form 7 (id \"42\", \"Contact form 1\"), form 2"),
        "{found:?}"
    );
    assert!(
        found[2].starts_with("a form made by WPForms (id \"7\"), form 3"),
        "{found:?}"
    );
    assert!(
        found[3].starts_with("a form made by the acme plugin (\"Quote\"), form 4"),
        "{found:?}"
    );
    assert!(
        found[4].starts_with("an HTML form, its plugin unknown, form 5"),
        "{found:?}"
    );
    assert_eq!(kinds(&out.tree.blocks), ["p", "p"]);
}

#[test]
fn a_word_starting_with_form_is_not_a_form_block() {
    let body = "<!-- wp:acme/formatted-text --><p>Kept</p><!-- /wp:acme/formatted-text -->";
    let out = Fixture::new().convert_str(body, 1);
    assert_eq!(codes(&out), ["block_from_html"]);
    assert_eq!(kinds(&out.tree.blocks), ["p"]);
}

#[test]
fn older_converters_reported_forms_under_other_codes() {
    let with_form = Summary::of(&Fixture::new().convert_str("[contact-form-7 id=\"1\"]", 1));
    let renamed = renamed_codes(1, &with_form);
    assert_eq!(renamed, FORM_CODES_BEFORE_2.into_iter().collect());
    // This converter, or a body with no form: nothing renamed.
    assert!(renamed_codes(CONVERTER_VERSION, &with_form).is_empty());
    let plain = Summary::of(&Fixture::new().convert_str("[foo bar=1]", 1));
    assert!(renamed_codes(1, &plain).is_empty());
}

#[test]
fn a_form_shortcode_in_a_comment_is_only_text() {
    let fx = Fixture::new();
    let ctx = Context {
        urls: &fx.urls,
        resolve: &Fake,
        attachments: &fx.attachments,
        reusable: &fx.reusable,
        item: 10,
        footnotes: None,
        styles: &crate::content::NoStyles,
    };
    let out = convert_classic("I tried [contact-form] but nothing shows.", &ctx);
    assert_eq!(codes(&out), ["shortcode_kept_as_text"]);
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
        panic!("a paragraph")
    };
    assert_eq!(text(runs), "I tried [contact-form] but nothing shows.");
    // With attributes or enclosing: dropped as any plugin shortcode, its content kept.
    let out = convert_classic(
        "See [contact-form-7 id=\"1\"] and [contact-form]inner words[/contact-form].",
        &ctx,
    );
    assert_eq!(codes(&out), ["shortcode_dropped", "shortcode_dropped"]);
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
        panic!("a paragraph")
    };
    assert_eq!(text(runs), "See and inner words.");
}
