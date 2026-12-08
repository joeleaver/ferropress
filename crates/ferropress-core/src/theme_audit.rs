//! The theme-editing **audit trail**: one `ThemeChange` row per change to a stored
//! theme, naming who made it and with which token (`docs/design/theme-editing.md`,
//! section 5.4; the record is in `docs/design/theme-editing-history.md`, 11.2).
//!
//! Every draft write, delete, reset, discard, conflict resolution, publish, revert,
//! fork and theme deletion writes one. A row is staged into the same [`Transaction`]
//! as the change it records ([`stage`]), so a change is never stored without its row
//! or its row without the change. Its `author` link is staged there too
//! ([`stage_author`], which the revision records use for their own `author`).
//!
//! Rows are never deleted and never edited, with one exception: a draft's rows are
//! written with `revision` 0, and the publish that turns that draft into a revision
//! sets it, once ([`stage_tie`]). Each draft row names the draft it was made to (the
//! `ThemeDraft` row's id), so a publish ties only its own draft's rows, never those of
//! an earlier draft that was discarded.
//!
//! Schema: `ThemeChange` is an additive type. The embedded store's open-time reconcile
//! adds it; a remote rhypedb server needs it added before this build connects (see
//! `ferropress-schema-sdl`).

use std::collections::HashMap;

use crate::THEME_CHANGE_TYPE;
use crate::actor::{Actor, TokenRef};
use crate::error::{CoreError, Result};
use crate::query::{Compare, FilterSpec};
use crate::store::RhypeStore;
use crate::txn::{Guard, GuardValue, RowRef, Transaction};
use crate::value::{FieldMap, Object, ObjectId, TypeName, Value};

/// The `author` relation every theme record (`ThemeChange`, `ThemeRevision`) has.
pub const AUTHOR_FIELD: &str = "author";

/// What a change did. The stored `action` is [`as_str`](Self::as_str).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeAction {
    /// A draft file written (created or changed).
    Write,
    /// A draft file deleted.
    Delete,
    /// Draft files reset to the base's bytes.
    Reset,
    /// The draft thrown away.
    Discard,
    /// The draft brought up to date (`rebase_theme`): onto the live revision and a
    /// pending deploy's files, or onto a chosen file base.
    Rebase,
    /// A rebase conflict resolved in the draft (keep ours or take theirs).
    Resolve,
    /// The draft published as a revision.
    Publish,
    /// A revert to an earlier revision.
    Revert,
    /// A theme forked from this one (recorded on the new theme).
    Fork,
    /// A theme imported from a zip archive (recorded on the new theme).
    Import,
    /// A store-owned theme deleted (hidden, history kept).
    DeleteTheme,
    /// A deleted store-owned theme restored.
    RestoreTheme,
}

impl ThemeAction {
    const ALL: [ThemeAction; 12] = [
        ThemeAction::Write,
        ThemeAction::Delete,
        ThemeAction::Reset,
        ThemeAction::Discard,
        ThemeAction::Rebase,
        ThemeAction::Resolve,
        ThemeAction::Publish,
        ThemeAction::Revert,
        ThemeAction::Fork,
        ThemeAction::Import,
        ThemeAction::DeleteTheme,
        ThemeAction::RestoreTheme,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ThemeAction::Write => "write",
            ThemeAction::Delete => "delete",
            ThemeAction::Reset => "reset",
            ThemeAction::Discard => "discard",
            ThemeAction::Rebase => "rebase",
            ThemeAction::Resolve => "resolve",
            ThemeAction::Publish => "publish",
            ThemeAction::Revert => "revert",
            ThemeAction::Fork => "fork",
            ThemeAction::Import => "import",
            ThemeAction::DeleteTheme => "delete_theme",
            ThemeAction::RestoreTheme => "restore_theme",
        }
    }

    /// The action stored as `s`, if it is one.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

