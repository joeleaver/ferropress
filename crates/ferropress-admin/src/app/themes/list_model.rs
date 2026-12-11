//! The theme list's rules, as plain data: what each row's kind tag, customized
//! line, status stamps and notes say, from the theme's summary, its live
//! revision and how many of its files differ from its files. Pure, so tested
//! here; `list.rs` draws them.

use super::files::count_files;
use super::timeline::short_hash;
use crate::api::themes::{Rev, ThemeSummary};

/// A row's kind tag: its label, classes, and the small print inside it.
pub(super) fn kind_tag(theme: &ThemeSummary) -> (&'static str, &'static str, String) {
    match theme.kind.as_str() {
        "built_in" => (
            "Built in",
            "tag tag--builtin",
            "comes with Ferropress".to_owned(),
        ),
        "store" => ("Store-owned", "tag tag--store", "no files".to_owned()),
        _ => (
            "File theme",
            "tag tag--file",
            format!("themes/{}", theme.id),
        ),
    }
}

/// The kind as a phrase on its own, as History's header gives it.
pub(super) fn kind_phrase(kind: &str) -> &'static str {
    match kind {
        "built_in" => "Built-in theme",
        "store" => "Theme kept in the site\u{2019}s store",
        _ => "File theme",
    }
}

/// Whether the theme is a file theme (it has files on disk, so a base).
pub(super) fn is_file_theme(theme: &ThemeSummary) -> bool {
    theme.kind == "files"
}

/// Whether the row offers Export: a customized file theme has changes to take to
/// git, and a store-owned theme (no files anywhere) can be downloaded whole, as a
/// zip another site imports, or as a patch onto an empty folder.
pub(super) fn exportable(theme: &ThemeSummary) -> bool {
    match theme.kind.as_str() {
        "files" => theme.customized,
        "store" => theme.live_revision.is_some(),
        _ => false,
    }
}

/// Whether the theme has no folder on this server, or one that doesn't load:
/// its store revision keeps serving and it can't be edited until it does.
pub(super) fn files_unusable(theme: &ThemeSummary) -> bool {
    theme
        .base
        .as_ref()
        .is_some_and(|b| matches!(b.this_server.as_str(), "missing" | "fails_to_load"))
}

/// The line beside the kind tag: how the theme differs from its files.
/// `differing` is how many files differ, once counted.
pub(super) fn customized_line(theme: &ThemeSummary, differing: Option<usize>) -> Customized {
    match theme.kind.as_str() {
        "built_in" => {
            Customized::Muted("Comes with Ferropress. Fork it to edit a copy.".to_owned())
        }
        "store" => match &theme.forked_from {
            Some(from) => Customized::Muted(format!("Forked from {from}")),
            // Only a zip import makes a store-owned theme that is no fork. The
            // kind tag already says it has no files.
            None => Customized::Muted("Imported from a zip".to_owned()),
        },
        _ if !theme.customized => Customized::Muted("Same as its files".to_owned()),
        _ => Customized::Link(match differing {
            Some(1) => "Customized: 1 file differs from the files".to_owned(),
            Some(n) => format!("Customized: {n} files differ from the files"),
            None => "Customized".to_owned(),
        }),
    }
}

/// The customized line: plain, or a link to the modified screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Customized {
    Muted(String),
    Link(String),
}

/// A status stamp: its words, classes and tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) text: String,
    pub(super) class: &'static str,
    pub(super) title: String,
}

pub(super) fn stamp(
    text: impl Into<String>,
    class: &'static str,
    title: impl Into<String>,
) -> Stamp {
    Stamp {
        text: text.into(),
        class,
        title: title.into(),
    }
}

