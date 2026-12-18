//! The Pages service: every rule and write behind the admin Pages API, callable by any
//! admin surface (the HTTP handlers in [`super`] and the MCP tools) with the caller's
//! [`AuthedUser`]. The capability, ownership and hierarchy checks live here (and in
//! [`create`](super::create) for a new page), never in a handler, so every surface
//! enforces exactly the same thing for the same user.

use ferropress_core::PAGE_TYPE;
use ferropress_core::block::BlockTree;
use ferropress_core::comments_open::{COMMENTS_OPEN_FIELD, comments_open};
use ferropress_core::role::Capability;
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_serve::join_page_path;

use super::super::authorship::{AuthorNames, Authored};
use super::super::media_holders::update_content;
use super::super::posts::{effective_time, ensure_media_exists, parse_status};
use super::super::publish_date::{self, PublishDateDto};
use super::super::trash::{self, Kind, PurgeResponse, TrashResponse};
use super::super::{AdminError, AuthedUser, OnField, content_ops, terms as term_ops};
use super::hierarchy::{parent_of, recompute_descendants, resolve_parent_path, set_parent};
use super::impact::{ImpactFacts, TrashImpact};
use super::relations::{author_of, backfill_author, resolve_featured, set_featured};
use super::{
    PageDetail, PageSummary, SaveRequest, SaveResponse, TemplateOption, summary,
    template_unavailable, template_value, validate_template,
};
use crate::AppState;
use crate::fields::{i32_field, json_field, str_field};

pub use super::create::{create, create_by};

/// The Pages service's view of the trash ([`trash`](super::super::trash)).
const KIND: Kind = Kind {
    type_name: PAGE_TYPE,
    noun: "page",
};

/// `GET /admin/api/templates` — the page templates the active theme offers (value + label:
/// Default, Full width, then the theme's own `[page_templates]`) for the editor's Template
/// `<select>`. Any editing role may read them (they are theme metadata, not content).
pub fn templates(state: &AppState, who: &AuthedUser) -> Result<Vec<TemplateOption>, AdminError> {
    who.require(Capability::EditOwnContent)?;
    Ok(state.theme.page_templates())
}

/// `GET /admin/api/pages` — the non-trashed pages this user may edit, in tree order. Editor+
/// sees every page; a Contributor/Author sees only the pages they authored (same scoping as
/// posts).
pub async fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<PageSummary>, AdminError> {
    let mut pages = list_where(state, who, false).await?;
    // Tree order: sort by the materialized `path` — a parent's path is a prefix of its children,
    // so children sort directly under their parent; `menu_order` then `title` break ties.
    pages.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.menu_order.cmp(&b.menu_order))
            .then_with(|| a.title.cmp(&b.title))
    });
    Ok(pages)
}

/// `GET /admin/api/pages/trash` — the trashed pages this user may edit (the same scoping as
/// [`list`]), the most recently trashed first.
pub async fn list_trash(
    state: &AppState,
    who: &AuthedUser,
) -> Result<Vec<PageSummary>, AdminError> {
    let mut pages = list_where(state, who, true).await?;
    pages.sort_by_key(|p| std::cmp::Reverse(p.trashed_at));
    Ok(pages)
}

/// `POST /admin/api/pages/{id}/trash` — see [`trash::trash`]. Its child pages stay where
/// they are (and stay live): only this page leaves the site.
pub async fn trash(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
) -> Result<TrashResponse, AdminError> {
    trash::trash(state, who, KIND, id).await
}

/// `POST /admin/api/pages/{id}/restore` — see [`trash::restore`].
pub async fn restore(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
) -> Result<TrashResponse, AdminError> {
    trash::restore(state, who, KIND, id).await
}

/// `DELETE /admin/api/pages/{id}` — see [`trash::purge`].
pub async fn delete_permanently(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
) -> Result<PurgeResponse, AdminError> {
    trash::purge(state, who, KIND, id).await
}

