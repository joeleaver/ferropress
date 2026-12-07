//! The `theme` subcommands' output: plain text for a person at a shell, one fact per line
//! (`key: value`), so a script can also `grep` it.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use ferropress_serve::themes::stored::{
    Draft, LineageStatus, LocalFiles, LocalThemes, Origin, PendingRebase, Revision, ThemeExport,
    ThemeState, ThemeStatus, WrittenInto,
};

/// What `theme status` shows for one stored theme.
pub(crate) struct StatusReport<'a> {
    pub state: &'a ThemeState,
    /// `None` only if the state vanished between the reads.
    pub status: Option<ThemeStatus>,
    pub pending: Option<PendingRebase>,
    pub draft: Option<Draft>,
}

/// One theme's status block.
pub(crate) fn status(report: &StatusReport<'_>) -> Result<String> {
    let state = report.state;
    let mut out = format!("{} ({})\n", state.theme_id, state.name);
    let kind = match state.origin {
        Origin::Files => "files",
        Origin::Store => "store-owned",
    };
    line(&mut out, "kind", kind);
    if let Some(at) = state.deleted_at {
        line(&mut out, "deleted", &timestamp(at));
    }
    line(&mut out, "live", &format!("revision {}", state.live));
    let Some(status) = &report.status else {
        line(
            &mut out,
            "status",
            "unknown (the theme changed while it was read)",
        );
        out.push('\n');
        return Ok(out);
    };
    line(
        &mut out,
        "customized",
        if status.customized { "yes" } else { "no" },
    );
    let base = match (status.lineage, &report.pending) {
        (None, _) => "none (a store-owned theme has no files to rebase onto)".to_owned(),
        (Some(LineageStatus::Current), _) => {
            format!("current (newest files {})", state.newest_base)
        }
        (Some(LineageStatus::Behind), _) => format!(
            "behind: the newest files {} are not rebased onto yet",
            state.newest_base
        ),
        (Some(LineageStatus::Conflict), Some(pending)) => format!(
            "rebase pending from {} onto the newest files {}",
            pending.from_base, pending.onto
        ),
        (Some(LineageStatus::Conflict), None) => "rebase pending".to_owned(),
    };
    line(&mut out, "base", &base);
    if let Some(local) = &status.local {
        line(&mut out, "themes dir", &local_files(local));
    }
    if let Some(pending) = &report.pending {
        let conflicts: Vec<&str> = pending
            .conflicts()
            .iter()
            .map(|c| c.path.as_str())
            .collect();
        line(&mut out, "conflicts", &list(&conflicts));
        if !pending.older_versions.is_empty() {
            let older: Vec<&str> = pending.older_versions.iter().map(String::as_str).collect();
            line(&mut out, "older versions", &list(&older));
        }
        if !pending.rejected.is_empty() {
            line(
                &mut out,
                "held by the gate",
                &format!("{} error(s)", pending.rejected.len()),
            );
        }
    } else {
        line(&mut out, "conflicts", "none");
    }
    let draft = match &report.draft {
        None => "none".to_owned(),
        Some(draft) => {
            let conflicts = draft.open_conflicts()?;
            let paths: Vec<&str> = conflicts.iter().map(|c| c.path.as_str()).collect();
            let mut text = format!(
                "version {}, from revision {}",
                draft.version, draft.from_revision
            );
            if !paths.is_empty() {
                let _ = write!(text, ", unresolved conflicts: {}", paths.join(", "));
            }
            text
        }
    };
    line(&mut out, "draft", &draft);
    out.push('\n');
    Ok(out)
}

/// The folders of the themes dir whose theme has no stored lineage (`stored` lists the ids
/// that have one).
pub(crate) fn unrecorded(local: &LocalThemes, stored: &[&str]) -> String {
    local
        .theme_ids()
        .filter(|id| !stored.contains(id))
        .map(unrecorded_one)
        .collect()
}

/// A folder of the themes dir whose theme has no stored lineage yet.
pub(crate) fn unrecorded_one(theme_id: &str) -> String {
    format!(
        "{theme_id}\n  kind: files\n  status: not recorded yet (the server records it when it \
         boots with this folder)\n\n"
    )
}

/// A theme whose state row this binary cannot read.
pub(crate) fn unreadable(theme_id: &str) -> String {
    let id = if theme_id.is_empty() {
        "(unknown id)"
    } else {
        theme_id
    };
    format!("{id}\n  status: unreadable (written by a newer Ferropress?)\n\n")
}

