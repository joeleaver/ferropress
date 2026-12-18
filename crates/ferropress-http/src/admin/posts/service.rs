//! The Posts service: every rule and write behind the admin Posts API, callable by any
//! admin surface (the HTTP handlers in [`super`] and the MCP tools) with the caller's
//! [`AuthedUser`]. The capability and ownership checks live here, not in a handler, so
//! every surface enforces exactly the same thing for the same user.
//!
//! The request and response shapes are the wire DTOs in [`super`]; they carry
//! Ferropress's own `BlockTree` JSON (`block_tree`).

use std::collections::HashMap;

use uuid::Uuid;

use ferropress_core::POST_TYPE;
use ferropress_core::block::BlockTree;
use ferropress_core::comments_open::{COMMENTS_OPEN_FIELD, comments_open};
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::query::Edge;
use ferropress_core::role::Capability;
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::super::authorship::{AuthorNames, Authored, authorize_author};
use super::super::media_holders::{check_added_content, create_content, update_content};
use super::super::publish_date::{self, PublishDateDto};
use super::super::trash::{self, Kind, PurgeResponse, TrashResponse};
use super::super::{AdminError, AuthedUser, OnField, content_ops};
use super::relations::{
    author_of, backfill_author, ensure_media_exists, featured_edge, link_featured,
    resolve_featured, set_featured, settle_post,
};
use super::terms::{apply_terms, plan_terms, resolve_terms};
use super::{
    CreateRequest, CreateResponse, PostDetail, PostSummary, SaveRequest, SaveResponse, TermRefDto,
    effective_time, initial_status, parse_status, summary,
};
use crate::AppState;
use crate::fields::{json_field, str_field};
use ferropress_core::media_usage::HolderKind;

/// The Posts service's view of the trash ([`trash`](super::super::trash)).
const KIND: Kind = Kind {
    type_name: POST_TYPE,
    noun: "post",
};

/// `GET /admin/api/posts` — the non-trashed posts this user may edit, most-recently-
/// touched first. Editor+ (`EditOthersContent`) sees every post; a Contributor/Author
/// sees only the posts they authored.
pub async fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<PostSummary>, AdminError> {
    let mut posts = list_where(state, who, false).await?;
    // Most-recently-touched first (no server-side sort primitive; sort in Rust,
    // exactly like the comments island). Untimed rows (`None`) sink to the bottom.
    posts.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
    Ok(posts)
}

/// `GET /admin/api/posts/trash` — the trashed posts this user may edit (the same scoping
/// as [`list`]), the most recently trashed first.
pub async fn list_trash(
    state: &AppState,
    who: &AuthedUser,
) -> Result<Vec<PostSummary>, AdminError> {
    let mut posts = list_where(state, who, true).await?;
    posts.sort_by_key(|p| std::cmp::Reverse(p.trashed_at));
    Ok(posts)
}

/// `POST /admin/api/posts/{id}/trash` — see [`trash::trash`].
pub async fn trash(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
) -> Result<TrashResponse, AdminError> {
    trash::trash(state, who, KIND, id).await
}

/// `POST /admin/api/posts/{id}/restore` — see [`trash::restore`].
pub async fn restore(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
) -> Result<TrashResponse, AdminError> {
    trash::restore(state, who, KIND, id).await
}

/// `DELETE /admin/api/posts/{id}` — see [`trash::purge`].
pub async fn delete_permanently(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
) -> Result<PurgeResponse, AdminError> {
    trash::purge(state, who, KIND, id).await
}

/// The posts this user may edit that are in the trash (`trashed`) or not.
async fn list_where(
    state: &AppState,
    who: &AuthedUser,
    trashed: bool,
) -> Result<Vec<PostSummary>, AdminError> {
    // The minimum bar for any editing surface (a Subscriber → 403). `EditOthersContent`
    // implies `EditOwnContent` (the ladder is cumulative), so this admits Contributor+
    // and we branch on scope next.
    who.require(Capability::EditOwnContent)?;

    let objs: Vec<Object> = state
        .store
        .scan(&TypeName::from(POST_TYPE))
        .await?
        .into_iter()
        .filter(|o| (trash::status_of(o) == Status::Trashed) == trashed)
        .collect();

    // Scope to authorship (Editor+ sees everything; a lower role only their own) and
    // name each row's author, from one batched link read and one user scan.
    let authored = Authored::scoped(state, who, POST_TYPE, objs).await?;
    let names = AuthorNames::load(state).await?;

    // Resolve each row's featured image (a to-one relation, so it's a per-row link
    // read — fine for the admin galley, which is small and not a hot path).
    let mut posts = Vec::with_capacity(authored.rows.len());
    for (obj, authors) in &authored.rows {
        let featured = resolve_featured(state, obj.id).await?;
        posts.push(summary(
            obj,
            featured,
            names.of(authors),
            PublishDateDto::of(state, obj),
        ));
    }
    Ok(posts)
}

