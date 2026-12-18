//! Writing a post or page through the admin services, and reading one back: its stamp
//! (what an editor can change on it) and its path.

use ferropress_core::comments_open::comments_open;
use ferropress_core::query::Edge;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};

use super::super::Run;
use super::super::ledger::Hasher;
use super::source::Kind;
use crate::AppState;
use crate::admin::authorship::set_author;
use crate::admin::publish_date::DateEdit;
use crate::admin::{AdminError, pages, posts};
use crate::fields::str_field;

/// Everything a create or save writes.
#[derive(Debug, Clone)]
pub(super) struct Request {
    pub title: String,
    pub slug: String,
    pub status: &'static str,
    pub tree: serde_json::Value,
    pub excerpt: String,
    pub featured: Option<u64>,
    /// Posts only.
    pub terms: Vec<u64>,
    /// Pages only.
    pub parent: Option<u64>,
    pub menu_order: i32,
    /// Pages only: the page template its `_wp_page_template` maps to.
    pub template: TemplateChoice,
    pub date: DateEdit,
    pub author: ObjectId,
    /// Whether it takes comments, from WordPress's `comment_status`; `None` (no status in the
    /// export) leaves an existing entry's setting as it is, and a new one open.
    pub comments_open: Option<bool>,
}

/// The page template an imported page is written with. Only a template WordPress names and
/// the active theme offers changes an existing page's template: WordPress naming none (or
/// one the theme lacks) says nothing against a template chosen here, so an updated page
/// keeps the one it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TemplateChoice {
    /// WordPress names no template (or it's a post): a new page gets the default.
    Default,
    /// A template the active theme offers, by its value (`page-chapter`).
    Offered(String),
    /// WordPress named a template the active theme does not offer (reported): a new page
    /// gets the default, an updated one keeps the template it has.
    Unmatched,
}

/// Create the entry; answers its id and path.
pub(super) async fn create(
    run: &Run<'_>,
    kind: Kind,
    req: Request,
) -> Result<(u64, String), AdminError> {
    match kind {
        Kind::Post => {
            let body = posts::CreateRequest {
                title: req.title,
                slug: req.slug,
                status: Some(req.status.to_owned()),
                block_tree: req.tree,
                excerpt: Some(req.excerpt),
                comments_open: req.comments_open,
                featured_media: req.featured,
                terms: Some(req.terms),
                new_terms: None,
                publish_date: req.date,
            };
            let made = posts::service::create_by(run.state, run.who, body, req.author).await?;
            Ok((made.id, made.permalink))
        }
        Kind::Page => {
            let body = pages::CreateRequest {
                title: req.title,
                slug: req.slug,
                status: Some(req.status.to_owned()),
                block_tree: req.tree,
                excerpt: Some(req.excerpt),
                comments_open: req.comments_open,
                featured_media: req.featured,
                parent: req.parent,
                menu_order: req.menu_order,
                template: match req.template {
                    TemplateChoice::Offered(value) => Some(value),
                    TemplateChoice::Default | TemplateChoice::Unmatched => None,
                },
                publish_date: req.date,
            };
            let made = pages::service::create_by(run.state, run.who, body, req.author).await?;
            Ok((made.id, made.permalink))
        }
    }
}

/// Rewrite the entry `id` to `req` (its author too); answers its path.
pub(super) async fn update(
    run: &Run<'_>,
    kind: Kind,
    id: u64,
    req: Request,
) -> Result<String, AdminError> {
    let author = req.author;
    let path = match kind {
        Kind::Post => {
            let body = posts::SaveRequest {
                title: req.title,
                slug: req.slug,
                status: req.status.to_owned(),
                block_tree: req.tree,
                excerpt: Some(req.excerpt),
                comments_open: req.comments_open,
                featured_media: req.featured,
                terms: Some(req.terms),
                new_terms: None,
                publish_date: req.date,
            };
            posts::service::save(run.state, run.who, id, body)
                .await?
                .permalink
        }
        Kind::Page => {
            let body = pages::SaveRequest {
                title: req.title,
                slug: req.slug,
                status: req.status.to_owned(),
                block_tree: req.tree,
                excerpt: Some(req.excerpt),
                comments_open: req.comments_open,
                featured_media: req.featured,
                parent: req.parent,
                menu_order: req.menu_order,
                // The template WordPress names, when the theme offers it; otherwise the
                // page keeps the template it has (see `TemplateChoice`).
                template: match req.template {
                    TemplateChoice::Offered(value) => Some(value),
                    TemplateChoice::Default | TemplateChoice::Unmatched => {
                        current_template(run, id).await?
                    }
                },
                publish_date: req.date,
            };
            pages::service::save(run.state, run.who, id, body)
                .await?
                .permalink
        }
    };
    if authors_of(run, kind, id).await? != vec![author] {
        set_author(run.state, run.who, kind.type_name(), id, author).await?;
    }
    Ok(path)
}

/// A page's template as it stands (`None` when it has the default).
async fn current_template(run: &Run<'_>, id: u64) -> Result<Option<String>, AdminError> {
    let obj = run
        .state
        .store
        .get(&TypeName::from(Kind::Page.type_name()), ObjectId(id))
        .await?;
    Ok(str_field(&obj, "template").filter(|t| !t.is_empty()))
}

