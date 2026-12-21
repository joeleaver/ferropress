//! The theme-editing validation gate and `[listing] terms` (#317): the gate runs the same
//! `term-chips` check as the external-theme checker, so a draft whose listing rows drop their
//! chips is refused unless it declares `[listing] terms = false`, and a draft that declares it
//! is refused while its rows still read their terms.

use super::theme_gate::{assert_clean, edited, example_tree, run, seeded_site};
use crate::themes::gate::{Severity, Step, StepStatus};

/// The example theme's chip list on a listing row.
const ROW_CHIPS: &str = r#"{% if post.terms %}<ul class="terms">{% for term in post.terms %}<li><a href="{{ term.href }}" class="term">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}"#;

/// The example theme with its listing rows' chip list removed, declaring `[listing] terms =
/// false` when `declare`.
fn without_row_chips(declare: bool) -> std::collections::BTreeMap<String, Vec<u8>> {
    let tree = edited(example_tree(), "home.html", |s| {
        assert!(s.contains(ROW_CHIPS), "home.html shows row chips");
        s.replace(ROW_CHIPS, "")
    });
    declaring(tree, declare)
}

fn declaring(
    tree: std::collections::BTreeMap<String, Vec<u8>>,
    declare: bool,
) -> std::collections::BTreeMap<String, Vec<u8>> {
    if !declare {
        return tree;
    }
    edited(tree, "theme.toml", |s| {
        s.replace("[menus]", "[listing]\nterms = false\n\n[menus]")
    })
}

/// The contract step's issues, which must all be `term-chips` errors on `home.html`.
fn assert_term_chips_errors(report: &crate::themes::gate::GateReport) {
    let contract = report.step(Step::Contract);
    assert_eq!(contract.status, StepStatus::Fail, "{contract:#?}");
    assert!(
        contract.issues.iter().all(|i| i.check == "term-chips"
            && i.severity == Severity::Error
            && i.path.as_deref() == Some("home.html")),
        "{:#?}",
        contract.issues
    );
    assert!(!report.passed());
}

#[tokio::test]
async fn a_draft_dropping_row_chips_is_refused_unless_it_declares_none() {
    let site = seeded_site().await;
    let report = run(&site, "minimal", example_tree(), without_row_chips(false)).await;
    assert_term_chips_errors(&report);

    let report = run(&site, "minimal", example_tree(), without_row_chips(true)).await;
    assert_clean(&report);
}

#[tokio::test]
async fn a_draft_declaring_no_row_terms_while_rows_show_chips_is_refused() {
    let site = seeded_site().await;
    let report = run(
        &site,
        "minimal",
        example_tree(),
        declaring(example_tree(), true),
    )
    .await;
    assert_term_chips_errors(&report);
}
