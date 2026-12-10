//! The history screen's rules, as plain data: how a revision's source and author
//! read, which rows are ticked for a compare, and what a revert to a revision
//! asks and sends. Pure, so tested here.

use crate::api::themes::{Issue, Rev, RevertTo};

/// A source's label and tag classes.
pub(crate) fn source_tag(source: &str) -> (&'static str, &'static str) {
    match source {
        "mcp" => ("MCP", "tag src--mcp"),
        "cli" => ("CLI", "tag src--cli"),
        "deploy" => ("Deploy", "tag src--deploy"),
        "revert" => ("Revert", "tag src--revert"),
        "fork" => ("Fork", "tag src--fork"),
        "import" => ("Import", "tag src--import"),
        _ => ("Admin", "tag src--admin"),
    }
}

/// The small print beside a source tag: what a deploy or a revert did.
pub(crate) fn source_note(rev: &Rev) -> Option<String> {
    match rev.source.as_str() {
        "deploy" if rev.deploy.as_ref().is_some_and(|d| d.merged) => {
            Some("merged with live edits".to_owned())
        }
        "revert" => rev.reverted_to.map(|to| match rev.revert_mode.as_deref() {
            Some("edits_only") => format!("to r{to}, kept newer files"),
            Some("exact") => format!("to exactly r{to}"),
            _ => format!("to r{to}"),
        }),
        "fork" => rev.forked_from.as_ref().map(|from| match from.number {
            0 => format!("of {}, built in", from.label()),
            n => format!("of {} r{n}", from.label()),
        }),
        _ => None,
    }
}

/// Who made a revision, and the small print under it: the token an agent used,
/// or for a deploy the files' tree.
pub(crate) fn who(rev: &Rev) -> (String, Option<String>) {
    let name = rev.author.clone().unwrap_or_else(|| "System".to_owned());
    let small = if let Some(token) = &rev.via_token {
        Some(match &token.name {
            Some(n) if !n.is_empty() => format!("{n} \u{00B7} {}\u{2026}", token.hint),
            _ => format!("{}\u{2026}", token.hint),
        })
    } else if rev.source == "deploy" {
        rev.deploy
            .as_ref()
            .map(|d| format!("files tree {}\u{2026}", short_hash(&d.base_hash)))
    } else {
        None
    };
    (name, small)
}

/// The first four hex digits of a hash (after any `sha256:` prefix), as the
/// screens abbreviate it.
pub(crate) fn short_hash(hash: &str) -> String {
    let hex = hash.rsplit(':').next().unwrap_or(hash);
    hex.chars().take(4).collect()
}

/// Tick or untick row `n` for a compare. At most two stay ticked: ticking a
/// third drops the one ticked first.
pub(crate) fn toggle_pick(picked: &mut Vec<u64>, n: u64) {
    if let Some(i) = picked.iter().position(|p| *p == n) {
        picked.remove(i);
    } else {
        picked.push(n);
        if picked.len() > 2 {
            picked.remove(0);
        }
    }
}

/// The two ticked revisions, older first, once two are ticked.
pub(crate) fn compare_pair(picked: &[u64]) -> Option<(u64, u64)> {
    match picked {
        [a, b] => Some((*a.min(b), *a.max(b))),
        _ => None,
    }
}

/// Whether a revert to `target` must say which files it sits on: it must when
/// the revision was published on files older than the newest (the server
/// refuses it without a `mode` then).
pub(crate) fn needs_mode(target: &Rev, newest_base: &str) -> bool {
    !newest_base.is_empty() && target.base_hash != newest_base
}

/// The revisions a revert to `target` undoes in "edits only" mode: those after
/// it, up to live, that were edits rather than deploys (a deploy's files stay).
/// Newest first, as the timeline lists them.
pub(crate) fn edits_undone(revisions: &[Rev], target: u64, live: u64) -> Vec<u64> {
    revisions
        .iter()
        .filter(|r| r.number > target && r.number <= live && r.source != "deploy")
        .map(|r| r.number)
        .collect()
}

/// What an "edits only" revert to `target` changes: each path the undone
/// revisions touched, with the revisions that touched it (oldest first), in
/// path order. The server has no preview of this mode; the paths are what the
/// timeline knows.
pub(crate) fn undone_paths(revisions: &[Rev], target: u64, live: u64) -> Vec<(String, Vec<u64>)> {
    let undone = edits_undone(revisions, target, live);
    let mut paths: Vec<(String, Vec<u64>)> = Vec::new();
    for rev in revisions.iter().filter(|r| undone.contains(&r.number)) {
        for (path, _) in rev.changes.entries() {
            match paths.iter_mut().find(|(p, _)| *p == path) {
                Some((_, by)) => by.push(rev.number),
                None => paths.push((path, vec![rev.number])),
            }
        }
    }
    for (_, by) in &mut paths {
        by.sort_unstable();
    }
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    paths
}

