//! The block handle (`design/revamp/editor.html`'s `.blk__handle`): beside the
//! block under the pointer — or, with the pointer elsewhere, the block holding
//! the caret — a "+" that opens a menu of blocks to add below it, and a grip that
//! opens Move up / Move down / Delete block and, pressed and dragged, moves the
//! block to where a line shows it will land. Alt+Shift+↑/↓ move the caret's block.
//!
//! It is drawn in the editor's overlay slot (the `Editor { … }` children), which
//! scrolls with the text and whose presses are the app's own, never a caret
//! placement. Where each block's first line is drawn comes from the editor's
//! margin anchors (`set_margin_anchors` / `on_margin_layout`): one anchor per
//! top-level block, set again after every change. What a handle does to the
//! document is [`block_moves`](super::block_moves), run through
//! `EditorHandle::update`, so each action is one undo step.

use rinch::prelude::*;
use rinch::reactive::{Effect, untracked};
use rinch_editor_core::{EditorState, Pos, Transaction};
use rinch_web::{EditorHandle, EditorKey, MarginAnchor, MarginLine, OVERLAY_SLOT_ATTR};
use web_sys::Element;

use super::add_menu::{AddChoice, preset_shares};
use super::block_moves::{
    block_at, delete_block, first_line, move_block, nudge, open_below,
    paragraph_after_selected_block,
};
use crate::app::figure_card::insert_figure_at;
use crate::app::image_insert::{pick_gallery, pick_image};
use crate::app::media_picker::Picker;
use crate::app::{Icon, icon};
use ferropress_editor_bridge::figure_place::Placement;
use ferropress_editor_bridge::more_edit::holds_more;

/// How far outside the blocks (in CSS px) the pointer still counts as beside one.
const SLACK: f32 = 12.0;
/// How far (in CSS px) the pointer travels with the grip held before the press
/// is a drag rather than a click.
const DRAG_START: f32 = 4.0;

/// A block's first line as the editor last drew it, in the overlay's frame (the
/// editor's padding box, unscrolled).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub(super) top: f32,
    pub(super) height: f32,
}

/// The block whose handle the pointer at `y` (overlay frame) shows: the last
/// block whose first line starts at or above it. `lines` holds each block's first
/// line (`None` while it has no geometry) and `end` is the bottom of the
/// document. `None` when the pointer is clear of the blocks.
pub(super) fn hovered_block(lines: &[Option<Line>], end: f32, y: f32) -> Option<usize> {
    let first = lines.iter().flatten().next()?;
    if y < first.top - SLACK || y > end + SLACK {
        return None;
    }
    lines
        .iter()
        .rposition(|line| line.is_some_and(|l| l.top <= y))
        .or_else(|| lines.iter().position(Option::is_some))
}

/// Where a block dragged to `y` (overlay frame) lands: the boundary nearest the
/// pointer — before block `k` (its first line's top), or the end of the document
/// (`lines.len()`, at `end`) — with where its drop line is drawn. `None` while no
/// block has geometry.
pub(super) fn nearest_boundary(lines: &[Option<Line>], end: f32, y: f32) -> Option<(usize, f32)> {
    lines.iter().flatten().next()?;
    lines
        .iter()
        .enumerate()
        .filter_map(|(k, line)| line.map(|l| (k, l.top)))
        .chain(std::iter::once((lines.len(), end)))
        .min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs()))
}

/// Which way Alt+Shift+↑/↓ moves the caret's block: `Some(true)` up,
/// `Some(false)` down, `None` for any other key.
pub(super) fn nudge_key(key: &EditorKey<'_>) -> Option<bool> {
    if !key.alt || !key.shift || key.primary || key.ctrl || key.meta {
        return None;
    }
    match key.key {
        "ArrowUp" => Some(true),
        "ArrowDown" => Some(false),
        _ => None,
    }
}

/// Enter with no modifier held.
pub(super) fn is_plain_enter(key: &EditorKey<'_>) -> bool {
    key.key == "Enter" && !(key.shift || key.alt || key.primary || key.ctrl || key.meta)
}

/// Which of the handle's menus is open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Menu {
    Add,
    Block,
}

/// A block being dragged by its grip: where it came from, and the boundary it
/// would land at with its drop line's top.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dragging {
    from: usize,
    to: Option<(usize, f32)>,
}

/// The editor's overlay slot on the writing sheet.
fn overlay(root: &str) -> Option<Element> {
    let selector = format!("{root} [data-pm-editor] > [{OVERLAY_SLOT_ATTR}]");
    web_sys::window()?
        .document()?
        .query_selector(&selector)
        .ok()
        .flatten()
}

