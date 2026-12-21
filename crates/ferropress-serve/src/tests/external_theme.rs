//! The generic, env-driven external-theme contract checker: the harness that runs
//! [`crate::themes::contract`] on the bundled example theme and, when
//! `FERROPRESS_EXTERNAL_THEME_DIR` is set, on every theme in that themes dir (what `xtask
//! theme-contract-check` runs). One test per [`Check`], so a failure names its check.

use super::*;
use crate::themes::contract::{self, Check, ThemeUnderCheck};
use crate::{Chrome, WidgetBoard};

// ---------------------------------------------------------------------------
// External-theme contract checker — a GENERIC, env-driven structural check any theme
// project consuming this crate can run against its OWN theme dir to prove it stays
// compatible with the shared render contract. This crate asserts NOTHING about any
// particular consuming theme's copy, wording, class names, or scripts — only the
// structural contract every theme must honor (see `crate::themes::contract`). A
// consuming theme project owns its OWN parity tests for its OWN specific markup/copy/
// script, run from within that project (see this repo's CLAUDE.md).
// ---------------------------------------------------------------------------

/// The bundled example theme's themes dir (`examples/themes`, one folder: `minimal`) — the
/// complete theme `docs/themes.md` walks through. Every contract check below always runs on it,
/// so the documented example can never drift out of the contract.
pub(super) fn example_themes_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes")
}

/// The themes dirs the contract checks run on, each with its registry and the ids of the
/// non-default themes it registered: the bundled example ([`example_themes_dir`]) always, plus
/// `FERROPRESS_EXTERNAL_THEME_DIR` when set — the same themes-directory layout
/// [`crate::themes::ThemeRegistry::load_dir`] scans in production (one subfolder per theme,
/// each a `theme.toml` + the four canonical templates). Unset -> an `eprintln!` explaining how
/// to run these checks against your own theme, and only the example is checked.
fn contract_registries() -> Vec<(crate::themes::ThemeRegistry, Vec<String>)> {
    let example = registered(&example_themes_dir());
    assert!(
        example.1.iter().any(|id| id == "minimal"),
        "the bundled example theme (examples/themes/minimal) must load; run with \
         RUST_LOG=error to see why it was skipped"
    );
    let mut found = vec![example];
    match std::env::var("FERROPRESS_EXTERNAL_THEME_DIR") {
        Ok(dir) => {
            let external = registered(std::path::Path::new(&dir));
            assert_external_themes_found(&dir, external.1.len());
            found.push(external);
        }
        Err(_) => eprintln!(
            "external-theme contract check: FERROPRESS_EXTERNAL_THEME_DIR is not set, so only \
             the bundled example theme is checked (point it at a themes/ dir -- one subfolder \
             per theme, each a theme.toml + the four canonical templates -- to check your own)"
        ),
    }
    found
}

/// `dir`'s registry and the ids of the non-default themes it registered.
fn registered(dir: &std::path::Path) -> (crate::themes::ThemeRegistry, Vec<String>) {
    let registry = crate::themes::ThemeRegistry::load_dir(dir);
    let ids = registry
        .choices()
        .into_iter()
        .map(|c| c.value)
        .filter(|id| id != ferropress_render_form::DEFAULT_THEME)
        .collect();
    (registry, ids)
}

