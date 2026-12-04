//! The external-theme contract for a listing row's full body (`posts[].body`), run through
//! [`crate::themes::contract`]: showing it is the theme's choice, but a theme that shows it as
//! markup must write it unescaped. Plus the guard that keeps that check from being vacuous.

use super::external_theme::{assert_every_theme_passes, themes_under_check};
use crate::themes::contract::{Check, probes};

#[test]
fn an_external_theme_that_shows_a_listing_body_writes_it_unescaped() {
    assert_every_theme_passes(Check::ListingBodyUnescaped);
}

/// The example theme (always checked first) shows its newest posts in full, so the check above
/// is never vacuous: it always covers at least one theme that writes a body.
#[test]
fn the_example_theme_shows_its_newest_posts_in_full() {
    let theme = themes_under_check()
        .into_iter()
        .find(|t| t.id == "minimal")
        .expect("the contract checks always cover the example theme");
    let html = theme
        .engine
        .render(
            crate::templates::HOME_TEMPLATE,
            &probes::listing_with_probe_body(false),
        )
        .expect("the example home renders");
    assert_eq!(
        html.matches(probes::BODY_PROBE_TAG).count(),
        1,
        "the example theme expands the first row (the probe body) once: {html}"
    );
}