/// The stamps after the live revision: the base status (a file theme only),
/// what this server serves when that is not the live revision with its fallback,
/// and a draft marker.
pub(super) fn stamps(theme: &ThemeSummary) -> Vec<Stamp> {
    let mut out = Vec::new();
    if let Some(pending) = &theme.pending_rebase {
        let n = pending.conflicts.len();
        let text = match n {
            0 => "Deploy waiting".to_owned(),
            1 => "Deploy waiting \u{00B7} 1 conflict".to_owned(),
            n => format!("Deploy waiting \u{00B7} {n} conflicts"),
        };
        out.push(stamp(
            text,
            "stamp stamp--conflict",
            "New files are waiting on a person: they conflict with live edits",
        ));
    } else if let Some(base) = &theme.base {
        match base.this_server.as_str() {
            "missing" => out.push(stamp("Folder missing", "stamp stamp--conflict", "")),
            "fails_to_load" => out.push(stamp("Fails to load", "stamp stamp--conflict", "")),
            _ => match base.status.as_str() {
                "current" => out.push(stamp(
                    "Current",
                    "stamp stamp--live",
                    "The live revision sits on the newest files",
                )),
                "behind" => out.push(stamp(
                    "Behind newest files",
                    "stamp stamp--behind",
                    "The live revision is not on the newest files",
                )),
                _ => {}
            },
        }
    }
    out.extend(super::server_status::server_stamp(theme));
    if let Some(draft) = &theme.draft {
        out.push(stamp(
            "Draft open",
            "stamp stamp--draft",
            format!(
                "Draft on r{}, {} changed",
                draft.from_revision,
                count_files(draft.changed_paths.len())
            ),
        ));
    }
    out
}

/// The small print after the live revision's plate: when, and by whom.
pub(super) fn rev_line(rev: &Rev, when: &str) -> String {
    let who = match rev.source.as_str() {
        "deploy" if rev.deploy.as_ref().is_some_and(|d| d.merged) => "deploy, merged".to_owned(),
        "deploy" => "deploy".to_owned(),
        _ => {
            let author = rev.author.clone().unwrap_or_else(|| "System".to_owned());
            match rev.via_token.as_ref().and_then(|t| t.name.clone()) {
                Some(token) if !token.is_empty() => format!("{author} via {token}"),
                _ => author,
            }
        }
    };
    if when.is_empty() {
        who
    } else {
        format!("{when} \u{00B7} {who}")
    }
}

/// A note under a row: what the server's own files or the live revision's
/// rendering need someone to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Note {
    /// The live revision failed on a page, which kept an older revision.
    Failed {
        revision: u64,
        path: String,
        error: String,
        fallback: Option<u64>,
    },
    /// This server's files are older than the newest; it can rebase onto them.
    OlderFiles {
        this_server: String,
        newest: String,
        live: Option<u64>,
    },
    /// The theme's folder is gone from this server.
    Missing { live: Option<u64> },
    /// The folder is there but doesn't load.
    FailsToLoad {
        live: Option<u64>,
        error: Option<String>,
    },
}

/// The notes a row carries, most urgent first.
pub(super) fn notes(theme: &ThemeSummary) -> Vec<Note> {
    let mut out = Vec::new();
    if let Some(failures) = &theme.runtime_failures
        && let Some(last) = &failures.last
    {
        out.push(Note::Failed {
            revision: failures.revision,
            path: last.path.clone(),
            error: last.error.clone(),
            fallback: failures.fallback,
        });
    }
    if let Some(base) = &theme.base {
        let live = theme.live_revision;
        match base.this_server.as_str() {
            "older" => out.push(Note::OlderFiles {
                this_server: base.this_server_base.clone().unwrap_or_default(),
                newest: base.newest.clone(),
                live,
            }),
            "missing" => out.push(Note::Missing { live }),
            "fails_to_load" => out.push(Note::FailsToLoad {
                live,
                error: base.this_server_error.clone(),
            }),
            _ => {}
        }
    }
    out
}

