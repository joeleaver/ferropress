//! The menu editor's state rules and pure decisions, on the native test target.

use rinch::Scope;
use rinch::prelude::Signal;

use super::super::reports::Reports;
use super::super::{AuthCtx, View};
use super::editor::seed_tree_from_detail;
use super::picker::{add_row, candidate_kind_of};
use super::{MenuCtx, MenuMeta, RowKind, api};

// S4/B3: an EXHAUSTIVE table over every `LinkCandidate::kind` string the
// server can send, plus a genuinely unrecognized one — the regression
// guard against ever silently defaulting an unknown kind to Post again.
// Exercises `candidate_kind_of` (the pure decision) directly —
// `candidate_kind` itself additionally logs on the `None` arm via
// `web_sys::console`, which aborts outside a real wasm/JS environment
// and so can't run under this crate's native test target.
#[test]
fn candidate_kind_maps_every_known_kind_and_skips_unknown() {
    assert_eq!(candidate_kind_of("page", 1), Some(RowKind::Page(1)));
    assert_eq!(candidate_kind_of("post", 2), Some(RowKind::Post(2)));
    assert_eq!(candidate_kind_of("term", 3), Some(RowKind::Term(3)));
    assert_eq!(candidate_kind_of("comment", 4), None);
    assert_eq!(candidate_kind_of("", 5), None);
}

// B3: dedupe against the tree compares the WHOLE `RowKind` (variant +
// id), never the bare id alone — a Term and a Post sharing the SAME
// numeric id (entirely possible; they're different object types) must
// never be treated as "the same item already in the menu".
#[test]
fn row_kind_equality_is_kind_aware_not_just_id_aware() {
    assert_ne!(RowKind::Term(7), RowKind::Post(7));
    assert_ne!(RowKind::Term(7), RowKind::Page(7));
    assert_ne!(RowKind::Post(7), RowKind::Page(7));
    assert_eq!(RowKind::Term(7), RowKind::Term(7));
}

/// Menu state built under a long-lived `state` scope, as `app()` builds it.
fn menu_in(state: &Scope) -> MenuCtx {
    state.run(|| {
        let auth = AuthCtx::default();
        MenuCtx::new(
            auth.view,
            Signal::new(String::new()),
            Signal::new(false),
            Reports::default(),
            auth,
        )
    })
}

/// A menu load/save/delete resolving after the user left through the nav
/// must not touch the editor or navigate: `on_visit` holds only while the
/// SAME editor visit is showing — not after leaving, and not after coming
/// back to another (or the same) menu, which is a new visit.
#[test]
fn a_menu_editor_visit_ends_when_the_user_leaves_or_reopens() {
    let state = Scope::new();
    let menu = menu_in(&state);
    state.run(|| {
        let visit = menu.begin_visit();
        menu.view.set(View::MenuEditor);
        assert!(menu.on_visit(visit));

        menu.view.set(View::List);
        assert!(!menu.on_visit(visit), "left through the nav");

        let next = menu.begin_visit();
        menu.view.set(View::MenuEditor);
        assert!(
            !menu.on_visit(visit),
            "back in the editor, but a newer visit"
        );
        assert!(menu.on_visit(next));
    });
    state.dispose();
}

/// "Add to menu" runs inside the picker modal's own scope, which closing the picker
/// disposes. The new row's edit signals must outlive it: they are held by
/// `menu.edits`, and the row's label input reads them right after.
#[test]
fn a_row_added_from_a_short_lived_scope_keeps_its_edit_signals() {
    let state = Scope::new();
    let menu = menu_in(&state);
    let picker = Scope::new();
    picker.run(|| {
        add_row(
            menu,
            RowKind::Custom,
            None,
            "Docs".to_owned(),
            "/docs".to_owned(),
        );
    });
    picker.dispose();

    let edit = menu
        .edits
        .get()
        .values()
        .next()
        .copied()
        .expect("a row was added");
    assert_eq!(edit.label.try_get().as_deref(), Some("Docs"));
    assert_eq!(edit.url.try_get().as_deref(), Some("/docs"));
    assert_eq!(edit.new_tab.try_get(), Some(false));
}

/// A load or post-save re-seed can also run under a scope that ends (the view that
/// fired it); the rows it builds must still belong to the menu state.
#[test]
fn a_reseed_from_a_short_lived_scope_keeps_its_edit_signals() {
    let state = Scope::new();
    let menu = menu_in(&state);
    let detail = api::MenuDetail {
        id: 7,
        slug: "main".to_owned(),
        name: "Main".to_owned(),
        auto_add_pages: false,
        rev: 3,
        items: vec![api::MenuItemNode {
            id: Some(1),
            client_id: "1".to_owned(),
            parent_client_id: None,
            label: "Home".to_owned(),
            target: api::LinkTarget::Custom {
                url: "/".to_owned(),
            },
            new_tab: true,
            resolved: None,
        }],
    };
    let view = Scope::new();
    view.run(|| seed_tree_from_detail(menu, detail));
    view.dispose();

    let edit = menu
        .edits
        .get()
        .get("1")
        .copied()
        .expect("the item was seeded");
    assert_eq!(edit.label.try_get().as_deref(), Some("Home"));
    assert_eq!(edit.new_tab.try_get(), Some(true));
    assert_eq!(menu.rev.get(), 3, "the next save sends the rev it loaded");
}

