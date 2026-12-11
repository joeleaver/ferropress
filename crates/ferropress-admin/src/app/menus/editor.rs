use std::collections::HashMap;

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::{Load, TermsCtx, View, api, confirm};

use super::cabinet::open_menus;
use super::picker::{open_picker, picker_modal, validate_custom_url};
use super::rows::{DropGap, MenuRowView};
use super::tree::{DropDest, apply_drop, build_rows, rows_to_forest};
use super::{MenuCtx, MenuMeta, RowKind, outcome};

/// The menu editor (`View::MenuEditor`, "the routing table"): one menu's name, slug and
/// item tree, with the add-item picker over it while open.
#[component]
pub(in super::super) fn menu_editor_view(menu: MenuCtx, terms: TermsCtx) -> NodeHandle {
    rsx! {
        // `.menued` scopes the tree's styles (styles/menus.rs) to this screen.
        div { class: "menued",
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    button {
                        class: "btn btn--quiet",
                        onclick: move || leave_menu_editor(menu),
                        "\u{2190} Menus"
                    }
                    span { class: "masthead__sep", "\u{00B7}" }
                    span { class: "masthead__here",
                        {move || { let n = menu.name.get(); if n.is_empty() { "Menu".to_owned() } else { n } }}
                    }
                    span { class: "masthead__spacer" }
                    button {
                        class: "btn btn--primary", style: "width:auto",
                        onclick: move || save_menu(menu),
                        {move || if menu.saving.get() { "Saving\u{2026}" } else { "Save menu" }}
                    }
                }
            }
            div { class: "wrap",
                div { class: "editor__meta",
                    div { class: "metaitem",
                        TextInput {
                            label: "Name", style: "width:16rem",
                            value_fn: move || menu.name.get(),
                            oninput: move |v: String| { if menu.saving.get() { return; } menu.name.set(v); menu.dirty.set(true); },
                        }
                    }
                    div { class: "metaitem",
                        TextInput {
                            label: "Slug", class: "field__mono", style: "width:16rem",
                            spellcheck: false,
                            value_fn: move || menu.slug.get(),
                            oninput: move |v: String| { if menu.saving.get() { return; } menu.slug.set(v); menu.dirty.set(true); },
                        }
                    }
                    span { class: "masthead__spacer", style: "flex:1" }
                    button {
                        class: "btn btn--danger",
                        onclick: move || delete_menu_clicked(menu),
                        "Delete menu"
                    }
                }
                if !menu.notice.get().is_empty() {
                    // C13 (same gap, same fix): every other
                    // `.editor__error` in the admin now has
                    // role="alert" — this was the one other surface
                    // still missing it.
                    div { class: "editor__error", role: "alert", {move || menu.notice.get()} }
                }
                // A save refused because the menu changed elsewhere since it loaded. The
                // person's edits stay on screen until they choose to reload.
                if menu.stale.get() {
                    div { class: "editor__error menued__stale", role: "alert",
                        p {
                            "This menu was changed somewhere else since you opened it (for example in another tab, by an agent, or by a page added automatically), so nothing was saved. Your changes are still here."
                        }
                        button {
                            class: "btn btn--ghost", style: "width:auto",
                            onclick: move || reload_menu_editor(menu),
                            "Reload (discards your changes)"
                        }
                    }
                }
                if matches!(menu.load.get(), Load::Loading) {
                    div { class: "galley__state", "Loading the menu\u{2026}" }
                }
                if matches!(menu.load.get(), Load::Error) {
                    div { class: "galley__state err", "This menu couldn't be loaded \u{2014} go back and try again." }
                }
                // The item tree — only when the menu loaded cleanly, so a Save can
                // never PUT a forest derived from an errored/empty load (must-fix M1).
                if matches!(menu.load.get(), Load::Ready) {
                    // WordPress's "Automatically add new top-level pages to this menu".
                    div { class: "menucfg",
                        Switch {
                            label: "Automatically add new top-level pages to this menu",
                            "title": "New top-level pages are added to this menu automatically",
                            checked_fn: move || menu.auto_add.get(),
                            onchange: move || { if menu.saving.get() { return; } menu.auto_add.update(|on| *on = !*on); menu.dirty.set(true); },
                        }
                    }
                    div { class: "menubar",
                        span { class: "galley__count",
                            {move || { let n = menu.tree.get().len(); if n == 0 { String::new() } else { format!("{} item{}", n, if n == 1 { "" } else { "s" }) } }}
                        }
                        button {
                            class: "btn btn--ghost", style: "width:auto",
                            onclick: move || open_picker(menu, terms),
                            "\u{002B} Add item"
                        }
                    }
                    // A `role=list` of div rows. The drop gaps between rows are plain divs with
                    // no role: spacing plus an insertion line while dragging, never list items
                    // of their own (as `<li>`s they rendered as stray empty bullets).
                    div { class: "tree", role: "list", aria-label: "Menu items",
                        for row in menu.tree.get() {
                            // The insert-between gap is the FIRST child + carries the
                            // for-item key (so it moves with its row); MenuRowView follows.
                            DropGap {
                                key: row.cid.clone(),
                                cid: row.cid.clone(),
                                tree: menu.tree,
                                dirty: menu.dirty,
                                saving: menu.saving,
                                drag: menu.drag,
                                drop_hint: menu.drop_hint,
                            }
                            MenuRowView {
                                cid: row.cid.clone(),
                                kind: row.kind.clone(),
                                resolved: row.resolved.clone(),
                                edits: menu.edits,
                                tree: menu.tree,
                                dirty: menu.dirty,
                                saving: menu.saving,
                                drag: menu.drag,
                                drop_hint: menu.drop_hint,
                            }
                        }
                        // The trailing drop zone: drop here to append at the top level. Only
                        // under rows: an empty menu has nothing to drag, and its empty-state
                        // note says what to do instead.
                        if !menu.tree.get().is_empty() {
                            div {
                                class: {move || if menu.drop_hint.get() == "end" { "dropgap dropgap--end is-hint" } else { "dropgap dropgap--end" }},
                                ondragenter: move || menu.drop_hint.set("end".to_owned()),
                                ondragleave: move || { if menu.drop_hint.get() == "end" { menu.drop_hint.set(String::new()); } },
                                ondrop: move || apply_drop(menu.saving, menu.tree, menu.dirty, menu.drag, menu.drop_hint, DropDest::End),
                            }
                        }
                    }
                    if menu.tree.get().is_empty() {
                        div { class: "emptytree", "This menu is empty. Add a page, post, or custom link." }
                    }
                    div { class: "savebar",
                        if menu.dirty.get() {
                            span { class: "dirtydot", "\u{25CF} unsaved changes" }
                        }
                    }
                }
            }
            if menu.picker_open.get() {
                {picker_modal(__scope, menu, terms)}
            }
        }
    }
}

