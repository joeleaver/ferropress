//! One menu item's row in the editor tree, and the drop gap before it.
//!
//! Design: `design/menus-mockup.html`; styles: `styles/menus.rs`. A row reads
//! grip | label over `[KIND] target  /href` | the joined reorder group | new-tab + remove.
//! The tree is a `role=list` of these `role=listitem` rows. The gaps between them are
//! plain divs, so they never show up as list items.

use std::collections::HashMap;

use rinch::prelude::*;

use super::super::api;
use super::tree::{
    DropDest, apply_drop, apply_op, can_indent, can_move_down, can_move_up, can_outdent, indent,
    move_down, move_up, outdent, remove_row, reorder_ok, row_depth,
};
use super::{MenuRow, RowEdit, RowKind};

// ── the insert-between drop gap ─────────────────────────────────────────────────

/// The thin drop zone rendered BEFORE each row — dropping a dragged subtree here re-inserts it as
/// a sibling at that position ([`DropDest::Before`]). A `#[component]` (not inline `for`-body
/// markup) so it can hold its own Copy `cid_sig` for the reactive highlight closure (which is
/// re-created each effect run and so must capture only Copy). It is the FIRST child of the
/// per-row `for` body and carries the for-item `key` (so the gap + its row reconcile as one unit
/// and move together); the drop/hover handlers are stored once, so they may capture the non-Copy
/// cid clones by move. A plain div with no role: spacing, and an insertion line while a drag
/// hovers it, never an item of the list.
#[component]
pub(super) fn DropGap(
    cid: String,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    saving: Signal<bool>,
    drag: DragContext<String>,
    drop_hint: Signal<String>,
) -> NodeHandle {
    let cid_sig = Signal::new(cid.clone());
    let (c_drop, c_enter, c_leave) = (cid.clone(), cid.clone(), cid.clone());
    rsx! {
        div {
            class: {move || if drop_hint.get() == format!("gap:{}", cid_sig.get()) { "dropgap is-hint" } else { "dropgap" }},
            ondragenter: move || drop_hint.set(format!("gap:{c_enter}")),
            ondragleave: move || { if drop_hint.get() == format!("gap:{c_leave}") { drop_hint.set(String::new()); } },
            ondrop: move || apply_drop(saving, tree, dirty, drag, drop_hint, DropDest::Before(c_drop.clone())),
        }
    }
}

// ── one tree row ──────────────────────────────────────────────────────────────

