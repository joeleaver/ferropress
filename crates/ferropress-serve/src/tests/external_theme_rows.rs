//! The external-theme contract for a listing row's full body (`posts[].body`): showing it is
//! the theme's choice, but a theme that shows it as markup must write it unescaped (`| safe`; core hands
//! it over already sanitized), or the reader sees markup as text. Structural only, like the
//! rest of the checker: a distinctive probe body, nothing about the theme's own markup.

use super::external_theme::{contract_probe_base_ctx, external_theme_engines, probe_row, set_rows};

const PROBE_TEXT: &str = "Contract-Probe-Body-b9q4m1";
const PROBE_TAG: &str = r#"<em class="contract-probe-b9q4m1">"#;
/// The start of [`PROBE_TAG`] as MiniJinja's HTML escaping writes it. Only escaped markup fails
/// the check: a theme may still use the body as text (`striptags`, a teaser) or not at all.
const PROBE_TAG_ESCAPED: &str = "&lt;em class=";

/// A listing whose FIRST row carries the probe body: the row a theme that expands any rows
/// expands. `archive` makes it a term archive's listing.
fn listing_with_probe_body(archive: bool) -> serde_json::Value {
    let mut ctx = contract_probe_base_ctx();
    ctx["is_home"] = serde_json::json!(!archive);
    ctx["pager"] = serde_json::Value::Null;
    ctx["archive"] = if archive {
        serde_json::json!({"name": "Sample Term", "description": null, "total": 2})
    } else {
        serde_json::Value::Null
    };
    let mut first = probe_row();
    first["body"] = format!("{PROBE_TAG}{PROBE_TEXT}</em>").into();
    set_rows(&mut ctx, vec![first, probe_row()], 2);
    ctx
}

#[test]
fn an_external_theme_that_shows_a_listing_body_writes_it_unescaped() {
    for (id, engine) in external_theme_engines() {
        for archive in [false, true] {
            let html = engine
                .render(
                    crate::templates::HOME_TEMPLATE,
                    &listing_with_probe_body(archive),
                )
                .unwrap_or_else(|e| panic!("{id}: home.html must render rows with bodies: {e}"));
            assert!(
                !html.contains(PROBE_TAG_ESCAPED),
                "{id}: home.html shows a row's `post.body` escaped; write it with `| safe` \
                 (core sanitizes it). archive = {archive}; was:\n{html}"
            );
        }
    }
}

/// The example theme (always checked first) shows its newest posts in full, so the check above
/// is never vacuous: it always covers at least one theme that writes a body.
#[test]
fn the_example_theme_shows_its_newest_posts_in_full() {
    let (_, engine) = external_theme_engines()
        .into_iter()
        .find(|(id, _)| id == "minimal")
        .expect("the contract checks always cover the example theme");
    let html = engine
        .render(
            crate::templates::HOME_TEMPLATE,
            &listing_with_probe_body(false),
        )
        .expect("the example home renders");
    assert_eq!(
        html.matches(PROBE_TAG).count(),
        1,
        "the example theme expands the first row (the probe body) once: {html}"
    );
}