/// The newest deploy after `target` (the files a revert would leave behind in
/// "exact" mode), if the timeline shows one.
pub(crate) fn newer_deploy(revisions: &[Rev], target: u64) -> Option<&Rev> {
    revisions
        .iter()
        .filter(|r| r.number > target && r.source == "deploy")
        .max_by_key(|r| r.number)
}

/// "r33, r35 and r36".
pub(crate) fn list_revisions(numbers: &[u64]) -> String {
    let mut sorted = numbers.to_vec();
    sorted.sort_unstable();
    let names: Vec<String> = sorted.iter().map(|n| format!("r{n}")).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a revert leaves in history: the revisions after its target, up to
/// live. Nothing after it (reverting to live itself): nothing to say.
pub(crate) fn kept_in_history(first: u64, live: u64) -> String {
    if first > live {
        String::new()
    } else if first == live {
        format!("r{live} stays in history.")
    } else {
        format!("r{first} to r{live} stay in history.")
    }
}

/// How a revert sits on its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RevertMode {
    /// Keep the newest files and undo only the edits since the revision.
    EditsOnly,
    /// Go back to exactly the revision, files included.
    Exact,
}

impl RevertMode {
    fn wire(self) -> &'static str {
        match self {
            RevertMode::EditsOnly => "edits_only",
            RevertMode::Exact => "exact",
        }
    }
}

/// The revert request: the mode only when the revision needs one, the message
/// only when it isn't blank, into the draft when asked.
pub(crate) fn revert_body(
    target: u64,
    mode: Option<RevertMode>,
    message: &str,
    into_draft: bool,
) -> RevertTo {
    let message = message.trim();
    RevertTo {
        to: target,
        mode: mode.map(|m| m.wire().to_owned()),
        message: (!message.is_empty()).then(|| message.to_owned()),
        into_draft,
    }
}

/// The message a revert dialog starts with.
pub(crate) fn default_revert_message(target: u64) -> String {
    format!("Reverted to r{target}")
}

/// "2 errors, 1 warning", "No errors", for a validation's problems.
pub(crate) fn problems_summary(problems: &[Issue]) -> String {
    let errors = problems.iter().filter(|p| p.is_error()).count();
    let warnings = problems.len() - errors;
    let plural = |n: usize, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    match (errors, warnings) {
        (0, 0) => "No problems".to_owned(),
        (0, w) => format!("No errors, {}", plural(w, "warning")),
        (e, 0) => plural(e, "error"),
        (e, w) => format!("{}, {}", plural(e, "error"), plural(w, "warning")),
    }
}

