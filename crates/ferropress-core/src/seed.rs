//! Idempotent provisioning of the data every Ferropress site needs to exist.
//!
//! Called from `ferropress-schema migrate` AND from every server start, against
//! whichever store backend is configured, so a fresh database (embedded or a
//! remote rhypedb server provisioned out of band) is usable without a separate
//! migration step.
//!
//! Idempotence rides the schema's `@unique` constraint rather than a
//! check-then-create: each default is simply created, and a
//! [`CoreError::UniqueViolation`] means it already exists — which is exactly the
//! desired end state. That is race-free across concurrent boots (two servers
//! starting against one remote database both succeed; exactly one copy lands)
//! and costs one round-trip per default.

use crate::TAXONOMY_TYPE;
use crate::error::{CoreError, Result};
use crate::store::RhypeStore;
use crate::value::{FieldMap, TypeName, Value};

/// The WP-default taxonomies every site starts with:
/// `(key, label, hierarchical)`, all multi-assign.
pub const DEFAULT_TAXONOMIES: [(&str, &str, bool); 2] =
    [("category", "Categories", true), ("tag", "Tags", false)];

/// What happened to one default during a seed run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedOutcome {
    /// It did not exist and was created by this run.
    Created,
    /// It already existed (its `@unique` key collided); left untouched.
    AlreadyPresent,
}

/// Create the [`DEFAULT_TAXONOMIES`] that do not exist yet. Returns each
/// taxonomy key with its outcome, in declaration order. Any error other than the
/// expected `UniqueViolation` (the store is unreachable, the schema lacks the
/// type) is returned unchanged.
pub async fn seed_default_taxonomies(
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
        let outcome = match store.create(&TypeName::from(TAXONOMY_TYPE), fields).await {
            Ok(_) => SeedOutcome::Created,
            Err(CoreError::UniqueViolation { .. }) => SeedOutcome::AlreadyPresent,
            Err(e) => return Err(e),
        };
        report.push((key, outcome));
    }
    Ok(report)
}
