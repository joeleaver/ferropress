use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::{Load, View, api, select_options};

use super::editor::open_menu_editor;
use super::new_menu::new_menu_button;
use super::{LocCtx, MenuCtx};

// ── one location-assignment row (a Select of menus) ───────────────────────────

/// One theme-location row in the Locations panel: a rinch `Select` of every menu
/// (plus "none", plus an out-of-vocab "(current)" fallback for a stranded binding, see
/// [`select_options::location_options`]). Its own component so the option build is
/// per-row. On change it assigns and RELOADS the locations list as the source of
/// truth; the control's value reads that list, so a failed assign reverts it.
#[component]
fn MenuLocationView(row: api::MenuLocationRow, lc: LocCtx) -> NodeHandle {
    let loc = row.location.clone();
    let options = select_options::location_options(&lc.list.get(), row.menu.as_ref());
    let bound_value = {
        let loc = row.location.clone();
        move || {
            let bound = lc
                .locations
                .get()
                .iter()
                .find(|r| r.location == loc)
                .and_then(|r| r.menu.as_ref().map(|m| m.id));
            select_options::opt_value(bound)
        }
    };

    let row_class = if row.declared {
        "setrow"
    } else {
        "setrow setrow--stranded"
    };
    let declared = row.declared;
    let label_text = if row.label.is_empty() {
        row.location.clone()
    } else {
        row.label.clone()
    };
    // The control's own (visually hidden) label: the row label, plus the stranded
    // note the visible label shows beneath it.
    let field_label = if declared {
        label_text.clone()
    } else {
        format!("{label_text} (theme no longer declares this)")
    };
    rsx! {
        div { class: row_class,
            div { class: "setrow__label", aria-hidden: "true",
                {label_text}
                if !declared {
                    small { "theme no longer declares this" }
                }
            }
            div { class: "setrow__control",
                Select {
                    label: field_label,
                    placeholder: select_options::empty_label(&options),
                    data: options,
                    value_fn: bound_value,
                    onchange: move |v: String| assign_menu_location(lc, &loc, select_options::opt_id(&v)),
                }
            }
        }
    }
}

/// The Menus screen (`View::Menus`, "the cabinet"): the theme's locations, each bound to a
/// menu, above the list of menus.
#[component]
pub(in super::super) fn menus_view(menu: MenuCtx) -> NodeHandle {
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Menus" }
                    span { class: "masthead__spacer" }
                    {new_menu_button(__scope, menu)}
                }
            }
            div { class: "wrap",
                // Location assignment (each theme location → a bound menu).
                div { class: "panel",
                    h2 { class: "panel__title", "Locations" }
                    for row in menu.locations.get() {
                        MenuLocationView { key: row.location.clone(), row: row, lc: LocCtx { list: menu.list, locations: menu.locations, notice: menu.notice, auth: menu.auth } }
                    }
                    if matches!(menu.list_state.get(), Load::Ready) && menu.locations.get().is_empty() {
                        p { class: "panel__note", "This theme declares no menu locations." }
                    }
                    p { class: "panel__note", "A location shows one menu; a menu can fill many locations. Clearing a location falls back to the theme default." }
                }
                div { class: "galley__head",
                    h2 { class: "galley__title", "Menus" }
                    span { class: "galley__count",
                        {move || match menu.list_state.get() {
                            Load::Ready => format!("{} menus", menu.list.get().len()),
                            _ => String::new(),
                        }}
                    }
                }
                if !menu.notice.get().is_empty() {
                    div { class: "galley__state err", {move || menu.notice.get()} }
                }
                if matches!(menu.list_state.get(), Load::Loading) {
                    div { class: "galley__state", "Opening the cabinet\u{2026}" }
                }
                if matches!(menu.list_state.get(), Load::Error) {
                    div { class: "galley__state err", "Menus are unavailable right now." }
                }
                for m in menu.list.get() {
                    button {
                        key: m.id,
                        class: "row", style: "grid-template-columns: 24px 1fr auto auto",
                        onclick: { let id = m.id; move || open_menu_editor(id, menu) },
                        span { class: "row__mark", "\u{2295}" }
                        span {
                            span { class: "row__title", {m.name.clone()} }
                            span { class: "row__slug", {m.slug.clone()} }
                        }
                        span { class: "row__time", {format!("{} item{}", m.item_count, if m.item_count == 1 { "" } else { "s" })} }
                        span { class: "row__edit", "Edit \u{2192}" }
                    }
                }
                if matches!(menu.list_state.get(), Load::Ready) && menu.list.get().is_empty() {
                    div { class: "galley__state", "No menus yet. Create one to get started." }
                }
            }
        }
    }
}

// ── navigation / load ─────────────────────────────────────────────────────────

/// Switch to the Menus cabinet and (re)load the menu list, THEN the location assignments.
/// The order is load-bearing: each location `<select>`'s options are the menu list, and a
/// `MenuLocationView` reads that list once when it is built (on a `locations` change). So
/// the list must be populated BEFORE `locations` is set — otherwise the selects render
/// with no menu options. Clearing `locations` first guarantees the rebuild re-fires.
pub(in super::super) fn open_menus(menu: MenuCtx) {
    menu.notice.set(String::new());
    menu.view.set(View::Menus);
    menu.list_state.set(Load::Loading);
    menu.locations.set(Vec::new());
    spawn_local(async move {
        match api::list_menus().await {
            Ok(v) => {
                menu.list.set(v);
                menu.list_state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => {
                menu.auth.session_expired();
                return;
            }
            Err(api::ApiError::Message(_)) => menu.list_state.set(Load::Error),
        }
        // List is populated (or errored) — now the selects can offer the menus.
        match api::list_menu_locations().await {
            Ok(v) => menu.locations.set(v),
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(_)) => {}
        }
    });
}

/// Fetch the location assignments (the source of truth for the Locations `<select>`s).
fn reload_menu_locations(lc: LocCtx) {
    spawn_local(async move {
        match api::list_menu_locations().await {
            // Clear THEN set so the keyed `for` genuinely rebuilds each `MenuLocationView`
            // (its `<select>` `selected` flags are built once, non-reactively). Without the
            // clear, a reload whose data is PartialEq-equal to the current rows (e.g. a
            // FAILED assign, where the binding is unchanged) would be a no-op — leaving the
            // native `<select>` still showing the user's rejected pick (must-fix F3).
            Ok(v) => {
                lc.locations.set(Vec::new());
                lc.locations.set(v);
            }
            Err(api::ApiError::Unauthorized) => lc.auth.session_expired(),
            // A failed locations fetch leaves the panel stale rather than blanking it.
            Err(api::ApiError::Message(_)) => {}
        }
    });
}

/// Assign (or clear) a location's menu, then reload the locations panel — the source of
/// truth, so a failed assign reverts the control instead of lying.
fn assign_menu_location(lc: LocCtx, location: &str, menu_id: Option<u64>) {
    lc.notice.set(String::new());
    let loc = location.to_owned();
    spawn_local(async move {
        match api::assign_location(&loc, menu_id).await {
            Ok(()) => reload_menu_locations(lc),
            Err(api::ApiError::Unauthorized) => lc.auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                lc.notice.set(e);
                reload_menu_locations(lc);
            }
        }
    });
}
