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

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};

use uuid::Uuid;

use ferropress_core::POST_TYPE;
use ferropress_core::block::BlockTree;
use ferropress_core::query::Edge;
use ferropress_core::role::Capability;
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::publish_date::{self, DateEdit, PublishDateDto};
use super::{AdminError, AdminJson, AuthedUser, OnField, content_ops};
use crate::AppState;
use crate::fields::{datetime_field, json_field, str_field};

mod relations;
mod terms;

pub(super) use relations::{author_of, ensure_media_exists};
use relations::{backfill_author, featured_edge, resolve_featured, set_featured, settle_post};
use terms::{apply_terms, plan_terms, resolve_terms};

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
}

/// The full post the editor loads (body included).
#[derive(Serialize)]
pub struct PostDetail {
    pub id: u64,
    pub title: String,
    pub slug: String,
    pub status: String,
    /// The canonical block tree as JSON — the SPA converts it to the rinch editor
    /// model client-side.
    pub block_tree: serde_json::Value,
    pub updated_at: Option<i64>,
    /// The post's featured image, if any (shown in the editor's featured control).
    pub featured_media: Option<FeaturedMediaDto>,
    /// The post's assigned terms (categories/tags), resolved for the editor's
    /// assignment panel. Echoing ids back on save sets the membership.
    pub terms: Vec<TermRefDto>,
    /// The publish date (see [`publish_date`]).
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

/// `GET /admin/api/posts` — the non-trashed posts this user may edit, most-recently-
/// touched first. Editor+ (`EditOthersContent`) sees every post; a Contributor/Author
/// sees only the posts they authored.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<PostSummary>>, AdminError> {
    // The minimum bar for any editing surface (a Subscriber → 403). `EditOthersContent`
    // implies `EditOwnContent` (the ladder is cumulative), so this admits Contributor+
    // and we branch on scope next.
    who.require(Capability::EditOwnContent)?;

    let objs: Vec<Object> = state
        .store
        .scan(&TypeName::from(POST_TYPE))
        .await?
        .into_iter()
        .filter(|o| str_field(o, "status").as_deref() != Some(Status::Trashed.as_str()))
        .collect();

    // Scope to authorship. Editor+ sees everything; a lower role sees only their own.
    // `author` has no `@inverse` reverse edge, so ownership is resolved by ONE batched
    // link read over the scanned ids (the id-only `get_links_many` fast path — a single
    // store round-trip, not N+1). A null-author (legacy) post belongs to no one, so it
    // is invisible to the own-only view until an Editor backfills it.
    let objs: Vec<Object> = if who.can_edit_others() {
        objs
    } else {
        let ids: Vec<ObjectId> = objs.iter().map(|o| o.id).collect();
        let authors = state
            .store
            .get_links_many(&TypeName::from(POST_TYPE), &ids, "author")
            .await?;
        objs.into_iter()
            .zip(authors)
            .filter(|(_, authors)| authors.contains(&who.id))
            .map(|(obj, _)| obj)
            .collect()
    };

    // Resolve each row's featured image (a to-one relation, so it's a per-row link
    // read — fine for the admin galley, which is small and not a hot path).
    let mut posts = Vec::with_capacity(objs.len());
    for obj in &objs {
        let featured = resolve_featured(&state, obj.id).await?;
        posts.push(summary(obj, featured));
    }

    // Most-recently-touched first (no server-side sort primitive; sort in Rust,
    // exactly like the comments island). Untimed rows (`None`) sink to the bottom.
    posts.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
    Ok(Json(posts))
}

