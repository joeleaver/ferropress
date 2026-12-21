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
    };
    assert_eq!(step_fill(&p, 0), 100);
    assert_eq!(step_fill(&p, 1), 100);
    assert_eq!(step_fill(&p, 2), 43);
    assert_eq!(step_fill(&p, 3), 0);
    assert_eq!(run_count(&p), "Images and files: 14 of 32");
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
fn a_cancelled_run_says_so_and_what_it_leaves() {
    let r = ImportResult::default();
    let mut j = job(false);
    j.status = "cancelled".to_owned();
    j.cancelled_by = Some("jane".to_owned());
    assert_eq!(verdict_title(&j, &r), "Import cancelled");
    assert!(
        verdict_line(&j, &r)
            .starts_with("jane cancelled it before it finished: what it imported stays"),
        "{}",
        verdict_line(&j, &r)
    );
    j.dry_run = true;
    assert_eq!(verdict_title(&j, &r), "Dry run cancelled");
    assert!(verdict_line(&j, &r).contains("nothing was changed"));
}

#[test]
fn a_running_job_says_whose_it_is_and_when_it_is_stopping() {
    let mut j = job(false);
    j.started_by = "jane".to_owned();
    j.upload.name = "blog.xml".to_owned();
    assert_eq!(run_title(&j, Some("jane")), "Importing\u{2026}");
    assert!(is_mine(&j, Some("jane")));
    assert!(!is_mine(&j, Some("joe")));
    assert!(!is_mine(&j, None));
    assert_eq!(run_title(&j, Some("joe")), "jane is importing blog.xml");
    assert!(busy_line(&j).contains("Wait for this one to finish, or cancel it"));
    j.dry_run = true;
    assert_eq!(
        run_title(&j, Some("joe")),
        "jane is running a dry run of blog.xml"
    );
    j.cancelled_by = Some("joe".to_owned());
    assert_eq!(
        run_title(&j, Some("jane")),
        "Cancelling the dry run\u{2026}"
    );
    assert!(busy_line(&j).starts_with("joe cancelled it"));
}
