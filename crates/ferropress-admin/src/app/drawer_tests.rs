//! The drawer's Escape on a headless rinch document (issue #186): it closes the
//! open drawer wherever the focus is and hands the focus back to the menu
//! button, and leaves the key alone while closed.

use std::cell::RefCell;
use std::rc::Rc;

use rinch::prelude::*;
use rinch_core::dom::NodeId;
use rinch_core::dom::mock::MockDomDocument;
use rinch_core::dom::traits::DomTree;
use rinch_core::events::dispatch_dismiss;

use super::Drawer;

/// The shell as `app` and `nav_bar` build it: the menu button and the sidebar
/// `aside`, with the drawer's Escape armed on the aside.
struct Shell {
    _doc: Rc<RefCell<MockDomDocument>>,
    scope: RenderScope,
    drawer: Drawer,
    menu: NodeHandle,
    side: NodeHandle,
}

impl Shell {
    fn mount() -> Self {
        let doc = Rc::new(RefCell::new(MockDomDocument::new()));
        let body = doc.borrow().body();
        let mut scope = RenderScope::new(doc.clone(), body);
        let drawer = Drawer::closed();
        let (menu, side) = {
            let __scope = &mut scope;
            let menu = rsx! { button { class: "iconbtn", "Menu" } };
            let side = rsx! {
                aside { class: "side", tabindex: "-1",
                    a { class: "nav__link", href: "#posts", "Posts" }
                }
            };
            (menu, side)
        };
        scope.parent().append_child(&menu);
        scope.parent().append_child(&side);
        drawer.arm_escape(&mut scope, &side);
        Shell {
            _doc: doc,
            scope,
            drawer,
            menu,
            side,
        }
    }

    fn focused(&self) -> Option<NodeId> {
        self.side.active_element().map(|n| n.node_id())
    }
}

/// Opened from the menu button, the focus moved into the drawer: Escape closes
/// it and the menu button has the focus again.
#[test]
fn escape_closes_the_open_drawer_and_returns_the_focus_to_the_menu_button() {
    let s = Shell::mount();
    s.menu.focus();
    s.drawer.open.set(true);
    // `toggle` moves the focus into the drawer on the next tick.
    s.side.focus();

    assert!(dispatch_dismiss(), "the open drawer consumes Escape");
    assert!(!s.drawer.is_open(), "Escape closed it");
    assert_eq!(
        s.focused(),
        Some(s.menu.node_id()),
        "the menu button has the focus"
    );
}

/// Escape needs no focus in the drawer: with the focus on `<body>` (a removed
/// element dropped it), Escape still closes it.
#[test]
fn escape_closes_the_drawer_with_the_focus_outside_it() {
    let s = Shell::mount();
    s.menu.focus();
    s.drawer.open.set(true);
    s.scope.parent().focus();

    assert!(dispatch_dismiss());
    assert!(!s.drawer.is_open());
    assert_eq!(s.focused(), Some(s.menu.node_id()));
}

/// Closed, the drawer leaves Escape alone, and moves no focus.
#[test]
fn a_closed_drawer_leaves_escape_and_the_focus_alone() {
    let s = Shell::mount();
    let link = s.side.children()[0].clone();
    link.focus();

    assert!(!dispatch_dismiss(), "closed: Escape is not the drawer's");
    assert_eq!(s.focused(), Some(link.node_id()), "the focus stays put");
}

/// Opened with nothing focused, Escape still closes it and focuses nothing in
/// particular: there is no opener to hand the focus back to.
#[test]
fn a_drawer_opened_with_nothing_focused_closes_without_moving_the_focus() {
    let s = Shell::mount();
    s.drawer.open.set(true);

    assert!(dispatch_dismiss());
    assert!(!s.drawer.is_open());
    assert_eq!(s.focused(), None);
}
