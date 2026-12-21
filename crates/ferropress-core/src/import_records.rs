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
//! A post's or page's record also says which converter made its body (`converter`,
//! `ferropress_import::content::CONVERTER_VERSION`; 0 on a record written before it was
//! recorded) and the codes that conversion reported (`lossy_codes`), so a re-run after an
//! upgrade can tell a body a newer converter carries over better.
//!
//! A term's record is keyed by its slug (`…:term:category:news`), so a category the export
//! gives an ID has a second record, of kind [`CATEGORY_ID_KIND`], keyed by that ID and naming
//! the same term: what a `/?cat=3` link is answered from. It has no fingerprint or stamp.
//! An author is keyed by its login, and one the export gives an ID has a second record too,
//! of kind [`AUTHOR_ID_KIND`], answering `/?author=2`.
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

/// The kind of the record that says which term a WordPress category ID became.
pub const CATEGORY_ID_KIND: &str = "category_id";

/// The kind of the record that says which user a WordPress author ID became (the author's
/// own record is keyed by its login).
pub const AUTHOR_ID_KIND: &str = "author_id";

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
    /// The converter version that made a post's or page's body; 0 for any other kind,
    /// and for a record written before versions were recorded.
    pub converter: u64,
    /// The codes that conversion reported, sorted, each once (empty for other kinds and
    /// for version 0, which did not record them).
    pub lossy_codes: Vec<String>,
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
            converter: match obj.get("converter") {
                Some(Value::U64(v)) => *v,
                _ => 0,
            },
            lossy_codes: s("lossy_codes")
                .split(',')
                .filter(|c| !c.is_empty())
                .map(str::to_owned)
                .collect(),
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
        f.insert("converter".to_owned(), Value::U64(self.converter));
        // Codes are `snake_case` words, so a comma never occurs in one.
        f.insert(
            "lossy_codes".to_owned(),
            Value::String(self.lossy_codes.join(",")),
        );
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
            converter: 1,
            lossy_codes: vec!["block_unsupported".to_owned(), "table_flattened".to_owned()],
        };
        let obj = Object {
            type_name: TypeName::from(IMPORT_RECORD_TYPE),
            id: ObjectId(9),
            fields: record.fields(),
        };
        assert_eq!(ImportRecord::from_object(&obj), record);
        assert_eq!(record.key, "wp:example.com:post:42");
    }

    #[test]
    fn a_record_from_before_converter_versions_reads_as_version_0() {
        let mut fields = FieldMap::new();
        fields.insert("key".to_owned(), Value::String("wp:x:post:1".to_owned()));
        fields.insert("target_id".to_owned(), Value::U64(3));
        let obj = Object {
            type_name: TypeName::from(IMPORT_RECORD_TYPE),
            id: ObjectId(1),
            fields,
        };
        let record = ImportRecord::from_object(&obj);
        assert_eq!(record.converter, 0);
        assert!(record.lossy_codes.is_empty());
    }
}
