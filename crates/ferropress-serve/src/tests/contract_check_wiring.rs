//! `xtask theme-contract-check` runs every contract step: a theme dir handed over through
//! `FERROPRESS_EXTERNAL_THEME_DIR` fails on each kind of break, named by step and theme.
//!
//! Each test copies the example theme into a temporary themes dir under a new id, breaks one
//! contract rule in it (the theme still loads), and runs this test binary again as the xtask
//! does: the same test-name filter, the dir in the environment. The run must fail with
//! exactly that step reported, on that theme only. A child process, because the environment
//! is process-wide.
//!
//! These tests' own names leave out the filter, so the xtask run does not start them; one
//! that matched it would start itself again in the child, which [`CHILD_MARKER`] turns into a
//! failure rather than an endless chain of runs.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use super::external_theme::{example_themes_dir, failure_heading};
use crate::themes::contract::Check;
use crate::themes::contract::tests::copy_dir;

/// The test-name filter `xtask theme-contract-check` passes to `cargo test` (xtask/src/main.rs,
/// `run_theme_contract_check`).
const XTASK_FILTER: &str = "external_theme";

/// The one test whose failure reports the contract steps.
const ALL_CHECKS_TEST: &str = "tests::external_theme::external_theme_passes_every_contract_check";

/// Set on the child run, so a test of this module that the filter picks up fails at once.
const CHILD_MARKER: &str = "FERROPRESS_CONTRACT_WIRING_CHILD";

/// A themes dir holding the example theme as `id`, with `from` replaced by `to` in `file`.
fn broken_themes_dir(id: &str, file: &str, from: &str, to: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dest = tmp.path().join(id);
    copy_dir(&example_themes_dir().join("minimal"), &dest);
    for (file, from, to) in [
        ("theme.toml", "id = \"minimal\"", format!("id = \"{id}\"")),
        (file, from, to.to_owned()),
    ] {
        let path = dest.join(file);
        let source = std::fs::read_to_string(&path).expect("read the copied template");
        assert!(source.contains(from), "{file} must contain {from:?}");
        std::fs::write(&path, source.replacen(from, &to, 1)).expect("write the edited file");
    }
    tmp
}

/// Run the contract tests as the xtask does, on `themes_dir`; the run's output, after
/// asserting that it failed in the all-checks test alone.
fn xtask_run_fails(themes_dir: &Path) -> String {
    assert!(
        std::env::var_os(CHILD_MARKER).is_none(),
        "a contract_check_wiring test matched the `{XTASK_FILTER}` filter and ran in its own \
         child run; rename it to leave the filter out"
    );
    let out = Command::new(std::env::current_exe().expect("this test binary"))
        .arg(XTASK_FILTER)
        .env("FERROPRESS_EXTERNAL_THEME_DIR", themes_dir)
        .env(CHILD_MARKER, "1")
        .output()
        .expect("run the contract tests");
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success(),
        "the contract run must fail:\n{output}"
    );
    let failed: Vec<&str> = output
        .lines()
        .filter_map(|l| l.strip_prefix("test ")?.strip_suffix(" ... FAILED"))
        .collect();
    assert_eq!(
        failed,
        [ALL_CHECKS_TEST],
        "only the all-checks test fails:\n{output}"
    );
    output
}

/// The `(check, theme)` failure headings in `output`.
fn failed_steps(output: &str) -> BTreeSet<&str> {
    output
        .lines()
        .filter(|l| l.contains("` failed on theme `"))
        .map(|l| l.trim().trim_end_matches(':'))
        .collect()
}

/// Break `file` in a copy of the example theme and expect the run to report `check` alone.
fn assert_break_fails_only(check: Check, id: &str, file: &str, from: &str, to: &str) {
    let dir = broken_themes_dir(id, file, from, to);
    let output = xtask_run_fails(dir.path());
    let expected = failure_heading(check, id);
    assert_eq!(
        failed_steps(&output),
        BTreeSet::from([expected.as_str()]),
        "{output}"
    );
}

#[test]
fn the_contract_run_fails_a_search_box_that_posts() {
    assert_break_fails_only(
        Check::Search,
        "probe-search",
        "base.html",
        "<form class=\"search-box\" role=\"search\" action=\"/\" method=\"get\">",
        "<form class=\"search-box\" role=\"search\" action=\"/\" method=\"post\">",
    );
}

#[test]
fn the_contract_run_fails_a_form_page_without_its_message() {
    assert_break_fails_only(
        Check::FormResult,
        "probe-form",
        "form.html",
        "<p class=\"form-result__message\">{{ form_result.message }}</p>",
        "",
    );
}

#[test]
fn the_contract_run_fails_a_page_template_hiding_its_recent_posts() {
    assert_break_fails_only(
        Check::RecentPosts,
        "probe-recent",
        "page-showcase.html",
        "{% if recent_posts %}",
        "{% if recent_posts and false %}",
    );
}