/// Open one menu in the editor: reset the editing state, fetch it, and seed the tree +
/// per-row signals from the response.
pub(super) fn open_menu_editor(id: u64, menu: MenuCtx) {
    menu.notice.set(String::new());
    menu.stale.set(false);
    menu.edit_id.set(Some(id));
    menu.load.set(Load::Loading);
    menu.dirty.set(false);
    menu.tree.set(Vec::new());
    menu.edits.set(HashMap::new());
    menu.name.set(String::new());
    menu.slug.set(String::new());
    let visit = menu.begin_visit();
    menu.view.set(View::MenuEditor);
    spawn_local(async move {
        let result = api::get_menu(id).await;
        // Left (or opened another menu) while it loaded: not ours to seed.
        if !menu.on_visit(visit) && !matches!(result, Err(api::ApiError::Unauthorized)) {
            return;
        }
        match result {
            Ok(detail) => {
                seed_meta(menu, meta_of(&detail));
                seed_tree_from_detail(menu, detail);
                menu.dirty.set(false);
                menu.load.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                menu.notice.set(e);
                menu.load.set(Load::Error);
            }
        }
    });
}

/// Reload the open menu from the server after a refused (stale) save. The button that
/// calls this says it discards the person's changes, so it asks nothing more.
fn reload_menu_editor(menu: MenuCtx) {
    if menu.saving.get() {
        return;
    }
    if let Some(id) = menu.edit_id.get() {
        open_menu_editor(id, menu);
    }
}

/// Leave the editor for the Menus list — guarded by an unsaved-changes confirm.
fn leave_menu_editor(menu: MenuCtx) {
    if menu_editor_may_leave(menu) {
        open_menus(menu);
    }
}

