//! What each converter version reported (`content::version`).

use super::*;
use crate::content::version::{Summary, earlier_codes};

const COLUMNS: &str = "<!-- wp:columns --><div class=\"wp-block-columns\">\
    <!-- wp:column --><div class=\"wp-block-column\"><!-- wp:paragraph --><p>One</p><!-- /wp:paragraph --></div><!-- /wp:column -->\
    <!-- wp:column --><div class=\"wp-block-column\"><!-- wp:paragraph --><p>Two</p><!-- /wp:paragraph --></div><!-- /wp:column -->\
    </div><!-- /wp:columns -->";

#[test]
fn the_oldest_converter_flattened_what_is_now_a_layout() {
    let converted = Fixture::new().convert_str(COLUMNS, 1);
    let now = Summary::of(&converted);
    assert!(now.holds_layout);
    assert!(!now.codes.contains("layout_flattened"));
    assert!(earlier_codes(0, &now, None).contains("layout_flattened"));
    // A version-0 record whose stored tree already holds the layout was made by 0.9.0.
    assert!(!earlier_codes(0, &now, Some(&converted.tree)).contains("layout_flattened"));
    // Version 1 is this converter: nothing it reported differently to predict.
    assert_eq!(earlier_codes(1, &now, None), now.codes);
}

#[test]
fn a_body_with_no_layout_converts_alike_in_every_version() {
    let now = Summary::of(
        &Fixture::new().convert_str("<!-- wp:paragraph --><p>Plain</p><!-- /wp:paragraph -->", 1),
    );
    assert!(!now.holds_layout);
    assert_eq!(earlier_codes(0, &now, None), now.codes);
}

#[test]
fn a_converter_before_5_made_a_link_of_what_is_now_a_button() {
    use crate::content::version::BUTTON_FLATTENED;
    let lone = "<!-- wp:button --><div class=\"wp-block-button\">\
        <a class=\"wp-block-button__link\" href=\"/a\">A</a></div><!-- /wp:button -->";
    let now = Summary::of(&Fixture::new().convert_str(lone, 1));
    assert!(now.holds_button);
    assert!(now.codes.is_empty(), "{:?}", now.codes);
    for version in [0, 1, 2, 3, 4] {
        assert!(
            earlier_codes(version, &now, None).contains(BUTTON_FLATTENED),
            "{version}"
        );
    }
    assert_eq!(earlier_codes(5, &now, None), now.codes);
}

#[test]
fn a_converter_before_6_dropped_what_is_now_an_alignment() {
    use crate::content::version::TEXT_ALIGN_DROPPED;
    let centred = "<!-- wp:paragraph {\"align\":\"center\"} -->\
        <p class=\"has-text-align-center\">Hi</p><!-- /wp:paragraph -->";
    let now = Summary::of(&Fixture::new().convert_str(centred, 1));
    assert!(now.holds_text_align);
    assert!(now.codes.is_empty(), "{:?}", now.codes);
    for version in 0..6 {
        assert!(
            earlier_codes(version, &now, None).contains(TEXT_ALIGN_DROPPED),
            "{version}"
        );
    }
    assert_eq!(earlier_codes(6, &now, None), now.codes);
    // A body with no alignment is not converted again for it.
    let plain = Summary::of(&Fixture::new().convert_str("<p>Hi</p>", 1));
    assert!(!plain.holds_text_align);
    assert!(!earlier_codes(5, &plain, None).contains(TEXT_ALIGN_DROPPED));
}

#[test]
fn a_converter_before_16_removed_what_is_now_a_kept_break() {
    use crate::content::version::{MORE_TAG, renamed_codes};
    let fx = Fixture::new();
    let kept = Summary::of(&fx.convert_str("Lead.<!--more-->Rest.", 1));
    assert!(kept.holds_more);
    assert!(kept.codes.is_empty(), "{:?}", kept.codes);
    // A record without codes (version 0) is judged by what this converter keeps.
    assert!(earlier_codes(0, &kept, None).contains(MORE_TAG));
    assert!(earlier_codes(15, &kept, None).contains(MORE_TAG));
    assert!(!earlier_codes(16, &kept, None).contains(MORE_TAG));
    assert!(!renamed_codes(15, &kept).contains(MORE_TAG));

    // A break this converter removes too was `more_tag`, now `more_dropped`: the same
    // loss, so a re-run does not convert the entry again for it.
    let nested = Summary::of(&fx.convert_str("<ul><li>A<!--more-->B</li></ul>", 1));
    assert!(!nested.holds_more);
    assert!(renamed_codes(15, &nested).contains(MORE_TAG));
    assert!(!renamed_codes(16, &nested).contains(MORE_TAG));
    assert!(!earlier_codes(15, &nested, None).contains(MORE_TAG));
}
