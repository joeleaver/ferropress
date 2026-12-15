//! The media usage index: which rows use which media, kept by the store so that a media
//! item still in use can never be deleted, however the save and the delete interleave.
//!
//! ## Two kinds of reference
//!
//! A **typed link** to `Media` (a post's or page's `featured_media`, a user's
//! `avatar_media`) is declared `@on_delete(deny)` in the schema, so the store refuses to
//! delete media while one points at it ([`CoreError::DeleteDenied`]).
//!
//! Every **other reference is plain data** the schema can't see: an image block names its
//! media by `uuid` inside the `block_tree` JSON, a post's `seo.og_image_media_id` holds a
//! bare id, a plugin's [`Custom`](crate::BlockKind::Custom) block names media under
//! [`CUSTOM_MEDIA_KEY`], and settings and widget configs hold bare ids in their
//! `MediaPicker` (or `EntityRef` to media) fields. For each row holding such references (a
//! *holder*: a post, page, widget or setting) the index keeps one [`MEDIA_USAGE_TYPE`] row,
//! its *usage set*: a `holder` key (`@unique`), a link to the holder row, and a to-many
//! `media` link to every media item the holder uses, declared `@on_delete(deny)`. So
//! deleting media a usage set lists is refused by the store, exactly as for a typed link.
//!
//! ## The write
//!
//! A write that changes a holder's references writes the holder and replaces its usage set
//! **in one transaction** ([`update_holder`], [`create_holder`], or [`stage_replace`] for a
//! caller building its own transaction). The store decides a link and a delete of either
//! end inside their commits (rhypedb#120): if a media delete commits first, the save's link
//! to it fails and the save reads again; if the save commits first, the delete is refused.
//!
//! The set is replaced, never edited: the old one is deleted with a guard that it still
//! exists, and a new one is created under the same `@unique` key. So two writes of one
//! holder can't both commit on the same old state: the second fails (the old set is gone,
//! or the key is taken), reads again (the usage set FIRST, then the holder row, so the row
//! it reads is never older than the set it replaces) and builds its set from what is there
//! now. A holder with no usage set uses nothing.
//!
//! A save may keep a reference to media that no longer exists (legacy content), but never
//! **add** one: a reference the holder did not hold before must name media that exists, or
//! the write fails with [`UsageError::Missing`]. That is what makes a save that loses the
//! race to a delete fail rather than store a reference to the deleted image.
//!
//! A holder created in the same transaction has no id yet to key its set by, so its set is
//! created under a `pending:` key and renamed once the commit names the id. A crash between
//! the two leaves a pending set, which still protects its media; [`reconcile`] (run at
//! boot) settles it.
//!
//! The same writes keep the holder's form set ([`crate::form_usage`]) in the same
//! transaction, under the same rules.
//!
//! Deleting a holder cascades to its usage set. Usage sets are deleted the plain way (no id
//! fence, [`crate::id_fence`]): nothing names one by id.

mod reconcile;
mod refs;
mod write;

pub use reconcile::{ReconcileReport, reconcile, reconcile_all, reconcile_users_of};
pub use refs::{CUSTOM_MEDIA_KEY, MediaRefs, Resolved, resolve};
pub use write::{
    UsageError, WRITE_ATTEMPTS, create_holder, current_set, finish_pending, lost_race,
    stage_replace, update_holder,
};

use crate::value::ObjectId;
use crate::{PAGE_TYPE, POST_TYPE, SETTING_TYPE, WIDGET_TYPE};

pub use crate::MEDIA_USAGE_TYPE;

/// The key prefix of a usage set whose holder was created in the same transaction and
/// whose final key is not written yet (module docs).
pub const PENDING_PREFIX: &str = "pending:";

/// What kind of row holds media references the schema's typed links can't see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HolderKind {
    Post,
    Page,
    Widget,
    /// A `Setting` row (a site or plugin setting whose form field picks media).
    Setting,
    /// A `Form` row: its body is an ordinary block tree, so it may hold images. The form
    /// service keeps its set (`ferropress_serve::forms`).
    Form,
}

impl HolderKind {
    /// Every holder kind.
    pub const ALL: [HolderKind; 5] = [
        HolderKind::Post,
        HolderKind::Page,
        HolderKind::Widget,
        HolderKind::Setting,
        HolderKind::Form,
    ];

    /// The holder rows' store type.
    pub fn type_name(self) -> &'static str {
        match self {
            HolderKind::Post => POST_TYPE,
            HolderKind::Page => PAGE_TYPE,
            HolderKind::Widget => WIDGET_TYPE,
            HolderKind::Setting => SETTING_TYPE,
            HolderKind::Form => crate::forms::FORM_TYPE,
        }
    }

    /// The `MediaUsage` relation that ties a usage set to its holder row (deleting the
    /// holder cascades to the set).
    pub fn field(self) -> &'static str {
        match self {
            HolderKind::Post => "post",
            HolderKind::Page => "page",
            HolderKind::Widget => "widget",
            HolderKind::Setting => "setting",
            HolderKind::Form => "form",
        }
    }
}

/// The usage-set key of a post, page or widget, by its id (`post:12`).
pub fn row_key(kind: HolderKind, id: ObjectId) -> String {
    format!("{}:{}", kind.field(), id.0)
}

/// The usage-set key of the setting stored under `key` (`setting:site.logo`). A setting
/// is keyed by its key, which is known before its row exists, so a setting created in
/// the same transaction needs no pending key.
pub fn setting_key(key: &str) -> String {
    format!("setting:{key}")
}

#[cfg(test)]
mod tests;