/// The menu editor's leave guard, shared by its back button and the nav: an
/// unsaved menu asks first. `true` (and the menu no longer dirty) means leave.
pub(in super::super) fn menu_editor_may_leave(menu: MenuCtx) -> bool {
    if menu.dirty.get() && !confirm("Leave without saving? Your changes to this menu will be lost.")
    {
        return false;
    }
    menu.dirty.set(false);
    true
}

/// A loaded/saved menu's own settings.
fn meta_of(detail: &api::MenuDetail) -> MenuMeta {
    MenuMeta {
        name: detail.name.clone(),
        slug: detail.slug.clone(),
        auto_add: detail.auto_add_pages,
    }
}

/// Show `meta` as the menu's settings and remember it as what the server holds (the
/// baseline a later save diffs against).
fn seed_meta(menu: MenuCtx, meta: MenuMeta) {
    menu.name.set(meta.name.clone());
    menu.slug.set(meta.slug.clone());
    menu.auto_add.set(meta.auto_add);
    menu.base.set(meta);
}

/// Rebuild the tree structure + per-row edit signals from a loaded/saved
/// [`api::MenuDetail`], and keep its revision for the next save.
pub(super) fn seed_tree_from_detail(menu: MenuCtx, detail: api::MenuDetail) {
    // Keep the authoritative id from the response (a load/save always echoes it).
    menu.edit_id.set(Some(detail.id));
    menu.rev.set(detail.rev);
    // Reuse the currently-mounted rows' signals for cids that survive (a re-seed after
    // save), so a still-mounted MenuRowView's inputs keep binding to live cells (see
    // `push_subtree`). On a fresh open the current map is empty, so all are new.
    let prev = menu.edits.get();
    let (rows, edits) = menu.in_state_owner(|| build_rows(&detail.items, &prev));
    menu.edits.set(edits);
    menu.tree.set(rows);
    // New-item cids ("n{k}") restart from 0 — every loaded cid is a numeric server id,
    // so "n0" can't collide.
    menu.next_cid.set(0);
}

// ── save / delete ─────────────────────────────────────────────────────────────

