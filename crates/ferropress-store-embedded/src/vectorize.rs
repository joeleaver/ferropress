//! Enqueue `@vectorize` jobs for freshly written objects.
//!
//! At the pinned rhypedb rev the engine does NOT enqueue vectorization on its
//! own: `Database::create` / `update` write the object and stop, and the embed
//! worker only embeds what sits in the vectorizer's queue. So the embedded
//! adapter enqueues after each committed write itself. Without it no object
//! written through the embedded store is ever embedded, and vector search finds
//! nothing.
//!
//! The rule is rhypedb#69's (`Database::attach_vectorizer`, which moves this
//! into the engine): a committed `create`, `create_batch` or `update` enqueues
//! one job per `@vectorize` field of the written type whose SOURCE field the
//! write's own field set names, whatever its value. A write that leaves the
//! source field out gets no job: the vector depends only on the source text and
//! the model. Writing the source with unchanged text still re-embeds. All of one
//! write's jobs go in one `enqueue_many` transaction. Once #69 lands at the
//! pinned rev, this module is replaced by attaching the vectorizer at open.
//!
//! The enqueue runs AFTER the object write has committed (as in #69, it is not
//! part of the write's transaction). If it fails, the write must not be
//! reported as failed (the caller would retry and duplicate a create), so the
//! failure is logged at `error` level naming the objects: their vectors stay
//! stale until their source field is next written.

use rhypedb_engine::database::Database;
use rhypedb_engine::object::FieldMap as DbFieldMap;
use rhypedb_engine::vectorizer::{VectorizeJob, Vectorizer};

/// One job per (written row, `@vectorize` field of `type_name` whose source
/// field that row names). Empty when the type has no `@vectorize` field (or
/// does not exist) or no row names a source field.
fn jobs_for<'a>(
    db: &Database,
    type_name: &str,
    rows: impl IntoIterator<Item = (u64, &'a DbFieldMap)>,
) -> Vec<VectorizeJob> {
    let Some(type_def) = db.schema().get_type(type_name) else {
        return Vec::new();
    };
    let vectorized: Vec<_> = type_def
        .fields
        .iter()
        .filter_map(|f| f.vectorize().map(|v| (f, v)))
        .collect();
    if vectorized.is_empty() {
        return Vec::new();
    }
    let mut jobs = Vec::new();
    for (object_id, written) in rows {
        for (field, vec_def) in &vectorized {
            if written.contains_key(&vec_def.source_field) {
                jobs.push(VectorizeJob {
                    type_name: type_name.to_owned(),
                    object_id,
                    source_field: vec_def.source_field.clone(),
                    vector_field: field.name.clone(),
                    model: vec_def.model.clone(),
                });
            }
        }
    }
    jobs
}

/// Enqueue vectorization for `rows` (object id, the fields that write named),
/// all of type `type_name`, just committed. Blocking (one storage commit when
/// there is anything to enqueue); call from inside `spawn_blocking`.
pub(crate) fn enqueue_written<'a>(
    db: &Database,
    vectorizer: &Vectorizer,
    type_name: &str,
    rows: impl IntoIterator<Item = (u64, &'a DbFieldMap)>,
) {
    let jobs = jobs_for(db, type_name, rows);
    if jobs.is_empty() {
        return;
    }
    if let Err(e) = vectorizer.enqueue_many(&jobs) {
        let ids: Vec<u64> = jobs.iter().map(|j| j.object_id).collect();
        tracing::error!(
            type_name,
            ?ids,
            error = %e,
            "failed to enqueue vectorization; vectors stay stale until the source is next written"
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

    /// The cases rhypedb#69's engine tests pin, so moving to
    /// `attach_vectorizer` later cannot change behaviour unnoticed.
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

    #[tokio::test]
    async fn writes_that_do_not_name_the_source_field_enqueue_nothing() {
        let (_dir, store) = open_without_worker();
        let post = TypeName::from("Post");
        let mut f = FieldMap::new();
        f.insert("slug".into(), Value::String("no-body".into()));
        let id = store.create(&post, f).await.expect("create");
        assert_eq!(pending(&store), 0, "create without `plaintext`");

        let mut patch = FieldMap::new();
        patch.insert("title".into(), Value::String("retitled".into()));
        store.update(&post, id, patch).await.expect("update");
        assert_eq!(pending(&store), 0, "update without `plaintext`");

        let mut rows = vec![post_fields("with-body")];
        let mut bare = FieldMap::new();
        bare.insert("slug".into(), Value::String("bare".into()));
        rows.push(bare);
        store.create_batch(&post, rows).await.expect("batch");
        assert_eq!(pending(&store), 1, "only the row naming `plaintext`");
    }

    #[tokio::test]
    async fn rewriting_the_source_with_unchanged_text_re_embeds() {
        let (_dir, store) = open_without_worker();
        let post = TypeName::from("Post");
        let id = store.create(&post, post_fields("a")).await.expect("create");
        let mut patch = FieldMap::new();
        patch.insert("plaintext".into(), Value::String("body of a".into()));
        store.update(&post, id, patch).await.expect("update");
        assert_eq!(pending(&store), 2);
    }

    /// The plugin `content:write` port writes through the engine directly (to
    /// stamp the plugin origin), so it applies the same rule: a page stub has no
    /// body text and `set_meta` writes only `meta`, so neither names a source
    /// field and neither enqueues.
    #[test]
    fn content_writer_writes_follow_the_source_field_rule() {
        use ferropress_core::plugin_caps::ContentWriter;
        let (_dir, store) = open_without_worker();
        let id = store.create_page_stub("stub", "Stub").expect("stub");
        store
            .set_meta("Page", id, "ns", "k", serde_json::json!(1))
            .expect("set_meta");
        assert_eq!(pending(&store), 0);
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