/// `theme history`'s text: the newest revisions first, the live one marked.
pub(crate) fn history(state: &ThemeState, revisions: &[Revision]) -> String {
    let mut out = format!(
        "{} ({}): live revision {} of {}\n",
        state.theme_id, state.name, state.live, state.head
    );
    for r in revisions {
        let live = if r.number == state.live {
            "  [live]"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "\nr{} {} {} by {}{live}",
            r.number,
            timestamp(r.created_at),
            r.source.as_str(),
            author(r)
        );
        if !r.message.is_empty() {
            // Continuation lines are indented, so every line still starts with its key or
            // with the revision's own `r<n>`.
            let message = r.message.trim_end().replace('\n', "\n    ");
            let _ = writeln!(out, "  message: {message}");
        }
        if r.reverted_to != 0 {
            let mode = r.revert_mode.map_or("", |m| m.as_str());
            let _ = writeln!(out, "  reverted to: r{} {mode}", r.reverted_to);
        }
        if let Some(merged) = r.deploy.as_ref().and_then(|d| d["merged"].as_bool()) {
            let how = if merged {
                "merged with live edits"
            } else {
                "the files as deployed"
            };
            let _ = writeln!(out, "  deploy: {how}");
        }
        let base = if r.base_hash.is_empty() {
            "none"
        } else {
            &r.base_hash
        };
        let _ = writeln!(out, "  tree: {}\n  base: {base}", r.tree_hash);
        for (label, paths) in [
            ("added", &r.changes.added),
            ("modified", &r.changes.modified),
            ("deleted", &r.changes.deleted),
        ] {
            if !paths.is_empty() {
                let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
                let _ = writeln!(out, "  {label}: {}", paths.join(", "));
            }
        }
    }
    out
}

/// What `theme export --patch` wrote, for standard error.
pub(crate) fn patch_summary(export: &ThemeExport, file: &Path) -> String {
    let to = if file == Path::new("-") {
        "standard output".to_owned()
    } else {
        file.display().to_string()
    };
    if export.is_empty() {
        return format!(
            "{}: nothing to export, the live tree equals its base {}; wrote an empty patch to {to}\n",
            export.theme_id, export.base_hash
        );
    }
    let mut out = format!(
        "{}: wrote the changes of {} file(s) against base {} to {to}\n",
        export.theme_id,
        export.files.len(),
        export.base_hash
    );
    for file in export.files.iter().filter(|f| !f.in_patch) {
        let _ = writeln!(
            out,
            "  {} is binary and not in the patch ({}): export it with --into",
            file.path,
            file.status.as_str()
        );
    }
    out
}

/// What `theme export --into` did.
pub(crate) fn into_summary(export: &ThemeExport, dir: &Path, done: &WrittenInto) -> String {
    if export.is_empty() {
        return format!(
            "{}: nothing to export, {} already holds the live tree\n",
            export.theme_id,
            dir.display()
        );
    }
    let mut out = format!(
        "{}: wrote {} file(s) and removed {} in {}; it now holds the live tree {}\n",
        export.theme_id,
        done.written.len(),
        done.removed.len(),
        dir.display(),
        export.tree_hash
    );
    for path in &done.written {
        let _ = writeln!(out, "  wrote {path}");
    }
    for path in &done.removed {
        let _ = writeln!(out, "  removed {path}");
    }
    out
}

fn local_files(local: &LocalFiles) -> String {
    match local {
        LocalFiles::Newest => "the newest files".to_owned(),
        LocalFiles::Older { base_hash } => format!("older files {base_hash}"),
        LocalFiles::Missing => "no folder for this theme".to_owned(),
        LocalFiles::FailsToLoad { error } => format!("the folder fails to load: {error}"),
        LocalFiles::ShadowedByStore { dir } => format!(
            "{} has this store-owned theme's id, so it is skipped",
            dir.display()
        ),
    }
}

fn author(r: &Revision) -> String {
    let who = if r.author_name.is_empty() {
        "the system".to_owned()
    } else {
        r.author_name.clone()
    };
    match r.token() {
        Some(token) => format!("{who} (API token {})", token.hint),
        None => who,
    }
}

fn list(items: &[&str]) -> String {
    if items.is_empty() {
        "none".to_owned()
    } else {
        items.join(", ")
    }
}

fn line(out: &mut String, key: &str, value: &str) {
    let _ = writeln!(out, "  {key}: {value}");
}

/// Epoch milliseconds as RFC 3339 in UTC, to the second (`2026-12-07T14:05:09Z`).
fn timestamp(ms: i64) -> String {
    OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_else(|| format!("{ms} ms since the epoch"))
}
