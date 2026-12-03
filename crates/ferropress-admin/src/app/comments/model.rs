//! The Comments screen's pure logic: which actions a row offers in each status, the
//! paging arithmetic, and the words the screen shows. No DOM, so it is tested natively.

use super::super::api::{CommentAction, CommentCounts, CommentStatus};

/// Rows per page.
pub(super) const PER_PAGE: usize = 20;

/// One button on a comment row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowAction {
    Moderate(CommentAction),
    /// Permanent deletion; offered only in the trash, and confirmed first.
    Delete,
}

/// What a row button looks like: its label and its CSS class.
pub(super) struct ActionLook {
    pub(super) action: RowAction,
    pub(super) label: &'static str,
    pub(super) class: &'static str,
}

const PLAIN: &str = "crow__act";
const GO: &str = "crow__act crow__act--go";
const DANGER: &str = "crow__act crow__act--danger";

/// The actions a comment in `status` offers, left to right. They are exactly the moves
/// the server's state machine accepts from that status, so no button leads to a 409.
pub(super) fn actions_for(status: CommentStatus) -> Vec<ActionLook> {
    use CommentAction::{Approve, Restore, Spam, Trash, Unapprove};
    let look = |action, label, class| ActionLook {
        action,
        label,
        class,
    };
    match status {
        CommentStatus::Pending => vec![
            look(RowAction::Moderate(Approve), "Approve", GO),
            look(RowAction::Moderate(Spam), "Spam", PLAIN),
            look(RowAction::Moderate(Trash), "Trash", DANGER),
        ],
        CommentStatus::Approved => vec![
            look(RowAction::Moderate(Unapprove), "Unapprove", PLAIN),
            look(RowAction::Moderate(Spam), "Spam", PLAIN),
            look(RowAction::Moderate(Trash), "Trash", DANGER),
        ],
        CommentStatus::Spam => vec![
            look(RowAction::Moderate(Restore), "Not spam", PLAIN),
            look(RowAction::Moderate(Trash), "Trash", DANGER),
        ],
        CommentStatus::Trash => vec![
            look(RowAction::Moderate(Restore), "Restore", PLAIN),
            look(RowAction::Delete, "Delete permanently", DANGER),
        ],
    }
}

/// A status tab's label.
pub(super) fn status_label(status: CommentStatus) -> &'static str {
    match status {
        CommentStatus::Pending => "Pending",
        CommentStatus::Approved => "Approved",
        CommentStatus::Spam => "Spam",
        CommentStatus::Trash => "Trash",
    }
}

/// A status tab's class: the Pending tab's count is marked while anything waits.
pub(super) fn tab_class(status: CommentStatus, counts: &CommentCounts) -> &'static str {
    if status == CommentStatus::Pending && counts.pending > 0 {
        "cstatus__tab cstatus__tab--waiting"
    } else {
        "cstatus__tab"
    }
}

/// What an empty status says.
pub(super) fn empty_text(status: CommentStatus) -> &'static str {
    match status {
        CommentStatus::Pending => "Nothing is waiting for review.",
        CommentStatus::Approved => "No comments have been approved yet.",
        CommentStatus::Spam => "No comments are marked as spam.",
        CommentStatus::Trash => "The trash is empty.",
    }
}

/// The heading's summary of the queue.
pub(super) fn waiting_text(counts: &CommentCounts) -> String {
    match counts.pending {
        0 => "Nothing waiting".to_owned(),
        n => format!("{n} waiting"),
    }
}

/// How many pages `total` rows fill (at least one, so "Page 1 of 1" when empty).
pub(super) fn page_count(total: usize) -> usize {
    total.div_ceil(PER_PAGE).max(1)
}

/// The pager's "Page X of Y".
pub(super) fn pager_text(page: usize, total: usize) -> String {
    format!("Page {page} of {}", page_count(total))
}

/// The page to show after a fetch answered `total` rows for `page`: the same page, or
/// the last one when an action emptied the page being shown.
pub(super) fn clamp_page(page: usize, total: usize) -> usize {
    page.clamp(1, page_count(total))
}

/// An author's website as shown on the row: the host and path without the scheme or
/// a trailing slash (`https://example.org/` → `example.org`).
pub(super) fn site_label(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    rest.trim_end_matches('/').to_owned()
}

/// Whether an author URL may be linked: only `http(s)`, so a stored `javascript:` URL
/// is shown as text, never made clickable.
pub(super) fn is_web_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// The row's class: pending rows carry the "held" rule, and a row whose action is in
/// flight is dimmed.
pub(super) fn row_class(status: CommentStatus, busy: bool) -> &'static str {
    match (status == CommentStatus::Pending, busy) {
        (true, true) => "crow crow--pending is-busy",
        (true, false) => "crow crow--pending",
        (false, true) => "crow is-busy",
        (false, false) => "crow",
    }
}

