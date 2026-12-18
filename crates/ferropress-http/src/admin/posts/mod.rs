//! Post read/list/save for the editor, scoped per author. A session with the
//! `EditOthersContent` capability (Editor+) may act on ANY post; a Contributor/Author
//! with only `EditOwnContent` is limited to posts they authored (the list is filtered,
//! and get/save on someone else's post return 403). Moving a post INTO or OUT OF a
//! published state additionally requires a `Publish*` capability — this is what lets a
//! Contributor edit their own drafts yet not publish them. A CLI-seeded / legacy post
//! with no `author` link is *backfilled* to whoever (with `EditOthersContent`) first
//! opens or saves it, bringing it into the ownership model.
//!
//! The wire body is Ferropress's own `BlockTree` JSON (`block_tree`), never rinch's
//! `DocNode` — the editor↔BlockTree conversion is client-side in the wasm SPA.

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};

use ferropress_core::status::Status;
use ferropress_core::value::Object;

use super::publish_date::{DateEdit, PublishDateDto};
use super::trash::{PurgeResponse, TrashResponse, trashed_at};
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::{datetime_field, str_field};

mod relations;
pub mod service;
mod terms;

/// A save's inline tags when the vocabulary changes between its plan and its apply.
#[cfg(test)]
mod terms_race_tests;

pub(super) use relations::{author_of, ensure_media_exists, link_featured, set_featured_edge};

/// A post's featured image, resolved for the client: the Media's `id` (echoed back
/// on save to set the relation) and its public `url` (for the thumbnail). The `id`
/// is an authenticated-admin handle, not a public URL — the enumeration guard is on
/// the public `/media` route, keyed by the unguessable uuid inside `url`.
#[derive(Serialize)]
pub struct FeaturedMediaDto {
    pub id: u64,
    pub url: String,
}

/// One row in the editor's post list.
#[derive(Serialize)]
pub struct PostSummary {
    pub id: u64,
    pub title: String,
    pub slug: String,
    pub status: String,
    /// Effective last-touched instant (updated_at, else created_at), epoch millis.
    pub updated_at: Option<i64>,
    /// The post's featured image, if any (for the galley-row thumbnail).
    pub featured_media: Option<FeaturedMediaDto>,
    /// The author's name (display name, else username); `null` when the post has
    /// no author (a CLI-seeded or legacy post).
    pub author: Option<String>,
    /// The publish date (see [`publish_date`](super::publish_date)): when a
    /// published post went out, or when a scheduled one will.
    #[serde(flatten)]
    pub publish: PublishDateDto,
    /// When the post was moved to the trash (epoch millis); `null` unless it is there.
    pub trashed_at: Option<i64>,
}

