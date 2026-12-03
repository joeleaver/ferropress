use std::collections::{HashMap, HashSet};

use rinch::prelude::*;

use super::super::{api, confirm};
use crate::api::LinkTarget;

use super::{MAX_MENU_DEPTH, MenuRow, RowEdit, RowKind};

// ── flat ⇄ forest conversion ───────────────────────────────────────────────────

/// Build the flat-with-depth rows + per-row edit signals from the server's item forest.
/// Groups by `parent_client_id` (preserving Vec order for sibling order), walks pre-order
/// from the roots, and — mirroring serve's `assemble_tree` — PROMOTES any item whose
/// parent is absent from the payload to a root (never drops it, so it can't be silently
/// deleted on the next whole-tree save). A visited set breaks any cycle.
pub(super) fn build_rows(
    items: &[api::MenuItemNode],
    prev: &HashMap<String, RowEdit>,
) -> (Vec<MenuRow>, HashMap<String, RowEdit>) {
    let present: HashSet<&str> = items.iter().map(|i| i.client_id.as_str()).collect();
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    let mut roots: Vec<usize> = Vec::new();
    for (idx, it) in items.iter().enumerate() {
        match &it.parent_client_id {
            Some(p) if present.contains(p.as_str()) => {
                children.entry(p.clone()).or_default().push(idx);
            }
            // A root, OR an orphan whose parent isn't present → promoted to a root.
            _ => roots.push(idx),
        }
    }
    let mut rows: Vec<MenuRow> = Vec::with_capacity(items.len());
    let mut edits: HashMap<String, RowEdit> = HashMap::with_capacity(items.len());
    let mut visited = vec![false; items.len()];
    for &r in &roots {
        push_subtree(
            r,
            0,
            items,
            &children,
            prev,
            &mut rows,
            &mut edits,
            &mut visited,
        );
    }
    // Any item still unvisited is a cycle survivor (its ancestors loop) — surface it as a
    // root so it survives the round-trip rather than vanishing.
    for idx in 0..items.len() {
        if !visited[idx] {
            push_subtree(
                idx,
                0,
                items,
                &children,
                prev,
                &mut rows,
                &mut edits,
                &mut visited,
            );
        }
    }
    (rows, edits)
}

/// Recursive pre-order walk used by [`build_rows`]: emit the row + its edit signals, then
/// recurse into its children (in payload order).
///
/// For a cid that already exists in `prev` (a re-seed after save — the server echoes a kept
/// item's id AS its client_id, so the cid is stable), the EXISTING `RowEdit` signals are
/// REUSED (their values re-set to the authoritative server echo), never re-allocated. This
/// is load-bearing: the keyed tree `for` preserves the DOM of a surviving cid and does NOT
/// re-run its `MenuRowView`, so that row's inputs stay bound to the signals captured at its
/// first build. Allocating fresh signals here would strand those bindings — a subsequent
/// field edit would write the mounted (old) signal while a save reads the new one, silently
/// dropping the edit. Reusing keeps the mounted binding live (and preserves focus/caret).
#[allow(clippy::too_many_arguments)]
fn push_subtree(
    idx: usize,
    depth: u32,
    items: &[api::MenuItemNode],
    children: &HashMap<String, Vec<usize>>,
    prev: &HashMap<String, RowEdit>,
    rows: &mut Vec<MenuRow>,
    edits: &mut HashMap<String, RowEdit>,
    visited: &mut [bool],
) {
    if visited[idx] {
        return;
    }
    visited[idx] = true;
    let it = &items[idx];
    let url = match &it.target {
        LinkTarget::Custom { url } => url.clone(),
        _ => String::new(),
    };
    let edit = match prev.get(&it.client_id) {
        // Reuse the mounted row's signals, re-seeding them to the server's authoritative
        // values (idempotent right after a save; reflects any server normalization).
        Some(e) => {
            e.label.set(it.label.clone());
            e.url.set(url);
            e.new_tab.set(it.new_tab);
            *e
        }
        None => RowEdit {
            label: Signal::new(it.label.clone()),
            url: Signal::new(url),
            new_tab: Signal::new(it.new_tab),
        },
    };
    edits.insert(it.client_id.clone(), edit);
    rows.push(MenuRow {
        cid: it.client_id.clone(),
        server_id: it.id,
        depth,
        kind: kind_of(&it.target),
        resolved: it.resolved.clone(),
    });
    if let Some(kids) = children.get(&it.client_id) {
        for &k in kids {
            push_subtree(k, depth + 1, items, children, prev, rows, edits, visited);
        }
    }
}