/// What a change was made to: a draft, or a revision it produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeTarget {
    /// A change to the draft whose `ThemeDraft` row is this id. Its row's
    /// `revision` stays 0 until that draft is published ([`stage_tie`]).
    Draft(ObjectId),
    /// A change that produced revision `n` (publish, revert, fork).
    Revision(u64),
    /// Neither: a theme deleted or restored.
    Theme,
}

/// One change to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeChange {
    pub theme_id: String,
    pub action: ThemeAction,
    /// The theme-relative paths it touched (empty for a whole-theme action).
    pub paths: Vec<String>,
    pub target: ChangeTarget,
}

/// A stored audit row, as history reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeChangeRow {
    pub id: ObjectId,
    pub theme_id: String,
    pub at: i64,
    /// The stored action; `None` if a newer build wrote one this build does not know.
    pub action: Option<ThemeAction>,
    pub paths: Vec<String>,
    /// The revision it produced or was published in; 0 while its draft is unpublished
    /// (or for good, once that draft was discarded).
    pub revision: u64,
    /// The `ThemeDraft` row it was made to; 0 for a change that is not to a draft.
    pub draft: u64,
    /// The author's `User`, while that user exists.
    pub author: Option<ObjectId>,
    pub author_name: String,
    /// The token used, or `None` for an admin session.
    pub via_token: Option<TokenRef>,
}

fn change_type() -> TypeName {
    TypeName::from(THEME_CHANGE_TYPE)
}

/// The fields every theme record names its author with, besides the `author` link:
/// `author_name` and `via_token`. `ThemeRevision` rows carry the same two.
pub fn author_fields(actor: &Actor) -> FieldMap {
    HashMap::from([
        ("author_name".to_owned(), Value::String(actor.name.clone())),
        (
            "via_token".to_owned(),
            Value::String(actor.credential.via_token()),
        ),
    ])
}

/// Stage the link from `row.author` (a relation of `type_name`) to the actor's user.
/// If the user was deleted meanwhile, the transaction fails with `NotFound`.
pub fn stage_author(tx: &mut Transaction, type_name: &str, row: RowRef, actor: &Actor) {
    tx.link(type_name, row, AUTHOR_FIELD, actor.user);
}

/// Stage `change`'s audit row, and its author link, into `tx`: commit `tx` and the
/// row is written with the change, or not at all. `at` is the change's time (epoch
/// millis). Returns the row's reference within `tx`.
pub fn stage(tx: &mut Transaction, actor: &Actor, change: &ThemeChange, at: i64) -> RowRef {
    let (revision, draft) = match change.target {
        ChangeTarget::Draft(draft) => (0, draft.0),
        ChangeTarget::Revision(n) => (n, 0),
        ChangeTarget::Theme => (0, 0),
    };
    let mut fields = author_fields(actor);
    fields.extend([
        (
            "theme_id".to_owned(),
            Value::String(change.theme_id.clone()),
        ),
        ("at".to_owned(), Value::DateTime(at)),
        (
            "action".to_owned(),
            Value::String(change.action.as_str().to_owned()),
        ),
        (
            "paths".to_owned(),
            Value::Json(serde_json::json!(change.paths)),
        ),
        ("revision".to_owned(), Value::U64(revision)),
        ("draft".to_owned(), Value::U64(draft)),
    ]);
    let row = tx.create_row(THEME_CHANGE_TYPE, fields);
    stage_author(tx, THEME_CHANGE_TYPE, row, actor);
    row
}

/// Record `change` on its own, for a change that writes nothing else in the store.
/// A change that does write must [`stage`] its row into its own transaction instead.
pub async fn record(
    store: &dyn RhypeStore,
    actor: &Actor,
    change: &ThemeChange,
    at: i64,
) -> Result<ObjectId> {
    let mut tx = Transaction::new();
    stage(&mut tx, actor, change, at);
    let done = store.transaction(tx).await?;
    done.created
        .first()
        .copied()
        .ok_or_else(|| CoreError::Store("a committed audit row came back without its id".into()))
}

