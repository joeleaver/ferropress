//! Idempotent, once-per-site provisioning of the data a fresh Ferropress site
//! starts with (today: the default taxonomies).
//!
//! [`provision_defaults`] is THE entry point. It runs on every server start and
//! from `ferropress-schema migrate`, against whichever store backend is
//! configured, so a fresh database (embedded, or a remote rhypedb server
//! provisioned out of band) is usable without a separate migration step.
//!
//! # Seeded once, never again
//!
//! The defaults are a starting point, not an invariant: a site owner may delete
//! or re-key "Categories" or "Tags", and a restart must not bring them back. So
//! a completed seed records a marker, the `Setting` row [`SEED_MARKER_KEY`];
//! once it exists, provisioning does nothing. "Never seeded" (no marker) and
//! "deleted on purpose" (marker present, row gone) are thereby distinct.
//!
//! # Order, crashes and concurrent boots
//!
//! The defaults are created first and the marker last, so a boot that dies
//! between the two simply seeds again next time. Each create rides the schema's
//! `@unique` constraint rather than a check-then-create: a
//! [`CoreError::UniqueViolation`] means the row already exists, which is the
//! desired end state. Two processes booting at once against one database (the
//! remote store) therefore both succeed, and exactly one copy of each default
//! and of the marker lands. A store seeded before the marker existed (by an
//! older release) gets every default reported as already present and the marker
//! written.
//!
//! The one window left open: a default deleted by a user *while* another
//! process is still inside its first-ever seed (it read "no marker" before the
//! first seed finished) can be recreated by that process. That needs a user
//! acting on a site whose very first boot is still in progress, and closing it
//! would need a cross-type transaction the store port does not offer.

use crate::error::{CoreError, Result};
use crate::query::{Compare, FilterSpec};
use crate::store::RhypeStore;
use crate::value::{FieldMap, TypeName, Value};
use crate::{SETTING_TYPE, TAXONOMY_TYPE};

/// The WP-default taxonomies every site starts with:
/// `(key, label, hierarchical)`, all multi-assign.
pub const DEFAULT_TAXONOMIES: [(&str, &str, bool); 2] =
    [("category", "Categories", true), ("tag", "Tags", false)];

/// The `Setting` key whose row records that the defaults were seeded. Not a
/// site setting: the settings overlay only reads keys its schema names, so
/// this row is invisible to themes and the settings screen.
pub const SEED_MARKER_KEY: &str = "core.seed.default_taxonomies";

/// The marker's stored value (JSON, like every `Setting` value): the seed
/// generation that completed. Generation 1 is the two [`DEFAULT_TAXONOMIES`].
/// Today only the marker's presence is checked; the value is recorded so a
/// later release that adds defaults can read it and seed just the new ones.
pub const SEED_GENERATION: u32 = 1;

/// What happened to one default during a seed run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedOutcome {
    /// It did not exist and was created by this run.
    Created,
    /// It already existed (its `@unique` key collided); left untouched.
    AlreadyPresent,
}

/// What one [`provision_defaults`] call did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provisioned {
    /// The marker was already present: the site was seeded before, so nothing
    /// was created (even if a default has since been deleted).
    AlreadySeeded,
    /// This call ran the seed: each default taxonomy key with its outcome, in
    /// declaration order, and the marker is now present.
    Seeded(Vec<(&'static str, SeedOutcome)>),
}

/// Seed the defaults unless this site was seeded before (see the module docs).
/// Any error other than the expected `UniqueViolation` (the store is
/// unreachable, the schema lacks a type) is returned unchanged, and leaves the
/// marker unwritten so the next call retries.
pub async fn provision_defaults(store: &dyn RhypeStore) -> Result<Provisioned> {
    if seed_marker_present(store).await? {
        return Ok(Provisioned::AlreadySeeded);
    }
    let report = create_default_taxonomies(store).await?;
    write_seed_marker(store).await?;
    Ok(Provisioned::Seeded(report))
}

/// Whether the [`SEED_MARKER_KEY`] row exists.
pub async fn seed_marker_present(store: &dyn RhypeStore) -> Result<bool> {
    let hits = store
        .filter(FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: Value::String(SEED_MARKER_KEY.to_owned()),
            limit: Some(1),
        })
        .await?;
    Ok(!hits.is_empty())
}

/// Create each default; one that already exists is reported, not an error.
async fn create_default_taxonomies(
    store: &dyn RhypeStore,
) -> Result<Vec<(&'static str, SeedOutcome)>> {
    let mut report = Vec::with_capacity(DEFAULT_TAXONOMIES.len());
    for (key, label, hierarchical) in DEFAULT_TAXONOMIES {
        let mut fields = FieldMap::new();
        fields.insert("key".to_owned(), Value::String(key.to_owned()));
        fields.insert("label".to_owned(), Value::String(label.to_owned()));
        fields.insert("hierarchical".to_owned(), Value::Bool(hierarchical));
        fields.insert("multiple".to_owned(), Value::Bool(true));
        fields.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
        let outcome = created_or_present(store, TAXONOMY_TYPE, fields).await?;
        report.push((key, outcome));
    }
    Ok(report)
}

/// Record the completed seed. A concurrent boot that wrote it first is fine.
async fn write_seed_marker(store: &dyn RhypeStore) -> Result<()> {
    let mut fields = FieldMap::new();
    fields.insert("key".to_owned(), Value::String(SEED_MARKER_KEY.to_owned()));
    fields.insert(
        "value".to_owned(),
        Value::String(SEED_GENERATION.to_string()),
    );
    fields.insert("autoload".to_owned(), Value::Bool(false));
    created_or_present(store, SETTING_TYPE, fields).await?;
    Ok(())
}

/// Create a row whose `@unique` key may already be taken.
async fn created_or_present(
    store: &dyn RhypeStore,
    type_name: &str,
    fields: FieldMap,
) -> Result<SeedOutcome> {
    match store.create(&TypeName::from(type_name), fields).await {
        Ok(_) => Ok(SeedOutcome::Created),
        Err(CoreError::UniqueViolation { .. }) => Ok(SeedOutcome::AlreadyPresent),
        Err(e) => Err(e),
    }
}