/// The overlay's top in the viewport, the document's height below it, and the
/// editor's width: what turns a pointer's viewport `y` into the overlay frame.
fn frame(root: &str) -> Option<(f32, f32, f32)> {
    let slot = overlay(root)?;
    let editor = slot.parent_element()?.get_bounding_client_rect();
    let top = slot.get_bounding_client_rect().top() as f32;
    Some((top, editor.height() as f32, editor.width() as f32))
}

/// The pointer over the writing sheet, in the overlay's frame, with the
/// document's height then; `None` once it leaves. The sheet feeds it
/// ([`track`](Self::track) on mouse moves, [`leave`](Self::leave)), and the
/// handle follows it. `root` is the selector of the sheet the editor is in: the
/// editor view's, or a cell editor's (`cell_editor`), so each handle measures
/// its own editor; `depth` is how deep in layouts that editor's document sits (0:
/// the entry's own, else its cell's layout's), which decides whether "+" offers
/// layouts.
#[derive(Clone, Copy)]
pub(in crate::app) struct BlockHover {
    pointer: Signal<Option<(f32, f32)>>,
    root: Signal<String>,
    depth: usize,
}

/// The editor view's sheet.
const MAIN_SHEET: &str = ".ed__work > .sheet";

impl BlockHover {
    /// The pointer over the editor view's sheet.
    pub(super) fn new() -> BlockHover {
        BlockHover::new_in(MAIN_SHEET.to_owned(), 0)
    }

    /// The pointer over the sheet `root` selects, its editor `depth` layouts deep.
    pub(in crate::app) fn new_in(root: String, depth: usize) -> BlockHover {
        BlockHover {
            pointer: Signal::new(None),
            root: Signal::new(root),
            depth,
        }
    }

    /// Where this hover's editor is drawn now (see [`frame`]).
    fn frame(self) -> Option<(f32, f32, f32)> {
        self.root.with(|root| frame(root))
    }

    /// The pointer moved over the sheet (read from the event's click context).
    pub(in crate::app) fn track(self) {
        let y = get_click_context().mouse_y;
        self.pointer
            .set(self.frame().map(|(top, end, _)| (y - top, end)));
    }

    /// The pointer left the sheet.
    pub(in crate::app) fn leave(self) {
        self.pointer.set(None);
    }
}

/// The rule that dims block `index` of the editor in the sheet `root` while it
/// is dragged: the blocks are the editor's children that carry `data-pm-type`, in
/// document order (its caret, placeholder and overlay layers carry none).
pub(super) fn dragged_rule(root: &str, index: usize) -> String {
    format!(
        "{root} [data-pm-editor] > :nth-child({} of [data-pm-type]) {{ opacity: .45; }}",
        index + 1
    )
}

/// The block holding the caret.
fn caret_block(handle: &EditorHandle) -> Option<usize> {
    block_at(&handle.doc(), handle.selection().head().0)
}

/// Run `build` on the editor as one undo step, then hand it the keyboard back.
fn apply(editor: Signal<EditorHandle>, build: impl FnOnce(&EditorState) -> Option<Transaction>) {
    let handle = editor.get();
    handle.update(build);
    handle.focus();
}

