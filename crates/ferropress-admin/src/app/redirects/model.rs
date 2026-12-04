//! The Redirects screen's pure rules: the form, the checks run before a save is sent
//! (the same `ferropress_core::redirects` validators the server runs, plus the list's
//! own duplicate and loop checks), and the labels the list shows. Plain functions,
//! unit-tested here; the screen (`super`) only wires them to signals and the API.
//!
//! The server stays the authority: it also refuses a path the site itself answers
//! (feeds, the admin, …) or that a post, page or archive uses, which the SPA can't
//! know, and its refusal is shown under the field it names.

use std::collections::HashMap;

use ferropress_core::input::InvalidInput;
use ferropress_core::redirects::{
    DEFAULT_REDIRECT_STATUS, Destination, FROM_FIELD, REDIRECT_STATUSES, RedirectOrigin,
    SOURCE_TAKEN, STATUS_FIELD, TO_FIELD, check_no_loop, normalize_path, parse_destination,
    status_label, validate_source, validate_status,
};
use rinch::prelude::SelectOption;

use crate::api::{RedirectBody, RedirectRow, Rejection};

/// Every field a refusal may name; anything else is shown above the form.
pub(super) const FIELDS: [&str; 3] = [FROM_FIELD, TO_FIELD, STATUS_FIELD];

/// The form's current values, as typed. The status is the picker's value (`"301"`).
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct RedirectForm {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) status: String,
}

impl RedirectForm {
    /// A blank form for a new redirect: a permanent move, like WordPress's
    /// Redirection plugin.
    pub(super) fn blank() -> Self {
        RedirectForm {
            status: DEFAULT_REDIRECT_STATUS.to_string(),
            ..RedirectForm::default()
        }
    }

    /// The form for editing `row`: each path as the server answered it. That is the escaped
    /// form (`ferropress_core::redirects`), which is also how it would be typed, so saving
    /// it unchanged stores it unchanged (the literal path `/a%41` is `/a%2541`, and
    /// `/my old page` is `/my%20old%20page`).
    pub(super) fn from_row(row: &RedirectRow) -> Self {
        RedirectForm {
            from: row.from_path.clone(),
            to: row.to_path.clone(),
            status: row.status_code.to_string(),
        }
    }
}

/// Check `form` before it is sent and build the body: each path in the escaped form the
/// validators return, which the server's own validators read back as exactly that path (so
/// a path is decoded once, here or there, never twice). `editing` is the redirect being
/// edited, left out of the duplicate and loop checks against `rows` (the list as last read,
/// its paths in the same form). The first failing field, in form order, is the refusal.
pub(super) fn check(
    form: &RedirectForm,
    editing: Option<u64>,
    rows: &[RedirectRow],
) -> Result<RedirectBody, Rejection> {
    let from = validate_source(&form.from).map_err(rejection)?;
    let to = parse_destination(&form.to).map_err(rejection)?;
    let status =
        validate_status(Some(form.status.trim().parse().unwrap_or(0))).map_err(rejection)?;
    let others = || rows.iter().filter(|r| Some(r.id) != editing);
    // Listed sources are in the escaped form already: compared as listed, never decoded.
    if others().any(|r| normalize_path(&r.from_path) == from) {
        return Err(Rejection {
            message: SOURCE_TAKEN.to_owned(),
            field: Some(FROM_FIELD.to_owned()),
        });
    }
    let table: HashMap<String, Destination> = others()
        .map(|r| {
            (
                normalize_path(&r.from_path),
                Destination::from_stored(&r.to_path),
            )
        })
        .collect();
    check_no_loop(&from, &to, &table).map_err(rejection)?;
    Ok(RedirectBody {
        from_path: from,
        to_path: to.stored(),
        status_code: status,
    })
}

/// What to show once the user has finished editing `edited`: a refusal on that field
/// is checked again (it clears once the field is right, or changes to its new
/// mistake); any other refusal stays until its own field is edited or the form is sent.
pub(super) fn after_commit(
    shown: &Option<Rejection>,
    edited: &str,
    form: &RedirectForm,
    editing: Option<u64>,
    rows: &[RedirectRow],
) -> Option<Rejection> {
    match shown {
        Some(r) if r.field.as_deref() == Some(edited) => check(form, editing, rows)
            .err()
            .filter(|now| now.field.as_deref() == Some(edited)),
        other => other.clone(),
    }
}

fn rejection(e: InvalidInput) -> Rejection {
    Rejection {
        message: e.message,
        field: Some(e.field.to_owned()),
    }
}