/// The pages this user may edit that are in the trash (`trashed`) or not.
async fn list_where(
    state: &AppState,
    who: &AuthedUser,
    trashed: bool,
) -> Result<Vec<PageSummary>, AdminError> {
    who.require(Capability::EditOwnContent)?;

    let objs: Vec<Object> = state
        .store
        .scan(&TypeName::from(PAGE_TYPE))
        .await?
        .into_iter()
        .filter(|o| (trash::status_of(o) == Status::Trashed) == trashed)
        .collect();

    // Author-scope (Editor+ sees all; a lower role only their own) and name each row's
    // author, from one batched link read and one user scan.
    let authored = Authored::scoped(state, who, PAGE_TYPE, objs).await?;
    let names = AuthorNames::load(state).await?;
    // A page in the trash has already left the site: nothing to warn about.
    let facts = match trashed {
        false => Some(ImpactFacts::load(state).await?),
        true => None,
    };

    // Resolve parent + featured per row (small admin set, not a hot path).
    let mut pages = Vec::with_capacity(authored.rows.len());
    for (obj, authors) in &authored.rows {
        let featured = resolve_featured(state, obj.id).await?;
        let parent = parent_of(state, obj.id).await?.map(|p| p.0);
        let trash_impact = match &facts {
            Some(facts) => facts.of(state, obj.id).await?,
            None => TrashImpact::default(),
        };
        pages.push(summary(
            obj,
            parent,
            featured,
            names.of(authors),
            PublishDateDto::of(state, obj),
            trash_impact,
        ));
    }
    Ok(pages)
}

/// `GET /admin/api/pages/{id}` — one page with its body + hierarchy meta, for the editor.
pub async fn get(state: &AppState, who: &AuthedUser, id: u64) -> Result<PageDetail, AdminError> {
    let obj = state
        .store
        .get(&TypeName::from(PAGE_TYPE), ObjectId(id))
        .await?;
    let author = author_of(state, ObjectId(id)).await?;
    who.require_post_access(author)?;
    backfill_author(state, ObjectId(id), who, author).await;

    let path = str_field(&obj, "path").unwrap_or_default();
    let template = template_value(&obj);
    Ok(PageDetail {
        id,
        title: str_field(&obj, "title").unwrap_or_default(),
        slug: str_field(&obj, "slug").unwrap_or_default(),
        permalink: content_ops::permalink(PAGE_TYPE, &path),
        path,
        status: str_field(&obj, "status").unwrap_or_default(),
        excerpt: str_field(&obj, "excerpt").unwrap_or_default(),
        comments_open: comments_open(&obj),
        block_tree: json_field(&obj, "block_tree").unwrap_or_else(|| {
            BlockTree::from_blocks(Vec::new())
                .to_json_value()
                .unwrap_or(serde_json::Value::Null)
        }),
        updated_at: effective_time(&obj),
        menu_order: i32_field(&obj, "menu_order"),
        parent: parent_of(state, ObjectId(id)).await?.map(|p| p.0),
        template_unavailable: template_unavailable(
            &state.theme.page_templates(),
            template.as_deref(),
        ),
        template,
        featured_media: resolve_featured(state, ObjectId(id)).await?,
        publish: PublishDateDto::of(state, &obj),
        trash_impact: ImpactFacts::load(state)
            .await?
            .of(state, ObjectId(id))
            .await?,
    })
}