/// Flatten the tree + per-row edits back into the whole-tree PUT forest. Each row's parent
/// is the nearest preceding row at `depth - 1` (the flat-invariant parent); item order is
/// left to the server (it renumbers from the payload order).
pub(super) fn rows_to_forest(
    tree: &[MenuRow],
    edits: &HashMap<String, RowEdit>,
) -> Vec<api::MenuItemNode> {
    tree.iter()
        .enumerate()
        .map(|(i, r)| {
            let parent_client_id = if r.depth == 0 {
                None
            } else {
                tree[..i]
                    .iter()
                    .rev()
                    .find(|p| p.depth == r.depth - 1)
                    .map(|p| p.cid.clone())
            };
            let e = edits.get(&r.cid);
            let label = e.map(|e| e.label.get()).unwrap_or_default();
            let new_tab = e.map(|e| e.new_tab.get()).unwrap_or(false);
            let target = match &r.kind {
                RowKind::Post(id) => LinkTarget::Post { id: *id },
                RowKind::Page(id) => LinkTarget::Page { id: *id },
                RowKind::Term(id) => LinkTarget::Term { id: *id },
                RowKind::Custom => LinkTarget::Custom {
                    url: e.map(|e| e.url.get()).unwrap_or_default(),
                },
            };
            api::MenuItemNode {
                id: r.server_id,
                client_id: r.cid.clone(),
                parent_client_id,
                label,
                target,
                new_tab,
                resolved: None,
            }
        })
        .collect()
}

// ── pure tree ops (validated by the HTML-first mockup's fuzz test) ─────────────

/// The index of the row with `cid`, if present.
fn index_of(tree: &[MenuRow], cid: &str) -> Option<usize> {
    tree.iter().position(|r| r.cid == cid)
}

/// The live depth of the row with `cid` (0 if absent).
pub(super) fn row_depth(tree: &[MenuRow], cid: &str) -> u32 {
    tree.iter()
        .find(|r| r.cid == cid)
        .map(|r| r.depth)
        .unwrap_or(0)
}

/// The end (exclusive) of the subtree rooted at `i`: the first later row at depth ≤ `i`'s.
fn subtree_end(tree: &[MenuRow], i: usize) -> usize {
    let d = tree[i].depth;
    let mut k = i + 1;
    while k < tree.len() && tree[k].depth > d {
        k += 1;
    }
    k
}

/// The previous SIBLING of `i` (nearest earlier row at the same depth before any shallower
/// one), or `None` when `i` is the first child / first top-level row.
fn prev_sibling(tree: &[MenuRow], i: usize) -> Option<usize> {
    let d = tree[i].depth;
    for j in (0..i).rev() {
        if tree[j].depth < d {
            return None;
        }
        if tree[j].depth == d {
            return Some(j);
        }
    }
    None
}

/// The next SIBLING of `i`, or `None` when `i` is the last in its sibling group.
fn next_sibling(tree: &[MenuRow], i: usize) -> Option<usize> {
    let d = tree[i].depth;
    let k = subtree_end(tree, i);
    if k < tree.len() && tree[k].depth == d {
        Some(k)
    } else {
        None
    }
}

/// The maximum depth within `[i, k)`.
fn max_depth_in(tree: &[MenuRow], i: usize, k: usize) -> u32 {
    tree[i..k].iter().map(|r| r.depth).max().unwrap_or(0)
}

pub(super) fn can_move_up(tree: &[MenuRow], i: usize) -> bool {
    prev_sibling(tree, i).is_some()
}
pub(super) fn can_move_down(tree: &[MenuRow], i: usize) -> bool {
    next_sibling(tree, i).is_some()
}
pub(super) fn can_indent(tree: &[MenuRow], i: usize) -> bool {
    prev_sibling(tree, i).is_some() && max_depth_in(tree, i, subtree_end(tree, i)) < MAX_MENU_DEPTH
}
pub(super) fn can_outdent(tree: &[MenuRow], i: usize) -> bool {
    tree[i].depth > 0
}

/// Move `i`'s subtree up past its previous sibling's subtree (both keep their internal depths).
pub(super) fn move_up(tree: &mut Vec<MenuRow>, i: usize) {
    let Some(p) = prev_sibling(tree, i) else {
        return;
    };
    let k = subtree_end(tree, i);
    let block: Vec<MenuRow> = tree.drain(i..k).collect();
    for (off, r) in block.into_iter().enumerate() {
        tree.insert(p + off, r);
    }
}