/// The handle, its menus and the drop line; rendered as the editor's overlay
/// child. `tick` is the view's change counter, `hover` the sheet's pointer.
#[component]
pub(in crate::app) fn block_handles(
    editor: Signal<EditorHandle>,
    tick: Signal<u64>,
    editor_session: Signal<u64>,
    notice: Signal<String>,
    picker: Picker,
    hover: BlockHover,
) -> NodeHandle {
    let lines: Signal<Vec<Option<Line>>> = Signal::new(Vec::new());
    let menu: Signal<Option<(Menu, usize)>> = Signal::new(None);
    let drag: Signal<Option<Dragging>> = Signal::new(None);
    // A press on the grip that became a drag must not also open its menu.
    let dragged = Signal::new(false);

    // One anchor per top-level block, at its first line, set again after every
    // change (a block's index is its key, and indices shift). A document loaded
    // into the open view bumps `editor_session`.
    Effect::new(move || {
        tick.get();
        editor_session.get();
        let handle = untracked(|| editor.get());
        let doc = handle.doc();
        let anchors = (0..doc.child_count())
            .filter_map(|i| first_line(&doc, i).map(|at| MarginAnchor::at(i.to_string(), Pos(at))))
            .collect();
        handle.set_margin_anchors(anchors);
    });
    editor
        .get()
        .on_margin_layout(move |reported: &[MarginLine]| {
            let count = editor.get().doc().child_count();
            let mut next = vec![None; count];
            for line in reported {
                if let Ok(i) = line.key.parse::<usize>()
                    && let Some(slot) = next.get_mut(i)
                {
                    *slot = Some(Line {
                        top: line.top,
                        height: line.height,
                    });
                }
            }
            lines.set(next);
        });
    editor.get().on_key(move |key: &EditorKey<'_>| {
        if is_plain_enter(key) {
            // Keep a selected figure or separator: Enter opens a paragraph after it.
            return editor.get().update(paragraph_after_selected_block);
        }
        let Some(up) = nudge_key(key) else {
            return false;
        };
        let handle = editor.get();
        if let Some(index) = caret_block(&handle) {
            handle.update(|state| nudge(state, index, up));
        }
        true
    });

    // The block the handle is beside: the one being dragged or whose menu is
    // open, else the one under the pointer, else the caret's.
    let shown = move || -> Option<usize> {
        if let Some(d) = drag.get() {
            return Some(d.from);
        }
        if let Some((_, index)) = menu.get() {
            return Some(index);
        }
        if let Some((y, end)) = hover.pointer.get()
            && let Some(index) = lines.with(|l| hovered_block(l, end, y))
        {
            return Some(index);
        }
        tick.get();
        caret_block(&editor.get())
    };
    let shown_line = move || shown().and_then(|i| lines.with(|l| l.get(i).copied().flatten()));
    let block_count = move || {
        tick.get();
        editor.get().doc().child_count()
    };
    // Whether the document already holds its read-more break.
    let holds_break = move || {
        tick.get();
        holds_more(editor.get().doc().content())
    };
    let is_open = move |which: Menu| menu.get().is_some_and(|(m, _)| m == which);
    let toggle = move |which: Menu| {
        if is_open(which) {
            menu.set(None);
        } else if let Some(index) = shown() {
            menu.set(Some((which, index)));
        }
    };
    // Close the open menu and run `act` on the block it was opened for.
    let on_menu_block = move |act: &dyn Fn(usize)| {
        if let Some((_, index)) = menu.get() {
            menu.set(None);
            act(index);
        }
    };
    let add = move |choice: AddChoice| {
        on_menu_block(&|index| {
            apply(editor, |state| open_below(state, index));
            if let Some(command) = choice.command() {
                editor.get().command(command);
            }
            match choice {
                AddChoice::Image => pick_image(
                    editor,
                    editor_session,
                    notice,
                    picker,
                    Placement::ReplacingEmpty,
                ),
                AddChoice::Gallery => pick_gallery(editor, editor_session, notice, picker),
                _ => {}
            }
            // A spacer or a layout takes the empty paragraph's place at once.
            if let Some(block) = choice.figure() {
                let handle = editor.get();
                let anchor = handle.anchor_selection();
                if !insert_figure_at(&handle, &anchor, block, Placement::ReplacingEmpty) {
                    notice.set(format!(
                        "Couldn\u{2019}t add the {} here.",
                        choice.label().to_lowercase()
                    ));
                }
                handle.focus();
            }
        });
    };

    let grip_down = move || {
        let Some(from) = shown() else {
            return;
        };
        menu.set(None);
        dragged.set(false);
        let start = get_click_context().mouse_y;
        Drag::absolute()
            .on_move(move |_x, y| {
                if drag.get().is_none() && (y - start).abs() < DRAG_START {
                    return;
                }
                let to = hover
                    .frame()
                    .and_then(|(top, end, _)| lines.with(|l| nearest_boundary(l, end, y - top)));
                drag.set(Some(Dragging { from, to }));
            })
            .on_end(move |_x, _y| {
                if let Some(d) = drag.get() {
                    dragged.set(true);
                    drag.set(None);
                    if let Some((to, _)) = d.to {
                        apply(editor, |state| move_block(state, d.from, to));
                    }
                }
            })
            .on_cancel(move |_x, _y| drag.set(None))
            .start();
    };
    // The click that ends a drag can arrive before the drag's own end (the
    // drag is still live) or after it (`dragged`); either way it is no click.
    let grip_click = move || {
        if drag.get().is_some() || dragged.get() {
            dragged.set(false);
        } else {
            toggle(Menu::Block);
        }
    };
    // Where the dragged block would land, and how wide its line is.
    let drop_line = move || {
        let to = drag.get()?.to?;
        Some((to.1, hover.frame().map_or(0.0, |(_, _, width)| width)))
    };

    rsx! {
        div { class: "blkbar",
            div {
                class: {move || match (shown_line().is_some(), drag.get().is_some()) {
                    (false, _) => "blk__handle",
                    (true, false) => "blk__handle is-on",
                    (true, true) => "blk__handle is-on is-dragging",
                }},
                style: {move || shown_line()
                    .map(|l| format!("top:{}px;height:{}px", l.top, l.height))
                    .unwrap_or_default()},
                Popover {
                    opened_fn: move || is_open(Menu::Add),
                    onclose: move || menu.set(None),
                    position: "bottom-start",
                    width: "15rem",
                    PopoverTarget {
                        button {
                            class: "blk__add",
                            r#type: "button",
                            title: "Add a block below",
                            aria-label: "Add a block below",
                            aria-haspopup: "menu",
                            aria-expanded: {move || if is_open(Menu::Add) { "true" } else { "false" }},
                            onclick: move || toggle(Menu::Add),
                            {icon(__scope, Icon::Plus)}
                        }
                    }
                    PopoverDropdown {
                        div { class: "blkmenu", role: "menu", aria-label: "Add a block below",
                            for choice in AddChoice::BLOCKS.to_vec() {
                                button {
                                    key: choice.label(),
                                    role: "menuitem",
                                    r#type: "button",
                                    // A body has one read-more break, in its own document.
                                    disabled: {move || !choice.fits_at(hover.depth)
                                        || (choice == AddChoice::More && holds_break())},
                                    onclick: move || add(choice),
                                    {choice.label()}
                                }
                            }
                            span { class: "blkmenu__sep", role: "separator" }
                            span { class: "blkmenu__group", "Layout" }
                            div { class: "blkmenu__layouts",
                                for choice in AddChoice::layouts() {
                                    button {
                                        key: choice.label(),
                                        class: "blkmenu__layout",
                                        role: "menuitem",
                                        r#type: "button",
                                        title: {format!("Layout: {}", choice.label())},
                                        aria-label: {format!("Layout, {}", choice.label())},
                                        disabled: !choice.fits_at(hover.depth),
                                        onclick: move || add(choice),
                                        span { class: "blkmenu__cells",
                                            {layout_cells(__scope, choice)}
                                        }
                                        span { class: "blkmenu__layout-label", {choice.label()} }
                                    }
                                }
                            }
                        }
                    }
                }
                Popover {
                    opened_fn: move || is_open(Menu::Block),
                    onclose: move || menu.set(None),
                    position: "bottom-start",
                    width: "15rem",
                    PopoverTarget {
                        button {
                            class: "blk__grip",
                            r#type: "button",
                            title: "Drag to move; click for more",
                            aria-label: "Move or delete this block (drag to move)",
                            aria-haspopup: "menu",
                            aria-expanded: {move || if is_open(Menu::Block) { "true" } else { "false" }},
                            onmousedown: grip_down,
                            onclick: grip_click,
                            // A keyboard press is never the tail of a drag.
                            onkeydown: move |_k: &KeyEventData| {
                                dragged.set(false);
                                false
                            },
                            {icon(__scope, Icon::Grip)}
                        }
                    }
                    PopoverDropdown {
                        div { class: "blkmenu", role: "menu", aria-label: "Block",
                            button {
                                role: "menuitem", r#type: "button",
                                disabled: {move || menu.get().is_none_or(|(_, i)| i == 0)},
                                onclick: move || on_menu_block(&|i| apply(editor, |state| nudge(state, i, true))),
                                {icon(__scope, Icon::Up)}
                                "Move up"
                                kbd { "Alt Shift \u{2191}" }
                            }
                            button {
                                role: "menuitem", r#type: "button",
                                disabled: {move || menu.get().is_none_or(|(_, i)| i + 1 >= block_count())},
                                onclick: move || on_menu_block(&|i| apply(editor, |state| nudge(state, i, false))),
                                {icon(__scope, Icon::Down)}
                                "Move down"
                                kbd { "Alt Shift \u{2193}" }
                            }
                            span { class: "blkmenu__sep", role: "separator" }
                            button {
                                class: "danger",
                                role: "menuitem", r#type: "button",
                                onclick: move || on_menu_block(&|i| apply(editor, |state| delete_block(state, i))),
                                {icon(__scope, Icon::Trash)}
                                "Delete block"
                            }
                        }
                    }
                }
            }
            // The dragged block, dimmed where it stands until it is dropped.
            style { {move || drag.get().map(|d| hover.root.with(|root| dragged_rule(root, d.from))).unwrap_or_default()} }
            if let Some((top, width)) = drop_line() {
                div { class: "dropline", style: {move || format!("top:{top}px;width:{width}px")} }
            }
        }
    }
}

