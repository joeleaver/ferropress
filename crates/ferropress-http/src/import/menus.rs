//! Menus: one per `nav_menu` term, its `nav_menu_item`s in order and nesting, each
//! pointed at what its target became. A menu the site already has (by slug) is
//! adopted and left as it is.

use std::collections::HashMap;

use ferropress_core::LinkTarget;
use ferropress_core::MENU_TYPE;
use ferropress_core::role::Capability;
use ferropress_import::report::{Level, Subject};
use ferropress_import::urls::LinkTarget as OldTarget;
use ferropress_import::wxr::Item;

use super::content::Kind;
use super::ledger::{Did, Hasher, Plan};
use super::permits::plan_unreadable;
use super::terms::taxonomy_of;
use super::{Run, decode_slug, describe, is_fatal};
use crate::admin::AdminError;
use crate::admin::menus::service as menus;
use crate::admin::menus::{
    CreateMenuRequest, MenuDetail, MenuItemNode, SaveItemsRequest, UpdateMenuRequest,
};
use crate::admin::menus::{MAX_MENU_DEPTH, MAX_MENU_ITEMS};

const KIND: &str = "menu";

/// A menu to import: its name and slug, and its items in menu order.
struct Source<'e> {
    slug: String,
    name: String,
    items: Vec<&'e Item>,
}

pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    let sources = collect(run.export);
    if sources.is_empty() {
        return Ok(());
    }
    if !run.who.role.has(Capability::ManageMenus) {
        for src in &sources {
            let subject = Subject::new("menu", None, src.name.clone());
            let fingerprint = fingerprint(run, src);
            plan_unreadable(
                run,
                KIND,
                &src.slug,
                &fingerprint,
                MENU_TYPE,
                &subject,
                Capability::ManageMenus,
                "importing a menu",
            )
            .await?;
        }
        return Ok(());
    }
    let existing: HashMap<String, u64> = match menus::list(run.state, run.who).await {
        Ok(list) => list.into_iter().map(|m| (m.slug, m.id)).collect(),
        Err(e) => return Err(e),
    };
    for src in &sources {
        import_one(run, src, &existing).await?;
    }
    Ok(())
}

/// Every `nav_menu` term (from the export's terms and from its items' own), with its
/// items.
fn collect(export: &ferropress_import::wxr::Export) -> Vec<Source<'_>> {
    let mut out: Vec<Source<'_>> = Vec::new();
    let add = |slug: &str, name: &str, out: &mut Vec<Source<'_>>| {
        let slug = decode_slug(slug);
        if !slug.is_empty() && !out.iter().any(|s| s.slug == slug) {
            out.push(Source {
                slug,
                name: name.trim().to_owned(),
                items: Vec::new(),
            });
        }
    };
    for t in export.terms.iter().filter(|t| t.taxonomy == "nav_menu") {
        add(&t.slug, &t.name, &mut out);
    }
    for item in export
        .items
        .iter()
        .filter(|i| i.post_type == "nav_menu_item")
    {
        for t in item.terms.iter().filter(|t| t.domain == "nav_menu") {
            add(&t.slug, &t.name, &mut out);
            let slug = decode_slug(&t.slug);
            if let Some(src) = out.iter_mut().find(|s| s.slug == slug)
                && !src.items.iter().any(|i| i.id == item.id)
            {
                src.items.push(item);
            }
        }
    }
    for src in &mut out {
        src.items.sort_by_key(|i| (i.menu_order, i.id));
        if src.name.is_empty() {
            src.name = src.slug.clone();
        }
    }
    out
}