/// One menu-item row in the editor tree. A `#[component]` (not inline `for`-body markup)
/// so the row's one-shot setup — the target descriptor, a `match` on its kind — runs in
/// plain Rust once. Its `depth`,
/// indent, and reorder-button enabled state are read REACTIVELY from the live tree signal
/// (an indent/outdent or reorder does not rebuild a keyed row: `MenuRow`'s `PartialEq`
/// excludes `depth`), and its label/URL/new-tab bind to this
/// row's own [`RowEdit`] signals so a keystroke touches only its own input.
#[component]
pub(super) fn MenuRowView(
    cid: String,
    kind: RowKind,
    resolved: Option<api::ResolvedTarget>,
    edits: Signal<HashMap<String, RowEdit>>,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    /// True while a save is in flight — every mutation handler no-ops so a concurrent edit
    /// can't be silently clobbered by the post-save re-seed (must-fix B2).
    saving: Signal<bool>,
    /// Drag-and-drop: this row's grip is the drag SOURCE (sets `drag`); the whole row is a
    /// nest-drop TARGET ([`DropDest::Into`]). `drop_hint` drives the reactive drop highlight.
    drag: DragContext<String>,
    drop_hint: Signal<String>,
) -> NodeHandle {
    // This row's per-row edit signals (created at add/load; the invariant is that every
    // cid in the tree has one). A defensive empty row if somehow absent — never hit.
    let Some(edit) = edits.get().get(&cid).copied() else {
        return rsx! { div { class: "menurow", role: "listitem" } };
    };
    let kind_word = kind_display_word(&kind, &resolved);
    let kind_tag = kind_tag_class(&kind);
    let title = resolved
        .as_ref()
        .map(|r| r.title.clone())
        .unwrap_or_default();
    let resolved_href = resolved.as_ref().and_then(|r| r.href.clone());
    let placeholder = if title.is_empty() {
        "Label".to_owned()
    } else {
        title.clone()
    };
    let target = target_node(__scope, &kind, &title, resolved_href, edit, saving, dirty);

    // The reorder/remove button aria-labels — pre-formatted (the rsx macro wraps each
    // attribute value in its own closure, so a shared `name` would be moved five times).
    // Name the item by its current label, else its resolved title, else the cid — a Custom
    // item has no resolved title, so its label is the meaningful name.
    let name = {
        let label = edit.label.get();
        if !label.is_empty() {
            label
        } else if !title.is_empty() {
            title.clone()
        } else {
            cid.clone()
        }
    };
    let aria_up = format!("Move {name} up");
    let aria_down = format!("Move {name} down");
    let aria_out = format!("Outdent {name}");
    let aria_in = format!("Indent {name}");
    let aria_rm = format!("Remove {name}");
    // A Copy handle to this row's (constant) cid: the reactive class/style closures are
    // RE-CREATED on each effect run, so they must capture only Copy values — capturing the
    // non-Copy `cid` by move would move it out of the effect repeatedly. The onclick
    // handlers are stored once, so they keep plain per-handler clones.
    let cid_sig = Signal::new(cid.clone());
    let (c_up, c_down, c_out, c_in, c_rm) = (
        cid.clone(),
        cid.clone(),
        cid.clone(),
        cid.clone(),
        cid.clone(),
    );
    // Clones for the drag grip (source) + the row's nest-drop (Into) handlers — stored once, so
    // capturing the non-Copy cid by move is fine.
    let (c_grip, c_into_drop, c_into_enter, c_into_leave) =
        (cid.clone(), cid.clone(), cid.clone(), cid.clone());

    rsx! {
        div {
            role: "listitem",
            // Depth indent + the drag-source dim + the nest-drop highlight, all reactive (a keyed
            // row isn't rebuilt on a tree/hint change; depth is excluded from `MenuRow`'s PartialEq).
            class: {move || {
                let c = cid_sig.get();
                let mut s = if row_depth(&tree.get(), &c) > 0 { "menurow is-child".to_owned() } else { "menurow".to_owned() };
                if drag.get().as_deref() == Some(c.as_str()) { s.push_str(" is-dragging"); }
                if drop_hint.get() == format!("into:{c}") { s.push_str(" is-droptarget"); }
                s
            }},
            // The stylesheet turns the depth into the indent (narrower on a phone).
            style: {move || format!("--depth:{}", row_depth(&tree.get(), &cid_sig.get()))},
            // The whole row is a nest-drop target (drop → make the dragged subtree its last child).
            ondragenter: move || drop_hint.set(format!("into:{c_into_enter}")),
            ondragleave: move || { if drop_hint.get() == format!("into:{c_into_leave}") { drop_hint.set(String::new()); } },
            ondrop: move || apply_drop(saving, tree, dirty, drag, drop_hint, DropDest::Into(c_into_drop.clone())),
            span {
                class: "menurow__grip", draggable: "true",
                aria-hidden: "true", title: "Drag to reorder or nest",
                ondragstart: move || drag.set(c_grip.clone()),
                ondragend: move || { drag.clear(); drop_hint.set(String::new()); },
                "\u{283F}"
            }
            span { class: "menurow__body",
                // Plain inputs here and for a custom URL: in-row edits named by
                // `aria-label`, with no visible label or field chrome (`TextInput` always
                // renders its own visible label).
                input {
                    class: "menurow__labelinput",
                    value: {move || edit.label.get()},
                    placeholder: placeholder,
                    aria-label: "Menu item label",
                    oninput: move |v: String| { if saving.get() { return; } edit.label.set(v); dirty.set(true); },
                }
                span { class: "menurow__meta",
                    span { class: kind_tag, {kind_word} }
                    {target}
                }
            }
            span { class: "menurow__reorder", role: "group", aria-label: "Move",
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_move_up))},
                    aria-label: aria_up, title: "Move up",
                    onclick: move || apply_op(saving, tree, dirty, &c_up, can_move_up, move_up),
                    "\u{2191}"
                }
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_move_down))},
                    aria-label: aria_down, title: "Move down",
                    onclick: move || apply_op(saving, tree, dirty, &c_down, can_move_down, move_down),
                    "\u{2193}"
                }
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_outdent))},
                    aria-label: aria_out, title: "Outdent",
                    onclick: move || apply_op(saving, tree, dirty, &c_out, can_outdent, outdent),
                    "\u{21E4}"
                }
                button {
                    r#type: "button",
                    class: {move || rbtn_class(reorder_ok(tree, &cid_sig.get(), can_indent))},
                    aria-label: aria_in, title: "Indent",
                    onclick: move || apply_op(saving, tree, dirty, &c_in, can_indent, indent),
                    "\u{21E5}"
                }
            }
            span { class: "menurow__actions",
                Switch {
                    label: "New tab", class: "menurow__newtab",
                    "title": "Open in a new tab",
                    checked_fn: move || edit.new_tab.get(),
                    onchange: move || { if saving.get() { return; } edit.new_tab.update(|on| *on = !*on); dirty.set(true); },
                }
                button {
                    r#type: "button", class: "xbtn",
                    aria-label: aria_rm, title: "Remove",
                    onclick: move || remove_row(saving, tree, edits, dirty, &c_rm),
                    "\u{2715}"
                }
            }
        }
    }
}