/// Persist the menu: validate custom URLs, reconcile its whole item forest (sent with
/// the `rev` it was loaded at), then save whatever the person changed of its name, slug
/// and auto-add flag. Items go first so a menu changed elsewhere refuses the save before
/// anything is written; the editor then keeps the person's edits and offers a reload.
/// Re-seeds the editor from the authoritative answers (new ids, fresh resolved display,
/// the new rev) and clears the dirty flag. Gated on a clean load (must-fix M1). Answered
/// once the editor visit is over (the person left, or opened another menu), the outcome
/// goes to the app's reports instead, naming the menu: the save stands or fails all the
/// same, and the person must hear which.
fn save_menu(menu: MenuCtx) {
    if menu.saving.get() {
        return;
    }
    // M1: never derive a forest from anything but a cleanly-loaded menu.
    let Some(id) = menu.edit_id.get() else {
        return;
    };
    if !matches!(menu.load.get(), Load::Ready) {
        return;
    }

    let tree = menu.tree.get();
    let edits = menu.edits.get();
    // Validate every Custom URL client-side (distinct whitespace vs scheme messages).
    for r in &tree {
        if matches!(r.kind, RowKind::Custom)
            && let Some(e) = edits.get(&r.cid)
            && let Err(msg) = validate_custom_url(&e.url.get())
        {
            let label = e.label.get();
            let which = if label.is_empty() {
                "a custom link".to_owned()
            } else {
                format!("\u{201c}{label}\u{201d}")
            };
            menu.notice.set(format!("{which}: {msg}"));
            return;
        }
    }
    let forest = rows_to_forest(&tree, &edits);
    // Guard an accidental empty save (a desired-state PUT would clear every item).
    if forest.is_empty()
        && !confirm(
            "Save this menu with no items? Any location using it falls back to the theme default.",
        )
    {
        return;
    }

    menu.notice.set(String::new());
    menu.saving.set(true);
    let edited = MenuMeta {
        name: menu.name.get(),
        slug: menu.slug.get(),
        auto_add: menu.auto_add.get(),
    };
    let changes = menu.base.get().changes(&edited);
    // The menu's name as the server holds it: what a report calls it.
    let name = menu.base.get().name;
    let rev = menu.rev.get();
    // The save itself completes whatever the user does next; only its effect
    // on the editor is limited to this visit.
    let visit = menu.visit.get();
    spawn_local(async move {
        let detail = match api::save_menu_items(id, rev, &forest).await {
            Ok(detail) => detail,
            Err(api::SaveItemsError::Unauthorized) => {
                menu.saving.set(false);
                menu.auth.session_expired();
                return;
            }
            Err(api::SaveItemsError::Stale) => {
                menu.saving.set(false);
                if menu.on_visit(visit) {
                    menu.stale.set(true);
                } else {
                    menu.reports.failed(outcome::stale(&name));
                }
                return;
            }
            Err(api::SaveItemsError::Message(e)) => {
                menu.saving.set(false);
                if menu.on_visit(visit) {
                    menu.notice.set(e);
                } else {
                    menu.reports.failed(outcome::not_saved(&name, &e));
                }
                return;
            }
        };
        let mut saved = meta_of(&detail);
        // The items are saved: show them (new ids, the new rev) at once. The settings
        // inputs keep the person's edits until their own save answers.
        if menu.on_visit(visit) {
            menu.stale.set(false);
            seed_tree_from_detail(menu, detail);
        }
        if !changes.is_empty() {
            match api::update_menu(id, &changes).await {
                Ok(m) => {
                    saved.name = m.name;
                    saved.slug = m.slug;
                    if let Some(flag) = changes.auto_add_pages {
                        saved.auto_add = flag;
                    }
                }
                Err(api::ApiError::Unauthorized) => {
                    menu.saving.set(false);
                    menu.auth.session_expired();
                    return;
                }
                Err(api::ApiError::Message(e)) => {
                    menu.saving.set(false);
                    if menu.on_visit(visit) {
                        // The items are saved, the settings aren't: keep the person's
                        // edits (still unsaved) over what the server now holds.
                        menu.base.set(saved);
                        menu.notice.set(e);
                    } else {
                        menu.reports.failed(outcome::settings_not_saved(&name, &e));
                    }
                    return;
                }
            }
        }
        menu.saving.set(false);
        if !menu.on_visit(visit) {
            // Left while it saved: the save stands; the editor showing now
            // (if any) is another visit's, never reseeded from this one. Say it
            // went through, as nothing on screen does.
            menu.reports.done(outcome::saved(&saved.name));
            return;
        }
        seed_meta(menu, saved);
        menu.dirty.set(false);
        menu.toast.set(true);
        TimeoutFuture::new(1600).await;
        menu.toast.set(false);
    });
}

/// Delete the open menu (after a confirm that names any bound locations), then return to
/// the Menus list.
fn delete_menu_clicked(menu: MenuCtx) {
    if menu.saving.get() {
        return;
    }
    let Some(id) = menu.edit_id.get() else {
        return;
    };
    let name = menu.name.get();
    // Name the locations this menu is bound to, so the author knows the nav there breaks.
    let bound: Vec<String> = menu
        .locations
        .get()
        .iter()
        .filter(|l| l.menu.as_ref().map(|m| m.id) == Some(id))
        .map(|l| {
            if l.label.is_empty() {
                l.location.clone()
            } else {
                l.label.clone()
            }
        })
        .collect();
    let label = if name.is_empty() {
        "this menu".to_owned()
    } else {
        format!("\u{201c}{name}\u{201d}")
    };
    let msg = if bound.is_empty() {
        format!("Delete {label}? This can\u{2019}t be undone.")
    } else {
        format!(
            "Delete {label}? It is shown in {} \u{2014} the nav there will fall back to the theme default.",
            bound.join(", ")
        )
    };
    if !confirm(&msg) {
        return;
    }
    let name = menu.base.get().name;
    menu.notice.set(String::new());
    let visit = menu.visit.get();
    spawn_local(async move {
        match api::delete_menu(id).await {
            Ok(()) if menu.on_visit(visit) => {
                menu.dirty.set(false);
                open_menus(menu);
            }
            // Left while it deleted: refresh the Menus list if that's where
            // the user went (it may still list the menu), else stay put.
            Ok(()) => {
                if menu.view.get() == View::Menus {
                    open_menus(menu);
                }
                menu.reports.done(outcome::deleted(&name));
            }
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                if menu.on_visit(visit) {
                    menu.notice.set(e);
                } else {
                    menu.reports.failed(outcome::not_deleted(&name, &e));
                }
            }
        }
    });
}