/// The status picker's options: `"301 · Moved Permanently"`, ….
pub(super) fn status_options() -> Vec<SelectOption> {
    REDIRECT_STATUSES
        .iter()
        .map(|code| {
            let label = status_label(*code).unwrap_or_default();
            SelectOption::new(code.to_string(), format!("{code} \u{00B7} {label}"))
        })
        .collect()
}

/// The status stamp's class: solid for a permanent move (301, 308), dashed for a
/// temporary one (302, 307).
pub(super) fn stamp_class(code: u32) -> &'static str {
    if matches!(code, 301 | 308) {
        "stamp stamp--permanent"
    } else {
        "stamp stamp--temporary"
    }
}

/// The stamp's hover text: the status's reason phrase.
pub(super) fn stamp_title(code: u32) -> String {
    status_label(code).unwrap_or_default().to_owned()
}

/// The origin tag's class: a manual redirect is marked, an automatic one is quiet.
pub(super) fn origin_class(origin: RedirectOrigin) -> &'static str {
    match origin {
        RedirectOrigin::Manual => "redir__origin redir__origin--manual",
        RedirectOrigin::Auto => "redir__origin",
    }
}

/// The editor's note on what the redirect's origin means for it, and for saving it.
pub(super) fn origin_note(origin: RedirectOrigin) -> &'static str {
    match origin {
        RedirectOrigin::Manual => {
            "Added by an administrator. No post or page can use its From path until it is deleted."
        }
        RedirectOrigin::Auto => {
            "Recorded automatically when a post or page moved; a post or page created at its \
             From path replaces it. Saving it here makes it an administrator\u{2019}s redirect, \
             which no post or page can replace."
        }
    }
}

/// Whether a listed `to_path` leaves the site.
pub(super) fn is_external(to_path: &str) -> bool {
    matches!(Destination::from_stored(to_path), Destination::External(_))
}

/// The "N redirects" count line.
pub(super) fn count_label(n: usize) -> String {
    if n == 1 {
        "1 redirect".to_owned()
    } else {
        format!("{n} redirects")
    }
}