/// A save sends only the settings the person changed, so it never writes back a
/// loaded name, slug or auto-add flag over a change made elsewhere since.
#[test]
fn a_save_changes_only_the_settings_the_person_edited() {
    let loaded = MenuMeta {
        name: "Main".to_owned(),
        slug: "main".to_owned(),
        auto_add: false,
    };
    assert!(loaded.changes(&loaded).is_empty());

    let edited = MenuMeta {
        auto_add: true,
        ..loaded.clone()
    };
    assert_eq!(
        loaded.changes(&edited),
        api::MenuChanges {
            name: None,
            slug: None,
            auto_add_pages: Some(true),
        }
    );

    let edited = MenuMeta {
        name: "Primary".to_owned(),
        ..loaded.clone()
    };
    assert_eq!(
        loaded.changes(&edited),
        api::MenuChanges {
            name: Some("Primary".to_owned()),
            slug: None,
            auto_add_pages: None,
        }
    );
}

fn location(key: &str, label: &str, menu: Option<u64>) -> api::MenuLocationRow {
    api::MenuLocationRow {
        location: key.to_owned(),
        label: label.to_owned(),
        menu: menu.map(|id| api::MenuRef {
            id,
            slug: String::new(),
            name: String::new(),
        }),
        declared: true,
    }
}

#[test]
fn the_shows_in_column_names_every_location_a_menu_fills() {
    use super::cabinet::filled_locations;
    let rows = [
        location("primary", "Primary navigation", Some(1)),
        location("footer", "", Some(1)),
        location("social", "Social links", Some(2)),
        location("aside", "Aside", None),
    ];
    assert_eq!(filled_locations(&rows, 1), "Primary navigation, footer");
    assert_eq!(filled_locations(&rows, 2), "Social links");
    assert_eq!(filled_locations(&rows, 3), "");
}

#[test]
fn item_counts_agree_in_number() {
    use super::cabinet::item_count_text;
    assert_eq!(item_count_text(0), "0 items");
    assert_eq!(item_count_text(1), "1 item");
    assert_eq!(item_count_text(7), "7 items");
}

/// The add-item picker over the real menu editor, on rinch-core's headless
/// document (#186): Escape closes it wherever the focus is, and closing hands
/// the focus back to its opener, the "+ Add item" button.
#[test]
fn escape_closes_the_picker_and_returns_the_focus_to_add_item() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use rinch::prelude::*;
    use rinch_core::dom::mock::MockDomDocument;
    use rinch_core::dom::traits::DomTree;
    use rinch_core::events::dispatch_dismiss;

    use super::super::modal::find_class;
    use super::super::{Load, TermsCtx};
    use super::editor::menu_editor_view;

    let state = Scope::new();
    let menu = menu_in(&state);
    let doc = Rc::new(RefCell::new(MockDomDocument::new()));
    let body = doc.borrow().body();
    let mut scope = RenderScope::new(doc.clone(), body);
    menu.load.set(Load::Ready);
    let root = menu_editor_view(&mut scope, menu, TermsCtx::default());
    scope.parent().append_child(&root);
    let add = find_class(&root, "menubar")
        .and_then(|bar| find_class(&bar, "btn--ghost"))
        .expect("the \"+ Add item\" button");
    let focused = || root.active_element().map(|n| n.node_id());
    assert!(!dispatch_dismiss(), "closed: Escape is not the picker's");

    // Opened from the button; then the focus falls out of it (a reload
    // dropped the focused candidate), onto the page behind.
    add.focus();
    menu.picker_open.set(true);
    let overlay = find_class(&root, "media-modal").expect("the open picker");
    assert!(overlay.get_attribute("data-trap-focus").is_some());
    scope.parent().focus();

    assert!(dispatch_dismiss(), "the open picker consumes Escape");
    assert!(!menu.picker_open.get(), "Escape closed it");
    assert!(
        find_class(&root, "media-modal").is_none(),
        "and unmounted it"
    );
    assert_eq!(
        focused(),
        Some(add.node_id()),
        "\"+ Add item\" has the focus"
    );
    assert!(!dispatch_dismiss(), "its entry went with it");
    scope.dispose();
    state.dispose();
}
