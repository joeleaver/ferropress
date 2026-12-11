//! What this server serves for a theme with a stored lineage (`this_server` in the
//! theme list), as a row's stamp and note: an earlier revision because the live one
//! doesn't load, a revision kept while it waits for the live one (or its fallback),
//! or a live revision with no fallback. Nothing shows while it serves the live
//! revision with its fallback. Pure, so tested here; `list.rs` draws them.

use super::list_model::{Stamp, stamp};
use crate::api::themes::{ThemeSummary, ThisServer};

/// A row's note about this server: its sentence, the server's own words beside
/// it, and whether it warns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ServerNote {
    pub(super) text: String,
    pub(super) detail: String,
    pub(super) warn: bool,
}

/// What this server shows of the theme, when it has anything to say.
fn status(theme: &ThemeSummary) -> Option<&ThisServer> {
    theme.this_server.as_ref()
}

/// What it serves in place of a stored revision, when it serves none.
fn instead(theme: &ThemeSummary, served: Option<u64>) -> String {
    match served {
        Some(n) => format!("revision {n}"),
        None if theme.store_owned() => "nothing of it".to_owned(),
        None => "the theme\u{2019}s files".to_owned(),
    }
}

/// The stamp after the live revision, when this server serves something else, waits,
/// or has no fallback.
pub(super) fn server_stamp(theme: &ThemeSummary) -> Option<Stamp> {
    let s = status(theme)?;
    if let Some(waiting) = &s.waiting {
        return Some(stamp(
            "Waiting on this server",
            "stamp stamp--behind",
            waiting.clone(),
        ));
    }
    if let Some(error) = &s.load_error {
        let text = match s.served {
            Some(n) => format!("Serving r{n} here"),
            None => "Not loading here".to_owned(),
        };
        return Some(stamp(text, "stamp stamp--conflict", error.clone()));
    }
    s.fallback_error
        .as_ref()
        .map(|error| stamp("No fallback", "stamp stamp--behind", error.clone()))
}

/// The note under the row, when this server serves something else, waits, or has no
/// fallback.
pub(super) fn server_note(theme: &ThemeSummary) -> Option<ServerNote> {
    let s = status(theme)?;
    if let Some(waiting) = &s.waiting {
        return Some(ServerNote {
            text: format!(
                "This server keeps serving {} while it waits, and tries again on its own:",
                instead(theme, s.served)
            ),
            detail: waiting.clone(),
            warn: false,
        });
    }
    if let Some(error) = &s.load_error {
        return Some(ServerNote {
            text: format!(
                "Revision {} doesn\u{2019}t load on this server, so it serves {} instead:",
                s.live,
                instead(theme, s.served)
            ),
            detail: error.clone(),
            warn: true,
        });
    }
    s.fallback_error.as_ref().map(|error| ServerNote {
        text: format!(
            "Revision {} has no fallback on this server: a page it fails to render shows the error page. Its parent doesn\u{2019}t load:",
            s.live
        ),
        detail: error.clone(),
        warn: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(kind: &str, this_server: ThisServer) -> ThemeSummary {
        ThemeSummary {
            id: "bold".into(),
            kind: kind.into(),
            live_revision: Some(this_server.live),
            this_server: Some(this_server),
            ..ThemeSummary::default()
        }
    }

    #[test]
    fn a_server_serving_live_with_its_fallback_says_nothing() {
        let t = theme(
            "files",
            ThisServer {
                live: 3,
                served: Some(3),
                fallback: Some(2),
                ..ThisServer::default()
            },
        );
        assert_eq!(server_stamp(&t), None);
        assert_eq!(server_note(&t), None);
        let built_in = ThemeSummary::default();
        assert_eq!(server_note(&built_in), None);
    }

    #[test]
    fn a_wait_names_what_is_kept_and_what_it_waits_for() {
        let waiting = "r4: its stored bytes are not here yet; trying again";
        let t = theme(
            "files",
            ThisServer {
                live: 3,
                served: Some(3),
                fallback: Some(2),
                waiting: Some(waiting.into()),
                ..ThisServer::default()
            },
        );
        let stamp = server_stamp(&t).unwrap();
        assert_eq!(
            (stamp.text.as_str(), stamp.title.as_str()),
            ("Waiting on this server", waiting)
        );
        assert_eq!(
            server_note(&t),
            Some(ServerNote {
                text: "This server keeps serving revision 3 while it waits, and tries again on its own:".into(),
                detail: waiting.into(),
                warn: false,
            })
        );
        // A new store-owned theme waits with nothing of it served yet.
        let fresh = theme(
            "store",
            ThisServer {
                live: 1,
                waiting: Some("r1: its stored bytes are not here yet; trying again".into()),
                ..ThisServer::default()
            },
        );
        assert!(
            server_note(&fresh)
                .unwrap()
                .text
                .starts_with("This server keeps serving nothing of it while")
        );
    }

    #[test]
    fn a_live_revision_that_does_not_load_names_what_serves_instead() {
        let error = "r5: its theme.toml names theme \"other\", not \"bold\"";
        let earlier = theme(
            "files",
            ThisServer {
                live: 5,
                served: Some(4),
                load_error: Some(error.into()),
                ..ThisServer::default()
            },
        );
        assert_eq!(server_stamp(&earlier).unwrap().text, "Serving r4 here");
        let note = server_note(&earlier).unwrap();
        assert_eq!(
            note.text,
            "Revision 5 doesn\u{2019}t load on this server, so it serves revision 4 instead:"
        );
        assert_eq!((note.detail.as_str(), note.warn), (error, true));

        let folder = theme(
            "files",
            ThisServer {
                live: 5,
                load_error: Some(error.into()),
                ..ThisServer::default()
            },
        );
        assert_eq!(server_stamp(&folder).unwrap().text, "Not loading here");
        assert!(
            server_note(&folder)
                .unwrap()
                .text
                .ends_with("so it serves the theme\u{2019}s files instead:")
        );
    }

    #[test]
    fn a_live_revision_without_its_fallback_says_why() {
        let t = theme(
            "store",
            ThisServer {
                live: 3,
                served: Some(3),
                fallback_error: Some("r2: it does not compile".into()),
                ..ThisServer::default()
            },
        );
        assert_eq!(server_stamp(&t).unwrap().text, "No fallback");
        let note = server_note(&t).unwrap();
        assert!(
            note.text
                .starts_with("Revision 3 has no fallback on this server")
        );
        assert_eq!(note.detail, "r2: it does not compile");
    }
}
