//! The overlay helpers on a headless rinch document (issue #13): Escape closes
//! an overlay wherever the focus is, and a modal takes the focus back when the
//! element holding it is removed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rinch::prelude::*;
use rinch_core::dom::NodeId;
use rinch_core::dom::mock::MockDomDocument;
use rinch_core::dom::traits::DomTree;
use rinch_core::events::dispatch_dismiss;

use super::{close_on_escape, find_class, keep_focus_inside};

/// A dialog like the menu picker's: a focusable root over a list of candidate
/// rows that a reload replaces, and a Done button that stays put.
struct Dialog {
    _doc: Rc<RefCell<MockDomDocument>>,
    scope: Option<RenderScope>,
    root: NodeHandle,
    rows: Signal<Vec<u64>>,
    closes: Rc<Cell<u32>>,
}

impl Dialog {
    /// Mount it, armed as the pickers arm theirs; `open` is what the Escape
    /// entry asks (the pickers pass `|| true`, the drawer its open state).
    fn mount(open: Signal<bool>) -> Self {
        let doc = Rc::new(RefCell::new(MockDomDocument::new()));
        let body = doc.borrow().body();
        let mut scope = RenderScope::new(doc.clone(), body);
        let rows = Signal::new(vec![1, 2, 3]);
        let closes = Rc::new(Cell::new(0));
        let root = {
            let __scope = &mut scope;
            rsx! {
                div { class: "media-modal", tabindex: "-1",
                    for id in rows.get() {
                        button { key: id, class: {format!("row row-{id}")}, {id.to_string()} }
                    }
                    button { class: "done", "Done" }
                }
            }
        };
        scope.parent().append_child(&root);
        let counter = closes.clone();
        close_on_escape(
            &mut scope,
            &root,
            move || open.get(),
            move || counter.set(counter.get() + 1),
        );
        keep_focus_inside(&mut scope, &root);
        Dialog {
            _doc: doc,
            scope: Some(scope),
            root,
            rows,
            closes,
        }
    }

    fn find(&self, class: &str) -> NodeHandle {
        find_class(&self.root, class).unwrap_or_else(|| panic!("no .{class} in the dialog"))
    }

    fn focused(&self) -> Option<NodeId> {
        self.root.active_element().map(|n| n.node_id())
    }
}

/// The fault in #13: the focused candidate is removed by a reload, the focus
/// is left outside the dialog, and Escape must still close it.
#[test]
fn escape_closes_the_dialog_after_the_focused_row_is_removed() {
    let d = Dialog::mount(Signal::new(true));
    d.find("row-2").focus();
    d.rows.set(vec![1, 3]);

    assert!(dispatch_dismiss(), "the dialog consumes Escape");
    assert_eq!(d.closes.get(), 1, "Escape closed it");
}

/// Escape needs no focus in the dialog at all: nothing focused still closes it.
#[test]
fn escape_closes_the_dialog_with_nothing_focused() {
    let d = Dialog::mount(Signal::new(true));
    assert_eq!(d.focused(), None, "precondition: nothing holds the focus");

    assert!(dispatch_dismiss());
    assert_eq!(d.closes.get(), 1);
}

/// An overlay that stays mounted while closed (the drawer) leaves Escape alone
/// while closed, so the key reaches whatever is on screen.
#[test]
fn a_closed_overlay_leaves_escape_alone() {
    let open = Signal::new(false);
    let d = Dialog::mount(open);
    assert!(!dispatch_dismiss(), "closed: Escape is not consumed");
    assert_eq!(d.closes.get(), 0);

    open.set(true);
    assert!(dispatch_dismiss(), "open again: it is");
    assert_eq!(d.closes.get(), 1);
}

/// Unmounting the dialog takes its entry off the dismiss stack.
#[test]
fn an_unmounted_dialog_no_longer_answers_escape() {
    let mut d = Dialog::mount(Signal::new(true));
    d.scope.take().expect("mounted").dispose();

    assert!(!dispatch_dismiss(), "nothing is left to consume Escape");
    assert_eq!(d.closes.get(), 0);
}

/// The focused row is removed by a reload: the focus comes back to the
/// dialog's root instead of staying outside it.
#[test]
fn the_dialog_takes_the_focus_back_when_the_focused_row_is_removed() {
    let d = Dialog::mount(Signal::new(true));
    d.find("row-2").focus();

    d.rows.set(vec![1, 3]);
    assert_eq!(
        d.focused(),
        Some(d.root.node_id()),
        "the focus is back on the dialog"
    );
}

/// An update that leaves the focused element in place moves nothing: the
/// user's own focus inside the dialog is theirs.
#[test]
fn focus_inside_the_dialog_stays_where_it_is() {
    let d = Dialog::mount(Signal::new(true));
    let done = d.find("done");
    done.focus();

    d.rows.set(vec![4, 5]);
    assert_eq!(d.focused(), Some(done.node_id()), "Done keeps the focus");

    let row = d.find("row-4");
    row.focus();
    d.rows.set(vec![4, 6]);
    assert_eq!(
        d.focused(),
        Some(row.node_id()),
        "a row that stays keeps it"
    );
}

/// Tab is confined to the dialog through rinch's own trap attribute.
#[test]
fn the_dialog_traps_tab() {
    let d = Dialog::mount(Signal::new(true));
    assert!(d.root.get_attribute("data-trap-focus").is_some());
}

/// Two overlays the DOM does not nest (#186's review: the drawer opened over
/// the media details' sheet): the one opened last answers Escape first, even
/// when the other was mounted after it was.
#[test]
fn the_overlay_opened_last_answers_escape_first() {
    let drawer_open = Signal::new(false);
    let drawer = Dialog::mount(drawer_open);
    let sheet = Dialog::mount(Signal::new(true));

    drawer_open.set(true);
    assert!(dispatch_dismiss());
    assert_eq!(drawer.closes.get(), 1, "the drawer, opened last, closed");
    assert_eq!(sheet.closes.get(), 0, "the sheet under it did not");

    // Closed (as its `close` would), the drawer passes the next one on.
    drawer_open.set(false);
    assert!(dispatch_dismiss());
    assert_eq!(sheet.closes.get(), 1, "then the sheet");
    assert_eq!(drawer.closes.get(), 1);
}

/// Writing an open overlay's state again without a change keeps its entry.
#[test]
fn an_open_overlay_rewritten_as_open_still_answers_escape() {
    let open = Signal::new(true);
    let d = Dialog::mount(open);
    open.set(true);

    assert!(dispatch_dismiss());
    assert_eq!(d.closes.get(), 1);
}
