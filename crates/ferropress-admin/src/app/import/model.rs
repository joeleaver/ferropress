//! The Import screen's words and rules, kept pure so they are unit-tested: what an
//! export holds, how far a run has got, what the report says.

use crate::api::{ExportCounts, ImportJob, ImportProgress, ImportResult, NotPermitted};

/// The steps a run goes through, in order, as the server names them, with their words.
pub(super) const STEPS: [(&str, &str); 7] = [
    ("authors", "Authors"),
    ("terms", "Categories and tags"),
    ("media", "Images"),
    ("entries", "Posts and pages"),
    ("comments", "Comments"),
    ("menus", "Menus"),
    ("redirects", "Redirects"),
];

/// The tally's rows, in the order a reader expects them. A kind the server adds
/// later still shows, after these, under its own name.
const KINDS: [(&str, &str); 10] = [
    ("author", "Authors"),
    ("term", "Categories and tags"),
    ("media", "Images and files"),
    ("post", "Posts"),
    ("page", "Pages"),
    ("comment", "Comments"),
    ("menu", "Menus"),
    ("redirect", "Redirects"),
    ("other", "Other content"),
    ("site", "The site"),
];

/// The role a new author's account gets, by default.
pub(super) const DEFAULT_ROLE: &str = "author";

/// The roles a new author may get, with their words.
pub(super) const ROLES: [(&str, &str); 4] = [
    ("contributor", "Contributor"),
    ("author", "Author"),
    ("editor", "Editor"),
    ("administrator", "Administrator"),
];

/// The finding levels, as tabs: errors, warnings, notes.
pub(super) const LEVELS: [(&str, &str); 3] = [
    ("error", "Errors"),
    ("warning", "Warnings"),
    ("note", "Notes"),
];

/// How many findings a page shows.
pub(super) const PAGE: usize = 25;

/// "48 posts", "1 image or file": what an export holds, leaving out what it hasn't.
pub(super) fn holds(c: &ExportCounts) -> Vec<(usize, &'static str)> {
    [
        (c.authors, "author", "authors"),
        (c.posts, "post", "posts"),
        (c.pages, "page", "pages"),
        (c.media, "image or file", "images and files"),
        (c.comments, "comment", "comments"),
        (c.terms, "category or tag", "categories and tags"),
        (c.menus, "menu", "menus"),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| (n, if n == 1 { one } else { many }))
    .collect()
}

/// The export's title and the site it came from, as one line.
pub(super) fn source_line(title: &str, site_url: &str) -> String {
    match (title.trim(), site_url.trim()) {
        ("", "") => String::new(),
        (t, "") => t.to_owned(),
        ("", u) => u.to_owned(),
        (t, u) => format!("{t} \u{b7} {u}"),
    }
}

/// The step's words, or the server's name for one this screen doesn't know.
pub(super) fn step_label(step: &str) -> String {
    STEPS
        .iter()
        .find(|(name, _)| *name == step)
        .map_or_else(|| step.to_owned(), |(_, label)| (*label).to_owned())
}

/// How much of step `index` (0-based) is done, as a percentage of its bar.
pub(super) fn step_fill(p: &ImportProgress, index: usize) -> u32 {
    let number = index + 1;
    if p.step_number > number {
        100
    } else if p.step_number < number || p.total == 0 {
        0
    } else {
        // `done` never passes `total`, but a bar never overflows its box either.
        (p.done.min(p.total) * 100 / p.total) as u32
    }
}

/// The line over the bar: "Checking what your role allows…", "Importing…".
pub(super) fn run_title(job: &ImportJob) -> &'static str {
    if job.progress.checking {
        "Checking what your role allows\u{2026}"
    } else if job.dry_run {
        "Dry run\u{2026}"
    } else {
        "Importing\u{2026}"
    }
}

/// "Images: 14 of 32", or the step's name alone before it has counted anything.
pub(super) fn run_count(p: &ImportProgress) -> String {
    if p.step.is_empty() {
        "Reading the export".to_owned()
    } else if p.total == 0 {
        step_label(&p.step)
    } else {
        format!("{}: {} of {}", step_label(&p.step), p.done, p.total)
    }
}

/// The report's heading.
pub(super) fn verdict_title(job: &ImportJob, result: &ImportResult) -> &'static str {
    if result.stopped {
        "Nothing was imported"
    } else if job.dry_run {
        "The dry run"
    } else if result.wrote {
        "Imported"
    } else {
        "Already up to date"
    }
}

