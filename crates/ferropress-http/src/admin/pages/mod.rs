//! Page read/list/save/create for the admin editor — the hierarchical counterpart to
//! [`posts`](super::posts). A Page is served at a NESTED permalink built from its ancestor
//! slugs + its own slug, so this handler owns the materialized-`path` bookkeeping the flat Post
//! handler does not need:
//!   * it validates + maintains a page's `parent` (a self-relation), rejecting a self-parent or
//!     a cycle;
//!   * on every create/save it computes the page's full `path` from the parent chain, and on a
//!     rename/re-parent it CASCADES the recomputed path to every descendant and records the
//!     old→new move (cache eviction + a 301 redirect) via [`content_ops`](super::content_ops);
//!   * all hierarchy-mutating writes are serialized under the shared `hierarchy_lock` so two
//!     concurrent re-parents can't race into a cycle or a duplicate path.
//!
//! Authorization, the publish gate, per-author scoping (404-not-403 masking), featured-image
//! reconciliation, and the status ladder are IDENTICAL to posts — the entity-agnostic pieces
//! are reused from [`posts`](super::posts); only the Page-shaped fields and the hierarchy logic
//! are new here. Pages carry no `post_type` and no taxonomy.

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};

use uuid::Uuid;

use ferropress_core::PAGE_TYPE;
use ferropress_core::block::BlockTree;
use ferropress_core::role::Capability;
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_serve::join_page_path;
use ferropress_serve::templates::page_templates;

use super::posts::{
    FeaturedMediaDto, effective_time, ensure_media_exists, initial_status, parse_status,
};
use super::publish_date::{self, DateEdit, PublishDateDto};
use super::{AdminError, AdminJson, AuthedUser, OnField, content_ops, terms as term_ops};
use crate::AppState;
use crate::fields::{i32_field, json_field, str_field};

mod hierarchy;
mod relations;

use hierarchy::{parent_of, recompute_descendants, resolve_parent_path, set_parent};
pub(super) use relations::author_of;
use relations::{
    author_edge, backfill_author, featured_edge, parent_edge, resolve_featured, set_featured,
};

/// A runaway guard on the descendant cascade: the max number of subtree nodes a single
/// re-parent/rename will recompute. Far above any real page tree; a corrupt tree that somehow
/// exceeds it stops rather than spinning.
const MAX_SUBTREE_NODES: usize = 10_000;

/// One row in the editor's page list. Carries `parent` + `path` + `depth` so the client can
/// render the tree (indent by depth), and `menu_order` for sibling ordering.
#[derive(Serialize)]
pub struct PageSummary {
    pub id: u64,
    pub title: String,
    pub slug: String,
    pub path: String,
    pub status: String,
    pub updated_at: Option<i64>,
    pub menu_order: i32,
    pub parent: Option<u64>,
    /// Ancestor count (0 = top-level), derived from `path` for the tree indent.
    pub depth: u32,
    pub featured_media: Option<FeaturedMediaDto>,
}

/// One theme page-template option for the editor's Template `<select>`.
#[derive(Serialize)]
pub struct TemplateOption {
    pub value: String,
    pub label: String,
}

/// `GET /admin/api/templates` — the theme's page templates (value + label) for the editor's
/// Template `<select>`. Any editing role may read them (they are theme metadata, not content).
pub async fn templates(who: AuthedUser) -> Result<Json<Vec<TemplateOption>>, AdminError> {
    who.require(Capability::EditOwnContent)?;
    Ok(Json(
        page_templates()
            .iter()
            .map(|(value, label)| TemplateOption {
                value: (*value).to_owned(),
                label: (*label).to_owned(),
            })
            .collect(),
    ))
}