/// Where a problem points: `path:line`, `path`, or the page it broke.
pub(crate) fn problem_where(issue: &Issue) -> String {
    match (&issue.path, issue.line, &issue.page) {
        (Some(path), Some(line), _) => format!("{path}:{line}"),
        (Some(path), None, _) => path.clone(),
        (None, _, Some(page)) => page.clone(),
        (None, _, None) => "the theme".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::themes::{Changes, DeployInfo, ForkedFrom, TokenRef};

    #[test]
    fn what_a_revert_keeps_in_history_reads_for_one_and_for_many() {
        assert_eq!(kept_in_history(2, 2), "r2 stays in history.");
        assert_eq!(kept_in_history(33, 36), "r33 to r36 stay in history.");
        assert_eq!(kept_in_history(5, 4), "");
    }

    #[test]
    fn an_edits_only_revert_lists_the_paths_the_undone_edits_touched() {
        let edit = |n: u64, paths: &[&str]| Rev {
            number: n,
            source: "admin".into(),
            changes: Changes {
                modified: paths.iter().map(|p| p.to_string()).collect(),
                ..Changes::default()
            },
            ..Rev::default()
        };
        let mut deploy = edit(34, &["base.html"]);
        deploy.source = "deploy".into();
        let revisions = vec![
            edit(36, &["site.css", "card.html"]),
            edit(35, &["post.html"]),
            deploy,
            edit(33, &["site.css"]),
            edit(32, &["print.css"]),
        ];
        assert_eq!(
            undone_paths(&revisions, 32, 36),
            vec![
                ("card.html".to_owned(), vec![36]),
                ("post.html".to_owned(), vec![35]),
                ("site.css".to_owned(), vec![33, 36]),
            ]
        );
    }

    fn rev(number: u64, source: &str) -> Rev {
        Rev {
            number,
            source: source.to_owned(),
            ..Rev::default()
        }
    }

    #[test]
    fn sources_read_as_the_mockup_tags_them() {
        assert_eq!(source_tag("admin"), ("Admin", "tag src--admin"));
        assert_eq!(source_tag("mcp").0, "MCP");
        assert_eq!(source_tag("cli").0, "CLI");
        assert_eq!(source_tag("deploy").1, "tag src--deploy");
        assert_eq!(source_tag("import"), ("Import", "tag src--import"));
        let mut r = rev(5, "revert");
        r.reverted_to = Some(2);
        r.revert_mode = Some("edits_only".into());
        assert_eq!(source_note(&r).as_deref(), Some("to r2, kept newer files"));
        let mut d = rev(3, "deploy");
        d.deploy = Some(DeployInfo {
            base_hash: "sha256:c07a5e19".into(),
            merged: true,
            ..DeployInfo::default()
        });
        assert_eq!(source_note(&d).as_deref(), Some("merged with live edits"));
        assert_eq!(
            who(&d),
            ("System".into(), Some("files tree c07a\u{2026}".into()))
        );
    }

    #[test]
    fn a_forks_first_revision_names_where_it_came_from() {
        let mut r = rev(1, "fork");
        r.forked_from = Some(ForkedFrom {
            theme_id: "big-and-bold".into(),
            name: "Big and Bold".into(),
            number: 30,
            ..ForkedFrom::default()
        });
        assert_eq!(source_note(&r).as_deref(), Some("of Big and Bold r30"));
        r.forked_from = Some(ForkedFrom {
            theme_id: "letterpress".into(),
            ..ForkedFrom::default()
        });
        assert_eq!(source_note(&r).as_deref(), Some("of letterpress, built in"));
    }

    #[test]
    fn an_agents_revision_names_its_token() {
        let mut r = rev(36, "mcp");
        r.author = Some("jane".into());
        r.via_token = Some(TokenRef {
            id: 1,
            hint: "fpat_k3J9".into(),
            name: Some("laptop agent".into()),
        });
        assert_eq!(
            who(&r),
            (
                "jane".into(),
                Some("laptop agent \u{00B7} fpat_k3J9\u{2026}".into())
            )
        );
    }

    #[test]
    fn at_most_two_rows_stay_ticked() {
        let mut picked = Vec::new();
        toggle_pick(&mut picked, 36);
        assert_eq!(compare_pair(&picked), None);
        toggle_pick(&mut picked, 32);
        assert_eq!(compare_pair(&picked), Some((32, 36)));
        toggle_pick(&mut picked, 30);
        assert_eq!(picked, vec![32, 30]);
        toggle_pick(&mut picked, 32);
        assert_eq!(picked, vec![30]);
    }

    #[test]
    fn a_revert_asks_for_a_mode_only_off_the_newest_files() {
        let mut target = rev(32, "admin");
        target.base_hash = "old".into();
        assert!(needs_mode(&target, "new"));
        assert!(!needs_mode(&target, "old"));
        let timeline = [
            rev(36, "mcp"),
            rev(35, "admin"),
            rev(34, "deploy"),
            rev(33, "admin"),
            rev(32, "admin"),
        ];
        assert_eq!(edits_undone(&timeline, 32, 36), vec![36, 35, 33]);
        assert_eq!(list_revisions(&[36, 35, 33]), "r33, r35 and r36");
        assert_eq!(list_revisions(&[4]), "r4");
        assert_eq!(newer_deploy(&timeline, 32).map(|r| r.number), Some(34));
        assert_eq!(newer_deploy(&timeline, 34).map(|r| r.number), None);
    }

    #[test]
    fn the_revert_body_carries_only_what_applies() {
        let body = revert_body(32, Some(RevertMode::EditsOnly), "  ", false);
        assert_eq!(body.mode.as_deref(), Some("edits_only"));
        assert_eq!(body.message, None);
        let body = revert_body(35, None, default_revert_message(35).as_str(), true);
        assert_eq!(body.mode, None);
        assert_eq!(body.message.as_deref(), Some("Reverted to r35"));
        assert!(body.into_draft);
        assert_eq!(
            revert_body(1, Some(RevertMode::Exact), "x", false)
                .mode
                .as_deref(),
            Some("exact")
        );
    }

    #[test]
    fn problems_summarise_and_point_at_their_place() {
        let issue = |severity: &str, path: Option<&str>, line: Option<usize>| Issue {
            severity: severity.into(),
            path: path.map(Into::into),
            line,
            ..Issue::default()
        };
        let problems = [
            issue("error", Some("a.html"), Some(18)),
            issue("error", None, None),
            issue("warning", Some("site.css"), None),
        ];
        assert_eq!(problems_summary(&problems), "2 errors, 1 warning");
        assert_eq!(problems_summary(&problems[2..]), "No errors, 1 warning");
        assert_eq!(problems_summary(&[]), "No problems");
        assert_eq!(problem_where(&problems[0]), "a.html:18");
        assert_eq!(problem_where(&problems[2]), "site.css");
        assert_eq!(problem_where(&problems[1]), "the theme");
        assert_eq!(short_hash("sha256:abcdef"), "abcd");
    }
}
