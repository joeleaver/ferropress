//! The form usage index: which forms each post, page or widget embeds, kept by the store
//! so a form still embedded can never be deleted (`docs/design/forms.md`, 3.1).
//!
//! It mirrors [`crate::media_usage`]. For each holder that embeds forms there is one
//! [`FORM_USAGE_TYPE`] row, its *form set*: a `holder` key (`@unique`, the same
//! `post:12` keys as the media index), a link to the holder row (`@on_delete(cascade)`),
//! and a to-many `forms` link to every form it embeds, declared `@on_delete(deny)`. So the
//! store refuses to delete a form a set lists ([`crate::CoreError::DeleteDenied`]), and
//! the index answers "which pages embed this form" ([`holders_of`]), which a form edit
//! re-prerenders.
//!
//! ## The write
//!
//! A holder's form set is written in the same transaction as the holder, by the media
//! index's holder writes ([`crate::media_usage::update_holder`],
//! [`crate::media_usage::create_holder`]), with the same rules: the set is replaced, never
//! edited (the old one deleted with a guard that it is still the set under its key), so
//! two writes of one holder can't both commit on the same old state; and a write may keep
//! an embed of a form that is gone or in the trash, but never **add** one
//! ([`crate::media_usage::UsageError::MissingForms`]). A holder that embeds no form has no
//! set (a write that leaves it embedding none deletes the set it had), so posts without
//! forms cost nothing. A form in the trash is still listed: it can be restored, and
//! deleting it for good is refused while it is embedded.
//!
//! A holder created in the same transaction gets its set under a pending key, renamed once
//! the commit names the id; [`reconcile_all`], run at boot, settles a set a crash left
//! pending, and brings every set in line with its holder.
//!
//! Form sets are deleted the plain way (no id fence): nothing names one by id.

mod reconcile;

pub use reconcile::reconcile_all;

use std::collections::{BTreeMap, BTreeSet};

use crate::block::BlockTree;
use crate::error::Result;
use crate::forms::FORM_TYPE;
use crate::media_usage::HolderKind;
use crate::query::{Compare, Edge, FilterSpec};
use crate::store::RhypeStore;
use crate::txn::{Guard, GuardValue, RowRef, Transaction};
use crate::value::{FieldMap, ObjectId, TypeName, Value};

pub use crate::forms::FORM_USAGE_TYPE;

/// The `Form` back-relation listing the form sets that name a form: the inverse of
/// `FormUsage.forms`, which [`holders_of`] traverses.
pub const FORM_USAGES_FIELD: &str = "usages";

/// The uuids of the forms a holder embeds.
pub type FormRefs = BTreeSet<String>;

/// The holder kinds a form set can belong to (a setting never embeds a form).
pub const FORM_HOLDER_KINDS: [HolderKind; 3] =
    [HolderKind::Post, HolderKind::Page, HolderKind::Widget];

/// Whether rows of `kind` can embed forms.
pub fn holds_forms(kind: HolderKind) -> bool {
    FORM_HOLDER_KINDS.contains(&kind)
}

/// The fields of a `kind` row its form embeds are read from: a post's or page's
/// `block_tree`. (A widget embeds none yet: the `form` widget kind is its own slice.)
fn source_fields(kind: HolderKind) -> &'static [&'static str] {
    match kind {
        HolderKind::Post | HolderKind::Page => &["block_tree"],
        // A form never embeds another form (`validate_form_body` refuses it).
        HolderKind::Widget | HolderKind::Setting | HolderKind::Form => &[],
    }
}

/// The forms a `kind` row with these fields embeds. A body that doesn't parse embeds
/// nothing (it can't render one either).
pub fn refs_of(kind: HolderKind, fields: &FieldMap) -> FormRefs {
    match (kind, fields.get("block_tree")) {
        (HolderKind::Post | HolderKind::Page, Some(Value::Json(json))) => {
            BlockTree::from_json_value(json.clone())
                .map(|tree| tree.referenced_forms())
                .unwrap_or_default()
        }
        _ => FormRefs::new(),
    }
}

/// Whether a patch of a `kind` row can change the forms it embeds.
pub fn patch_touches(kind: HolderKind, patch: &FieldMap) -> bool {
    source_fields(kind).iter().any(|f| patch.contains_key(*f))
}

/// What a holder's form embeds name, in the store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    /// Every form named that exists, in the trash or not: what the set protects.
    pub forms: BTreeSet<ObjectId>,
    /// The uuids naming no form, or a form in the trash: an embed of one may be kept,
    /// never added.
    pub unavailable: FormRefs,
}