/// What a failed action says, prefixed with what was being done.
pub(super) fn action_verb(action: RowAction) -> &'static str {
    match action {
        RowAction::Moderate(CommentAction::Approve) => "Couldn't approve the comment",
        RowAction::Moderate(CommentAction::Unapprove) => "Couldn't unapprove the comment",
        RowAction::Moderate(CommentAction::Spam) => "Couldn't mark the comment as spam",
        RowAction::Moderate(CommentAction::Trash) => "Couldn't move the comment to the trash",
        RowAction::Moderate(CommentAction::Restore) => "Couldn't restore the comment",
        RowAction::Delete => "Couldn't delete the comment",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(status: CommentStatus) -> Vec<&'static str> {
        actions_for(status).iter().map(|a| a.label).collect()
    }

    #[test]
    fn each_status_offers_only_the_moves_the_server_accepts() {
        assert_eq!(labels(CommentStatus::Pending), ["Approve", "Spam", "Trash"]);
        assert_eq!(
            labels(CommentStatus::Approved),
            ["Unapprove", "Spam", "Trash"]
        );
        assert_eq!(labels(CommentStatus::Spam), ["Not spam", "Trash"]);
        assert_eq!(
            labels(CommentStatus::Trash),
            ["Restore", "Delete permanently"]
        );
        // Permanent deletion only ever from the trash.
        for status in [
            CommentStatus::Pending,
            CommentStatus::Approved,
            CommentStatus::Spam,
        ] {
            assert!(
                actions_for(status)
                    .iter()
                    .all(|a| a.action != RowAction::Delete),
                "{status:?}"
            );
        }
        // A spam or trashed comment is never approved straight out of its folder.
        for status in [CommentStatus::Spam, CommentStatus::Trash] {
            assert!(
                actions_for(status)
                    .iter()
                    .all(|a| a.action != RowAction::Moderate(CommentAction::Approve)),
                "{status:?}"
            );
        }
    }

    #[test]
    fn destructive_actions_are_marked_and_approval_is_green() {
        let pending = actions_for(CommentStatus::Pending);
        assert_eq!(pending[0].class, GO);
        assert_eq!(pending[2].class, DANGER);
        assert_eq!(actions_for(CommentStatus::Trash)[1].class, DANGER);
    }

    #[test]
    fn paging_counts_whole_pages_and_clamps_after_an_emptied_page() {
        assert_eq!(page_count(0), 1);
        assert_eq!(page_count(PER_PAGE), 1);
        assert_eq!(page_count(PER_PAGE + 1), 2);
        assert_eq!(pager_text(2, PER_PAGE * 2 + 3), "Page 2 of 3");
        assert_eq!(pager_text(1, 0), "Page 1 of 1");
        // The last row of page 3 was approved away: show page 2.
        assert_eq!(clamp_page(3, PER_PAGE * 2), 2);
        assert_eq!(clamp_page(2, PER_PAGE * 2), 2);
        assert_eq!(clamp_page(4, 0), 1);
        assert_eq!(clamp_page(0, 5), 1);
    }

    #[test]
    fn the_queue_summary_and_tabs_mark_what_is_waiting() {
        let none = CommentCounts::default();
        let some = CommentCounts {
            pending: 3,
            ..CommentCounts::default()
        };
        assert_eq!(waiting_text(&none), "Nothing waiting");
        assert_eq!(waiting_text(&some), "3 waiting");
        assert_eq!(
            tab_class(CommentStatus::Pending, &some),
            "cstatus__tab cstatus__tab--waiting"
        );
        assert_eq!(tab_class(CommentStatus::Pending, &none), "cstatus__tab");
        assert_eq!(tab_class(CommentStatus::Spam, &some), "cstatus__tab");
    }

    #[test]
    fn every_status_has_its_own_empty_text() {
        let texts: Vec<&str> = CommentStatus::ALL.iter().map(|s| empty_text(*s)).collect();
        let mut unique = texts.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), texts.len());
    }

    #[test]
    fn author_sites_show_without_scheme_and_only_web_urls_link() {
        assert_eq!(site_label("https://example.org/"), "example.org");
        assert_eq!(
            site_label("http://www.example.org/blog/"),
            "example.org/blog"
        );
        assert_eq!(site_label("example.org"), "example.org");
        assert!(is_web_url("https://example.org"));
        assert!(is_web_url(" HTTP://example.org"));
        assert!(!is_web_url("javascript:alert(1)"));
        assert!(!is_web_url("example.org"));
    }

    #[test]
    fn rows_mark_pending_and_busy() {
        assert_eq!(
            row_class(CommentStatus::Pending, false),
            "crow crow--pending"
        );
        assert_eq!(
            row_class(CommentStatus::Pending, true),
            "crow crow--pending is-busy"
        );
        assert_eq!(row_class(CommentStatus::Trash, true), "crow is-busy");
        assert_eq!(row_class(CommentStatus::Approved, false), "crow");
    }
}
