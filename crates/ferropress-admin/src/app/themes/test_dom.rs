//! Mounting a theme screen's dialog on rinch-core's headless document, for the
//! tests of its Escape and focus wiring (#186).

use std::cell::RefCell;
use std::rc::Rc;

use ferropress_form_view::OnPickMedia;
use rinch::prelude::*;
use rinch_core::dom::NodeId;
use rinch_core::dom::mock::MockDomDocument;
use rinch_core::dom::traits::DomTree;

use super::super::AuthCtx;
use super::super::reports::Reports;
use super::super::settings::SettingsScreen;
use super::colors;
use super::route::ThemeRoute;
use super::shared::Ctx;

/// The theme screens' state as `ThemesScreen::new` builds it, with nothing
/// read from the browser.
pub(super) fn ctx() -> Ctx {
    let auth = AuthCtx::default();
    let settings = SettingsScreen::new(
        Signal::new(String::new()),
        Signal::new(false),
        auth.view,
        Reports::default(),
        auth,
        Signal::new(OnPickMedia::default()),
    );
    Ctx {
        route: Signal::new(ThemeRoute::List),
        generation: Signal::new(0),
        summary: Signal::new(None),
        deleted: Signal::new(None),
        summary_asked: Signal::new(0),
        summary_kept: Signal::new(0),
        unsaved: Signal::new(false),
        scheme: Signal::new(colors::theme_for(false)),
        view: auth.view,
        me_user: Signal::new(None),
        auth,
        settings,
    }
}

/// A screen with a dialog: the button that opens it, and the dialog's
/// component (mounting nothing until it opens).
pub(super) struct Screen {
    _doc: Rc<RefCell<MockDomDocument>>,
    pub(super) scope: RenderScope,
    pub(super) root: NodeHandle,
    pub(super) opener: NodeHandle,
}

impl Screen {
    /// Mount `dialog` (a dialog component, given the scope) beside an opener.
    pub(super) fn mount(dialog: impl FnOnce(&mut RenderScope) -> NodeHandle) -> Self {
        let doc = Rc::new(RefCell::new(MockDomDocument::new()));
        let body = doc.borrow().body();
        let mut scope = RenderScope::new(doc.clone(), body);
        let opener = {
            let __scope = &mut scope;
            rsx! { button { class: "btn", "Open" } }
        };
        let root = {
            let __scope = &mut scope;
            rsx! { div { {opener.clone()} {dialog(__scope)} } }
        };
        scope.parent().append_child(&root);
        Screen {
            _doc: doc,
            scope,
            root,
            opener,
        }
    }

    /// The open dialog (`.dialog`), if one is mounted.
    pub(super) fn dialog(&self) -> Option<NodeHandle> {
        super::super::modal::find_class(&self.root, "dialog")
    }

    pub(super) fn focused(&self) -> Option<NodeId> {
        self.root.active_element().map(|n| n.node_id())
    }

    /// Drop the focus onto the page behind, as when the element holding it in
    /// the dialog is removed.
    pub(super) fn lose_focus(&self) {
        self.scope.parent().focus();
    }
}