/// A layout choice's row of cells, drawn at their shares.
fn layout_cells(scope: &mut RenderScope, choice: AddChoice) -> Vec<NodeHandle> {
    let __scope = scope;
    let AddChoice::Layout(preset) = choice else {
        return Vec::new();
    };
    preset_shares(preset)
        .into_iter()
        .map(|grow| rsx! { span { class: "blkmenu__cell", style: format!("flex-grow:{grow}") } })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(top: f32) -> Option<Line> {
        Some(Line { top, height: 20.0 })
    }

    #[test]
    fn the_pointer_shows_the_block_whose_first_line_is_above_it() {
        let lines = [line(0.0), line(40.0), line(100.0)];
        assert_eq!(hovered_block(&lines, 160.0, 5.0), Some(0));
        assert_eq!(hovered_block(&lines, 160.0, 40.0), Some(1));
        assert_eq!(hovered_block(&lines, 160.0, 99.0), Some(1));
        assert_eq!(hovered_block(&lines, 160.0, 150.0), Some(2));
        // Just above the first block still counts as beside it.
        assert_eq!(hovered_block(&lines, 160.0, -SLACK + 1.0), Some(0));
    }

    #[test]
    fn a_pointer_clear_of_the_blocks_shows_none() {
        let lines = [line(0.0), line(40.0)];
        assert_eq!(hovered_block(&lines, 80.0, -SLACK - 1.0), None);
        assert_eq!(hovered_block(&lines, 80.0, 80.0 + SLACK + 1.0), None);
        assert_eq!(hovered_block(&[], 80.0, 10.0), None);
        assert_eq!(hovered_block(&[None, None], 80.0, 10.0), None);
    }

    #[test]
    fn a_block_without_geometry_is_skipped() {
        let lines = [line(0.0), None, line(100.0)];
        assert_eq!(hovered_block(&lines, 160.0, 60.0), Some(0));
    }

    #[test]
    fn a_drop_lands_at_the_nearest_boundary() {
        let lines = [line(0.0), line(40.0), line(100.0)];
        assert_eq!(nearest_boundary(&lines, 160.0, 15.0), Some((0, 0.0)));
        assert_eq!(nearest_boundary(&lines, 160.0, 25.0), Some((1, 40.0)));
        assert_eq!(nearest_boundary(&lines, 160.0, 90.0), Some((2, 100.0)));
        // Past the middle of the last block: the end of the document.
        assert_eq!(nearest_boundary(&lines, 160.0, 140.0), Some((3, 160.0)));
        assert_eq!(nearest_boundary(&[], 160.0, 10.0), None);
    }

    fn key(name: &str, alt: bool, shift: bool, primary: bool) -> EditorKey<'_> {
        EditorKey {
            key: name,
            primary,
            ctrl: primary,
            meta: false,
            shift,
            alt,
            repeat: false,
        }
    }

    #[test]
    fn the_dragged_block_is_picked_among_the_blocks_only() {
        assert_eq!(
            dragged_rule(MAIN_SHEET, 0),
            ".ed__work > .sheet [data-pm-editor] > :nth-child(1 of [data-pm-type]) { opacity: .45; }"
        );
        assert!(
            dragged_rule("#fp-celled-1 .sheet", 4).starts_with(
                "#fp-celled-1 .sheet [data-pm-editor] > :nth-child(5 of [data-pm-type])"
            )
        );
    }

    #[test]
    fn alt_shift_arrows_nudge_and_nothing_else_does() {
        assert_eq!(nudge_key(&key("ArrowUp", true, true, false)), Some(true));
        assert_eq!(nudge_key(&key("ArrowDown", true, true, false)), Some(false));
        assert_eq!(nudge_key(&key("ArrowUp", true, false, false)), None);
        assert_eq!(nudge_key(&key("ArrowUp", false, true, false)), None);
        assert_eq!(nudge_key(&key("ArrowUp", true, true, true)), None);
        assert_eq!(nudge_key(&key("ArrowLeft", true, true, false)), None);
    }
}