/// Every theme under check (see [`contract_registries`]), ready for the contract checks.
pub(super) fn themes_under_check() -> Vec<ThemeUnderCheck> {
    contract_registries()
        .into_iter()
        .flat_map(|(registry, ids)| {
            ids.into_iter()
                .map(|id| {
                    ThemeUnderCheck::from_registry(&registry, &id)
                        .unwrap_or_else(|e| panic!("a registered theme must build: {e}"))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Run `check` on every theme under check; fail naming each theme's findings.
pub(super) fn assert_every_theme_passes(check: Check) {
    let failures: Vec<String> = themes_under_check()
        .iter()
        .map(|theme| contract::check_only(theme, &[check]))
        .filter(|report| !report.passed())
        .map(|report| report.to_string())
        .collect();
    assert!(
        failures.is_empty(),
        "contract check `{check}` failed:\n{}",
        failures.join("\n")
    );
}

#[test]
fn external_theme_asset_urls_resolve() {
    assert_every_theme_passes(Check::AssetUrlsResolve);
}

/// Review C7's guard, pulled out as a pure function purely so it's directly,
/// race-freely unit-testable (the real caller above touches the process-global
/// `FERROPRESS_EXTERNAL_THEME_DIR` env var and a real `ThemeRegistry`, neither
/// of which a test should mutate/exercise just to pin down this one invariant).
///
/// `load_dir` is deliberately INFALLIBLE — a misconfigured `dir` (wrong path,
/// an empty directory, a theme folder given directly instead of its PARENT)
/// silently falls back to registering only the built-in theme, which the
/// caller's `!= DEFAULT_THEME` filter then removes, leaving `count == 0`.
/// That's INDISTINGUISHABLE, at that point, from the intentionally-skipped
/// "env var unset" branch — except here the caller explicitly SET the env
/// var, so they clearly meant for real themes to be checked. Silently
/// returning empty made every one of the four `external_theme_*` tests
/// iterate zero times and report as PASSING, having asserted nothing at all —
/// `xtask theme-contract-check` would print "OK" over a directory that was
/// never actually rendered against the shared contract. Fail loudly instead.
fn assert_external_themes_found(dir: &str, count: usize) {
    assert!(
        count > 0,
        "FERROPRESS_EXTERNAL_THEME_DIR={dir} registered ZERO non-default themes -- \
         this almost always means the path is wrong (point it at the PARENT directory \
         that contains one subfolder per theme, each with its own theme.toml -- not a \
         single theme's own folder) or that directory has no theme.toml anywhere under \
         it. Silently continuing here would make every external_theme_* contract test \
         vacuously pass without rendering anything."
    );
}

#[test]
fn external_themes_found_rejects_a_set_but_empty_directory() {
    let result =
        std::panic::catch_unwind(|| assert_external_themes_found("/some/misconfigured/dir", 0));
    assert!(
        result.is_err(),
        "a SET FERROPRESS_EXTERNAL_THEME_DIR that yields zero themes must panic loudly, \
         never silently pass through as \"nothing to check\""
    );
}

#[test]
fn external_themes_found_accepts_a_populated_directory() {
    // Must NOT panic — this is the ordinary, well-configured case.
    assert_external_themes_found("/some/well-formed/themes/dir", 3);
}

#[test]
fn external_theme_renders_every_declared_widget_area() {
    assert_every_theme_passes(Check::WidgetAreasRender);
}

#[test]
fn external_theme_carries_the_pager_hook_contract() {
    assert_every_theme_passes(Check::PagerHooks);
}

#[test]
fn external_theme_surfaces_the_archive_identity_and_keeps_pager_hooks() {
    assert_every_theme_passes(Check::ArchiveIdentity);
}

#[test]
fn external_theme_surfaces_injected_chip_identity() {
    assert_every_theme_passes(Check::TermChips);
}

#[test]
fn external_theme_smoke_renders_every_canonical_shape() {
    assert_every_theme_passes(Check::CanonicalShapesRender);
}

#[test]
fn external_theme_omits_search_without_a_backend() {
    assert_every_theme_passes(Check::SearchOmittedWithoutBackend);
}

#[test]
fn external_theme_renders_and_styles_layout_blocks() {
    assert_every_theme_passes(Check::LayoutBlocks);
}

#[test]
fn external_theme_draws_its_block_styles() {
    assert_every_theme_passes(Check::BlockStyles);
}

#[test]
fn external_theme_draws_its_font_sizes() {
    assert_every_theme_passes(Check::FontSizes);
}

#[test]
fn external_theme_draws_its_colors() {
    assert_every_theme_passes(Check::Colors);
}

/// The endless-scroll script lives in the SHARED base chrome (present on every page, matching
/// where the APG disclosure-nav controller already lives), so a single-post permalink page —
/// which has no pager at all — still ships the script text, but the DOM hooks it depends on
/// (`data-fp-rows`/`data-fp-pager`/`data-fp-next`) are structurally ABSENT there. That absence
/// is exactly what the script's own early-return guard (`if (!rows || !pagerNav || !nextEl...)
/// return;`) turns into a silent no-op at runtime — a Rust test can prove the absence (the
/// precondition), not the runtime branch itself (covered by the real-browser verification).
#[tokio::test]
async fn endless_scroll_script_is_a_structural_noop_on_a_single_post_page() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        &format!("/{SLUG}"),
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    assert!(
        html.contains("IntersectionObserver"),
        "the shared chrome still ships the script on a single-post page; was:\n{html}"
    );
    // The script's OWN source references these same hook names as bracketed CSS-selector
    // strings ('[data-fp-rows]', …), so a bare `contains(hook)` would be vacuous (the same
    // class of bug the D2/D3 pager tests already hit). A real markup ATTRIBUTE always ends
    // the hook name with `>` (a bare boolean attribute immediately closing its tag); the
    // script's references never do — they end with `]'`. Check that distinguishing form.
    for hook in ["data-fp-rows>", "data-fp-pager>", "data-fp-next>"] {
        assert!(
            !html.contains(hook),
            "a single-post page has no listing, so it must carry no {hook:?} markup attribute \
             — the script's early-return guard relies on this absence; was:\n{html}"
        );
    }
}
