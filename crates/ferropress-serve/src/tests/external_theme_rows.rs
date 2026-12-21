//! The guard that keeps the external-theme contract for a listing row's full body
//! (`posts[].body`, [`crate::themes::contract::Check::ListingBodyUnescaped`]) from being
//! vacuous: showing a body is the theme's choice, but a theme that shows it as markup must
//! write it unescaped, and `external_theme_passes_every_contract_check` checks that.

use super::external_theme::themes_under_check;
use crate::themes::contract::probes;

/// The example theme (always checked first) shows its newest posts in full, so that check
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