/// The full post the editor loads (body included).
#[derive(Serialize)]
pub struct PostDetail {
    pub id: u64,
    pub title: String,
    pub slug: String,
    /// The post's public address, root-relative (`/hello-world`): where it is served
    /// once published, or will be.
    pub permalink: String,
    pub status: String,
    /// The author's hand-written summary (plain text); empty when none was written,
    /// and listings, feeds and the meta description then use the start of the body.
    pub excerpt: String,
    /// Whether the entry takes new comments: `false` once its author closed them. An entry
    /// that never had the setting is open (`ferropress_core::comments_open`).
    pub comments_open: bool,
    /// The canonical block tree as JSON — the SPA converts it to the rinch editor
    /// model client-side.
    pub block_tree: serde_json::Value,
    pub updated_at: Option<i64>,
    /// The post's featured image, if any (shown in the editor's featured control).
    pub featured_media: Option<FeaturedMediaDto>,
    /// The post's assigned terms (categories/tags), resolved for the editor's
    /// assignment panel. Echoing ids back on save sets the membership.
    pub terms: Vec<TermRefDto>,
    /// The publish date (see [`publish_date`](super::publish_date)).
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// One assigned term, resolved for the client (editor chips + the assignment
/// panel's current-selection seed). `taxonomy` is the owning taxonomy's KEY.
#[derive(Serialize)]
pub struct TermRefDto {
    pub id: u64,
    pub name: String,
    pub slug: String,
    pub taxonomy: String,
}

/// An inline new-tag request riding a post save/create (WP's "add new tag" box):
/// create — or REUSE by derived slug, WP-style — a root term in a FLAT taxonomy and
/// assign it to the post. Rides the post-edit gate, NOT `ManageTerms`; the server
/// restricts it to non-hierarchical taxonomies (WP: authors mint tags, never
/// categories — those go through the `ManageTerms`-gated terms endpoint).
#[derive(Deserialize)]
pub struct NewTermRequest {
    /// The FLAT taxonomy's key (e.g. `"tag"`).
    pub taxonomy: String,
    pub name: String,
}

/// `GET /admin/api/posts` — see [`service::list`].
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<PostSummary>>, AdminError> {
    service::list(&state, &who).await.map(Json)
}

/// `GET /admin/api/posts/trash` — see [`service::list_trash`].
pub async fn list_trash(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<PostSummary>>, AdminError> {
    service::list_trash(&state, &who).await.map(Json)
}

/// `POST /admin/api/posts/{id}/trash` — see [`service::trash`].
pub async fn trash(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<TrashResponse>, AdminError> {
    service::trash(&state, &who, id).await.map(Json)
}

/// `POST /admin/api/posts/{id}/restore` — see [`service::restore`].
pub async fn restore(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<TrashResponse>, AdminError> {
    service::restore(&state, &who, id).await.map(Json)
}

/// `DELETE /admin/api/posts/{id}` — see [`service::delete_permanently`].
pub async fn delete_permanently(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<PurgeResponse>, AdminError> {
    service::delete_permanently(&state, &who, id)
        .await
        .map(Json)
}

/// `GET /admin/api/posts/{id}` — see [`service::get`].
pub async fn get_one(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<PostDetail>, AdminError> {
    service::get(&state, &who, id).await.map(Json)
}

/// The editor's save payload.
#[derive(Deserialize)]
pub struct SaveRequest {
    pub title: String,
    /// The permalink slug. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`](super::content_ops::resolve_slug)).
    #[serde(default)]
    pub slug: String,
    pub status: String,
    /// The edited block tree as JSON (Ferropress's shape, converted from the rinch
    /// editor client-side).
    pub block_tree: serde_json::Value,
    /// The excerpt (see [`PostDetail::excerpt`]). Absent leaves it as it is; `""`
    /// clears it.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// Open (`true`) or close (`false`) comments on it (see [`PostDetail::comments_open`]). Absent
    /// leaves the setting as it is.
    #[serde(default)]
    pub comments_open: Option<bool>,
    /// The featured image's Media id, or `null`/absent to clear it. The save
    /// reconciles the to-one `featured_media` relation to match.
    #[serde(default)]
    pub featured_media: Option<u64>,
    /// Desired term memberships (term ids). `None`/absent = LEAVE UNCHANGED — an
    /// absent field must never clear, or a save from an older client (or any path
    /// that omits it) silently strips every category/tag off the post. `Some(v)` =
    /// set-reconcile the membership to exactly `v` (plus any `new_terms`);
    /// `Some([])` clears. This asymmetry with a plain `Vec` default is deliberate
    /// and load-bearing.
    #[serde(default)]
    pub terms: Option<Vec<u64>>,
    /// Inline new tags to create-or-reuse and assign, ADDITIVE on top of `terms`
    /// (or on top of the current membership when `terms` is absent). Flat
    /// taxonomies only; see [`NewTermRequest`].
    #[serde(default)]
    pub new_terms: Option<Vec<NewTermRequest>>,
    /// The publish date: absent keeps it, `null` is "Publish immediately", a site
    /// wall-clock sets it (see [`publish_date`](super::publish_date)).
    #[serde(default)]
    pub publish_date: DateEdit,
}

#[derive(Serialize)]
pub struct SaveResponse {
    pub id: u64,
    /// The slug the content was saved under — the client's own, or the one derived
    /// from the title when it sent none — so the editor shows what was stored.
    pub slug: String,
    /// The public address it was saved under (see [`PostDetail::permalink`]).
    pub permalink: String,
    pub updated_at: i64,
    /// The post's terms AFTER the save's reconcile — authoritative, so the editor
    /// re-seeds its assignment panel from this (inline-created tags gain real ids).
    pub terms: Vec<TermRefDto>,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `PUT /admin/api/posts/{id}` — see [`service::save`].
pub async fn save(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SaveRequest>,
) -> Result<Json<SaveResponse>, AdminError> {
    service::save(&state, &who, id, body).await.map(Json)
}

/// The editor's "New post" payload. `status` is optional (a new post is born a
/// `Draft`); `block_tree` may be an empty tree for a blank draft.
#[derive(Deserialize)]
pub struct CreateRequest {
    pub title: String,
    /// The permalink slug. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`](super::content_ops::resolve_slug)).
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub status: Option<String>,
    /// The initial block tree as JSON (Ferropress's shape). Usually the empty tree.
    pub block_tree: serde_json::Value,
    /// The excerpt (see [`PostDetail::excerpt`]); absent means none.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// Whether it takes comments (see [`PostDetail::comments_open`]); absent means open.
    #[serde(default)]
    pub comments_open: Option<bool>,
    /// An optional featured image (Media id) to attach to the new post.
    #[serde(default)]
    pub featured_media: Option<u64>,
    /// Initial term memberships (term ids). Same contract as
    /// [`SaveRequest::terms`]; on create, absent simply means "no terms".
    #[serde(default)]
    pub terms: Option<Vec<u64>>,
    /// Inline new tags to create-or-reuse and assign (see [`NewTermRequest`]).
    #[serde(default)]
    pub new_terms: Option<Vec<NewTermRequest>>,
    /// The publish date (see [`SaveRequest::publish_date`]; absent = none).
    #[serde(default)]
    pub publish_date: DateEdit,
}

#[derive(Serialize)]
pub struct CreateResponse {
    pub id: u64,
    /// The slug the content was saved under — the client's own, or the one derived
    /// from the title when it sent none — so the editor shows what was stored.
    pub slug: String,
    /// The public address it was saved under (see [`PostDetail::permalink`]).
    pub permalink: String,
    pub created_at: i64,
    /// The new post's terms after the reconcile — authoritative (inline-created
    /// tags carry their real ids).
    pub terms: Vec<TermRefDto>,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `POST /admin/api/posts` — see [`service::create`].
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateRequest>,
) -> Result<Json<CreateResponse>, AdminError> {
    service::create(&state, &who, body).await.map(Json)
}

/// Validate the initial status of a NEW post or page. An entry is born a `Draft`; an
/// explicit status must be a legal departure from `Draft` (so `Published`,
/// `Pending`, `Scheduled` are allowed), or `Private` (published for logged-in readers
/// only: a publish act the caller gates like `Published`, so an imported private post
/// needn't pass through public), and never `Trashed`. Absent/empty → `Draft`.
pub(super) fn initial_status(raw: Option<&str>) -> Result<Status, AdminError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(Status::Draft),
        Some(s) => {
            let status = parse_status(s)
                .ok_or_else(|| AdminError::BadRequest(format!("unknown status {s:?}")))?;
            if status == Status::Draft || status == Status::Private {
                return Ok(status);
            }
            if status == Status::Trashed || !Status::Draft.can_transition_to(status) {
                return Err(AdminError::BadRequest(format!(
                    "a new post can't start as {}",
                    status.as_str()
                )));
            }
            Ok(status)
        }
    }
}

/// Build a list-row summary from a post object + its resolved featured image.
pub(super) fn summary(
    obj: &Object,
    featured: Option<FeaturedMediaDto>,
    author: Option<String>,
    publish: PublishDateDto,
) -> PostSummary {
    PostSummary {
        id: obj.id.0,
        title: str_field(obj, "title").unwrap_or_default(),
        slug: str_field(obj, "slug").unwrap_or_default(),
        status: str_field(obj, "status").unwrap_or_default(),
        updated_at: effective_time(obj),
        featured_media: featured,
        author,
        publish,
        trashed_at: trashed_at(obj),
    }
}

/// `updated_at` if present, else `created_at` — the instant the list sorts on.
pub(super) fn effective_time(obj: &Object) -> Option<i64> {
    datetime_field(obj, "updated_at").or_else(|| datetime_field(obj, "created_at"))
}

/// Parse a snake_case status string into a [`Status`] via serde.
pub(super) fn parse_status(s: &str) -> Option<Status> {
    serde_json::from_value::<Status>(serde_json::Value::String(s.to_owned())).ok()
}