/// The report's first line: what changed, and how many findings of each level.
pub(super) fn verdict_line(job: &ImportJob, result: &ImportResult) -> String {
    let changed = if result.stopped {
        "Nothing was changed."
    } else if job.dry_run {
        "Nothing was changed; this is what an import would do."
    } else if result.wrote {
        "The site now has what the export holds."
    } else {
        "Nothing needed changing: the site already had all of it."
    };
    let counts = format!(
        "{}, {}, {}.",
        counted(result.errors, "error", "errors"),
        counted(result.warnings, "warning", "warnings"),
        counted(result.notes, "note", "notes"),
    );
    // A sentence of its own, so it starts with a capital ("No errors").
    let mut chars = counts.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    format!(
        "{changed} {}{}",
        first.map(String::from).unwrap_or_default(),
        chars.as_str()
    )
}

fn counted(n: usize, one: &str, many: &str) -> String {
    match n {
        0 => format!("no {many}"),
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

/// The banner over a report whose run met things the user's role may not do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct DenialBanner {
    pub(super) title: &'static str,
    pub(super) lead: &'static str,
    /// The button that runs it again leaving those things out, if that is still to do.
    pub(super) action: Option<&'static str>,
}

/// The banner for `result`'s denials (none without any). An import stops before
/// writing; a dry run says the import would; a run that left them out says so, with
/// no button.
pub(super) fn denial_banner(job: &ImportJob, result: &ImportResult) -> Option<DenialBanner> {
    if result.not_permitted.is_empty() {
        return None;
    }
    let lead = "This export needs some things your role may not do:";
    Some(if job.skip_not_permitted {
        DenialBanner {
            title: "Left out: what your role may not do",
            lead: "These were not imported; someone whose role may do them can run it again:",
            action: None,
        }
    } else if job.dry_run {
        DenialBanner {
            title: "An import would stop here: your role can\u{2019}t do all of it",
            lead,
            action: Some("Dry run the rest"),
        }
    } else {
        DenialBanner {
            title: "Nothing was imported: your role can\u{2019}t do all of it",
            lead,
            action: Some("Import the rest"),
        }
    })
}

/// One line of the stop banner, "Authors (2): matching or creating its account", and
/// the capability it needs.
pub(super) fn denial_line(d: &NotPermitted) -> (String, String) {
    (
        format!("{} ({}): {}", kind_label(&d.kind), d.count, d.what),
        d.capability.clone(),
    )
}

/// The tally's row name for a kind.
pub(super) fn kind_label(kind: &str) -> String {
    KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or_else(|| kind.replace('_', " "), |(_, label)| (*label).to_owned())
}

/// The tally's rows, known kinds first in their order, then any others by name.
pub(super) fn tally_rows(result: &ImportResult) -> Vec<(String, [usize; 6])> {
    let mut kinds: Vec<&String> = result.tally.keys().collect();
    let rank = |k: &str| {
        KINDS
            .iter()
            .position(|(known, _)| *known == k)
            .unwrap_or(KINDS.len())
    };
    kinds.sort_by_key(|k| (rank(k), (*k).clone()));
    kinds
        .into_iter()
        .map(|k| {
            let t = &result.tally[k];
            (
                kind_label(k),
                // Adopted: an object already here, matched to its export entry
                // without a change, so it reads as unchanged.
                [
                    t.created,
                    t.updated,
                    t.unchanged + t.adopted,
                    t.conflicts,
                    t.failed,
                    t.skipped,
                ],
            )
        })
        .collect()
}

/// How many findings `result` has of `level`.
pub(super) fn level_count(result: &ImportResult, level: &str) -> usize {
    match level {
        "error" => result.errors,
        "warning" => result.warnings,
        "note" => result.notes,
        _ => result.errors + result.warnings + result.notes,
    }
}

/// The tab a report opens on: the most serious level it has.
pub(super) fn first_level(result: &ImportResult) -> &'static str {
    LEVELS
        .iter()
        .map(|(level, _)| *level)
        .find(|level| level_count(result, level) > 0)
        .unwrap_or("warning")
}

/// The badge word for a finding's level.
pub(super) fn level_word(level: &str) -> &'static str {
    match level {
        "error" => "Error",
        "warning" => "Warning",
        _ => "Note",
    }
}

/// "post 555": the finding's subject as WordPress knew it.
pub(super) fn subject_ref(kind: &str, wp_id: Option<u64>) -> String {
    match wp_id {
        Some(id) => format!("{} {id}", kind.replace('_', " ")),
        None => kind.replace('_', " "),
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