async fn import_one(
    run: &mut Run<'_>,
    src: &Source<'_>,
    existing: &HashMap<String, u64>,
) -> Result<(), AdminError> {
    let subject = Subject::new("menu", None, src.name.clone());
    let fingerprint = fingerprint(run, src);
    let current = match run.ledger.record(KIND, &src.slug) {
        Some(r) => detail(run, r.target_id).await?,
        None => None,
    };
    let current_stamp = current.as_ref().map(stamp_of);
    let plan = run.ledger.plan(
        &mut run.report,
        &subject,
        KIND,
        &src.slug,
        &fingerprint,
        current_stamp.as_deref(),
    );
    let (id, did, adopted) = match plan {
        Plan::Keep { adopted, .. } => {
            run.ledger.count(
                KIND,
                if adopted {
                    Did::Adopted
                } else {
                    Did::Unchanged
                },
            );
            return Ok(());
        }
        Plan::Conflict => return Ok(()),
        Plan::Create if existing.contains_key(&src.slug) => {
            run.push(
                Level::Note,
                "menu_adopted",
                &subject,
                "the site already has a menu with this slug; its items are left as they are",
            );
            (existing[&src.slug], Did::Adopted, true)
        }
        Plan::Create if run.ledger.dry_run() => {
            items(run, src, &subject);
            (run.placeholder(), Did::Created, false)
        }
        Plan::Update { target } if run.ledger.dry_run() => {
            items(run, src, &subject);
            (target, Did::Updated, false)
        }
        Plan::Create => {
            let body = CreateMenuRequest {
                name: src.name.clone(),
                slug: Some(src.slug.clone()),
            };
            match menus::create(run.state, run.who, &body).await {
                Ok(made) => match save(run, src, &subject, made.id).await? {
                    true => (made.id, Did::Created, false),
                    false => {
                        // Its items were refused (reported): take the empty menu away
                        // again, so a later run makes it whole instead of adopting it.
                        menus::delete(run.state, run.who, made.id).await?;
                        return Ok(());
                    }
                },
                Err(e) => return failed(run, &subject, e),
            }
        }
        Plan::Update { target } => {
            let body = UpdateMenuRequest {
                name: Some(src.name.clone()),
                slug: None,
                auto_add_pages: None,
            };
            if let Err(e) = menus::update(run.state, run.who, target, &body).await {
                return failed(run, &subject, e);
            }
            match save(run, src, &subject, target).await? {
                true => (target, Did::Updated, false),
                false => return Ok(()),
            }
        }
    };
    run.ledger.count(KIND, did);
    if run.ledger.dry_run() {
        return Ok(());
    }
    let stamp = detail(run, id)
        .await?
        .as_ref()
        .map(stamp_of)
        .unwrap_or_default();
    run.ledger
        .save(
            run.state,
            KIND,
            &src.slug,
            MENU_TYPE,
            id,
            &fingerprint,
            &stamp,
            adopted,
        )
        .await
}

/// Replace the menu's items with the source's; `false` when refused (reported).
async fn save(
    run: &mut Run<'_>,
    src: &Source<'_>,
    subject: &Subject,
    id: u64,
) -> Result<bool, AdminError> {
    let nodes = items(run, src, subject);
    let rev = match menus::get_one(run.state, run.who, id).await {
        Ok(d) => d.rev,
        Err(e) => return failed(run, subject, e).map(|()| false),
    };
    let body = SaveItemsRequest {
        items: nodes,
        rev: Some(rev),
    };
    match menus::save_items(run.state, run.who, id, &body).await {
        Ok(_) => Ok(true),
        Err(e) => failed(run, subject, e).map(|()| false),
    }
}

fn failed(run: &mut Run<'_>, subject: &Subject, e: AdminError) -> Result<(), AdminError> {
    if is_fatal(&e) {
        return Err(e);
    }
    run.push(
        Level::Error,
        "menu_failed",
        subject,
        format!("not imported: {}", describe(&e)),
    );
    run.ledger.count(KIND, Did::Failed);
    Ok(())
}

/// The menu's items as the menu service takes them, unresolved targets reported.
fn items(run: &mut Run<'_>, src: &Source<'_>, subject: &Subject) -> Vec<MenuItemNode> {
    let in_menu: Vec<u64> = src.items.iter().map(|i| i.id).collect();
    let mut out = Vec::with_capacity(src.items.len());
    for item in &src.items {
        let (target, title) = target_of(run, item);
        let target = match target {
            Some(t) => t,
            None => {
                let url = old_url(run, item);
                if url.is_empty() {
                    run.push(
                        Level::Warning,
                        "menu_item_unresolved",
                        subject,
                        format!("item {:?} points at nothing the import brought and has no URL; left out", item.title),
                    );
                    continue;
                }
                run.push(
                    Level::Warning,
                    "menu_item_unresolved",
                    subject,
                    format!(
                        "item {:?} points at something not imported; it links to {url}",
                        item.title
                    ),
                );
                LinkTarget::Custom { url }
            }
        };
        if let LinkTarget::Custom { url } = &target
            && ferropress_core::sanitize_href(url).is_none()
        {
            run.push(
                Level::Warning,
                "menu_item_dropped",
                subject,
                format!(
                    "item {:?} links to {url:?}, which a Ferropress menu does not allow; left out",
                    item.title
                ),
            );
            continue;
        }
        let label = ferropress_import::content::plain_text(&item.title);
        let label = if label.trim().is_empty() {
            title
        } else {
            label
        };
        let parent = item
            .meta("_menu_item_menu_item_parent")
            .and_then(|p| p.trim().parse::<u64>().ok())
            .filter(|p| *p != 0 && in_menu.contains(p));
        out.push(MenuItemNode {
            id: None,
            client_id: item.id.to_string(),
            parent_client_id: parent.map(|p| p.to_string()),
            label: label.trim().to_owned(),
            target,
            new_tab: item.meta("_menu_item_target") == Some("_blank"),
            resolved: None,
        });
    }
    if out.len() > MAX_MENU_ITEMS {
        run.push(
            Level::Warning,
            "menu_item_dropped",
            subject,
            format!(
                "{} items; a Ferropress menu holds at most {MAX_MENU_ITEMS}, the rest are left out",
                out.len()
            ),
        );
        out.truncate(MAX_MENU_ITEMS);
    }
    // A child whose parent was left out goes to the top level.
    let kept: Vec<String> = out.iter().map(|n| n.client_id.clone()).collect();
    for n in &mut out {
        if n.parent_client_id
            .as_ref()
            .is_some_and(|p| !kept.contains(p))
        {
            n.parent_client_id = None;
        }
    }
    let moved = flatten_deep(&mut out);
    if moved > 0 {
        run.push(
            Level::Warning,
            "menu_flattened",
            subject,
            format!(
                "{moved} item(s) nested deeper than Ferropress menus go ({MAX_MENU_DEPTH} levels below the top) moved up to the deepest level"
            ),
        );
    }
    out
}

