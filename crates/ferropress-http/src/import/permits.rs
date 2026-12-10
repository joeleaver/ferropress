//! What the importing user may write (`docs/import.md`, *Who may import what*).
//!
//! Every step asks before each write it would make whether the importing user's role
//! allows it. When it does not, the object is skipped and reported `not_permitted`,
//! and the run notes it. A dry run asks the same questions at the same points, so it
//! finds everything a real run would be refused. That is the preflight: [`super::apply`]
//! runs it first for a user who lacks any capability an import can need, and writes
//! nothing when it finds something, unless the caller chose to skip those objects.

use std::collections::BTreeMap;

use serde::Serialize;

use ferropress_core::role::Capability;
use ferropress_import::report::{Level, Subject};

use ferropress_core::value::{ObjectId, TypeName};

use super::Run;
use super::ledger::{Did, Plan};
use crate::admin::AdminError;

/// Every capability some step of an import can need. A user who holds them all (an
/// Administrator) needs no preflight.
pub(super) const IMPORT_CAPS: [Capability; 10] = [
    Capability::ManageUsers,
    Capability::ManageTerms,
    Capability::UploadMedia,
    Capability::ManageRedirects,
    Capability::EditOwnContent,
    Capability::PublishOwnContent,
    Capability::EditOthersContent,
    Capability::PublishOthersContent,
    Capability::CommentModerate,
    Capability::ManageMenus,
];

/// One kind of thing the importing user may not do, and how many objects it held back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Denied {
    /// The kind of object (`author`, `term`, `media`, `post`, `page`, `comment`, `menu`,
    /// `redirect`).
    pub kind: &'static str,
    /// The capability it needs (`manage_users`, …).
    pub capability: Capability,
    /// What it is for, in words.
    pub what: &'static str,
    /// How many objects of the export it held back.
    pub count: usize,
}

/// What a run was refused, by kind and capability.
#[derive(Debug, Default)]
pub(super) struct Denials(BTreeMap<(&'static str, Capability), (&'static str, usize)>);

impl Denials {
    pub(super) fn into_list(self) -> Vec<Denied> {
        self.0
            .into_iter()
            .map(|((kind, capability), (what, count))| Denied {
                kind,
                capability,
                what,
                count,
            })
            .collect()
    }
}

/// The snake_case name of a capability, as roles and the API spell it.
pub fn capability_name(cap: Capability) -> String {
    serde_json::to_value(cap)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

impl Run<'_> {
    /// Whether the importing user holds `cap`. When not, `subject` is reported
    /// `not_permitted` (`what` says what it was for) and noted; the caller skips it.
    pub(super) fn permitted(
        &mut self,
        cap: Capability,
        kind: &'static str,
        subject: &Subject,
        what: &'static str,
    ) -> bool {
        if self.who.role.has(cap) {
            return true;
        }
        self.denied.0.entry((kind, cap)).or_insert((what, 0)).1 += 1;
        self.push(
            Level::Warning,
            "not_permitted",
            subject,
            format!(
                "{what} needs the {} capability, which the importing user does not have; skipped",
                capability_name(cap)
            ),
        );
        false
    }

    /// Whether `plan` may go ahead: anything that keeps the object as it is may; a
    /// create or an update needs `cap` ([`Self::permitted`]).
    pub(super) fn may_write(
        &mut self,
        plan: &Plan,
        cap: Capability,
        kind: &'static str,
        subject: &Subject,
        what: &'static str,
    ) -> bool {
        match plan {
            Plan::Keep { .. } | Plan::Conflict => true,
            Plan::Create | Plan::Update { .. } => self.permitted(cap, kind, subject, what),
        }
    }
}

/// Whether the entry (a post or page) `plan` would write may be written: writing it
/// needs editing own content, or others' when `own` is false (its author, or the author
/// it has now, is someone else); and publishing, own or others', when it is or would
/// be in a published state.
pub(super) fn may_write_entry(
    run: &mut Run<'_>,
    plan: &Plan,
    kind: &'static str,
    subject: &Subject,
    own: bool,
    publishes: bool,
) -> bool {
    if !matches!(plan, Plan::Create | Plan::Update { .. }) {
        return true;
    }
    let (edit, publish, edit_what, publish_what) = if own {
        (
            Capability::EditOwnContent,
            Capability::PublishOwnContent,
            "writing it",
            "publishing it",
        )
    } else {
        (
            Capability::EditOthersContent,
            Capability::PublishOthersContent,
            "writing it in another author's name",
            "publishing it in another author's name",
        )
    };
    run.permitted(edit, kind, subject, edit_what)
        && (!publishes || run.permitted(publish, kind, subject, publish_what))
}

/// One object of a step whose current state the importing user may not read through
/// its service (menus, redirects): planned from its record alone, its target read
/// from the store only to know it still exists. Kept as it is when nothing changed;
/// a write it would need is refused ([`Run::permitted`]).
#[allow(clippy::too_many_arguments)]
pub(super) async fn plan_unreadable(
    run: &mut Run<'_>,
    kind: &'static str,
    id_key: &str,
    fingerprint: &str,
    target_type: &str,
    subject: &Subject,
    cap: Capability,
    what: &'static str,
) -> Result<(), AdminError> {
    let record = run
        .ledger
        .record(kind, id_key)
        .map(|r| (r.target_id, r.stamp.clone()));
    let current = match record {
        Some((target, stamp)) => {
            match run
                .state
                .store
                .get(&TypeName::from(target_type), ObjectId(target))
                .await
            {
                Ok(_) => Some(stamp),
                Err(ferropress_core::error::CoreError::NotFound { .. }) => None,
                Err(e) => return Err(e.into()),
            }
        }
        None => None,
    };
    let plan = run.ledger.plan(
        &mut run.report,
        subject,
        kind,
        id_key,
        fingerprint,
        current.as_deref(),
    );
    match plan {
        Plan::Keep { adopted, .. } => run.ledger.count(
            kind,
            if adopted {
                Did::Adopted
            } else {
                Did::Unchanged
            },
        ),
        Plan::Conflict => {}
        Plan::Create | Plan::Update { .. } => {
            run.permitted(cap, kind, subject, what);
            run.ledger.count(kind, Did::Skipped);
        }
    }
    Ok(())
}

/// Whether a status is a published state (publishing into or out of it is a publish
/// act, as the services count it).
pub(super) fn is_public_status(status: &str) -> bool {
    matches!(status, "published" | "scheduled" | "private")
}
