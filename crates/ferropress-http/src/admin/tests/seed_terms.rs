//! Shared test fixtures: taxonomy and term rows seeded straight into the store.

use std::collections::HashMap;
use std::sync::Arc;

use ferropress_core::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};

/// Seed a taxonomy row (the migrate tool's shape). Returns the new id.
pub(crate) async fn seed_taxonomy(
    store: &Arc<dyn RhypeStore>,
    key: &str,
    hierarchical: bool,
    multiple: bool,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("key".to_owned(), Value::String(key.to_owned()));
    f.insert("label".to_owned(), Value::String(key.to_owned()));
    f.insert("hierarchical".to_owned(), Value::Bool(hierarchical));
    f.insert("multiple".to_owned(), Value::Bool(multiple));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    store
        .create(&TypeName::from("Taxonomy"), f)
        .await
        .expect("seed taxonomy")
}

/// Seed a Term row DIRECTLY (bypassing the admin handlers' own validation) linked
/// to `taxonomy_id` and, optionally, a parent term — for tests that need term
/// fixtures without exercising `create`'s own guards. `meta` starts empty (rev 0
/// — a genuinely never-touched term, matching what a migrate-tool-seeded row
/// looks like before its first admin edit).
pub(crate) async fn seed_term(
    store: &Arc<dyn RhypeStore>,
    taxonomy_id: ObjectId,
    slug: &str,
    name: &str,
    parent: Option<ObjectId>,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("name".to_owned(), Value::String(name.to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String(name.to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = store
        .create(&TypeName::from("Term"), f)
        .await
        .expect("seed term");
    store
        .link(
            &Edge {
                type_name: TypeName::from("Term"),
                id,
                field: "taxonomy".to_owned(),
            },
            taxonomy_id,
            HashMap::new(),
        )
        .await
        .expect("link term taxonomy");
    if let Some(p) = parent {
        store
            .link(
                &Edge {
                    type_name: TypeName::from("Term"),
                    id,
                    field: "parent".to_owned(),
                },
                p,
                HashMap::new(),
            )
            .await
            .expect("link term parent");
    }
    id
}