/// `GET /admin/api/posts/{id}` — one post with its body, for the editor to load.
pub async fn get(state: &AppState, who: &AuthedUser, id: u64) -> Result<PostDetail, AdminError> {
    // Load first (a missing post is 404 regardless of who asks), then authorize against
    // its author: Editor+ may open any post, a lower role only their own.
    let obj = state
        .store
        .get(&TypeName::from(POST_TYPE), ObjectId(id))
        .await?;
    let author = author_of(state, ObjectId(id)).await?;
    // 404 (not 403) when denied, so a lower role can't tell another author's post from
    // a missing id — matching the scoped list, which hides those posts.
    who.require_post_access(author)?;
    // Opening a legacy null-author post in the editor claims authorship for the opener
    // (backfill-on-touch). Best-effort: never fail the read on a link hiccup.
    backfill_author(state, ObjectId(id), who, author).await;

    let slug = str_field(&obj, "slug").unwrap_or_default();
    Ok(PostDetail {
        id,
        title: str_field(&obj, "title").unwrap_or_default(),
        permalink: content_ops::permalink(POST_TYPE, &slug),
        slug,
        status: str_field(&obj, "status").unwrap_or_default(),
        excerpt: str_field(&obj, "excerpt").unwrap_or_default(),
        comments_open: comments_open(&obj),
        block_tree: json_field(&obj, "block_tree").unwrap_or_else(|| {
            // A post with no body yet: hand back a valid empty tree so the editor
            // always loads a well-formed document.
            BlockTree::from_blocks(Vec::new())
                .to_json_value()
                .unwrap_or(serde_json::Value::Null)
        }),
        updated_at: effective_time(&obj),
        featured_media: resolve_featured(state, ObjectId(id)).await?,
        terms: resolve_terms(state, ObjectId(id)).await?,
        publish: PublishDateDto::of(state, &obj),
    })
}