/// Move `i`'s subtree down past its next sibling's subtree.
pub(super) fn move_down(tree: &mut Vec<MenuRow>, i: usize) {
    let Some(n) = next_sibling(tree, i) else {
        return;
    };
    let k = subtree_end(tree, i); // [i, k) == [i, n)
    let m = subtree_end(tree, n); // [n, m)
    let next: Vec<MenuRow> = tree[n..m].to_vec();
    let mine: Vec<MenuRow> = tree[i..k].to_vec();
    tree.splice(i..m, next.into_iter().chain(mine));
}

/// Nest `i`'s subtree one level deeper (it becomes the previous sibling's last child).
// `&mut Vec` (not `&mut [_]`) so the signature matches the length-changing ops (move_up/
// move_down) passed alongside it to `apply_op`'s uniform `fn(&mut Vec<MenuRow>, usize)`.
#[allow(clippy::ptr_arg)]
pub(super) fn indent(tree: &mut Vec<MenuRow>, i: usize) {
    if !can_indent(tree, i) {
        return;
    }
    let k = subtree_end(tree, i);
    for r in &mut tree[i..k] {
        r.depth += 1;
    }
}

/// Un-nest `i`'s subtree one level (WP-faithful: any following same-depth siblings become
/// its children, which falls out of the flat invariant).
#[allow(clippy::ptr_arg)] // uniform `fn(&mut Vec<MenuRow>, usize)` signature — see `indent`.
pub(super) fn outdent(tree: &mut Vec<MenuRow>, i: usize) {
    if tree[i].depth == 0 {
        return;
    }
    let k = subtree_end(tree, i);
    for r in &mut tree[i..k] {
        r.depth -= 1;
    }
}

/// Where a dragged subtree is dropped. `Before` = as the anchor row's PREVIOUS SIBLING (at the
/// anchor's own depth); `Into` = as the target's LAST child (its depth + 1); `End` = appended at
/// the top level. The `String` is the anchor/target row's cid.
pub(super) enum DropDest {
    Before(String),
    Into(String),
    End,
}

/// Move the subtree rooted at `src` to `dest`, re-basing every moved row's depth uniformly so the
/// only row that changes parent is the moved root (a `Before` drop places it at the anchor's own
/// depth, a `Into` under the target, an `End` at the top). Returns whether the tree changed.
/// REJECTS (no-op) a drop whose anchor/target lies inside the
/// moving subtree (the is-descendant guard — can't nest a node into its own subtree) and one that
/// would push any moved row past [`MAX_MENU_DEPTH`] (bounce, never silently clamp — matching the
/// keyboard indent's disable and the server's reject). Because it only reorders + re-depths
/// EXISTING rows (unchanged cid/kind/resolved), the keyed `for` relocates their DOM without a
/// rebuild (depth is excluded from `MenuRow`'s `PartialEq`, re-rendered by the reactive class).
/// Fuzz-proven (invariant + cid-multiset preserved) in `design/move-subtree.fuzz.mjs`.
fn move_subtree(tree: &mut Vec<MenuRow>, src: &str, dest: &DropDest) -> bool {
    let Some(i) = index_of(tree, src) else {
        return false;
    };
    let k = subtree_end(tree, i);
    // is-descendant / self guard on the ORIGINAL tree: the anchor/target must survive the cut.
    if let DropDest::Before(cid) | DropDest::Into(cid) = dest {
        let Some(a) = index_of(tree, cid) else {
            return false;
        };
        if a >= i && a < k {
            return false;
        }
    }
    let block: Vec<MenuRow> = tree[i..k].to_vec();
    let mut post: Vec<MenuRow> = Vec::with_capacity(tree.len() - block.len());
    post.extend_from_slice(&tree[..i]);
    post.extend_from_slice(&tree[k..]);

    // Insertion index + the moved root's new depth, computed in the POST-cut Vec so a gap's depth
    // never reads a row that was inside the cut block (must-fix).
    let (ins_at, new_root) = match dest {
        DropDest::End => (post.len(), 0u32),
        DropDest::Before(cid) => {
            let a = index_of(&post, cid).expect("anchor survived the cut");
            // Insert as the anchor's PREVIOUS SIBLING → the anchor's OWN depth. (Using the row
            // ABOVE the gap would land a first-child anchor's block at that shallower depth and
            // silently REPARENT the anchor's whole subtree under the dropped item — a valid,
            // cid-preserving tree the fuzz can't flag, so it's asserted in the fuzz's
            // parent-preservation check instead.)
            (a, post[a].depth)
        }
        DropDest::Into(cid) => {
            let t = index_of(&post, cid).expect("target survived the cut");
            (subtree_end(&post, t), post[t].depth + 1)
        }
    };
    // Re-base by delta (may be negative); reject if the deepest moved row would exceed the cap.
    let block_root = block[0].depth as i64;
    let block_max = block.iter().map(|r| r.depth).max().unwrap_or(0) as i64;
    let delta = new_root as i64 - block_root;
    if block_max + delta > MAX_MENU_DEPTH as i64 {
        return false;
    }
    let mut rebased = block;
    for r in &mut rebased {
        r.depth = (r.depth as i64 + delta) as u32;
    }
    post.splice(ins_at..ins_at, rebased);
    // A genuine no-op (same order + depths) must not dirty the menu.
    if post.len() == tree.len()
        && post
            .iter()
            .zip(tree.iter())
            .all(|(a, b)| a.cid == b.cid && a.depth == b.depth)
    {
        return false;
    }
    *tree = post;
    true
}