/// Whether the form differs from what it was opened with (`None`: a new redirect).
pub(super) fn is_dirty(form: &RedirectForm, original: Option<&RedirectRow>) -> bool {
    match original {
        Some(row) => *form != RedirectForm::from_row(row),
        None => *form != RedirectForm::blank(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, from: &str, to: &str) -> RedirectRow {
        RedirectRow {
            id,
            from_path: from.to_owned(),
            to_path: to.to_owned(),
            status_code: 301,
            origin: RedirectOrigin::Auto,
        }
    }

    fn form(from: &str, to: &str, status: &str) -> RedirectForm {
        RedirectForm {
            from: from.to_owned(),
            to: to.to_owned(),
            status: status.to_owned(),
        }
    }

    fn field(r: Result<RedirectBody, Rejection>) -> String {
        r.expect_err("refused").field.expect("names a field")
    }

    #[test]
    fn a_valid_form_is_sent_in_canonical_form() {
        let body = check(
            &form(" /wp/sms-opt-in/ ", "/sms-opt-in?x=1", "308"),
            None,
            &[],
        )
        .unwrap();
        assert_eq!(
            body,
            RedirectBody {
                from_path: "/wp/sms-opt-in".to_owned(),
                to_path: "/sms-opt-in?x=1".to_owned(),
                status_code: 308,
            }
        );
        let off = check(
            &form("/sale", "HTTPS://Shop.Example.com/x", "302"),
            None,
            &[],
        )
        .unwrap();
        assert_eq!(off.to_path, "https://shop.example.com/x");
    }

    #[test]
    fn each_field_rule_names_its_field_in_form_order() {
        let rows = [row(1, "/taken", "/b"), row(2, "/b", "/c")];
        let cases = [
            (form("", "/x", "301"), FROM_FIELD),
            (form("old", "/x", "301"), FROM_FIELD),
            (form("/", "/x", "301"), FROM_FIELD),
            (form("/a?q=1", "/x", "301"), FROM_FIELD),
            (form("/taken/", "/x", "301"), FROM_FIELD),
            // The from field is checked first, even when the others are wrong too.
            (form("bad", "bad", "999"), FROM_FIELD),
            (form("/a", "", "301"), TO_FIELD),
            (form("/a", "//elsewhere.test", "301"), TO_FIELD),
            (form("/a", "ftp://x.test", "301"), TO_FIELD),
            (form("/a", "/a/", "301"), TO_FIELD),
            (form("/c", "/taken", "301"), TO_FIELD),
            (form("/a", "/x", "303"), STATUS_FIELD),
            (form("/a", "/x", ""), STATUS_FIELD),
        ];
        for (f, want) in cases {
            assert_eq!(field(check(&f, None, &rows)), want, "{f:?}");
        }
    }

    #[test]
    fn a_duplicate_uses_the_servers_message() {
        let rows = [row(1, "/caf\u{e9}", "/b")];
        let err = check(&form("/caf%C3%A9", "/x", "301"), None, &rows).unwrap_err();
        assert_eq!(err.message, SOURCE_TAKEN);
    }

    /// What the server makes of a body: it runs the same validators on it, as typed.
    fn as_the_server_reads(body: &RedirectBody) -> (String, String) {
        (
            validate_source(&body.from_path).expect("the server accepts the source"),
            parse_destination(&body.to_path)
                .expect("the server accepts the destination")
                .stored(),
        )
    }

    #[test]
    fn a_listed_source_is_not_decoded_again() {
        // The literal path `/a%41` is listed as `/a%2541`; it and `/aA` are different sources.
        let rows = [row(1, "/a%2541", "/b")];
        assert!(check(&form("/aA", "/x", "301"), None, &rows).is_ok());
        let err = check(&form("/a%2541", "/x", "301"), None, &rows).unwrap_err();
        assert_eq!(err.message, SOURCE_TAKEN);
        // Opened for editing and saved unchanged, it keeps its stored form.
        let r = row(1, "/a%2541", "/to%2541?q=%41");
        let opened = RedirectForm::from_row(&r);
        assert_eq!(opened.from, "/a%2541");
        let body = check(&opened, Some(1), &rows).unwrap();
        assert_eq!(body.from_path, "/a%2541");
        assert_eq!(body.to_path, "/to%2541?q=%41");
        assert_eq!(
            as_the_server_reads(&body),
            ("/a%2541".to_owned(), "/to%2541?q=%41".to_owned())
        );
    }

    #[test]
    fn a_path_with_spaces_can_be_saved_unchanged() {
        // Issue #82: a row whose path has spaces is listed (and opened) escaped, and what the
        // form sends is a path the server accepts and stores as the same path.
        let r = row(1, "/my%20old%20page", "/new%20home?x=1");
        let opened = RedirectForm::from_row(&r);
        assert_eq!(opened.from, "/my%20old%20page");
        assert_eq!(opened.to, "/new%20home?x=1");
        assert!(!is_dirty(&opened, Some(&r)));
        let body = check(&opened, Some(1), std::slice::from_ref(&r)).unwrap();
        assert_eq!(body.from_path, "/my%20old%20page");
        assert_eq!(body.to_path, "/new%20home?x=1");
        assert_eq!(
            as_the_server_reads(&body),
            (r.from_path.clone(), r.to_path.clone())
        );
        // Typed fresh, the same.
        let body = check(&form("/my%20old%20page/", "/new", "301"), None, &[]).unwrap();
        assert_eq!(body.from_path, "/my%20old%20page");
        assert_eq!(as_the_server_reads(&body).0, "/my%20old%20page");
    }

    #[test]
    fn an_escaped_percent_is_sent_so_the_server_keeps_it() {
        // Issue #82: typing `/a%2541` (the literal path `/a%41`) is saved as that path,
        // not decoded again by the server into `/aA`.
        let body = check(&form("/a%2541", "/b%2541", "301"), None, &[]).unwrap();
        assert_eq!(body.from_path, "/a%2541");
        assert_eq!(body.to_path, "/b%2541");
        assert_eq!(
            as_the_server_reads(&body),
            ("/a%2541".to_owned(), "/b%2541".to_owned())
        );
    }

    #[test]
    fn escaped_question_marks_hashes_and_unicode_reach_the_server_as_typed() {
        for (typed_from, typed_to, from, to) in [
            ("/x", "/x%3Fy", "/x", "/x%3Fy"),
            ("/a%23b", "/c%23d#top", "/a%23b", "/c%23d#top"),
            (
                "/caf%C3%A9/",
                "/th\u{e9}?q=\u{e9}",
                "/caf\u{e9}",
                "/th\u{e9}?q=\u{e9}",
            ),
        ] {
            let body = check(&form(typed_from, typed_to, "301"), None, &[]).unwrap();
            assert_eq!((body.from_path.as_str(), body.to_path.as_str()), (from, to));
            assert_eq!(as_the_server_reads(&body), (from.to_owned(), to.to_owned()));
        }
        // `/x` → `/x%3Fy` is no loop: the destination is the path `/x?y`.
        let rows = [row(1, "/x%3Fy", "/x")];
        let err = check(&form("/x", "/x%3fy", "301"), None, &rows).unwrap_err();
        assert_eq!(
            err.field.as_deref(),
            Some(TO_FIELD),
            "a loop through /x%3Fy"
        );
        assert!(check(&form("/x", "/x%3Fy", "301"), None, &[]).is_ok());
    }

    #[test]
    fn the_redirect_being_edited_is_not_its_own_duplicate_or_loop() {
        let rows = [row(1, "/a", "/b"), row(2, "/b", "/c")];
        // Editing /a itself: keeping its path, or pointing it at /c, is fine.
        assert!(check(&form("/a", "/c", "301"), Some(1), &rows).is_ok());
        // Editing /b to point back at /a would loop: /b → /a → /b.
        let err = check(&form("/b", "/a", "301"), Some(2), &rows).unwrap_err();
        assert_eq!(err.field.as_deref(), Some(TO_FIELD));
        assert!(
            err.message.contains("/b \u{2192} /a \u{2192} /b"),
            "{}",
            err.message
        );
    }

    #[test]
    fn finishing_a_field_rechecks_only_the_refusal_on_it() {
        let rows = [];
        let on = |f: &str| {
            Some(Rejection {
                message: "m".to_owned(),
                field: Some(f.to_owned()),
            })
        };
        // Fixed: the refusal clears.
        assert_eq!(
            after_commit(
                &on(FROM_FIELD),
                FROM_FIELD,
                &form("/ok", "", "301"),
                None,
                &rows
            ),
            None
        );
        // Still wrong: the new mistake on that field shows.
        let still = after_commit(
            &on(FROM_FIELD),
            FROM_FIELD,
            &form("ok", "/x", "301"),
            None,
            &rows,
        );
        assert_eq!(still.and_then(|r| r.field).as_deref(), Some(FROM_FIELD));
        // A refusal on another field (or none) is left as it is.
        assert_eq!(
            after_commit(
                &on(TO_FIELD),
                FROM_FIELD,
                &form("bad", "", "301"),
                None,
                &rows
            ),
            on(TO_FIELD)
        );
        assert_eq!(
            after_commit(&None, FROM_FIELD, &form("bad", "", "301"), None, &rows),
            None
        );
        // A server refusal with no field stays too.
        let general = Some(Rejection {
            message: "x".to_owned(),
            field: None,
        });
        assert_eq!(
            after_commit(&general, FROM_FIELD, &form("/a", "/b", "301"), None, &rows),
            general
        );
    }

    #[test]
    fn labels_and_stamps() {
        let options = status_options();
        assert_eq!(options.len(), 4);
        assert_eq!(options[0].value, "301");
        assert_eq!(options[0].label, "301 \u{00B7} Moved Permanently");
        assert_eq!(stamp_class(301), "stamp stamp--permanent");
        assert_eq!(stamp_class(308), "stamp stamp--permanent");
        assert_eq!(stamp_class(302), "stamp stamp--temporary");
        assert_eq!(stamp_class(307), "stamp stamp--temporary");
        assert_eq!(stamp_title(307), "Temporary Redirect");
        assert!(is_external("https://x.test/"));
        assert!(!is_external("/local"));
        assert_eq!(count_label(1), "1 redirect");
        assert_eq!(count_label(0), "0 redirects");
        assert_eq!(count_label(3), "3 redirects");
        assert_eq!(
            origin_class(RedirectOrigin::Manual),
            "redir__origin redir__origin--manual"
        );
        assert_eq!(origin_class(RedirectOrigin::Auto), "redir__origin");
        assert!(origin_note(RedirectOrigin::Auto).contains("Saving it here"));
    }

    #[test]
    fn dirty_means_changed_from_what_was_opened() {
        assert!(!is_dirty(&RedirectForm::blank(), None));
        assert!(is_dirty(&form("/a", "", "301"), None));
        let r = row(1, "/a", "/b");
        assert!(!is_dirty(&RedirectForm::from_row(&r), Some(&r)));
        assert!(is_dirty(&form("/a", "/b", "302"), Some(&r)));
    }
}