/// Stage the tie of draft `draft`'s rows to `revision`, the revision its publish
/// makes: each update is guarded on the row still having `revision` 0, so a row is
/// tied once, and a publish racing another tie of the same row fails as a
/// `Conflict` instead of retying it. `rows` comes from [`untied_rows`].
///
/// The caller must stage this in the publish transaction that is guarded on the
/// draft's `version` (as every publish is, section 4.1). That guard is what makes
/// `rows` complete: a draft write that commits after `rows` was read bumps the
/// version, so the publish fails and re-reads instead of leaving that write's row
/// untied for good.
pub fn stage_tie(tx: &mut Transaction, rows: &[ObjectId], revision: u64) {
    for id in rows {
        tx.update_if(
            THEME_CHANGE_TYPE,
            *id,
            HashMap::from([("revision".to_owned(), Value::U64(revision))]),
            Guard::field_eq("revision", GuardValue::U64(0)),
        );
    }
}

/// The rows of draft `draft` not yet tied to a revision, oldest first. Id 0 names no
/// draft (it is what non-draft rows store), so it has none.
pub async fn untied_rows(store: &dyn RhypeStore, draft: ObjectId) -> Result<Vec<ObjectId>> {
    if draft.0 == 0 {
        return Ok(Vec::new());
    }
    let rows = store
        .filter(FilterSpec {
            type_name: change_type(),
            field: "draft".to_owned(),
            op: Compare::Eq,
            value: Value::U64(draft.0),
            limit: None,
        })
        .await?;
    let mut untied: Vec<(i64, ObjectId)> = rows
        .iter()
        .filter(|o| o.fields.get("revision") == Some(&Value::U64(0)))
        .map(|o| (at_of(o), o.id))
        .collect();
    untied.sort();
    Ok(untied.into_iter().map(|(_, id)| id).collect())
}

/// Every audit row of theme `theme_id`, oldest first.
pub async fn list(store: &dyn RhypeStore, theme_id: &str) -> Result<Vec<ThemeChangeRow>> {
    let rows = store
        .filter(FilterSpec {
            type_name: change_type(),
            field: "theme_id".to_owned(),
            op: Compare::Eq,
            value: Value::String(theme_id.to_owned()),
            limit: None,
        })
        .await?;
    let ids: Vec<ObjectId> = rows.iter().map(|o| o.id).collect();
    let authors = store
        .get_links_many(&change_type(), &ids, AUTHOR_FIELD)
        .await?;
    let mut out: Vec<ThemeChangeRow> = rows
        .iter()
        .zip(authors)
        .map(|(o, author)| row_of(o, author.first().copied()))
        .collect();
    out.sort_by_key(|r| (r.at, r.id));
    Ok(out)
}

fn at_of(o: &Object) -> i64 {
    o.fields.get("at").and_then(Value::as_datetime).unwrap_or(0)
}

fn string_of(o: &Object, field: &str) -> String {
    match o.fields.get(field) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn u64_of(o: &Object, field: &str) -> u64 {
    match o.fields.get(field) {
        Some(Value::U64(n)) => *n,
        _ => 0,
    }
}

fn row_of(o: &Object, author: Option<ObjectId>) -> ThemeChangeRow {
    let paths = o
        .fields
        .get("paths")
        .and_then(Value::as_json)
        .and_then(|j| serde_json::from_value::<Vec<String>>(j.clone()).ok())
        .unwrap_or_default();
    ThemeChangeRow {
        id: o.id,
        theme_id: string_of(o, "theme_id"),
        at: at_of(o),
        action: ThemeAction::parse(&string_of(o, "action")),
        paths,
        revision: u64_of(o, "revision"),
        draft: u64_of(o, "draft"),
        author,
        author_name: string_of(o, "author_name"),
        via_token: TokenRef::from_field(&string_of(o, "via_token")),
    }
}

#[cfg(test)]
#[path = "theme_audit_tests.rs"]
mod tests;