/// `PUT /admin/api/pages/{id}` — persist a page edit, maintaining its hierarchy. On a slug or
/// parent change the page's `path` moves; every descendant's path is recomputed and the old→new
/// move recorded (cache eviction + 301). Serialized under the shared hierarchy lock.
pub async fn save(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: SaveRequest,
) -> Result<SaveResponse, AdminError> {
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

    // Held to the end of the save (outside every other lock): a scheduled publish of
    // this page can't fire between the read below and the write.
    let _writes = publish_date::lock_writes(state).await;

    let current = state
        .store
        .get(&TypeName::from(PAGE_TYPE), ObjectId(id))
        .await?;
    let current_status =
        parse_status(&str_field(&current, "status").unwrap_or_default()).unwrap_or(Status::Draft);
    let author = author_of(state, ObjectId(id)).await?;
    who.require_post_access(author)?;
    let offered = state.theme.page_templates();
    let template = validate_template(
        &offered,
        body.template.as_deref(),
        template_value(&current).as_deref(),
    )
    .on_field("template")?;
    let template_unavailable = template_unavailable(&offered, Some(&template));
    trash::ensure_editable(KIND, current_status, new_status)?;
    // The status the save stores follows the publish date (a future one schedules);
    // choosing a date is itself a publish act.
    let now = state.clock.now_millis();
    let publish = publish_date::resolve(who, author, new_status, date_choice, Some(&current), now)?;
    let new_status = publish.status;
    if current_status.is_publish_state() || new_status.is_publish_state() {
        who.require_publish(author)?;
    }
    if let Some(mid) = body.featured_media {
        ensure_media_exists(state, mid)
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
    publish_date::ensure_schedulable(state, &publish)?;

    // Capture the pre-write parent + a title clone (title moves into the patch) for the auto-add
    // hook: a page that BECOMES a published top-level page joins every auto-add menu.
    let old_parent = parent_of(state, ObjectId(id)).await?;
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
    let parent_path = resolve_parent_path(state, Some(ObjectId(id)), body.parent)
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
        recompute_descendants(state, ObjectId(id), &new_path)
            .await
            .on_field(path_field)?
    } else {
        Vec::new()
    };

    // Pre-flight cross-entity uniqueness for the page + EVERY descendant path, excluding the
    // moving subtree's own ids, BEFORE any write — a single collision aborts the whole move.
    let mut subtree: Vec<ObjectId> = vec![ObjectId(id)];
    subtree.extend(descendants.iter().map(|(cid, _, _)| *cid));
    for path in std::iter::once(&new_path).chain(descendants.iter().map(|(_, _, d)| d)) {
        // Only a path that moves can land on a reserved one (an unmoved page keeps its own).
        if moved {
            content_ops::ensure_unreserved_path(path).on_field(path_field)?;
        }
        if content_ops::is_taken(state, path, &subtree).await? {
            return Err(content_ops::in_use(state, "path", path, &subtree)
                .await?
                .on_field(path_field));
        }
    }

    // The REVERSE archive-path guard: term create/update/delete refuse a term path
    // landing on a live page — a page path landing on a live term archive must be
    // refused just the same, or the collision the 409s exist to prevent stays
    // reachable by moving the page second. Only MOVED paths are checked (an
    // unchanged path cannot newly collide, and re-checking it would brick edits of
    // a page in a legacy-corrupt collision state).
    if moved {
        let term_paths = term_ops::all_term_archive_paths(state).await?;
        for path in std::iter::once(&new_path).chain(descendants.iter().map(|(_, _, d)| d)) {
            if term_paths.contains(path) {
                return Err(AdminError::Conflict(format!(
                    "the path {path:?} is already used as a term archive"
                ))
                .on_field(path_field));
            }
            // Nor may a moved path be the source of an administrator's redirect (an
            // automatic one is retired by `record_move` below).
            content_ops::ensure_no_manual_redirect_at(state, path)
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
    if let Some(excerpt) = excerpt {
        patch.insert("excerpt".to_owned(), Value::String(excerpt));
    }
    if let Some(open) = body.comments_open {
        patch.insert(COMMENTS_OPEN_FIELD.to_owned(), Value::Bool(open));
    }
    patch.insert("menu_order".to_owned(), Value::I32(body.menu_order));
    patch.insert("template".to_owned(), Value::String(template));
    patch.insert("updated_at".to_owned(), Value::DateTime(now));
    // The fields and the page's media usage set in one transaction (`media_holders`); a
    // body adding media that does not exist is refused here, before anything else is
    // written.
    update_content(state, PAGE_TYPE, ObjectId(id), patch).await?;
    publish_date::sync_schedule(state, PAGE_TYPE, ObjectId(id), &publish).await?;

    // Reconcile the to-one `parent` relation to the request.
    set_parent(state, ObjectId(id), body.parent).await?;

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

    set_featured(state, ObjectId(id), body.featured_media).await?;

    // Path scalars are now the NEW values → do the move bookkeeping (evict old blobs + 301s).
    content_ops::record_move(state, &old_path, &new_path).await?;
    for (_, dold, dnew) in &descendants {
        content_ops::record_move(state, dold, dnew).await?;
    }

    backfill_author(state, ObjectId(id), who, author).await;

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
        super::super::menus::auto_add_top_level_page(state, id, &title).await;
    }

    Ok(SaveResponse {
        id,
        slug,
        updated_at: now,
        permalink: content_ops::permalink(PAGE_TYPE, &new_path),
        path: new_path,
        status: new_status.as_str().to_owned(),
        template_unavailable,
        publish: PublishDateDto::new(state, publish.published_at),
    })
}
