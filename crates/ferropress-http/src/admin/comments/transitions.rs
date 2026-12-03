//! The comment moderation state machine: which action moves a comment from which
//! status to which, and what a later **restore** goes back to. Pure, so every rule is
//! unit-tested here and the handlers only apply the plan.
//!
//! ```text
//!   approve    pending → approved
//!   unapprove  approved → pending
//!   spam       pending | approved → spam          (remembers where it came from)
//!   trash      pending | approved | spam → trash  (remembers where it came from)
//!   restore    trash | spam → the remembered status (pending when none is known)
//! ```
//!
//! An action that would leave the comment where it already is (approving an approved
//! comment) is a no-op, so two moderators acting on the same row converge instead of
//! one of them seeing an error. Any other move is refused: a spam or trashed comment
//! must be restored before it can be approved, so a moderator never publishes a comment
//! straight out of the spam folder by a misclick.

use ferropress_core::CommentStatus;

/// One moderation action, as named in the URL (`POST /admin/api/comments/{id}/{action}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Approve,
    Unapprove,
    Spam,
    Trash,
    Restore,
}

impl Action {
    /// Parse the URL segment; `None` for anything else.
    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "approve" => Action::Approve,
            "unapprove" => Action::Unapprove,
            "spam" => Action::Spam,
            "trash" => Action::Trash,
            "restore" => Action::Restore,
            _ => return None,
        })
    }
}

/// What applying an action does to a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Already where the action leads: write nothing.
    Unchanged,
    /// Set `status` to `to`, and record `remember` as the status a later restore returns
    /// to (`None` clears what was remembered).
    Move {
        to: CommentStatus,
        remember: Option<CommentStatus>,
    },
}

/// Plan `action` on a comment that is `current`, which last left `prior` (the status
/// remembered when it went to spam or trash). `Err` carries the client-facing reason
/// the move is refused.
pub(crate) fn plan(
    action: Action,
    current: CommentStatus,
    prior: Option<CommentStatus>,
) -> Result<Plan, &'static str> {
    use CommentStatus::{Approved, Pending, Spam, Trash};
    let move_to = |to, remember| Ok(Plan::Move { to, remember });
    match (action, current) {
        (Action::Approve, Approved)
        | (Action::Unapprove, Pending)
        | (Action::Spam, Spam)
        | (Action::Trash, Trash) => Ok(Plan::Unchanged),

        (Action::Approve, Pending) => move_to(Approved, None),
        (Action::Unapprove, Approved) => move_to(Pending, None),
        (Action::Spam, Pending | Approved) => move_to(Spam, Some(current)),
        (Action::Trash, Pending | Approved | Spam) => move_to(Trash, Some(current)),

        (Action::Restore, Trash) => {
            // Back to wherever it was trashed from; spam stays remembered no further
            // (a restored-to-spam comment restores again to pending).
            let to = match prior {
                Some(p @ (Pending | Approved | Spam)) => p,
                _ => Pending,
            };
            move_to(to, None)
        }
        (Action::Restore, Spam) => {
            let to = match prior {
                Some(p @ (Pending | Approved)) => p,
                _ => Pending,
            };
            move_to(to, None)
        }

        (Action::Approve | Action::Unapprove, Spam) => {
            Err("this comment is marked as spam; restore it first")
        }
        (Action::Approve | Action::Unapprove | Action::Spam, Trash) => {
            Err("this comment is in the trash; restore it first")
        }
        (Action::Restore, Pending | Approved) => {
            Err("only a comment in the trash or marked as spam can be restored")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CommentStatus::{Approved, Pending, Spam, Trash};

    fn moved(to: CommentStatus, remember: Option<CommentStatus>) -> Result<Plan, &'static str> {
        Ok(Plan::Move { to, remember })
    }

    #[test]
    fn approve_and_unapprove_flip_between_pending_and_approved() {
        assert_eq!(plan(Action::Approve, Pending, None), moved(Approved, None));
        assert_eq!(
            plan(Action::Unapprove, Approved, None),
            moved(Pending, None)
        );
    }

    #[test]
    fn an_action_on_a_comment_already_there_is_a_no_op() {
        assert_eq!(plan(Action::Approve, Approved, None), Ok(Plan::Unchanged));
        assert_eq!(plan(Action::Unapprove, Pending, None), Ok(Plan::Unchanged));
        assert_eq!(
            plan(Action::Spam, Spam, Some(Approved)),
            Ok(Plan::Unchanged)
        );
        assert_eq!(
            plan(Action::Trash, Trash, Some(Pending)),
            Ok(Plan::Unchanged)
        );
    }

    #[test]
    fn spam_and_trash_remember_where_the_comment_came_from_and_restore_returns_there() {
        assert_eq!(
            plan(Action::Spam, Approved, None),
            moved(Spam, Some(Approved))
        );
        assert_eq!(
            plan(Action::Restore, Spam, Some(Approved)),
            moved(Approved, None)
        );
        assert_eq!(
            plan(Action::Trash, Approved, None),
            moved(Trash, Some(Approved))
        );
        assert_eq!(
            plan(Action::Restore, Trash, Some(Approved)),
            moved(Approved, None)
        );
        assert_eq!(
            plan(Action::Trash, Spam, Some(Pending)),
            moved(Trash, Some(Spam))
        );
        assert_eq!(plan(Action::Restore, Trash, Some(Spam)), moved(Spam, None));
    }

    #[test]
    fn restore_with_nothing_remembered_goes_to_pending() {
        assert_eq!(plan(Action::Restore, Trash, None), moved(Pending, None));
        assert_eq!(plan(Action::Restore, Spam, None), moved(Pending, None));
        // A spam comment never "restores" to spam or trash.
        assert_eq!(
            plan(Action::Restore, Spam, Some(Trash)),
            moved(Pending, None)
        );
    }

    #[test]
    fn spam_or_trash_must_be_restored_before_approval() {
        for action in [Action::Approve, Action::Unapprove] {
            assert!(plan(action, Spam, Some(Pending)).is_err());
            assert!(plan(action, Trash, Some(Pending)).is_err());
        }
        assert!(plan(Action::Spam, Trash, Some(Pending)).is_err());
        assert!(plan(Action::Restore, Pending, None).is_err());
        assert!(plan(Action::Restore, Approved, None).is_err());
    }

    #[test]
    fn action_names_parse_exactly() {
        assert_eq!(Action::parse("approve"), Some(Action::Approve));
        assert_eq!(Action::parse("unapprove"), Some(Action::Unapprove));
        assert_eq!(Action::parse("spam"), Some(Action::Spam));
        assert_eq!(Action::parse("trash"), Some(Action::Trash));
        assert_eq!(Action::parse("restore"), Some(Action::Restore));
        assert_eq!(Action::parse("Approve"), None);
        assert_eq!(Action::parse("delete"), None);
    }
}