/// Apply a gated reorder op to the row with `cid`, marking the tree dirty iff it changed.
/// Gating lives HERE (in the handler), never on a `disabled:` attr (not reactive). A no-op
/// while a save is in flight (B2) so a reorder can't race the post-save re-seed.
pub(super) fn apply_op(
    saving: Signal<bool>,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    cid: &str,
    can: fn(&[MenuRow], usize) -> bool,
    op: fn(&mut Vec<MenuRow>, usize),
) {
    if saving.get() {
        return;
    }
    let mut changed = false;
    tree.update(|t| {
        if let Some(i) = index_of(t, cid)
            && can(t, i)
        {
            op(t, i);
            changed = true;
        }
    });
    if changed {
        dirty.set(true);
    }
}

/// Apply a completed drag-drop: move the dragged subtree (from the [`DragContext`]) to `dest`,
/// clearing the hover hint and marking the tree dirty iff it changed. A no-op while a save is in
/// flight (B2, mirroring `apply_op`), and `drag.take()` always empties the payload so a bounced or
/// mid-save drop can't leave a stale drag armed.
pub(super) fn apply_drop(
    saving: Signal<bool>,
    tree: Signal<Vec<MenuRow>>,
    dirty: Signal<bool>,
    drag: DragContext<String>,
    drop_hint: Signal<String>,
    dest: DropDest,
) {
    drop_hint.set(String::new());
    let Some(src) = drag.take() else {
        return;
    };
    if saving.get() {
        return;
    }
    let mut changed = false;
    tree.update(|t| {
        changed = move_subtree(t, &src, &dest);
    });
    if changed {
        dirty.set(true);
    }
}

/// Remove the row with `cid` AND its whole subtree (no orphans). Confirms when the subtree
/// is non-empty, and drops the removed rows' edit signals. A no-op while saving (B2).
pub(super) fn remove_row(
    saving: Signal<bool>,
    tree: Signal<Vec<MenuRow>>,
    edits: Signal<HashMap<String, RowEdit>>,
    dirty: Signal<bool>,
    cid: &str,
) {
    if saving.get() {
        return;
    }
    let t = tree.get();
    let Some(i) = index_of(&t, cid) else {
        return;
    };
    let k = subtree_end(&t, i);
    let n = k - i - 1;
    if n > 0 {
        let label = edits
            .get()
            .get(cid)
            .map(|e| e.label.get())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "this item".to_owned());
        if !confirm(&format!(
            "Remove \u{201c}{}\u{201d} and its {} sub-item{}?",
            label,
            n,
            if n == 1 { "" } else { "s" }
        )) {
            return;
        }
    }
    let removed: Vec<String> = t[i..k].iter().map(|r| r.cid.clone()).collect();
    tree.update(|v| {
        v.drain(i..k);
    });
    edits.update(|m| {
        for c in &removed {
            m.remove(c);
        }
    });
    dirty.set(true);
}

/// Whether the row with `cid` may currently perform `can` (reads the live tree).
pub(super) fn reorder_ok(
    tree: Signal<Vec<MenuRow>>,
    cid: &str,
    can: fn(&[MenuRow], usize) -> bool,
) -> bool {
    let t = tree.get();
    index_of(&t, cid).map(|i| can(&t, i)).unwrap_or(false)
}

/// The [`RowKind`] a target implies.
fn kind_of(t: &LinkTarget) -> RowKind {
    match t {
        LinkTarget::Post { id } => RowKind::Post(*id),
        LinkTarget::Page { id } => RowKind::Page(*id),
        LinkTarget::Term { id } => RowKind::Term(*id),
        LinkTarget::Custom { .. } => RowKind::Custom,
    }
}