/// The full page the editor loads (body + hierarchy meta included).
#[derive(Serialize)]
pub struct PageDetail {
    pub id: u64,
    pub title: String,
    pub slug: String,
    pub path: String,
    pub status: String,
    pub block_tree: serde_json::Value,
    pub updated_at: Option<i64>,
    pub menu_order: i32,
    pub parent: Option<u64>,
    pub template: Option<String>,
    pub featured_media: Option<FeaturedMediaDto>,
    /// The publish date (see [`publish_date`]).
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `GET /admin/api/pages` — the non-trashed pages this user may edit, in tree order. Editor+
/// sees every page; a Contributor/Author sees only the pages they authored (same scoping as
/// posts).
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<PageSummary>>, AdminError> {
    who.require(Capability::EditOwnContent)?;

    let objs: Vec<Object> = state
        .store
        .scan(&TypeName::from(PAGE_TYPE))
        .await?
        .into_iter()
        .filter(|o| str_field(o, "status").as_deref() != Some(Status::Trashed.as_str()))
        .collect();

    // Author-scope (Editor+ sees all; a lower role only their own) via ONE batched link read.
    let objs: Vec<Object> = if who.can_edit_others() {
        objs
    } else {
        let ids: Vec<ObjectId> = objs.iter().map(|o| o.id).collect();
        let authors = state
            .store
            .get_links_many(&TypeName::from(PAGE_TYPE), &ids, "author")
            .await?;
        objs.into_iter()
            .zip(authors)
            .filter(|(_, authors)| authors.contains(&who.id))
            .map(|(obj, _)| obj)
            .collect()
    };

    // Resolve parent + featured per row (small admin set, not a hot path).
    let mut pages = Vec::with_capacity(objs.len());
    for obj in &objs {
        let featured = resolve_featured(&state, obj.id).await?;
        let parent = parent_of(&state, obj.id).await?.map(|p| p.0);
        pages.push(summary(obj, parent, featured));
    }

    // Tree order: sort by the materialized `path` — a parent's path is a prefix of its children,
    // so children sort directly under their parent; `menu_order` then `title` break ties.
    pages.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.menu_order.cmp(&b.menu_order))
            .then_with(|| a.title.cmp(&b.title))
    });
    Ok(Json(pages))
}