/// Look up the forms `refs` name.
pub async fn resolve(store: &dyn RhypeStore, refs: &FormRefs) -> Result<Resolved> {
    let mut out = Resolved::default();
    for uuid in refs {
        let found = store
            .filter(FilterSpec {
                type_name: TypeName::from(FORM_TYPE),
                field: "uuid".to_owned(),
                op: Compare::Eq,
                value: Value::String(uuid.clone()),
                limit: Some(1),
            })
            .await?
            .into_iter()
            .next();
        match found {
            Some(form) => {
                out.forms.insert(form.id);
                if matches!(form.get("trashed_at"), Some(Value::DateTime(_))) {
                    out.unavailable.insert(uuid.clone());
                }
            }
            None => {
                out.unavailable.insert(uuid.clone());
            }
        }
    }
    Ok(out)
}

/// The form set stored under `key`, if any. Read it BEFORE the holder row it describes.
pub async fn current_set(store: &dyn RhypeStore, key: &str) -> Result<Option<ObjectId>> {
    Ok(store
        .filter(FilterSpec {
            type_name: TypeName::from(FORM_USAGE_TYPE),
            field: "holder".to_owned(),
            op: Compare::Eq,
            value: Value::String(key.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next()
        .map(|row| row.id))
}

/// Stage into `txn` the replacement of a holder's form set: delete `current` (guarded on
/// still being the set under `key`), then, when `forms` isn't empty, create a set under
/// `key` linked to the holder row and to every form in `forms`. Answers whether it staged
/// a create (the transaction's next one). `kind` must hold forms ([`holds_forms`]).
pub fn stage_replace(
    txn: &mut Transaction,
    kind: HolderKind,
    key: &str,
    holder: RowRef,
    current: Option<ObjectId>,
    forms: &BTreeSet<ObjectId>,
) -> bool {
    debug_assert!(holds_forms(kind), "a {kind:?} never embeds forms");
    if let Some(set) = current {
        txn.delete_if(
            FORM_USAGE_TYPE,
            set,
            Guard::field_eq("holder", GuardValue::String(key.to_owned())),
        );
    }
    if forms.is_empty() {
        return false;
    }
    let set = txn.create_row(
        FORM_USAGE_TYPE,
        FieldMap::from([("holder".to_owned(), Value::String(key.to_owned()))]),
    );
    txn.link(FORM_USAGE_TYPE, set, kind.field(), holder);
    for id in forms {
        txn.link(FORM_USAGE_TYPE, set, "forms", *id);
    }
    true
}

/// Every holder whose form set lists `form`: the posts, pages and widgets that embed it,
/// by kind, in id order. One indexed traversal from the form (`Form.usages`, the inverse of
/// `FormUsage.forms`) finds its sets, and one batched read per holder kind their holders,
/// so the cost follows how often the form is embedded, not how many sets the site has: a
/// form save calls this to re-render the pages that show it.
pub async fn holders_of(
    store: &dyn RhypeStore,
    form: ObjectId,
) -> Result<BTreeMap<HolderKind, Vec<ObjectId>>> {
    let sets: Vec<ObjectId> = store
        .get_links(&Edge {
            type_name: TypeName::from(FORM_TYPE),
            id: form,
            field: FORM_USAGES_FIELD.to_owned(),
        })
        .await?
        .into_iter()
        .map(|(set, _)| set)
        .collect();
    let mut out: BTreeMap<HolderKind, Vec<ObjectId>> = BTreeMap::new();
    if sets.is_empty() {
        return Ok(out);
    }
    let usage = TypeName::from(FORM_USAGE_TYPE);
    for kind in FORM_HOLDER_KINDS {
        let holders = store.get_links_many(&usage, &sets, kind.field()).await?;
        let mut ids: Vec<ObjectId> = holders.into_iter().flatten().collect();
        if ids.is_empty() {
            continue;
        }
        ids.sort();
        ids.dedup();
        out.insert(kind, ids);
    }
    Ok(out)
}

/// The holder row form set `set` is linked to.
pub(crate) async fn holder_of(
    store: &dyn RhypeStore,
    set: ObjectId,
) -> Result<Option<(HolderKind, ObjectId)>> {
    for kind in FORM_HOLDER_KINDS {
        let links = store
            .get_links(&Edge {
                type_name: TypeName::from(FORM_USAGE_TYPE),
                id: set,
                field: kind.field().to_owned(),
            })
            .await?;
        if let Some((id, _)) = links.first() {
            return Ok(Some((kind, *id)));
        }
    }
    Ok(None)
}
