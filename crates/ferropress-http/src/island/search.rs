//! The search island API: a query string in, the best-matching published entries out.
//!
//! Where the store ranks by meaning ([`RhypeStore::semantic_search`]), the answer is the
//! best-matching published **posts** by vector similarity, each hit marked
//! `"mode": "semantic"`. Elsewhere — the embedded store, or a remote one whose model is
//! not ready — it is the keyword index's best published posts and pages
//! ([`ferropress_serve::search`]), marked `"mode": "keyword"`, so the island answers on every
//! store. The array shape is the same either way.
//!
//! ## Semantic search
//! The match runs over `Post.search` — the `@vectorize`d field whose source is the
//! server-derived `plaintext` — via
//! [`RhypeStore::vector_search`](ferropress_core::store::RhypeStore::vector_search).
//!
//! ## Which stores can answer
//!
//! A remote `rhypedb-server` embeds the query text server-side with the same
//! model that vectorized the content (`all-MiniLM-L6-v2`, 384-dim), and embeds
//! every object created or updated through it (`create_batch` included), in the
//! background after the write. If its model is missing or still loading, the
//! store answers `Unavailable` and this endpoint answers by keyword instead.
//!
//! The **embedded store refuses semantic search** (it answers `Unavailable` at once), so it
//! is answered by keyword. Embedding in-process
//! can hang on a missing ONNX runtime (rhypedb#70), so that store embeds nothing;
//! see `ferropress-store-embedded`'s crate docs.
//! The handler's mapping / ranking / publish-gating logic is exercised in tests
//! with a store double, independent of ONNX.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use ferropress_core::error::CoreError;
use ferropress_core::query::VectorQuery;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{POST_TYPE, Status};
use ferropress_serve::search::{Query, SearchError};

use crate::AppState;
use crate::fields::str_field;
use crate::island::{ApiError, ApiQuery, status_is};

/// The `@vectorize`d field on `Post` (and every content type) per the SDL.
const SEARCH_FIELD: &str = "search";
/// Default result count when the client does not specify `k`.
const DEFAULT_K: usize = 10;
/// Upper bound on `k` (a public endpoint must not let a client request an
/// arbitrarily large scan).
const MAX_K: usize = 50;
/// HNSW search breadth (`ef`): a fixed, generous v1 value. Higher = better recall
/// at more cost; per-deployment tuning is a later increment.
const SEARCH_EF: usize = 64;
/// Cap the query text length (defensive; embedding cost scales with input).
const MAX_QUERY_LEN: usize = 1_000;

/// `GET /api/search?q=…&k=…` query. `q` is `Option` so a *missing* param is not
/// an extractor rejection: the handler treats absent and blank identically and
/// returns one uniform 400 JSON error.
#[derive(Deserialize)]
pub struct SearchParams {
    q: Option<String>,
    k: Option<usize>,
}

/// How a hit was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    /// By meaning, over published posts.
    Semantic,
    /// By the words of published posts' and pages' titles and text.
    Keyword,
}

/// One search result, in the order the store ranked it. On a semantic hit `distance` is the
/// vector distance to the query (LOWER = closer) and `rerank_score` is present only when the
/// store's cross-encoder ran for this hit (HIGHER = more relevant, on a scale unrelated to
/// `distance`); a keyword hit has neither. The array order is the ranking, never re-sort.
#[derive(Serialize)]
pub struct SearchHit {
    /// The entry's id: a post's, or on a keyword hit a page's (`kind` tells which).
    id: u64,
    /// `post` or `page`.
    kind: &'static str,
    /// The entry's slug, as stored (decoded: `café`); a page's is its full path
    /// (`about/team`).
    slug: String,
    /// The entry's root-relative permalink, percent-encoded for use as an `href`
    /// (`/caf%C3%A9`): the island links to this, never to a path it builds itself.
    url: String,
    title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    excerpt: String,
    mode: Mode,
    #[serde(skip_serializing_if = "Option::is_none")]
    distance: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rerank_score: Option<f32>,
}

