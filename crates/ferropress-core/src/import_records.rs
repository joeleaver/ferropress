//! What an import made of each object it read: one [`IMPORT_RECORD_TYPE`] row per source
//! object, so running the same import again changes only what changed at the source.
//!
//! A record is keyed by the source and the object's id there (`wp:example.com:post:42`,
//! `@unique`), and names the Ferropress object it became (`target_type`, `target_id`).
//! It keeps two hashes:
//!
//! - the **fingerprint** of the source data the object was made from: an unchanged
//!   fingerprint means there is nothing to do;
//! - the **stamp** of the Ferropress object as the import left it: when the object's
//!   stamp now differs, someone edited it here, and a changed source is a conflict
//!   rather than an update.
//!
//! An **adopted** record names an object that existed before the import and was matched
//! rather than created (a user found by email); an import never changes one.
//!
//! The rows are the importer's own bookkeeping, never content: nothing renders them, and
//! every object they name is written through the admin services. `docs/import.md` has the
//! rules a re-run follows.

use std::collections::HashMap;

use crate::IMPORT_RECORD_TYPE;
use crate::error::Result;
use crate::query::{Compare, FilterSpec};
use crate::store::RhypeStore;
use crate::value::{FieldMap, Object, ObjectId, TypeName, Value};

/// One record, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRecord {
    /// The row's own id (`None` before it is written).
    pub id: Option<ObjectId>,
    /// `<source>:<kind>:<source id>`.
    pub key: String,
    /// The source the record belongs to (`wp:example.com`).
    pub source: String,
    /// What the source object was (`author`, `term`, `post`, …).
    pub kind: String,
    /// The Ferropress type it became.
    pub target_type: String,
    pub target_id: u64,
    pub fingerprint: String,
    pub stamp: String,
    pub adopted: bool,
    /// When the record was last written, epoch millis.
    pub imported_at: i64,
}

impl ImportRecord {
    fn from_object(obj: &Object) -> Self {
        let s = |k: &str| match obj.get(k) {
            Some(Value::String(v)) => v.clone(),
            _ => String::new(),
        };
        Self {
            id: Some(obj.id),
            key: s("key"),
            source: s("source"),
            kind: s("kind"),
            target_type: s("target_type"),
            target_id: match obj.get("target_id") {
                Some(Value::U64(v)) => *v,
                _ => 0,
            },
            fingerprint: s("fingerprint"),
            stamp: s("stamp"),
            adopted: matches!(obj.get("adopted"), Some(Value::Bool(true))),
            imported_at: obj
                .get("imported_at")
                .and_then(Value::as_datetime)
                .unwrap_or(0),
        }
    }

    fn fields(&self) -> FieldMap {
        let mut f = FieldMap::new();
        f.insert("key".to_owned(), Value::String(self.key.clone()));
        f.insert("source".to_owned(), Value::String(self.source.clone()));
        f.insert("kind".to_owned(), Value::String(self.kind.clone()));
        f.insert(
            "target_type".to_owned(),
            Value::String(self.target_type.clone()),
        );
        f.insert("target_id".to_owned(), Value::U64(self.target_id));
        f.insert(
            "fingerprint".to_owned(),
            Value::String(self.fingerprint.clone()),
        );
        f.insert("stamp".to_owned(), Value::String(self.stamp.clone()));
        f.insert("adopted".to_owned(), Value::Bool(self.adopted));
        f.insert("imported_at".to_owned(), Value::DateTime(self.imported_at));
        f
    }
}

/// The record key of a source object: `<source>:<kind>:<id>`.
pub fn record_key(source: &str, kind: &str, id: &str) -> String {
    format!("{source}:{kind}:{id}")
}

/// Every record of one source, by key.
pub async fn load_source(
    store: &dyn RhypeStore,
    source: &str,
) -> Result<HashMap<String, ImportRecord>> {
    let rows = store
        .filter(FilterSpec {
            type_name: TypeName::from(IMPORT_RECORD_TYPE),
            field: "source".to_owned(),
            op: Compare::Eq,
            value: Value::String(source.to_owned()),
            limit: None,
        })
        .await?;
    Ok(rows
        .iter()
        .map(ImportRecord::from_object)
        .map(|r| (r.key.clone(), r))
        .collect())
}

/// Write a record: a new row when it has no id, else an update of its row. Returns
/// the record with its id.
pub async fn save(store: &dyn RhypeStore, mut record: ImportRecord) -> Result<ImportRecord> {
    let ty = TypeName::from(IMPORT_RECORD_TYPE);
    match record.id {
        Some(id) => store.update(&ty, id, record.fields()).await?,
        None => record.id = Some(store.create(&ty, record.fields()).await?),
    }
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_round_trips_through_its_fields() {
        let record = ImportRecord {
            id: Some(ObjectId(9)),
            key: record_key("wp:example.com", "post", "42"),
            source: "wp:example.com".to_owned(),
            kind: "post".to_owned(),
            target_type: "Post".to_owned(),
            target_id: 7,
            fingerprint: "f".to_owned(),
            stamp: "s".to_owned(),
            adopted: true,
            imported_at: 5,
        };
        let obj = Object {
            type_name: TypeName::from(IMPORT_RECORD_TYPE),
            id: ObjectId(9),
            fields: record.fields(),
        };
        assert_eq!(ImportRecord::from_object(&obj), record);
        assert_eq!(record.key, "wp:example.com:post:42");
    }
}
