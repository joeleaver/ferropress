//! Colours and fonts set on text: each body that loses some says so, once, with the values
//! and how many places (`content::text_look`).

use super::*;

/// The body's `style_dropped` notes about text, message and detail.
fn looks(c: &Converted) -> Vec<(&str, &str)> {
    c.issues
        .iter()
        .filter(|i| i.code == "style_dropped" && i.message.starts_with("colours and fonts"))
        .map(|i| (i.message.as_str(), i.detail.as_deref().unwrap_or_default()))
        .collect()
}

fn convert(body: &str) -> Converted {
    Fixture::new().convert_str(body, 1)
}

#[test]
fn the_classic_editors_text_colour_on_a_background_is_reported_once_per_body() {
    // A colour on a background keeps neither (`content::text_color`); one without is kept.
    let out = convert(
        "<p>Before <span style=\"color: #ff0000; background: #000\">a red note</span> after</p>\n\n\
         <h2 style=\"text-align:center\"><mark style=\"color: #33cccc;\">A heading</mark></h2>\n\n\
         <p>Again <span style=\"color: #FF0000;background-color:#000\">red</span> \
         <span style=\"color:#00f\">kept</span>.</p>",
    );
    let BlockKind::Paragraph { runs, .. } = &out.tree.blocks[0].kind else {
        panic!("{:?}", out.tree.blocks[0]);
    };
    assert_eq!(text(runs), "Before a red note after");
    let found = looks(&out);
    assert_eq!(found.len(), 1, "{found:?}");
    let (message, detail) = found[0];
    assert!(
        message.contains("text colour in 3 places (#33cccc, #ff0000)"),
        "{message}"
    );
    assert!(
        detail.contains("<mark style=\"color: #33cccc;\">"),
        "{detail}"
    );
}

#[test]
fn every_form_of_inline_colour_and_font_is_counted() {
    let out = convert(
        "<!-- wp:paragraph --><p>A <mark style=\"background-color:rgba(0, 0, 0, 0)\" \
         class=\"has-inline-color has-vivid-red-color\">block editor</mark> colour, \
         <font color=\"#00f\" face=\"Georgia\" size=\"5\">old</font> markup, \
         <span style=\"background-color: #ffff00\">highlighted</span>, \
         <mark>marked</mark> and <span style=\"font-family: 'Comic Sans MS'\">fonts</span>.\
         </p><!-- /wp:paragraph -->",
    );
    let found = looks(&out);
    assert_eq!(found.len(), 1, "{found:?}");
    let message = found[0].0;
    for part in [
        "background colour in 2 places (#ffff00, highlight)",
        "font in 2 places ('comic sans ms', georgia)",
        "font size in 1 place (5)",
    ] {
        assert!(message.contains(part), "{part}: {message}");
    }
    // Its text colours are kept (`content::text_color`).
    assert!(!message.contains("text colour"), "{message}");
}

#[test]
fn a_blocks_own_colour_and_font_classes_count() {
    let out = convert(
        "<!-- wp:paragraph {\"textColor\":\"vivid-red\",\"backgroundColor\":\"pale-pink\",\
         \"fontFamily\":\"serif\"} --><p class=\"has-vivid-red-color has-pale-pink-background-color \
         has-text-color has-background has-serif-font-family\">Loud</p><!-- /wp:paragraph -->",
    );
    let found = looks(&out);
    assert_eq!(found.len(), 1);
    assert!(
        found[0].0.contains("text colour in 1 place (vivid-red)"),
        "{}",
        found[0].0
    );
    assert!(
        found[0]
            .0
            .contains("background colour in 1 place (pale-pink)")
    );
    assert!(found[0].0.contains("font in 1 place (serif)"));
}

#[test]
fn a_containers_text_colour_is_read_from_its_settings() {
    let out = convert(
        "<!-- wp:group {\"textColor\":\"white\",\"style\":{\"typography\":{\"fontFamily\":\"mono\"}}} -->\
         <div class=\"wp-block-group has-white-color has-text-color\">\
         <!-- wp:paragraph --><p>Inside</p><!-- /wp:paragraph --></div><!-- /wp:group -->",
    );
    let found = looks(&out);
    assert_eq!(found.len(), 1, "{:?}", out.issues);
    assert!(
        found[0].0.contains("text colour in 1 place (white)"),
        "{}",
        found[0].0
    );
    assert!(
        found[0].0.contains("font in 1 place (mono)"),
        "{}",
        found[0].0
    );
}