/// What the row's meta line shows after the kind tag. A Custom item: its live URL input, plus
/// "needs a URL" while that is blank. Any other kind: the target's title, then where it links,
/// or why it won't appear on the site (`href: None` — unpublished, or no public URL). Built
/// once: a row's kind can't change without remove + re-add.
#[component]
fn target_node(
    kind: &RowKind,
    title: &str,
    href: Option<String>,
    edit: RowEdit,
    saving: Signal<bool>,
    dirty: Signal<bool>,
) -> NodeHandle {
    if matches!(kind, RowKind::Custom) {
        return rsx! {
            span { class: "menurow__target",
                input {
                    class: "menurow__urlinput",
                    value: {move || edit.url.get()},
                    placeholder: "/path or https://\u{2026}",
                    aria-label: "Custom link URL",
                    oninput: move |v: String| { if saving.get() { return; } edit.url.set(v); dirty.set(true); },
                }
                if edit.url.get().trim().is_empty() {
                    span { class: "menurow__warn", "needs a URL" }
                }
            }
        };
    }
    let title = title.to_owned();
    match href {
        Some(h) => rsx! {
            span { class: "menurow__target",
                span { class: "menurow__title", {title} }
                span { class: "menurow__href", {h} }
            }
        },
        None => rsx! {
            span { class: "menurow__target",
                span { class: "menurow__title", {title} }
                span { class: "menurow__warn", "won\u{2019}t appear: unpublished or no public URL" }
            }
        },
    }
}

// ── small helpers ─────────────────────────────────────────────────────────────

/// The reorder-button class for its enabled state (greyed via `is-off`, never `disabled`).
fn rbtn_class(ok: bool) -> &'static str {
    if ok { "rbtn" } else { "rbtn is-off" }
}

/// The kind word shown in a row's target tag.
fn kind_word(k: &RowKind) -> &'static str {
    match k {
        RowKind::Post(_) => "Post",
        RowKind::Page(_) => "Page",
        RowKind::Term(_) => "Term",
        RowKind::Custom => "Custom",
    }
}

/// SF14(e): a `Term` row's kind stamp shows its OWNING TAXONOMY's real label
/// ("Categories", "Tags") — never the literal word "Term" — sourced from the
/// SAME server-computed `resolved.taxonomy_label` sidecar `MenuRowView`
/// already carries (the S4 fix-forward to `ResolvedTarget`), never re-derived
/// client-side. Falls back to `kind_word`'s generic word only when that
/// sidecar genuinely has none (Post/Page/Custom, which never carry a
/// taxonomy label at all — or a not-yet-loaded Term row, never actually
/// reachable since `resolved` is seeded from the SAME load that supplies
/// `kind`).
fn kind_display_word(k: &RowKind, resolved: &Option<api::ResolvedTarget>) -> String {
    if matches!(k, RowKind::Term(_))
        && let Some(label) = resolved.as_ref().and_then(|r| r.taxonomy_label.clone())
    {
        return label;
    }
    kind_word(k).to_owned()
}

/// The tag CSS class for a target kind.
fn kind_tag_class(k: &RowKind) -> &'static str {
    match k {
        RowKind::Post(_) => "tag tag--post",
        RowKind::Page(_) => "tag tag--page",
        RowKind::Term(_) => "tag tag--term",
        RowKind::Custom => "tag tag--custom",
    }
}
