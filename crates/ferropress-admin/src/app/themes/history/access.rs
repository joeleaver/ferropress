//! What the history screen offers, by whether the theme can still be edited.
//!
//! A deleted theme's history stays readable (the server answers its timeline
//! with `deleted_at`), so the screen opens it from the deleted themes list, read
//! only: its revisions, their files, a diff of two ticked rows and a preview of
//! one. Everything that writes is left out: revert, fork (refused while the theme
//! is deleted), copying a file into the draft. So is "Compare with live": a
//! deleted theme serves nothing, so its live revision is only the one it served
//! when it was deleted. Restore stays on its row in the list.

use crate::api::themes::TimelineTheme;

/// Whether the theme's history can be acted on, or only read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    /// A theme in the list: every action.
    Editable,
    /// A deleted theme: read only.
    ReadOnly,
}

impl Access {
    /// The access a timeline's theme gives.
    pub(super) fn of(theme: &TimelineTheme) -> Self {
        if theme.deleted_at.is_some() {
            Access::ReadOnly
        } else {
            Access::Editable
        }
    }

    pub(super) fn read_only(self) -> bool {
        self == Access::ReadOnly
    }

    /// What revision `n`'s row offers, with `live` the theme's live revision (0
    /// before the first).
    pub(super) fn row_actions(self, n: u64, live: u64) -> RowActions {
        let editable = self == Access::Editable;
        let off_live = n != live && live > 0;
        RowActions {
            compare_with_live: editable && off_live,
            revert: editable && off_live,
            fork: editable,
        }
    }

    /// Whether the file viewer offers "Copy to draft" and "Revert to this".
    pub(super) fn viewer_writes(self) -> bool {
        self == Access::Editable
    }

    /// Whether the viewer and the lineage offer comparing with the live revision.
    pub(super) fn compares_with_live(self, live: u64) -> bool {
        self == Access::Editable && live > 0
    }
}

/// The actions a timeline row offers besides "View files" and "Preview", which
/// only read and so are always there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowActions {
    pub(super) compare_with_live: bool,
    pub(super) revert: bool,
    pub(super) fork: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(deleted_at: Option<i64>) -> TimelineTheme {
        TimelineTheme {
            id: "press".into(),
            name: "Press".into(),
            live: 3,
            head: 3,
            deleted_at,
        }
    }

    #[test]
    fn a_deleted_theme_is_read_only() {
        assert_eq!(Access::of(&theme(None)), Access::Editable);
        assert_eq!(
            Access::of(&theme(Some(1_700_000_000_000))),
            Access::ReadOnly
        );
        assert!(Access::ReadOnly.read_only());
        assert!(!Access::Editable.read_only());
    }

    #[test]
    fn an_editable_row_offers_what_its_place_allows() {
        let older = Access::Editable.row_actions(2, 3);
        assert_eq!(
            older,
            RowActions {
                compare_with_live: true,
                revert: true,
                fork: true,
            }
        );
        // The live row has nothing to compare with or revert to; it can be forked.
        let live = Access::Editable.row_actions(3, 3);
        assert_eq!(
            live,
            RowActions {
                compare_with_live: false,
                revert: false,
                fork: true,
            }
        );
        // Before the first live revision there is no live to compare with.
        assert!(!Access::Editable.row_actions(1, 0).compare_with_live);
    }

    #[test]
    fn a_read_only_row_offers_nothing_that_writes() {
        for (n, live) in [(1, 3), (3, 3), (1, 0)] {
            assert_eq!(
                Access::ReadOnly.row_actions(n, live),
                RowActions {
                    compare_with_live: false,
                    revert: false,
                    fork: false,
                },
                "r{n} of live r{live}"
            );
        }
        assert!(!Access::ReadOnly.viewer_writes());
        assert!(!Access::ReadOnly.compares_with_live(3));
        assert!(Access::Editable.viewer_writes());
        assert!(Access::Editable.compares_with_live(3));
        assert!(!Access::Editable.compares_with_live(0));
    }
}