/// `PUT /admin/api/posts/{id}` — persist an edit. Validates the slug, the status
/// (and its transition from the current one), and that the block tree is
/// well-formed; re-derives `plaintext` (for search) and stamps `updated_at`. The
/// regen loop then regenerates the affected public page off the change feed.
pub async fn save(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: SaveRequest,
) -> Result<SaveResponse, AdminError> {
    // Validate the request shape (independent of the stored resource) first. A post slug must be
    // a single flat path segment (the resolver's flat-vs-nested split assumes it).
    let slug = content_ops::resolve_slug(&body.slug, &body.title).on_field("slug")?;
    let new_status = parse_status(&body.status)
        .ok_or_else(|| AdminError::BadRequest(format!("unknown status {:?}", body.status)))
        .on_field("status")?;
    let tree = BlockTree::from_json_value(body.block_tree.clone())
        .and_then(|tree| tree.validate().map(|()| tree))
        .map_err(|e| AdminError::BadRequest(format!("invalid block tree: {e}")))
        .on_field("block_tree")?;
    let excerpt = body
        .excerpt
        .as_deref()
        .map(content_ops::validate_excerpt)
        .transpose()
        .on_field("excerpt")?;
    let date_choice = publish_date::parse_choice(state, &body.publish_date)?;

    // Held to the end of the save: a scheduled publish of this post can't fire
    // between the read below and the write.
    let _writes = publish_date::lock_writes(state).await;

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
    let author = author_of(state, ObjectId(id)).await?;
    // 404 (not 403) when denied — an unauthorized caller can't distinguish an existing
    // post they may not edit from a missing id (and can't probe the slug/media checks
    // below). See [`AuthedUser::require_post_access`].
    who.require_post_access(author)?;
    trash::ensure_editable(KIND, current_status, new_status)?;
    // The status the save stores follows the publish date (a future one schedules);
    // choosing a date is itself a publish act.
    let now = state.clock.now_millis();
    let publish = publish_date::resolve(who, author, new_status, date_choice, Some(&current), now)?;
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
        ensure_media_exists(state, mid)
            .await
            .on_field("featured_media")?;
    }

    // A NEW slug, and a new inline tag's archive, must not take a URL an administrator's
    // redirect starts from (an automatic one is retired: by `record_move` below for the
    // slug, by the tag's creation for its archive). The lock is held from those checks until
    // that bookkeeping is done, so such a redirect can't be created in between; a save that
    // takes no new URL needs none. Lock order: `AppState::redirect_lock` (then
    // `taxonomy_lock`, in `apply_terms`).
    let new_tags = body.new_terms.as_ref().is_some_and(|v| !v.is_empty());
    let _redirects = if slug != old_slug || new_tags {
        Some(state.redirect_lock.lock().await)
    } else {
        None
    };

    // Plan the term work up front too (reads only): every assigned id must be a real
    // Term with a taxonomy, inline tags must target a known flat taxonomy, and the
    // per-taxonomy `multiple` cap must hold — all BEFORE any mutation.
    let terms_plan = plan_terms(state, Some(ObjectId(id)), &body.terms, &body.new_terms).await?;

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
    if content_ops::is_taken(state, &slug, &[ObjectId(id)]).await? {
        return Err(content_ops::in_use(state, "slug", &slug, &[ObjectId(id)])
            .await?
            .on_field("slug"));
    }

    // A NEW slug must not be the source of an administrator's redirect (under the
    // redirect lock taken above).
    if slug != old_slug {
        content_ops::ensure_no_manual_redirect_at(state, &slug)
            .await
            .on_field("slug")?;
    }

    if !current_status.can_transition_to(new_status) {
        return Err(AdminError::BadRequest(format!(
            "cannot change status from {} to {}",
            current_status.as_str(),
            new_status.as_str()
        ))
        .on_field("status"));
    }
    publish_date::ensure_schedulable(state, &publish)?;

    // Relation work FIRST, the scalar update LAST. link/unlink put NO
    // ChangeEvent on the store feed, so the one Post Update below is the SETTLING event the regen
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
    //
    // A body that adds an image (or other media reference) that does not exist is refused
    // before any of that work; the write below checks again, atomically.
    let mut after = current.fields.clone();
    after.insert(
        "block_tree".to_owned(),
        Value::Json(body.block_tree.clone()),
    );
    check_added_content(state, HolderKind::Post, &current.fields, &after).await?;
    let relation_work: Result<(), AdminError> = async {
        if let Some(action) = terms_plan {
            apply_terms(state, ObjectId(id), action).await?;
        }
        set_featured(state, ObjectId(id), body.featured_media).await
    }
    .await;
    if let Err(e) = relation_work {
        settle_post(state, ObjectId(id), &current).await;
        return Err(e);
    }

    let mut patch: FieldMap = HashMap::new();
    patch.insert("title".to_owned(), Value::String(body.title));
    patch.insert("slug".to_owned(), Value::String(slug.to_owned()));
    // The status and publish date (the first publish dates the post; a later save
    // never moves that date unless the editor chose another).
    publish.write_into(&mut patch);
    patch.insert("block_tree".to_owned(), Value::Json(body.block_tree));
    if let Some(excerpt) = excerpt {
        patch.insert("excerpt".to_owned(), Value::String(excerpt));
    }
    if let Some(open) = body.comments_open {
        patch.insert(COMMENTS_OPEN_FIELD.to_owned(), Value::Bool(open));
    }
    // Refresh the @vectorize source so search tracks the edit.
    patch.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    patch.insert("updated_at".to_owned(), Value::DateTime(now));

    // The fields and the post's media usage set in one transaction: a media delete can't
    // slip between them (`media_holders`). Should it fail, the relation work above already
    // committed, so settle as that path does.
    if let Err(e) = update_content(state, POST_TYPE, ObjectId(id), patch).await {
        settle_post(state, ObjectId(id), &current).await;
        return Err(e);
    }
    publish_date::sync_schedule(state, POST_TYPE, ObjectId(id), &publish).await?;

    // The slug (hence the post's permalink) may have moved. The slug scalar is now the new
    // value, so evict the stale cache blob at the old path and record a 301 old→new (a no-op
    // when the slug is unchanged) — closing the renamed-post-serves-stale gap symmetrically
    // with pages.
    content_ops::record_move(state, &old_slug, &slug).await?;

    // A legacy null-author post that was just successfully edited is now attributed to
    // its editor (backfill-on-touch); best-effort so it never fails the save.
    backfill_author(state, ObjectId(id), who, author).await;

    Ok(SaveResponse {
        id,
        permalink: content_ops::permalink(POST_TYPE, &slug),
        slug,
        updated_at: now,
        terms: resolve_terms(state, ObjectId(id)).await?,
        status: new_status.as_str().to_owned(),
        publish: PublishDateDto::new(state, publish.published_at),
    })
}