/// Ferropress menus nest at most [`MAX_MENU_DEPTH`] levels below the top; an item
/// deeper than that moves up to the deepest level, under its ancestor there, so its
/// place in the order is kept. A parent cycle is broken at the top level. Answers how
/// many moved.
fn flatten_deep(nodes: &mut [MenuItemNode]) -> usize {
    let parents: HashMap<String, Option<String>> = nodes
        .iter()
        .map(|n| (n.client_id.clone(), n.parent_client_id.clone()))
        .collect();
    let mut moved = 0usize;
    for n in nodes.iter_mut() {
        // Its ancestors, nearest first.
        let mut chain: Vec<String> = Vec::new();
        let mut cur = n.parent_client_id.clone();
        while let Some(p) = cur {
            if p == n.client_id || chain.contains(&p) {
                chain.clear();
                n.parent_client_id = None;
                break;
            }
            cur = parents.get(&p).cloned().flatten();
            chain.push(p);
        }
        if chain.len() > MAX_MENU_DEPTH {
            n.parent_client_id = Some(chain[chain.len() - MAX_MENU_DEPTH].clone());
            moved += 1;
        }
    }
    moved
}

/// What a menu item points at now, and that target's title (the label of an item
/// WordPress showed under its target's title).
fn target_of(run: &Run<'_>, item: &Item) -> (Option<LinkTarget>, String) {
    let object_id = item
        .meta("_menu_item_object_id")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0);
    match item.meta("_menu_item_type").unwrap_or_default() {
        "post_type" => entry_target(run, object_id),
        "taxonomy" => {
            let taxonomy = item.meta("_menu_item_object").unwrap_or_default();
            let term = run
                .export
                .terms
                .iter()
                .find(|t| t.id == Some(object_id) && t.taxonomy == taxonomy);
            let found = term.and_then(|t| {
                let tax = taxonomy_of(&t.taxonomy)?;
                run.terms.get(&(tax, decode_slug(&t.slug))).copied()
            });
            (
                found.map(|id| LinkTarget::Term { id }),
                term.map(|t| t.name.clone()).unwrap_or_default(),
            )
        }
        _ => {
            let url = item.meta("_menu_item_url").unwrap_or_default().trim();
            match run.urls.classify(url) {
                // A link to the old site's own content points at what it became.
                Some(OldTarget::Item(id)) if run.items.contains_key(&id) => entry_target(run, id),
                Some(OldTarget::Item(id)) => match run.media.get(&id) {
                    Some(m) => (Some(media_link(m)), url.to_owned()),
                    None => (None, url.to_owned()),
                },
                Some(OldTarget::Media { attachment, .. }) => match run.media.get(&attachment) {
                    Some(m) => (Some(media_link(m)), url.to_owned()),
                    None => (None, url.to_owned()),
                },
                Some(OldTarget::Upload { .. }) => (None, url.to_owned()),
                None if url.is_empty() => (None, String::new()),
                // Another old-site address (the home page, an archive) keeps its path on
                // the new site; anything else is an outside link, kept as it is.
                None => {
                    let link = match run.urls.site().local(url) {
                        Some(local) => match local.query {
                            Some(q) => format!("{}?{q}", local.path),
                            None => local.path,
                        },
                        None => url.to_owned(),
                    };
                    (Some(LinkTarget::Custom { url: link }), url.to_owned())
                }
            }
        }
    }
}

