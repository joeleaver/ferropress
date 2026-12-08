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

/// The labels of the theme locations `menu_id` fills, in the theme's order: the
/// Menus table's "Shows in" column.
pub(super) fn filled_locations(locations: &[api::MenuLocationRow], menu_id: u64) -> String {
    locations
        .iter()
        .filter(|r| r.menu.as_ref().is_some_and(|m| m.id == menu_id))
        .map(|r| {
            if r.label.trim().is_empty() {
                r.location.clone()
            } else {
                r.label.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// "3 items", "1 item".
pub(super) fn item_count_text(n: usize) -> String {
    format!("{n} item{}", if n == 1 { "" } else { "s" })
}

/// The Menus screen (`View::Menus`, "the cabinet"): the full-width table of menus,
/// then the theme's locations, each bound to a menu, as a readable-width form.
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
            div { class: "wrap menuscreen",
                if !menu.notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || menu.notice.get()} }
                }
                p { class: "menuscreen__count",
                    {move || match menu.list_state.get() {
                        Load::Ready => {
                            let n = menu.list.get().len();
                            format!("{n} menu{}", if n == 1 { "" } else { "s" })
                        }
                        Load::Loading => "Loading menus\u{2026}".to_owned(),
                        Load::Error => String::new(),
                    }}
                }
                if matches!(menu.list_state.get(), Load::Error) {
                    p { class: "menuscreen__state err", "Menus are unavailable right now." }
                }
                if matches!(menu.list_state.get(), Load::Ready) && menu.list.get().is_empty() {
                    p { class: "menuscreen__state", "No menus yet. Create one to get started." }
                }
                if !menu.list.get().is_empty() {
                    table { class: "table menutable",
                        thead {
                            tr {
                                th { scope: "col", "Name" }
                                th { scope: "col", class: "col-shows", "Shows in" }
                                th { scope: "col", class: "t-num", "Items" }
                            }
                        }
                        tbody {
                            // The id rides beside the row so the reactive "Shows in"
                            // cell can capture it on its own.
                            for (id, m) in menu.list.get().into_iter().map(|m| (m.id, m)) {
                                tr { key: id,
                                    td {
                                        button {
                                            r#type: "button",
                                            class: "t-title menutable__name",
                                            onclick: move || open_menu_editor(id, menu),
                                            {m.name.clone()}
                                        }
                                        span { class: "t-slug", {m.slug.clone()} }
                                    }
                                    td { class: "col-shows t-meta",
                                        {move || filled_locations(&menu.locations.get(), id)}
                                    }
                                    td { class: "t-num", {item_count_text(m.item_count)} }
                                }
                            }
                        }
                    }
                }
                // Location assignment (each theme location → a bound menu).
                section { class: "menulocs", aria-labelledby: "menu-locations-heading",
                    h2 { id: "menu-locations-heading", class: "menulocs__title", "Locations" }
                    p { class: "menulocs__note", "A location shows one menu; a menu can fill many locations. Clearing a location falls back to the theme default." }
                    for row in menu.locations.get() {
                        MenuLocationView { key: row.location.clone(), row: row, lc: LocCtx { list: menu.list, locations: menu.locations, notice: menu.notice, auth: menu.auth } }
                    }
                    if matches!(menu.list_state.get(), Load::Ready) && menu.locations.get().is_empty() {
                        p { class: "menulocs__note", "This theme declares no menu locations." }
                    }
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