#[test]
fn what_shows_no_text_or_changes_nothing_is_not_a_place() {
    let out = convert(
        "<p><span style=\"font-family:red\"> </span>Plain \
         <span style=\"font-family:inherit\">inherit</span> \
         <span style=\"font-family:a\"><span style=\"font-family:a\">same</span></span> \
         <span style=\"font-family:b\"><b style=\"font-family:c\">inner</b></span>\
         <mark style=\"background-color:transparent\">clear</mark> \
         <span style=\"font-family:d\"><script>x</script></span></p>",
    );
    let found = looks(&out);
    assert_eq!(found.len(), 1);
    // `b` shows no text of its own: `c` sets the only words under it.
    assert!(
        found[0].0.ends_with("font in 2 places (a, c)"),
        "{}",
        found[0].0
    );
}

#[test]
fn a_body_with_no_colour_says_nothing() {
    let out = convert("<p>Plain <strong>bold</strong> <a href=\"/x\">text</a></p>");
    assert!(looks(&out).is_empty(), "{:?}", out.issues);
}

#[test]
fn a_buttons_own_colours_are_reported_with_the_button_only() {
    let button = "<!-- wp:button {\"textColor\":\"white\",\"backgroundColor\":\"black\"} -->\
         <div class=\"wp-block-button\"><a class=\"wp-block-button__link has-white-color \
         has-black-background-color has-text-color has-background\" href=\"/a\">Go</a></div>\
         <!-- /wp:button -->";
    let grouped = convert(&format!(
        "<!-- wp:buttons --><div class=\"wp-block-buttons\">{button}</div><!-- /wp:buttons -->"
    ));
    assert!(looks(&grouped).is_empty(), "{:?}", grouped.issues);
    assert!(
        grouped
            .issues
            .iter()
            .any(|i| i.message.starts_with("a button's own colours")),
        "{:?}",
        grouped.issues
    );
    // A button on its own is converted from its HTML, where its link's colours are read.
    let lone = convert(button);
    let found = looks(&lone);
    assert_eq!(found.len(), 1, "{:?}", lone.issues);
    assert!(
        found[0].0.contains("text colour in 1 place (white)"),
        "{}",
        found[0].0
    );
}

#[test]
fn a_shortcodes_caption_kept_as_text_is_counted() {
    let out = convert(
        "[caption id=\"attachment_20\" width=\"300\"]<img src=\"http://example.com/x.jpg\"> \
         A <span style=\"font-family:mono\">fixed</span> caption[/caption]",
    );
    // (Its text colour is kept, so only a font shows what a caption's looks count.)
    let found = looks(&out);
    assert_eq!(found.len(), 1, "{:?}", out.issues);
    assert!(found[0].0.contains("(mono)"), "{}", found[0].0);
}

#[test]
fn the_note_lists_a_few_values_and_cuts_long_ones() {
    let mut body = String::from("<p>");
    for i in 1..=8 {
        // On a background, so neither colour is kept and each is reported.
        body.push_str(&format!(
            "<span style=\"color:#00000{i};background:#fff\">a</span> "
        ));
    }
    body.push_str(&format!(
        "<span style=\"font-family:{}\">b</span></p>",
        "f".repeat(50)
    ));
    let out = convert(&body);
    let found = looks(&out);
    assert_eq!(found.len(), 1, "{found:?}");
    let message = found[0].0;
    assert!(
        message.contains(
            "text colour in 8 places (#000001, #000002, #000003, #000004, #000005, #000006, \
             and 2 more)"
        ),
        "{message}"
    );
    assert!(
        message.ends_with(&format!("font in 1 place ({}…)", "f".repeat(40))),
        "{message}"
    );
}

#[test]
fn many_places_under_one_long_value_are_counted_without_copying_it() {
    // Each of the 20,000 children once carried its own copy of the 100 KB colour.
    let body = format!(
        "<p style=\"color:{}\">{}x</p>",
        "a".repeat(100_000),
        "<i>y</i>".repeat(20_000)
    );
    let out = convert(&body);
    let found = looks(&out);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].0.contains("text colour in 1 place"),
        "{}",
        found[0].0
    );
    // That the start tags stop being collected past what the detail shows is
    // `text_look::tests`; here, the detail names the one place.
    assert!(found[0].1.starts_with("<p style="), "{}", found[0].1);
}
