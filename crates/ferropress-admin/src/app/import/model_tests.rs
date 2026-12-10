use super::*;
use crate::api::ImportTally;

fn job(dry_run: bool) -> ImportJob {
    ImportJob {
        dry_run,
        ..ImportJob::default()
    }
}

#[test]
fn holds_names_what_the_export_has_and_skips_what_it_hasnt() {
    let c = ExportCounts {
        authors: 1,
        posts: 48,
        media: 1,
        terms: 60,
        ..ExportCounts::default()
    };
    assert_eq!(
        holds(&c),
        [
            (1, "author"),
            (48, "posts"),
            (1, "image or file"),
            (60, "categories and tags")
        ]
    );
}

#[test]
fn the_bar_fills_steps_before_the_current_one() {
    let p = ImportProgress {
        step: "media".to_owned(),
        step_number: 3,
        steps: 7,
        done: 14,
        total: 32,
        ..ImportProgress::default()
    };
    assert_eq!(step_fill(&p, 0), 100);
    assert_eq!(step_fill(&p, 1), 100);
    assert_eq!(step_fill(&p, 2), 43);
    assert_eq!(step_fill(&p, 3), 0);
    assert_eq!(run_count(&p), "Images: 14 of 32");
    let empty = ImportProgress {
        step: "menus".to_owned(),
        step_number: 6,
        ..ImportProgress::default()
    };
    assert_eq!(step_fill(&empty, 5), 0, "a step with nothing to do");
    assert_eq!(run_count(&empty), "Menus");
    assert_eq!(run_count(&ImportProgress::default()), "Reading the export");
}

#[test]
fn the_verdict_says_whether_anything_changed() {
    let mut r = ImportResult {
        warnings: 41,
        notes: 1,
        ..ImportResult::default()
    };
    assert_eq!(verdict_title(&job(true), &r), "The dry run");
    assert_eq!(
        verdict_line(&job(true), &r),
        "Nothing was changed; this is what an import would do. No errors, 41 warnings, 1 note."
    );
    r.wrote = true;
    assert_eq!(verdict_title(&job(false), &r), "Imported");
    assert!(verdict_line(&job(false), &r).starts_with("The site now has"));
    r.wrote = false;
    assert_eq!(verdict_title(&job(false), &r), "Already up to date");
    assert!(verdict_line(&job(false), &r).starts_with("Nothing needed changing"));
    r.stopped = true;
    assert_eq!(verdict_title(&job(false), &r), "Nothing was imported");
}

#[test]
fn the_tally_puts_known_kinds_first_and_adopted_with_unchanged() {
    let mut r = ImportResult::default();
    let t = |created, unchanged, adopted| ImportTally {
        created,
        unchanged,
        adopted,
        ..ImportTally::default()
    };
    r.tally.insert("post".to_owned(), t(3, 1, 2));
    r.tally.insert("author".to_owned(), t(2, 0, 0));
    r.tally.insert("nav_thing".to_owned(), t(1, 0, 0));
    let rows = tally_rows(&r);
    assert_eq!(rows[0].0, "Authors");
    assert_eq!(rows[1], ("Posts".to_owned(), [3, 0, 3, 0, 0, 0]));
    assert_eq!(rows[2].0, "nav thing");
}

#[test]
fn a_report_opens_on_its_most_serious_level() {
    let mut r = ImportResult::default();
    assert_eq!(first_level(&r), "warning", "nothing to show: warnings");
    r.notes = 2;
    assert_eq!(first_level(&r), "note");
    r.warnings = 1;
    assert_eq!(first_level(&r), "warning");
    r.errors = 1;
    assert_eq!(first_level(&r), "error");
}

#[test]
fn a_denial_reads_as_a_sentence_with_its_capability() {
    let d = NotPermitted {
        kind: "author".to_owned(),
        capability: "manage_users".to_owned(),
        what: "matching or creating its account".to_owned(),
        count: 2,
    };
    assert_eq!(
        denial_line(&d),
        (
            "Authors (2): matching or creating its account".to_owned(),
            "manage_users".to_owned()
        )
    );
}

#[test]
fn the_source_line_drops_what_is_missing() {
    assert_eq!(
        source_line("Blog", "https://a.example"),
        "Blog \u{b7} https://a.example"
    );
    assert_eq!(source_line("", "https://a.example"), "https://a.example");
    assert_eq!(source_line(" ", ""), "");
    assert_eq!(subject_ref("menu_item", Some(4)), "menu item 4");
    assert_eq!(subject_ref("site", None), "site");
}

#[test]
fn the_denial_banner_matches_what_the_run_did() {
    let mut r = ImportResult::default();
    let mut j = job(false);
    assert_eq!(denial_banner(&j, &r), None, "nothing refused: no banner");
    r.not_permitted.push(NotPermitted::default());
    r.stopped = true;
    assert_eq!(
        denial_banner(&j, &r).unwrap().action,
        Some("Import the rest")
    );
    r.stopped = false;
    j.dry_run = true;
    let dry = denial_banner(&j, &r).unwrap();
    assert!(dry.title.starts_with("An import would stop"));
    assert_eq!(dry.action, Some("Dry run the rest"));
    j.skip_not_permitted = true;
    assert_eq!(
        denial_banner(&j, &r).unwrap().action,
        None,
        "already left out"
    );
}