/// `POST /admin/api/posts` — create a new post (the editor's "New post" flow).
/// Validates the slug (non-empty + globally unique) and the initial status, and
/// checks the block tree is well-formed; derives `plaintext` (for search) and
/// stamps `uuid`/`post_type`/`created_at`/`updated_at`. The post is attributed to
/// its creator via the `author` relation. Returns the new id so the editor can
/// switch from create to update on the next save; the regen loop then prerenders
/// it (a `Draft` stays out of the public index).
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    body: CreateRequest,
) -> Result<CreateResponse, AdminError> {
    create_by(state, who, body, who.id).await
}

/// [`create`], with `author` as the post's author rather than its creator. Writing in
/// someone else's name needs [`Capability::EditOthersContent`], and publishing it
/// [`Capability::PublishOthersContent`] ([`authorize_author`]). An import uses it to
/// keep each post's own author.
pub async fn create_by(
    state: &AppState,
    who: &AuthedUser,
    body: CreateRequest,
    author: ObjectId,
) -> Result<CreateResponse, AdminError> {
    // Anyone who can edit their own content may create (Contributor+); a Subscriber
    // is forbidden.
    who.require(Capability::EditOwnContent)?;
    authorize_author(state, who, author).await?;

    let slug = content_ops::resolve_slug(&body.slug, &body.title).on_field("slug")?;
    content_ops::ensure_unreserved_root(&slug).on_field("slug")?;
    let status = initial_status(body.status.as_deref()).on_field("status")?;
    let date_choice = publish_date::parse_choice(state, &body.publish_date)?;
    let now = state.clock.now_millis();
    let publish = publish_date::resolve(who, Some(author), status, date_choice, None, now)?;
    let status = publish.status;
    publish_date::ensure_schedulable(state, &publish)?;
    // A new post born directly into a published state is a publish act — gate it, with
    // the post's author as the owner: a Contributor may create a Draft/Pending but not a
    // Published post; an Author (PublishOwnContent) may publish their own, and only an
    // Editor (PublishOthersContent) someone else's.
    if status.is_publish_state() {
        who.require_publish(Some(author))?;
    }
    let tree = BlockTree::from_json_value(body.block_tree.clone())
        .and_then(|tree| tree.validate().map(|()| tree))
        .map_err(|e| AdminError::BadRequest(format!("invalid block tree: {e}")))
        .on_field("block_tree")?;
    let excerpt = content_ops::validate_excerpt(body.excerpt.as_deref().unwrap_or_default())
        .on_field("excerpt")?;

    // Validate a chosen featured image before creating anything.
    if let Some(mid) = body.featured_media {
        ensure_media_exists(state, mid)
            .await
            .on_field("featured_media")?;
    }

    // The new slug, and a new inline tag's archive, must not take a URL an administrator's
    // redirect starts from (an automatic one is retired: below for the slug, by the tag's
    // creation for its archive). Held from those checks until that bookkeeping, so such a
    // redirect can't be created in between. Lock order: `AppState::redirect_lock` (then
    // `taxonomy_lock`, in `apply_terms`).
    let _redirects = state.redirect_lock.lock().await;

    // Plan the term work before creating anything (reads only — see `save`).
    let terms_plan = plan_terms(state, None, &body.terms, &body.new_terms).await?;

    // No self to exclude on create: ANY post OR page already at this slug/path is a clash.
    if content_ops::is_taken(state, &slug, &[]).await? {
        return Err(content_ops::in_use(state, "slug", &slug, &[])
            .await?
            .on_field("slug"));
    }
    content_ops::ensure_no_manual_redirect_at(state, &slug)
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
    fields.insert("excerpt".to_owned(), Value::String(excerpt));
    if let Some(open) = body.comments_open {
        fields.insert(COMMENTS_OPEN_FIELD.to_owned(), Value::Bool(open));
    }
    // Derive the @vectorize source so a new post is immediately searchable.
    fields.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    fields.insert("created_at".to_owned(), Value::DateTime(now));
    fields.insert("updated_at".to_owned(), Value::DateTime(now));

    // The post and its media usage set in one transaction (`media_holders`).
    let id = create_content(state, POST_TYPE, fields).await?;

    // Attribute the post to its author (its creator unless `create_by` named another).
    // `author` is a to-one RELATION, set via
    // the link API (not a scalar field). If the link fails — e.g. the signed-in
    // user was deleted mid-session, so the link target no longer exists — roll the
    // just-created post back rather than leave an unattributed orphan, then report
    // the cause. (A later slice reads `author` for per-author `EditOwnContent`
    // scoping, so every created post must carry it.)
    let author_edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id,
        field: "author".to_owned(),
    };
    if let Err(e) = state
        .store
        .link(&author_edge, author, FieldMap::new())
        .await
    {
        rollback_created_post(state, id, "the author link").await;
        return Err(e.into());
    }

    // Attach the featured image if one was chosen (validated above). Like `author`,
    // a to-one relation set via the link API; roll the post back on failure so we
    // never leave an orphan.
    if let Some(mid) = body.featured_media
        && let Err(e) = link_featured(state, &featured_edge(id), mid).await
    {
        rollback_created_post(state, id, "the featured-media link").await;
        return Err(e);
    }

    // Apply the planned term work (validated above). Like the author/featured links,
    // a fault rolls the just-created post back rather than leaving a half-attributed
    // orphan (any inline tag already created survives — it is valid vocabulary).
    if let Some(action) = terms_plan
        && let Err(e) = apply_terms(state, id, action).await
    {
        rollback_created_post(state, id, "the term assignment").await;
        return Err(e);
    }

    // The rest of the create, each step a fault that rolls the post back too: an error
    // never stands for a post that was in fact created. (An automatic redirect a faulted
    // step had already retired stays retired: it was from the path this create was taking,
    // and a redirect is never put back from memory. Inline tags `apply_terms` created
    // survive, as above.)
    let finished: Result<Vec<TermRefDto>, AdminError> = async {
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

        // Shadow-guard: a live post now occupies this slug → drop any stale automatic 301
        // FROM it (e.g. a path freed by an earlier rename that this new post reuses).
        content_ops::retire_redirects_at(state, &slug).await?;
        let terms = resolve_terms(state, id).await?;
        // Last, so nothing that can still fault follows a scheduled publish being armed.
        publish_date::sync_schedule(state, POST_TYPE, id, &publish).await?;
        Ok(terms)
    }
    .await;
    let terms = match finished {
        Ok(terms) => terms,
        Err(e) => {
            rollback_created_post(state, id, "finishing the create").await;
            return Err(e);
        }
    };

    Ok(CreateResponse {
        id: id.0,
        permalink: content_ops::permalink(POST_TYPE, &slug),
        slug,
        created_at: now,
        terms,
        status: status.as_str().to_owned(),
        publish: PublishDateDto::new(state, publish.published_at),
    })
}

/// Best-effort delete of a just-created post whose follow-up work (`step`) faulted, so
/// no orphan is left behind and the error answered never stands for a post that exists.
/// The delete is itself an event, so the cache settles on the post being gone.
async fn rollback_created_post(state: &AppState, id: ObjectId, step: &str) {
    if let Err(e) = delete_retiring_id(state.store.as_ref(), &TypeName::from(POST_TYPE), id).await {
        tracing::error!(
            error = %e,
            post_id = id.0,
            "failed to roll back a just-created post after a fault in {step}"
        );
    }
}