fn media_link(m: &super::media::MediaRef) -> LinkTarget {
    LinkTarget::Custom {
        url: format!("{}{}", ferropress_core::MEDIA_URL_PREFIX, m.token),
    }
}

fn entry_target(run: &Run<'_>, wp_id: u64) -> (Option<LinkTarget>, String) {
    let title = run
        .export
        .items
        .iter()
        .find(|i| i.id == wp_id)
        .map(|i| ferropress_import::content::plain_text(&i.title))
        .unwrap_or_default();
    let target = run.items.get(&wp_id).map(|p| match p.kind {
        Kind::Post => LinkTarget::Post { id: p.id },
        Kind::Page => LinkTarget::Page { id: p.id },
    });
    (target, title)
}

/// Where an unresolved item pointed on the old site.
fn old_url(run: &Run<'_>, item: &Item) -> String {
    let url = item.meta("_menu_item_url").unwrap_or_default().trim();
    if !url.is_empty() {
        return url.to_owned();
    }
    let object_id = item
        .meta("_menu_item_object_id")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0);
    run.export
        .items
        .iter()
        .find(|i| i.id == object_id)
        .map(|i| i.link.trim().to_owned())
        .unwrap_or_default()
}

fn fingerprint(run: &Run<'_>, src: &Source<'_>) -> String {
    let mut h = Hasher::new(KIND);
    h.str(&src.name).str(&src.slug);
    for item in &src.items {
        h.u64(item.id)
            .str(&item.title)
            .i64(i64::from(item.menu_order));
        let mut meta: Vec<String> = item
            .meta
            .iter()
            .filter(|m| m.key.starts_with("_menu_item_"))
            .map(|m| format!("{}\u{1f}{}", m.key, m.value))
            .collect();
        meta.sort();
        h.strs(&meta);
        // Where the item points depends on what the import made of its target.
        let (target, _) = target_of(run, item);
        h.str(&target.map(|t| format!("{t:?}")).unwrap_or_default());
    }
    h.finish()
}

async fn detail(run: &Run<'_>, id: u64) -> Result<Option<MenuDetail>, AdminError> {
    match menus::get_one(run.state, run.who, id).await {
        Ok(d) => Ok(Some(d)),
        Err(AdminError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The stamp of a menu: its name and items (label, target, nesting, new tab).
fn stamp_of(d: &MenuDetail) -> String {
    let mut h = Hasher::new(KIND);
    h.str(&d.name).str(&d.slug);
    let position = |client_id: &str| d.items.iter().position(|n| n.client_id == client_id);
    for n in &d.items {
        h.str(&n.label)
            .str(&format!("{:?}", n.target))
            .opt_i64(
                n.parent_client_id
                    .as_deref()
                    .and_then(position)
                    .map(|p| p as i64),
            )
            .bool(n.new_tab);
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u32, parent: Option<u32>) -> MenuItemNode {
        MenuItemNode {
            id: None,
            client_id: id.to_string(),
            parent_client_id: parent.map(|p| p.to_string()),
            label: id.to_string(),
            target: LinkTarget::Custom {
                url: "/".to_owned(),
            },
            new_tab: false,
            resolved: None,
        }
    }

    #[test]
    fn items_too_deep_move_up_to_the_deepest_level() {
        // A chain 0 → 1 → … → 8, each under the one before.
        let mut nodes: Vec<MenuItemNode> = (0..9).map(|i| node(i, i.checked_sub(1))).collect();
        let moved = flatten_deep(&mut nodes);
        assert_eq!(moved, 9 - 1 - MAX_MENU_DEPTH);
        let deepest_parent = (MAX_MENU_DEPTH - 1).to_string();
        for n in &nodes[MAX_MENU_DEPTH..] {
            assert_eq!(n.parent_client_id.as_deref(), Some(deepest_parent.as_str()));
        }
        // The levels above are as they were.
        assert_eq!(nodes[1].parent_client_id.as_deref(), Some("0"));
    }

    #[test]
    fn a_parent_cycle_is_broken() {
        let mut nodes = vec![node(1, Some(2)), node(2, Some(1))];
        flatten_deep(&mut nodes);
        assert!(nodes.iter().any(|n| n.parent_client_id.is_none()));
    }
}