/// A note's sentence (the older-files note's button is drawn after it).
pub(super) fn note_text(theme_id: &str, note: &Note) -> String {
    let serving = |live: &Option<u64>| match live {
        Some(n) => format!("Revision {n} keeps serving from the store."),
        None => "Nothing of it is serving.".to_owned(),
    };
    match note {
        Note::Failed {
            revision,
            path,
            error,
            fallback,
        } => {
            let kept = match fallback {
                Some(f) => format!(", so that page kept revision {f}"),
                None => String::new(),
            };
            format!(
                "Revision {revision} failed on {path} ({error}){kept}. Every other page serves {revision}."
            )
        }
        Note::OlderFiles {
            this_server,
            newest,
            live,
        } => format!(
            "The files on this server are an older version than the newest (tree {}\u{2026} vs {}\u{2026}). {}",
            short_hash(this_server),
            short_hash(newest),
            serving(live)
        ),
        Note::Missing { live } => {
            format!(
                "This server has no themes/{theme_id} folder. {}",
                serving(live)
            )
        }
        Note::FailsToLoad { live, .. } => format!(
            "The files on this server don\u{2019}t load, so they were not taken in. {} Fix them in git and deploy again.",
            serving(live)
        ),
    }
}

/// The banner over the list for each theme a deploy is waiting on.
pub(super) fn waiting_banner(theme: &ThemeSummary) -> Option<String> {
    let pending = theme.pending_rebase.as_ref()?;
    let name = if theme.name.is_empty() {
        &theme.id
    } else {
        &theme.name
    };
    let n = pending.conflicts.len();
    let what = match n {
        0 => "it doesn\u{2019}t validate merged with live edits".to_owned(),
        1 => "1 file conflicts with live edits".to_owned(),
        n => format!("{n} files conflict with live edits"),
    };
    Some(format!("A deploy is waiting on {name}: {what}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::themes::{
        BaseSummary, DeployInfo, DraftSummary, PendingSummary, RuntimeFailure, RuntimeFailures,
        TokenRef,
    };

    fn file_theme() -> ThemeSummary {
        ThemeSummary {
            id: "big-and-bold".into(),
            name: "Big and Bold".into(),
            kind: "files".into(),
            customized: true,
            live_revision: Some(36),
            base: Some(BaseSummary {
                hash: "sha256:c07a5e19".into(),
                newest: "sha256:c07a5e19".into(),
                status: "current".into(),
                this_server: "newest".into(),
                ..BaseSummary::default()
            }),
            ..ThemeSummary::default()
        }
    }

    #[test]
    fn kinds_tag_and_describe_themselves() {
        let theme = file_theme();
        assert_eq!(kind_tag(&theme).2, "themes/big-and-bold");
        assert_eq!(
            customized_line(&theme, Some(5)),
            Customized::Link("Customized: 5 files differ from the files".into())
        );
        assert_eq!(
            customized_line(&theme, Some(1)),
            Customized::Link("Customized: 1 file differs from the files".into())
        );
        let plain = ThemeSummary {
            customized: false,
            ..file_theme()
        };
        assert_eq!(
            customized_line(&plain, None),
            Customized::Muted("Same as its files".into())
        );
        let built_in = ThemeSummary {
            kind: "built_in".into(),
            ..ThemeSummary::default()
        };
        assert_eq!(kind_tag(&built_in).0, "Built in");
        // A store-owned row says "no files" once, in its tag; the line beside it
        // says where the theme came from.
        let imported = ThemeSummary {
            kind: "store".into(),
            ..ThemeSummary::default()
        };
        assert_eq!(kind_tag(&imported).2, "no files");
        assert_eq!(
            customized_line(&imported, None),
            Customized::Muted("Imported from a zip".into())
        );
        let fork = ThemeSummary {
            forked_from: Some("Big and Bold r30".into()),
            ..imported
        };
        assert_eq!(
            customized_line(&fork, None),
            Customized::Muted("Forked from Big and Bold r30".into())
        );
        assert!(!is_file_theme(&built_in));
    }

    #[test]
    fn a_customized_file_theme_and_a_live_store_theme_offer_export() {
        assert!(exportable(&file_theme()));
        let plain = ThemeSummary {
            customized: false,
            ..file_theme()
        };
        assert!(!exportable(&plain));
        let store = ThemeSummary {
            kind: "store".into(),
            live_revision: Some(1),
            ..ThemeSummary::default()
        };
        assert!(exportable(&store));
        assert!(!exportable(&ThemeSummary {
            live_revision: None,
            ..store
        }));
        let built_in = ThemeSummary {
            kind: "built_in".into(),
            live_revision: Some(1),
            ..ThemeSummary::default()
        };
        assert!(!exportable(&built_in));
    }

    #[test]
    fn a_waiting_deploy_outranks_the_base_status_and_a_draft_adds_its_marker() {
        let mut theme = file_theme();
        assert_eq!(stamps(&theme)[0].text, "Current");
        theme.base.as_mut().unwrap().status = "behind".into();
        assert_eq!(stamps(&theme)[0].class, "stamp stamp--behind");
        theme.pending_rebase = Some(PendingSummary {
            conflicts: vec!["a".into(), "b".into()],
            ..PendingSummary::default()
        });
        theme.draft = Some(DraftSummary {
            version: 3,
            from_revision: 36,
            changed_paths: vec!["x".into(), "y".into(), "z".into()],
            ..DraftSummary::default()
        });
        let s = stamps(&theme);
        assert_eq!(s[0].text, "Deploy waiting \u{00B7} 2 conflicts");
        assert_eq!(s[1].title, "Draft on r36, 3 files changed");
        assert_eq!(
            waiting_banner(&theme).as_deref(),
            Some("A deploy is waiting on Big and Bold: 2 files conflict with live edits.")
        );
    }

    #[test]
    fn this_servers_files_get_a_stamp_and_a_note() {
        let mut theme = file_theme();
        theme.base.as_mut().unwrap().this_server = "missing".into();
        assert!(files_unusable(&theme));
        assert_eq!(stamps(&theme)[0].text, "Folder missing");
        assert_eq!(
            note_text("big-and-bold", &notes(&theme)[0]),
            "This server has no themes/big-and-bold folder. Revision 36 keeps serving from the store."
        );
        let base = theme.base.as_mut().unwrap();
        base.this_server = "older".into();
        base.this_server_base = Some("sha256:4be1aa".into());
        assert!(!files_unusable(&theme));
        assert_eq!(
            note_text("big-and-bold", &notes(&theme)[0]),
            "The files on this server are an older version than the newest (tree 4be1\u{2026} vs c07a\u{2026}). Revision 36 keeps serving from the store."
        );
    }

    #[test]
    fn a_runtime_failure_says_which_page_kept_which_revision() {
        let mut theme = file_theme();
        theme.runtime_failures = Some(RuntimeFailures {
            revision: 36,
            fallback: Some(35),
            count: 1,
            last: Some(RuntimeFailure {
                path: "/archive/2024/".into(),
                error: "post.kicker is undefined".into(),
                at: 0,
            }),
        });
        assert_eq!(
            note_text("x", &notes(&theme)[0]),
            "Revision 36 failed on /archive/2024/ (post.kicker is undefined), so that page kept revision 35. Every other page serves 36."
        );
    }

    #[test]
    fn the_live_revision_line_names_who_made_it() {
        let mut rev = Rev {
            number: 36,
            source: "mcp".into(),
            author: Some("jane".into()),
            via_token: Some(TokenRef {
                id: 1,
                hint: "fpat_k3J9".into(),
                name: Some("laptop agent".into()),
            }),
            ..Rev::default()
        };
        assert_eq!(
            rev_line(&rev, "2h ago"),
            "2h ago \u{00B7} jane via laptop agent"
        );
        rev.source = "deploy".into();
        rev.deploy = Some(DeployInfo {
            merged: true,
            ..DeployInfo::default()
        });
        assert_eq!(rev_line(&rev, ""), "deploy, merged");
    }

    #[test]
    fn each_kind_has_its_phrase() {
        assert_eq!(kind_phrase("files"), "File theme");
        assert_eq!(kind_phrase("built_in"), "Built-in theme");
        assert_eq!(
            kind_phrase("store"),
            "Theme kept in the site\u{2019}s store"
        );
    }
}