/// `GET /admin/api/posts/{id}` — one post with its body, for the editor to load.
pub async fn get_one(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<PostDetail>, AdminError> {
    // Load first (a missing post is 404 regardless of who asks), then authorize against
    // its author: Editor+ may open any post, a lower role only their own.
    let obj = state
        .store
        .get(&TypeName::from(POST_TYPE), ObjectId(id))
        .await?;
    let author = author_of(&state, ObjectId(id)).await?;
    // 404 (not 403) when denied, so a lower role can't tell another author's post from
    // a missing id — matching the scoped list, which hides those posts.
    who.require_post_access(author)?;
    // Opening a legacy null-author post in the editor claims authorship for the opener
    // (backfill-on-touch). Best-effort: never fail the read on a link hiccup.
    backfill_author(&state, ObjectId(id), &who, author).await;

    Ok(Json(PostDetail {
        id,
        title: str_field(&obj, "title").unwrap_or_default(),
        slug: str_field(&obj, "slug").unwrap_or_default(),
        status: str_field(&obj, "status").unwrap_or_default(),
        block_tree: json_field(&obj, "block_tree").unwrap_or_else(|| {
            // A post with no body yet: hand back a valid empty tree so the editor
            // always loads a well-formed document.
            BlockTree::from_blocks(Vec::new())
                .to_json_value()
                .unwrap_or(serde_json::Value::Null)
        }),
        updated_at: effective_time(&obj),
        featured_media: resolve_featured(&state, ObjectId(id)).await?,
        terms: resolve_terms(&state, ObjectId(id)).await?,
        publish: PublishDateDto::of(&state, &obj),
    }))
}

/// The editor's save payload.
#[derive(Deserialize)]
pub struct SaveRequest {
    pub title: String,
    /// The permalink slug. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`]).
    #[serde(default)]
    pub slug: String,
    pub status: String,
    /// The edited block tree as JSON (Ferropress's shape, converted from the rinch
    /// editor client-side).
    pub block_tree: serde_json::Value,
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
    /// wall-clock sets it (see [`publish_date`]).
    #[serde(default)]
    pub publish_date: DateEdit,
}

#[derive(Serialize)]
pub struct SaveResponse {
    pub id: u64,
    /// The slug the content was saved under — the client's own, or the one derived
    /// from the title when it sent none — so the editor shows what was stored.
    pub slug: String,
    pub updated_at: i64,
    /// The post's terms AFTER the save's reconcile — authoritative, so the editor
    /// re-seeds its assignment panel from this (inline-created tags gain real ids).
    pub terms: Vec<TermRefDto>,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `PUT /admin/api/posts/{id}` — persist an edit. Validates the slug, the status
/// (and its transition from the current one), and that the block tree is
/// well-formed; re-derives `plaintext` (for search) and stamps `updated_at`. The
/// regen loop then regenerates the affected public page off the change feed.
pub async fn save(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SaveRequest>,
) -> Result<Json<SaveResponse>, AdminError> {
    // Validate the request shape (independent of the stored resource) first. A post slug must be
    // a single flat path segment (the resolver's flat-vs-nested split assumes it).
    let slug = content_ops::resolve_slug(&body.slug, &body.title).on_field("slug")?;
    let new_status = parse_status(&body.status)
        .ok_or_else(|| AdminError::BadRequest(format!("unknown status {:?}", body.status)))
        .on_field("status")?;
    let tree = BlockTree::from_json_value(body.block_tree.clone())
        .map_err(|e| AdminError::BadRequest(format!("invalid block tree: {e}")))
        .on_field("block_tree")?;
    let date_choice = publish_date::parse_choice(&state, &body.publish_date)?;

    // Held to the end of the save: a scheduled publish of this post can't fire
    // between the read below and the write.
    let _writes = publish_date::lock_writes(&state).await;

    // Load the target and AUTHORIZE before touching any other resource — so an
    // unauthorized caller can't probe slug/media existence through the checks below.
    // A missing post is 404; its current status gates the transition.
    let current = state
        .store
        .get(&TypeName::from(POST_TYPE), ObjectId(id))
        .await?;
    let old_slug = str_field(&current, "slug").unwrap_or_default();
    let current_status =
        parse_status(&str_field(&current, "status").unwrap_or_default()).unwrap_or(Status::Draft);
    let author = author_of(&state, ObjectId(id)).await?;
    // 404 (not 403) when denied — an unauthorized caller can't distinguish an existing
    // post they may not edit from a missing id (and can't probe the slug/media checks
    // below). See [`AuthedUser::require_post_access`].
    who.require_post_access(author)?;
    // The status the save stores follows the publish date (a future one schedules);
    // choosing a date is itself a publish act.
    let now = state.clock.now_millis();
    let publish =
        publish_date::resolve(&who, author, new_status, date_choice, Some(&current), now)?;
    let new_status = publish.status;
    // Moving a post INTO or OUT OF a published state is a publish act — gate it on a
    // Publish* capability. A Contributor may edit their own draft but not publish it,
    // and (since a published post's current status is a publish state) may not edit a
    // published post at all; an Author may publish their own, an Editor anyone's.
    if current_status.is_publish_state() || new_status.is_publish_state() {
        who.require_publish(author)?;
    }

    // Validate the featured image up front so a bad id can't half-save (scalars
    // written, relation not) — the relation is reconciled after the scalar update.
    if let Some(mid) = body.featured_media {
        ensure_media_exists(&state, mid)
            .await
            .on_field("featured_media")?;
    }

    // Plan the term work up front too (reads only): every assigned id must be a real
    // Term with a taxonomy, inline tags must target a known flat taxonomy, and the
    // per-taxonomy `multiple` cap must hold — all BEFORE any mutation.
    let terms_plan = plan_terms(&state, Some(ObjectId(id)), &body.terms, &body.new_terms).await?;

    // Reserved URL bases (`page`/`feed` — the pagination + feed grammar) are enforced
    // only when the slug CHANGES: a post grandfathered at a reserved slug (created
    // before the reservation existed) must stay editable in place — a typo fix must
    // never 400 or force an unrequested permalink change. Only moving INTO the
    // reserved namespace is refused.
    if slug != old_slug {
        content_ops::ensure_unreserved_root(&slug).on_field("slug")?;
    }

    // Reject a slug already held in the permalink namespace by ANOTHER entity — a different
    // post OR a page at the same path (cross-entity: both share one cache key + resolver slot).
    if content_ops::is_taken(&state, &slug, &[ObjectId(id)]).await? {
        return Err(
            AdminError::Conflict(format!("the slug {slug:?} is already in use")).on_field("slug"),
        );
    }

    // A NEW slug must not be the source of an administrator's redirect (an automatic one is
    // retired by `record_move` below). The lock is held from this check until that
    // bookkeeping is done, so such a redirect can't be created in between; an unchanged slug
    // takes nothing new and needs neither. Lock order: `AppState::redirect_lock`.
    let _redirects = if slug != old_slug {
        let guard = state.redirect_lock.lock().await;
        content_ops::ensure_no_manual_redirect_at(&state, &slug)
            .await
            .on_field("slug")?;
        Some(guard)
    } else {
        None
    };

    if !current_status.can_transition_to(new_status) {
        return Err(AdminError::BadRequest(format!(
            "cannot change status from {} to {}",
            current_status.as_str(),
            new_status.as_str()
        ))
        .on_field("status"));
    }
    publish_date::ensure_schedulable(&state, &publish)?;

    // Relation work FIRST, the scalar update LAST. rhypedb link/unlink emit NO
    // ChangeEvent, so the one Post Update below is the SETTLING event the regen
    // loop rebuilds the page envelope from — ordered after the links, it can never
    // observe (and bake) a pre-reconcile membership/featured state. This is the
    // menus `touch_menu` discipline with the save's own scalar write as the touch.
    //
    // Term work runs BEFORE the featured reconcile: after plan_terms' pre-checks
    // (and apply_terms' own under-lock re-verification) the term path has no
    // user-input-triggerable failure left, but it is still the likelier fault
    // (races, more moving parts) — ordering it first keeps a term fault from
    // stranding a half-persisted featured change. And whatever DOES fault: any
    // relation work already committed is eventless, so the error path fires a
    // best-effort settling update — a torn save may be neither-old-nor-new, but it
    // is never event-INVISIBLE (the cache always converges to the store).
    let relation_work: Result<(), AdminError> = async {
        if let Some(action) = terms_plan {
            apply_terms(&state, ObjectId(id), action).await?;
        }
        set_featured(&state, ObjectId(id), body.featured_media).await
    }
    .await;
    if let Err(e) = relation_work {
        settle_post(&state, ObjectId(id), &current).await;
        return Err(e);
    }

    let mut patch: FieldMap = HashMap::new();
    patch.insert("title".to_owned(), Value::String(body.title));
    patch.insert("slug".to_owned(), Value::String(slug.to_owned()));
    // The status and publish date (the first publish dates the post; a later save
    // never moves that date unless the editor chose another).
    publish.write_into(&mut patch);
    patch.insert("block_tree".to_owned(), Value::Json(body.block_tree));
    // Refresh the @vectorize source so search tracks the edit.
    patch.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    patch.insert("updated_at".to_owned(), Value::DateTime(now));

    state
        .store
        .update(&TypeName::from(POST_TYPE), ObjectId(id), patch)
        .await?;
    publish_date::sync_schedule(&state, POST_TYPE, ObjectId(id), &publish).await?;

    // The slug (hence the post's permalink) may have moved. The slug scalar is now the new
    // value, so evict the stale cache blob at the old path and record a 301 old→new (a no-op
    // when the slug is unchanged) — closing the renamed-post-serves-stale gap symmetrically
    // with pages.
    content_ops::record_move(&state, &old_slug, &slug).await?;

    // A legacy null-author post that was just successfully edited is now attributed to
    // its editor (backfill-on-touch); best-effort so it never fails the save.
    backfill_author(&state, ObjectId(id), &who, author).await;

    Ok(Json(SaveResponse {
        id,
        slug,
        updated_at: now,
        terms: resolve_terms(&state, ObjectId(id)).await?,
        status: new_status.as_str().to_owned(),
        publish: PublishDateDto::new(&state, publish.published_at),
    }))
}

/// The editor's "New post" payload. `status` is optional (a new post is born a
/// `Draft`); `block_tree` may be an empty tree for a blank draft.
#[derive(Deserialize)]
pub struct CreateRequest {
    pub title: String,
    /// The permalink slug. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`]).
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub status: Option<String>,
    /// The initial block tree as JSON (Ferropress's shape). Usually the empty tree.
    pub block_tree: serde_json::Value,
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
    pub created_at: i64,
    /// The new post's terms after the reconcile — authoritative (inline-created
    /// tags carry their real ids).
    pub terms: Vec<TermRefDto>,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `POST /admin/api/posts` — create a new post (the editor's "New post" flow).
/// Validates the slug (non-empty + globally unique) and the initial status, and
/// checks the block tree is well-formed; derives `plaintext` (for search) and
/// stamps `uuid`/`post_type`/`created_at`/`updated_at`. The post is attributed to
/// its creator via the `author` relation. Returns the new id so the editor can
/// switch from create to update on the next save; the regen loop then prerenders
/// it (a `Draft` stays out of the public index).
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateRequest>,
) -> Result<Json<CreateResponse>, AdminError> {
    // Anyone who can edit their own content may create (Contributor+); a Subscriber
    // is forbidden.
    who.require(Capability::EditOwnContent)?;

    let slug = content_ops::resolve_slug(&body.slug, &body.title).on_field("slug")?;
    content_ops::ensure_unreserved_root(&slug).on_field("slug")?;
    let status = initial_status(body.status.as_deref()).on_field("status")?;
    let date_choice = publish_date::parse_choice(&state, &body.publish_date)?;
    let now = state.clock.now_millis();
    let publish = publish_date::resolve(&who, Some(who.id), status, date_choice, None, now)?;
    let status = publish.status;
    publish_date::ensure_schedulable(&state, &publish)?;
    // A new post born directly into a published state is a publish act — gate it. The
    // creator is the post's author, so authorize as the owner: a Contributor may create
    // a Draft/Pending but not a Published post; an Author (PublishOwnContent) may.
    if status.is_publish_state() {
        who.require_publish(Some(who.id))?;
    }
    let tree = BlockTree::from_json_value(body.block_tree.clone())
        .map_err(|e| AdminError::BadRequest(format!("invalid block tree: {e}")))
        .on_field("block_tree")?;

    // Validate a chosen featured image before creating anything.
    if let Some(mid) = body.featured_media {
        ensure_media_exists(&state, mid)
            .await
            .on_field("featured_media")?;
    }

    // Plan the term work before creating anything (reads only — see `save`).
    let terms_plan = plan_terms(&state, None, &body.terms, &body.new_terms).await?;

    // No self to exclude on create: ANY post OR page already at this slug/path is a clash.
    if content_ops::is_taken(&state, &slug, &[]).await? {
        return Err(
            AdminError::Conflict(format!("the slug {slug:?} is already in use")).on_field("slug"),
        );
    }
    // Nor may it be the source of an administrator's redirect (an automatic one is retired
    // below). Held from this check until that shadow-guard, so such a redirect can't be
    // created in between. Lock order: `AppState::redirect_lock`.
    let _redirects = state.redirect_lock.lock().await;
    content_ops::ensure_no_manual_redirect_at(&state, &slug)
        .await
        .on_field("slug")?;

    let mut fields: FieldMap = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(Uuid::now_v7().to_string()));
    fields.insert("slug".to_owned(), Value::String(slug.clone()));
    fields.insert("title".to_owned(), Value::String(body.title));
    // The status and publish date (created straight into Published: that is its
    // first publish, dated now unless a date was chosen).
    publish.write_into(&mut fields);
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert("block_tree".to_owned(), Value::Json(body.block_tree));
    // Derive the @vectorize source so a new post is immediately searchable.
    fields.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    fields.insert("created_at".to_owned(), Value::DateTime(now));
    fields.insert("updated_at".to_owned(), Value::DateTime(now));

    let id = state
        .store
        .create(&TypeName::from(POST_TYPE), fields)
        .await?;

    // Attribute the post to its creator. `author` is a to-one RELATION, set via
    // the link API (not a scalar field). If the link fails — e.g. the signed-in
    // user was deleted mid-session, so the link target no longer exists — roll the
    // just-created post back rather than leave an unattributed orphan, then report
    // the cause. (A later slice reads `author` for per-author `EditOwnContent`
    // scoping, so every created post must carry it.)
    let author = Edge {
        type_name: TypeName::from(POST_TYPE),
        id,
        field: "author".to_owned(),
    };
    if let Err(e) = state.store.link(&author, who.id, FieldMap::new()).await {
        if let Err(rollback) = state.store.delete(&TypeName::from(POST_TYPE), id).await {
            tracing::error!(
                error = %rollback,
                "failed to roll back orphan post after author-link failure"
            );
        }
        return Err(e.into());
    }

    // Attach the featured image if one was chosen (validated above). Like `author`,
    // a to-one relation set via the link API; roll the post back on failure so we
    // never leave an orphan.
    if let Some(mid) = body.featured_media
        && let Err(e) = state
            .store
            .link(&featured_edge(id), ObjectId(mid), FieldMap::new())
            .await
    {
        if let Err(rollback) = state.store.delete(&TypeName::from(POST_TYPE), id).await {
            tracing::error!(
                error = %rollback,
                "failed to roll back post after featured-media link failure"
            );
        }
        return Err(e.into());
    }

    // Apply the planned term work (validated above). Like the author/featured links,
    // a fault rolls the just-created post back rather than leaving a half-attributed
    // orphan (any inline tag already created survives — it is valid vocabulary).
    if let Some(action) = terms_plan
        && let Err(e) = apply_terms(&state, id, action).await
    {
        if let Err(rollback) = state.store.delete(&TypeName::from(POST_TYPE), id).await {
            tracing::error!(
                error = %rollback,
                "failed to roll back post after term-assignment failure"
            );
        }
        return Err(e);
    }

    // Settle: the Create event above raced the (eventless) author/featured/term
    // links, so a regen-loop rebuild triggered by it could read a pre-link state.
    // One trailing scalar Update AFTER all link work re-emits with everything in
    // place — the `touch_menu` discipline (harmless for a draft: the rebuild
    // publish-gates to an eviction either way).
    let mut settle: FieldMap = HashMap::new();
    settle.insert("updated_at".to_owned(), Value::DateTime(now));
    state
        .store
        .update(&TypeName::from(POST_TYPE), id, settle)
        .await?;

    // Shadow-guard: a live post now occupies this slug → drop any stale automatic 301 FROM it
    // (e.g. a path freed by an earlier rename that this new post reuses).
    content_ops::retire_redirects_at(&state, &slug).await?;
    publish_date::sync_schedule(&state, POST_TYPE, id, &publish).await?;

    Ok(Json(CreateResponse {
        id: id.0,
        slug,
        created_at: now,
        terms: resolve_terms(&state, id).await?,
        status: status.as_str().to_owned(),
        publish: PublishDateDto::new(&state, publish.published_at),
    }))
}

/// Validate the initial status of a NEW post. A post is born a `Draft`; an
/// explicit status must be a legal departure from `Draft` (so `Published`,
/// `Pending`, `Scheduled` are allowed) and never `Trashed`. Absent/empty → `Draft`.
pub(super) fn initial_status(raw: Option<&str>) -> Result<Status, AdminError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(Status::Draft),
        Some(s) => {
            let status = parse_status(s)
                .ok_or_else(|| AdminError::BadRequest(format!("unknown status {s:?}")))?;
            if status == Status::Draft {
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
fn summary(obj: &Object, featured: Option<FeaturedMediaDto>) -> PostSummary {
    PostSummary {
        id: obj.id.0,
        title: str_field(obj, "title").unwrap_or_default(),
        slug: str_field(obj, "slug").unwrap_or_default(),
        status: str_field(obj, "status").unwrap_or_default(),
        updated_at: effective_time(obj),
        featured_media: featured,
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