/// `GET /api/search?q=…` — the best published entries for `q`: by meaning where the store can,
/// by keyword otherwise. Unpublished content never surfaces.
pub async fn search(
    State(state): State<AppState>,
    ApiQuery(params): ApiQuery<SearchParams>,
) -> Result<Json<Vec<SearchHit>>, ApiError> {
    let query_text = params.q.as_deref().unwrap_or("").trim();
    if query_text.is_empty() {
        return Err(ApiError::BadRequest("missing or empty `q`".to_owned()));
    }
    if query_text.chars().count() > MAX_QUERY_LEN {
        return Err(ApiError::BadRequest(format!(
            "`q` exceeds {MAX_QUERY_LEN} characters"
        )));
    }
    let k = params.k.unwrap_or(DEFAULT_K).clamp(1, MAX_K);

    if state.store.semantic_search() {
        match semantic(state.store.as_ref(), query_text, k).await {
            Ok(hits) => return Ok(Json(hits)),
            // The model is missing or still loading: answer by keyword meanwhile.
            Err(CoreError::Unavailable(cause)) => {
                tracing::warn!(%cause, "semantic search unavailable; answering by keyword");
            }
            Err(other) => return Err(other.into()),
        }
    }
    keyword(&state, query_text, k).await.map(Json)
}

/// The keyword index's best `k` published posts and pages for `text`.
async fn keyword(state: &AppState, text: &str, k: usize) -> Result<Vec<SearchHit>, ApiError> {
    let ranked = match state.search_index.search(&Query::parse(text)).await {
        Ok(ranked) => ranked,
        Err(SearchError::Busy) => return Err(ApiError::Busy),
        Err(SearchError::Failed(cause)) => return Err(ApiError::Fault(cause)),
    };
    let front_page_id = state.settings.current().front_page_id;
    Ok(ranked
        .hits
        .into_iter()
        .take(k)
        .map(|hit| SearchHit {
            id: hit.key.id,
            kind: hit.key.kind.as_str(),
            slug: hit.shown.path.trim_start_matches('/').to_owned(),
            url: ferropress_core::encode_path(hit.public_path(front_page_id)),
            excerpt: hit.shown.default_excerpt(),
            title: hit.shown.title,
            mode: Mode::Keyword,
            distance: None,
            rerank_score: None,
        })
        .collect())
}

/// Semantic search over `Post.search`, published posts only.
async fn semantic(
    store: &dyn RhypeStore,
    query_text: &str,
    k: usize,
) -> Result<Vec<SearchHit>, CoreError> {
    let post_type = TypeName::from(POST_TYPE);
    let hits = store
        .vector_search(VectorQuery {
            type_name: post_type.clone(),
            vector_field: SEARCH_FIELD.to_owned(),
            query_text: query_text.to_owned(),
            k,
            ef: SEARCH_EF,
            exact_rescore: false,
            restrict: None,
        })
        .await?;
    if hits.is_empty() {
        return Ok(Vec::new());
    }

    // Resolve the scored ids to posts. `get_many` returns objects sorted+deduped
    // by id (NOT in score order), so index by id to restore the ranking below.
    let ids: Vec<ObjectId> = hits.iter().map(|hit| hit.id).collect();
    let by_id: HashMap<u64, _> = store
        .get_many(&post_type, &ids)
        .await?
        .into_iter()
        .map(|obj| (obj.id.0, obj))
        .collect();

    // Walk the hits in score order, keeping only PUBLISHED posts (a draft must
    // never surface in public search) that still resolve.
    let results: Vec<SearchHit> = hits
        .into_iter()
        .filter_map(|scored| {
            let obj = by_id.get(&scored.id.0)?;
            if !status_is(obj, Status::Published.as_str()) {
                return None;
            }
            let slug = str_field(obj, "slug").unwrap_or_default();
            Some(SearchHit {
                id: obj.id.0,
                kind: "post",
                url: ferropress_core::encode_path(&format!("/{slug}")),
                slug,
                title: str_field(obj, "title").unwrap_or_default(),
                excerpt: str_field(obj, "excerpt").unwrap_or_default(),
                mode: Mode::Semantic,
                distance: Some(scored.distance),
                rerank_score: scored.rerank_score,
            })
        })
        .collect();

    Ok(results)
}
