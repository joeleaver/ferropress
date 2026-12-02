//! Enqueue `@vectorize` jobs for freshly written objects.
//!
//! rhypedb's engine does NOT enqueue vectorization on its own: `Database::create`
//! / `update` write the object and stop. The embed worker only embeds what sits
//! in the vectorizer's queue, so whoever performs the write must enqueue a job per
//! `@vectorize` field. rhypedb-server does this in its `enqueue_vectorize` after
//! every create and update; this module is the embedded adapter's mirror of it.
//! Without it no object written through the embedded store is ever embedded, and
//! vector search finds nothing.
//!
//! Semantics mirror the server's: every create and every update re-enqueues every
//! `@vectorize` field of the written type (the worker re-embeds the CURRENT source
//! text, so a redundant job is harmless and idempotent). Unlike the server — which
//! enqueues one job per request and never for `create_batch` — the embedded adapter
//! also enqueues for each object of a batch create, in one transaction.
//!
//! The enqueue runs AFTER the object write has committed. If it fails, the write
//! must not be reported as failed (the caller would retry and duplicate a create),
//! so the failure is logged at `error` level naming the objects: their vectors stay
//! stale until the next write to them re-enqueues.

use rhypedb_engine::database::Database;
use rhypedb_engine::vectorizer::{VectorizeJob, Vectorizer};

/// Build one [`VectorizeJob`] per (object id, `@vectorize` field of `type_name`).
/// Empty when the type has no `@vectorize` field (or does not exist).
fn jobs_for(db: &Database, type_name: &str, ids: &[u64]) -> Vec<VectorizeJob> {
    let Some(type_def) = db.schema().get_type(type_name) else {
        return Vec::new();
    };
    let vectorized: Vec<_> = type_def
        .fields
        .iter()
        .filter_map(|f| f.vectorize().map(|v| (f, v)))
        .collect();
    ids.iter()
        .flat_map(|&object_id| {
            vectorized.iter().map(move |(field, vec_def)| VectorizeJob {
                type_name: type_name.to_owned(),
                object_id,
                source_field: vec_def.source_field.clone(),
                vector_field: field.name.clone(),
                model: vec_def.model.clone(),
            })
        })
        .collect()
}

/// Enqueue vectorization for `ids` (all of type `type_name`), just written.
/// Blocking (one storage commit); call from inside `spawn_blocking`.
pub(crate) fn enqueue_written(
    db: &Database,
    vectorizer: &Vectorizer,
    type_name: &str,
    ids: &[u64],
) {
    let jobs = jobs_for(db, type_name, ids);
    if let Err(e) = vectorizer.enqueue_many(&jobs) {
        tracing::error!(
            type_name,
            ?ids,
            error = %e,
            "failed to enqueue vectorization; vectors stay stale until the next write"
        );
    }
}

#[cfg(test)]
mod tests {
    use ferropress_core::store::RhypeStore;
    use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};

    use crate::EmbeddedStore;

    /// Open with NO embed worker, so the queue is never drained and its depth is
    /// exactly the number of jobs enqueued.
    fn open_without_worker() -> (tempfile::TempDir, EmbeddedStore) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = EmbeddedStore::open_with_embed_workers(dir.path(), 0).expect("open");
        (dir, store)
    }

    fn post_fields(slug: &str) -> FieldMap {
        let mut f = FieldMap::new();
        f.insert("slug".into(), Value::String(slug.into()));
        f.insert("plaintext".into(), Value::String(format!("body of {slug}")));
        f
    }

    fn pending(store: &EmbeddedStore) -> usize {
        store.vectorizer().status().pending
    }

    #[tokio::test]
    async fn create_update_and_batch_enqueue_one_job_per_vectorized_field() {
        let (_dir, store) = open_without_worker();
        let post = TypeName::from("Post");
        assert_eq!(pending(&store), 0);

        // Post has exactly one @vectorize field (`search` from `plaintext`).
        let id = store.create(&post, post_fields("a")).await.expect("create");
        assert_eq!(pending(&store), 1, "create must enqueue");

        let mut patch = FieldMap::new();
        patch.insert("plaintext".into(), Value::String("edited".into()));
        store.update(&post, id, patch).await.expect("update");
        assert_eq!(pending(&store), 2, "update must enqueue");

        let ids = store
            .create_batch(&post, vec![post_fields("b"), post_fields("c")])
            .await
            .expect("batch");
        assert_eq!(ids.len(), 2);
        assert_eq!(pending(&store), 4, "create_batch must enqueue per object");
    }

    /// The plugin `content:write` port writes through the engine directly (to stamp
    /// the plugin origin), so it must enqueue too.
    #[test]
    fn content_writer_create_and_set_meta_enqueue() {
        use ferropress_core::plugin_caps::ContentWriter;
        let (_dir, store) = open_without_worker();
        let id = store.create_page_stub("stub", "Stub").expect("stub");
        assert_eq!(pending(&store), 1, "create_page_stub must enqueue");
        store
            .set_meta("Page", id, "ns", "k", serde_json::json!(1))
            .expect("set_meta");
        assert_eq!(pending(&store), 2, "set_meta must enqueue");
    }

    #[tokio::test]
    async fn types_without_vectorize_enqueue_nothing() {
        let (_dir, store) = open_without_worker();
        let mut f = FieldMap::new();
        f.insert("key".into(), Value::String("k".into()));
        f.insert("value".into(), Value::String("v".into()));
        let ObjectId(_) = store
            .create(&TypeName::from("Setting"), f)
            .await
            .expect("create");
        assert_eq!(pending(&store), 0);
    }
}