/// Move the entry to the trash.
pub(super) async fn trash(run: &Run<'_>, kind: Kind, id: u64) -> Result<(), AdminError> {
    match kind {
        Kind::Post => posts::service::trash(run.state, run.who, id)
            .await
            .map(|_| ()),
        Kind::Page => pages::service::trash(run.state, run.who, id)
            .await
            .map(|_| ()),
    }
}

/// The body of the entry `id` as stored, `None` when it is gone or does not read as a tree.
pub(super) async fn stored_tree(
    run: &Run<'_>,
    kind: Kind,
    id: u64,
) -> Result<Option<ferropress_core::BlockTree>, AdminError> {
    let ty = TypeName::from(kind.type_name());
    let obj = match run.state.store.get(&ty, ObjectId(id)).await {
        Ok(obj) => obj,
        Err(ferropress_core::error::CoreError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(match obj.get("block_tree") {
        Some(Value::Json(j)) => serde_json::from_value(j.clone()).ok(),
        _ => None,
    })
}

/// An entry as it stands.
pub(super) struct Current {
    pub stamp: String,
    pub path: String,
    pub status: String,
    /// Whether it takes new comments here.
    pub comments_open: bool,
}

/// Read the entry `id` back, `None` when it is gone.
pub(super) async fn current(
    run: &Run<'_>,
    kind: Kind,
    id: u64,
) -> Result<Option<Current>, AdminError> {
    read_current(run.state, kind, id).await
}

/// [`current`], from the store alone.
pub(super) async fn read_current(
    state: &AppState,
    kind: Kind,
    id: u64,
) -> Result<Option<Current>, AdminError> {
    let ty = TypeName::from(kind.type_name());
    let obj = match state.store.get(&ty, ObjectId(id)).await {
        Ok(obj) => obj,
        Err(ferropress_core::error::CoreError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let links = |field: &'static str| link_ids(state, kind, id, field);
    let author = links("author").await?;
    let featured = links("featured_media").await?;
    let mut extra = match kind {
        Kind::Post => links("terms").await?,
        Kind::Page => links("parent").await?,
    };
    extra.sort_unstable();
    let status = str_field(&obj, "status").unwrap_or_default();
    let stamp = stamp(&obj, kind, &status, &author, &featured, &extra);
    let key = match kind {
        Kind::Post => str_field(&obj, "slug"),
        Kind::Page => str_field(&obj, "path"),
    }
    .unwrap_or_default();
    Ok(Some(Current {
        stamp,
        path: format!("/{key}"),
        status,
        comments_open: comments_open(&obj),
    }))
}

fn stamp(
    obj: &Object,
    kind: Kind,
    status: &str,
    author: &[u64],
    featured: &[u64],
    extra: &[u64],
) -> String {
    let mut h = Hasher::new(kind.ledger_kind());
    // A scheduled entry going live is the publisher's doing, not an edit.
    let status = if status == "scheduled" {
        "published"
    } else {
        status
    };
    let tree = obj
        .get("block_tree")
        .and_then(|v| match v {
            Value::Json(j) => serde_json::to_string(j).ok(),
            _ => None,
        })
        .unwrap_or_default();
    h.str(&str_field(obj, "title").unwrap_or_default())
        .str(&str_field(obj, "slug").unwrap_or_default())
        .str(status)
        .str(&tree)
        .str(&str_field(obj, "excerpt").unwrap_or_default())
        .opt_i64(ferropress_core::publish::published_at(obj));
    let ids = |h: &mut Hasher, ids: &[u64]| {
        h.u64(ids.len() as u64);
        for id in ids {
            h.u64(*id);
        }
    };
    ids(&mut h, author);
    ids(&mut h, featured);
    ids(&mut h, extra);
    if kind == Kind::Page {
        let order = match obj.get("menu_order") {
            Some(Value::I32(n)) => i64::from(*n),
            Some(Value::I64(n)) => *n,
            _ => 0,
        };
        // Choosing another template here is an edit like any other.
        h.i64(order)
            .str(&str_field(obj, "template").unwrap_or_default());
    }
    // Closing or reopening comments here is an edit. Only a closed entry adds to the hash, so
    // the stamps recorded before comments could be closed still match the open entries.
    if !comments_open(obj) {
        h.str("comments closed");
    }
    h.finish()
}

async fn link_ids(
    state: &AppState,
    kind: Kind,
    id: u64,
    field: &'static str,
) -> Result<Vec<u64>, AdminError> {
    Ok(state
        .store
        .get_links(&Edge {
            type_name: TypeName::from(kind.type_name()),
            id: ObjectId(id),
            field: field.to_owned(),
        })
        .await?
        .into_iter()
        .map(|(id, _)| id.0)
        .collect())
}

async fn authors_of(run: &Run<'_>, kind: Kind, id: u64) -> Result<Vec<ObjectId>, AdminError> {
    Ok(link_ids(run.state, kind, id, "author")
        .await?
        .into_iter()
        .map(ObjectId)
        .collect())
}
