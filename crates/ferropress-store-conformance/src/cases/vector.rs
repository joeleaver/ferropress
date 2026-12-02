//! Vector search over real embeddings. Embedding is asynchronous (a worker
//! drains the vectorize queue, and the first run downloads the model), so the
//! case polls until the index answers, within [`EMBED_DEADLINE`].

use std::time::{Duration, Instant};

use ferropress_core::POST_TYPE;
use ferropress_core::query::{ScoredId, VectorQuery};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName};

use crate::{fields, s};

/// How long to wait for written objects to become searchable (covers a cold
/// model download on the first run).
pub const EMBED_DEADLINE: Duration = Duration::from_secs(300);

/// A semantic query over Post `search`.
pub fn query(text: &str, k: usize) -> VectorQuery {
    VectorQuery {
        type_name: TypeName::from(POST_TYPE),
        vector_field: "search".to_owned(),
        query_text: text.to_owned(),
        k,
        ef: 64,
        exact_rescore: true,
        restrict: None,
    }
}

/// Poll `q` until `done` accepts its hits, or fail after [`EMBED_DEADLINE`]
/// with the last answer.
pub async fn search_until(
    store: &dyn RhypeStore,
    q: &VectorQuery,
    done: impl Fn(&[ScoredId]) -> bool,
) -> Vec<ScoredId> {
    let deadline = Instant::now() + EMBED_DEADLINE;
    loop {
        let last = store.vector_search(q.clone()).await;
        if let Ok(hits) = &last
            && done(hits)
        {
            return hits.clone();
        }
        assert!(
            Instant::now() < deadline,
            "vector search did not converge within {EMBED_DEADLINE:?}; last answer: {last:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Write two posts through single-object creates, then: the semantically
/// closer one ranks first, distances are ordered, and `k` bounds the result.
/// Returns the two ids (closer first).
pub async fn single_writes_are_searchable(store: &dyn RhypeStore) -> (ObjectId, ObjectId) {
    let post = TypeName::from(POST_TYPE);
    let fox = store
        .create(
            &post,
            fields([
                ("slug", s("fox")),
                (
                    "plaintext",
                    s("The quick brown fox jumps over the lazy dog."),
                ),
            ]),
        )
        .await
        .expect("fox");
    let tax = store
        .create(
            &post,
            fields([
                ("slug", s("tax")),
                (
                    "plaintext",
                    s("Quarterly corporate tax filing deadlines and penalties."),
                ),
            ]),
        )
        .await
        .expect("tax");

    let q = query("a fox leaping over a sleepy dog", 2);
    let hits = search_until(store, &q, |h| h.len() == 2).await;
    assert_eq!(hits[0].id, fox, "the closer post ranks first: {hits:?}");
    assert_eq!(hits[1].id, tax);
    assert!(hits[0].distance <= hits[1].distance, "{hits:?}");

    let one = store.vector_search(query("fox", 1)).await.expect("k=1");
    assert_eq!(one.len(), 1);

    // An update that rewrites the source re-embeds it: the post becomes the
    // best match for its new subject.
    store
        .update(
            &post,
            tax,
            fields([(
                "plaintext",
                s("A lighthouse keeper's diary of storms over the grey sea."),
            )]),
        )
        .await
        .expect("update");
    let q = query("lighthouse in a storm at sea", 1);
    search_until(store, &q, |h| h.first().map(|hit| hit.id) == Some(tax)).await;
    (fox, tax)
}