/// `GET /admin/api/pages/{id}` — one page with its body + hierarchy meta, for the editor.
pub async fn get_one(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<PageDetail>, AdminError> {
    let obj = state
        .store
        .get(&TypeName::from(PAGE_TYPE), ObjectId(id))
        .await?;
    let author = author_of(&state, ObjectId(id)).await?;
    who.require_post_access(author)?;
    backfill_author(&state, ObjectId(id), &who, author).await;

    Ok(Json(PageDetail {
        id,
        title: str_field(&obj, "title").unwrap_or_default(),
        slug: str_field(&obj, "slug").unwrap_or_default(),
        path: str_field(&obj, "path").unwrap_or_default(),
        status: str_field(&obj, "status").unwrap_or_default(),
        block_tree: json_field(&obj, "block_tree").unwrap_or_else(|| {
            BlockTree::from_blocks(Vec::new())
                .to_json_value()
                .unwrap_or(serde_json::Value::Null)
        }),
        updated_at: effective_time(&obj),
        menu_order: i32_field(&obj, "menu_order"),
        parent: parent_of(&state, ObjectId(id)).await?.map(|p| p.0),
        template: template_value(&obj),
        featured_media: resolve_featured(&state, ObjectId(id)).await?,
        publish: PublishDateDto::of(&state, &obj),
    }))
}

/// The editor's save payload for a page.
#[derive(Deserialize)]
pub struct SaveRequest {
    pub title: String,
    /// The page's own path segment. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`]).
    #[serde(default)]
    pub slug: String,
    pub status: String,
    pub block_tree: serde_json::Value,
    #[serde(default)]
    pub featured_media: Option<u64>,
    /// The parent page id (hierarchy), or `null`/absent for a top-level page.
    #[serde(default)]
    pub parent: Option<u64>,
    /// The sibling ordering key (default 0).
    #[serde(default)]
    pub menu_order: i32,
    /// The chosen theme template value (e.g. `"page-wide"`), or `null`/`""` for the default.
    #[serde(default)]
    pub template: Option<String>,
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
    /// The recomputed public path (may have moved if the slug/parent changed).
    pub path: String,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `PUT /admin/api/pages/{id}` — persist a page edit, maintaining its hierarchy. On a slug or
/// parent change the page's `path` moves; every descendant's path is recomputed and the old→new
/// move recorded (cache eviction + 301). Serialized under the shared hierarchy lock.
pub async fn save(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SaveRequest>,
) -> Result<Json<SaveResponse>, AdminError> {
    let slug = content_ops::resolve_slug(&body.slug, &body.title).on_field("slug")?;
    let new_status = parse_status(&body.status)
        .ok_or_else(|| AdminError::BadRequest(format!("unknown status {:?}", body.status)))
        .on_field("status")?;
    let tree = BlockTree::from_json_value(body.block_tree.clone())
        .map_err(|e| AdminError::BadRequest(format!("invalid block tree: {e}")))
        .on_field("block_tree")?;
    let template = validate_template(body.template.as_deref()).on_field("template")?;
    let date_choice = publish_date::parse_choice(&state, &body.publish_date)?;

    // Held to the end of the save (outside every other lock): a scheduled publish of
    // this page can't fire between the read below and the write.
    let _writes = publish_date::lock_writes(&state).await;

    let current = state
        .store
        .get(&TypeName::from(PAGE_TYPE), ObjectId(id))
        .await?;
    let current_status =
        parse_status(&str_field(&current, "status").unwrap_or_default()).unwrap_or(Status::Draft);
    let author = author_of(&state, ObjectId(id)).await?;
    who.require_post_access(author)?;
    // The status the save stores follows the publish date (a future one schedules);
    // choosing a date is itself a publish act.
    let now = state.clock.now_millis();
    let publish =
        publish_date::resolve(&who, author, new_status, date_choice, Some(&current), now)?;
    let new_status = publish.status;
    if current_status.is_publish_state() || new_status.is_publish_state() {
        who.require_publish(author)?;
    }
    if let Some(mid) = body.featured_media {
        ensure_media_exists(&state, mid)
            .await
            .on_field("featured_media")?;
    }
    if !current_status.can_transition_to(new_status) {
        return Err(AdminError::BadRequest(format!(
            "cannot change status from {} to {}",
            current_status.as_str(),
            new_status.as_str()
        ))
        .on_field("status"));
    }
    publish_date::ensure_schedulable(&state, &publish)?;

    // Capture the pre-write parent + a title clone (title moves into the patch) for the auto-add
    // hook: a page that BECOMES a published top-level page joins every auto-add menu.
    let old_parent = parent_of(&state, ObjectId(id)).await?;
    let title = body.title.clone();

    // Serialize hierarchy mutations from here: the cycle check + path-uniqueness pre-flight and
    // the writes must be atomic w.r.t. another concurrent re-parent.
    let hierarchy_guard = state.hierarchy_lock.lock().await;
    // Then the redirect lock (order: hierarchy → redirect → taxonomy; see
    // `AppState::redirect_lock`): the manual-redirect check below and the path writes must
    // be atomic w.r.t. an administrator creating a redirect at a path this save moves onto.
    let redirect_guard = state.redirect_lock.lock().await;
    // Nested INSIDE both — see `AppState::taxonomy_lock`: the term-archive collision check
    // below and the path writes must be atomic w.r.t. concurrent TERM writes, whose own
    // archive-path guard runs under this same lock. Without it, each side's check
    // can pass before the other side's row commits and a page and a term archive
    // land on one path (which the Inc-2 archive resolver would silently shadow).
    let taxonomy_guard = state.taxonomy_lock.lock().await;

    // Validate the parent (exists, is a Page, not self, no cycle) and compute the new path.
    let parent_path = resolve_parent_path(&state, Some(ObjectId(id)), body.parent)
        .await
        .on_field("parent")?;
    let new_path = join_page_path(parent_path.as_deref(), &slug);
    let old_path = str_field(&current, "path").unwrap_or_default();
    // A path problem (reserved root, collision) is the slug's to fix — unless this save
    // keeps the slug and moves the page to a new parent, which is what moved the path.
    let old_slug = str_field(&current, "slug").unwrap_or_default();
    let path_field = if slug == old_slug && body.parent != old_parent.map(|p| p.0) {
        "parent"
    } else {
        "slug"
    };
    // The ROOT segment must not be a reserved URL base (`page`/`feed` — pagination/
    // feed grammar). Checked on the whole computed path, so a re-parent to top level
    // can't smuggle a reserved slug in; descendants inherit an already-checked root.
    // Enforced only when the root segment actually CHANGES: a page grandfathered at
    // a reserved root (created before the reservation existed) — and every
    // descendant under it, whose recomputed path keeps that root — must stay
    // editable in place; only moving INTO the reserved namespace is refused.
    if new_path.split('/').next() != old_path.split('/').next() {
        content_ops::ensure_unreserved_root(&new_path).on_field(path_field)?;
    }

    // If the path moved, recompute every descendant's new path from the (new) parent chain.
    let moved = new_path != old_path;
    let descendants = if moved {
        recompute_descendants(&state, ObjectId(id), &new_path)
            .await
            .on_field(path_field)?
    } else {
        Vec::new()
    };

    // Pre-flight cross-entity uniqueness for the page + EVERY descendant path, excluding the
    // moving subtree's own ids, BEFORE any write — a single collision aborts the whole move.
    let mut subtree: Vec<ObjectId> = vec![ObjectId(id)];
    subtree.extend(descendants.iter().map(|(cid, _, _)| *cid));
    if content_ops::is_taken(&state, &new_path, &subtree).await? {
        return Err(
            AdminError::Conflict(format!("the path {new_path:?} is already in use"))
                .on_field(path_field),
        );
    }
    for (_, _, dnew) in &descendants {
        if content_ops::is_taken(&state, dnew, &subtree).await? {
            return Err(
                AdminError::Conflict(format!("the path {dnew:?} is already in use"))
                    .on_field(path_field),
            );
        }
    }

    // The REVERSE archive-path guard: term create/update/delete refuse a term path
    // landing on a live page — a page path landing on a live term archive must be
    // refused just the same, or the collision the 409s exist to prevent stays
    // reachable by moving the page second. Only MOVED paths are checked (an
    // unchanged path cannot newly collide, and re-checking it would brick edits of
    // a page in a legacy-corrupt collision state).
    if moved {
        let term_paths = term_ops::all_term_archive_paths(&state).await?;
        for path in std::iter::once(&new_path).chain(descendants.iter().map(|(_, _, d)| d)) {
            if term_paths.contains(path) {
                return Err(AdminError::Conflict(format!(
                    "the path {path:?} is already used as a term archive"
                ))
                .on_field(path_field));
            }
            // Nor may a moved path be the source of an administrator's redirect (an
            // automatic one is retired by `record_move` below).
            content_ops::ensure_no_manual_redirect_at(&state, path)
                .await
                .on_field(path_field)?;
        }
    }

    // Write the page's own fields, INCLUDING the new `path` scalar, FIRST — so once we evict the
    // old cache blob below, a concurrent read of the old path resolves to nothing (can't
    // repopulate it).
    let mut patch: FieldMap = FieldMap::new();
    patch.insert("title".to_owned(), Value::String(body.title));
    patch.insert("slug".to_owned(), Value::String(slug.clone()));
    patch.insert("path".to_owned(), Value::String(new_path.clone()));
    // The status and publish date (the first publish dates the page; a later save
    // never moves that date unless the editor chose another).
    publish.write_into(&mut patch);
    patch.insert("block_tree".to_owned(), Value::Json(body.block_tree));
    patch.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    patch.insert("menu_order".to_owned(), Value::I32(body.menu_order));
    patch.insert("template".to_owned(), Value::String(template));
    patch.insert("updated_at".to_owned(), Value::DateTime(now));
    state
        .store
        .update(&TypeName::from(PAGE_TYPE), ObjectId(id), patch)
        .await?;
    publish_date::sync_schedule(&state, PAGE_TYPE, ObjectId(id), &publish).await?;

    // Reconcile the to-one `parent` relation to the request.
    set_parent(&state, ObjectId(id), body.parent).await?;

    // Update each descendant's `path` scalar ONLY (not `updated_at` — a rename must not reorder
    // the admin last-touched list for pages the author didn't edit). Each emits a change, so the
    // regen loop rebuilds every descendant at its new key.
    for (cid, _old, dnew) in &descendants {
        let mut p: FieldMap = FieldMap::new();
        p.insert("path".to_owned(), Value::String(dnew.clone()));
        state
            .store
            .update(&TypeName::from(PAGE_TYPE), *cid, p)
            .await?;
    }

    set_featured(&state, ObjectId(id), body.featured_media).await?;

    // Path scalars are now the NEW values → do the move bookkeeping (evict old blobs + 301s).
    content_ops::record_move(&state, &old_path, &new_path).await?;
    for (_, dold, dnew) in &descendants {
        content_ops::record_move(&state, dold, dnew).await?;
    }

    backfill_author(&state, ObjectId(id), &who, author).await;

    // Release every lock BEFORE the auto-add hook (it takes `menu_lock` itself). Fire when
    // this save leaves the page as a published TOP-LEVEL page AND it just crossed into that state —
    // either by becoming published (WordPress's transition trigger) or by re-parenting to top level.
    drop(taxonomy_guard);
    drop(redirect_guard);
    drop(hierarchy_guard);
    let now_published_top = new_status.is_publish_state() && body.parent.is_none();
    let became_published = !current_status.is_publish_state() && new_status.is_publish_state();
    let became_top_level = old_parent.is_some() && body.parent.is_none();
    if now_published_top && (became_published || became_top_level) {
        super::menus::auto_add_top_level_page(&state, id, &title).await;
    }

    Ok(Json(SaveResponse {
        id,
        slug,
        updated_at: now,
        path: new_path,
        status: new_status.as_str().to_owned(),
        publish: PublishDateDto::new(&state, publish.published_at),
    }))
}

/// The editor's "New page" payload.
#[derive(Deserialize)]
pub struct CreateRequest {
    pub title: String,
    /// The page's own path segment. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`]).
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub status: Option<String>,
    pub block_tree: serde_json::Value,
    #[serde(default)]
    pub featured_media: Option<u64>,
    #[serde(default)]
    pub parent: Option<u64>,
    #[serde(default)]
    pub menu_order: i32,
    #[serde(default)]
    pub template: Option<String>,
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
    pub path: String,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `POST /admin/api/pages` — create a new page (the editor's "New page" flow). Validates the
/// slug, status, template, and parent (existence + type); computes the page's `path` from the
/// parent chain; enforces cross-entity uniqueness; attributes the page to its creator. Serialized
/// under the hierarchy lock.
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateRequest>,
) -> Result<Json<CreateResponse>, AdminError> {
    who.require(Capability::EditOwnContent)?;

    let slug = content_ops::resolve_slug(&body.slug, &body.title).on_field("slug")?;
    let status = initial_status(body.status.as_deref()).on_field("status")?;
    let date_choice = publish_date::parse_choice(&state, &body.publish_date)?;
    let now = state.clock.now_millis();
    let publish = publish_date::resolve(&who, Some(who.id), status, date_choice, None, now)?;
    let status = publish.status;
    publish_date::ensure_schedulable(&state, &publish)?;
    if status.is_publish_state() {
        who.require_publish(Some(who.id))?;
    }
    let tree = BlockTree::from_json_value(body.block_tree.clone())
        .map_err(|e| AdminError::BadRequest(format!("invalid block tree: {e}")))
        .on_field("block_tree")?;
    let template = validate_template(body.template.as_deref()).on_field("template")?;
    if let Some(mid) = body.featured_media {
        ensure_media_exists(&state, mid)
            .await
            .on_field("featured_media")?;
    }

    // A top-level page published on creation joins every auto-add menu (below, once the hierarchy
    // lock is released). Capture the facts + a title clone before `body.title` is moved into fields.
    let published = status.is_publish_state();
    let is_top_level = body.parent.is_none();
    let title = body.title.clone();

    let hierarchy_guard = state.hierarchy_lock.lock().await;
    // Then the redirect and taxonomy locks, in that order (see `AppState::redirect_lock`,
    // `AppState::taxonomy_lock` and the identical block in `save`).
    let redirect_guard = state.redirect_lock.lock().await;
    let taxonomy_guard = state.taxonomy_lock.lock().await;

    // Validate the parent (no self on create; a fresh page has no id yet) and compute the path.
    let parent_path = resolve_parent_path(&state, None, body.parent)
        .await
        .on_field("parent")?;
    let path = join_page_path(parent_path.as_deref(), &slug);
    // A ROOT page must not occupy a reserved URL base (`page`/`feed`).
    content_ops::ensure_unreserved_root(&path).on_field("slug")?;
    if content_ops::is_taken(&state, &path, &[]).await? {
        return Err(
            AdminError::Conflict(format!("the path {path:?} is already in use")).on_field("slug"),
        );
    }
    // The reverse archive-path guard (see `save`): a new page must not land on a
    // live term's archive path — the same collision the term side 409s in the
    // other creation order.
    if term_ops::all_term_archive_paths(&state)
        .await?
        .contains(&path)
    {
        return Err(AdminError::Conflict(format!(
            "the path {path:?} is already used as a term archive"
        ))
        .on_field("slug"));
    }
    // Nor may it be the source of an administrator's redirect (an automatic one is retired
    // below, once the page exists).
    content_ops::ensure_no_manual_redirect_at(&state, &path)
        .await
        .on_field("slug")?;

    let mut fields: FieldMap = FieldMap::new();
    fields.insert("uuid".to_owned(), Value::String(Uuid::now_v7().to_string()));
    fields.insert("slug".to_owned(), Value::String(slug.clone()));
    fields.insert("path".to_owned(), Value::String(path.clone()));
    fields.insert("title".to_owned(), Value::String(body.title));
    // The status and publish date (created straight into Published: that is its
    // first publish, dated now unless a date was chosen).
    publish.write_into(&mut fields);
    fields.insert("block_tree".to_owned(), Value::Json(body.block_tree));
    fields.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    fields.insert("menu_order".to_owned(), Value::I32(body.menu_order));
    fields.insert("template".to_owned(), Value::String(template));
    fields.insert("created_at".to_owned(), Value::DateTime(now));
    fields.insert("updated_at".to_owned(), Value::DateTime(now));

    let id = state
        .store
        .create(&TypeName::from(PAGE_TYPE), fields)
        .await?;

    // Attribute to the creator (rollback the orphan on a link failure).
    if let Err(e) = state
        .store
        .link(&author_edge(id), who.id, FieldMap::new())
        .await
    {
        rollback(&state, id).await;
        return Err(e.into());
    }
    // Link the parent (rollback on failure).
    if let Some(pid) = body.parent
        && let Err(e) = state
            .store
            .link(&parent_edge(id), ObjectId(pid), FieldMap::new())
            .await
    {
        rollback(&state, id).await;
        return Err(e.into());
    }
    // Attach the featured image if chosen (rollback on failure).
    if let Some(mid) = body.featured_media
        && let Err(e) = state
            .store
            .link(&featured_edge(id), ObjectId(mid), FieldMap::new())
            .await
    {
        rollback(&state, id).await;
        return Err(e.into());
    }

    // Shadow-guard: a live page now occupies this path → drop any stale automatic 301 FROM it.
    content_ops::retire_redirects_at(&state, &path).await?;
    publish_date::sync_schedule(&state, PAGE_TYPE, id, &publish).await?;

    // Release every lock BEFORE the auto-add hook — it takes `menu_lock` itself, never
    // nested under any of them. A newly-published top-level page joins every auto-add menu.
    drop(taxonomy_guard);
    drop(redirect_guard);
    drop(hierarchy_guard);
    if published && is_top_level {
        super::menus::auto_add_top_level_page(&state, id.0, &title).await;
    }

    Ok(Json(CreateResponse {
        id: id.0,
        slug,
        created_at: now,
        path,
        status: status.as_str().to_owned(),
        publish: PublishDateDto::new(&state, publish.published_at),
    }))
}

// ---- small field + validation helpers --------------------------------------

/// Build a page list-row summary. `depth` is derived from the materialized `path` (the number of
/// `/` separators = ancestor count).
fn summary(obj: &Object, parent: Option<u64>, featured: Option<FeaturedMediaDto>) -> PageSummary {
    let path = str_field(obj, "path").unwrap_or_default();
    let depth = path.matches('/').count() as u32;
    PageSummary {
        id: obj.id.0,
        title: str_field(obj, "title").unwrap_or_default(),
        slug: str_field(obj, "slug").unwrap_or_default(),
        path,
        status: str_field(obj, "status").unwrap_or_default(),
        updated_at: effective_time(obj),
        menu_order: i32_field(obj, "menu_order"),
        parent,
        depth,
        featured_media: featured,
    }
}

/// A page's `template` value as `Option` — an empty stored string is the default (None).
fn template_value(obj: &Object) -> Option<String> {
    match str_field(obj, "template") {
        Some(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// Validate a submitted template value against the theme's registered page templates. The empty
/// value (default) is stored as `""`; any other value must be a known template, else 400.
fn validate_template(value: Option<&str>) -> Result<String, AdminError> {
    let v = value.unwrap_or("").trim();
    if v.is_empty() {
        return Ok(String::new());
    }
    if page_templates().iter().any(|(val, _)| *val == v) {
        Ok(v.to_owned())
    } else {
        Err(AdminError::BadRequest(format!("unknown template {v:?}")))
    }
}

/// Delete a just-created page after a follow-up link failed, to avoid leaving an orphan.
async fn rollback(state: &AppState, id: ObjectId) {
    if let Err(e) = state.store.delete(&TypeName::from(PAGE_TYPE), id).await {
        tracing::error!(error = %e, page_id = id.0, "failed to roll back a page after a link failure");
    }
}
