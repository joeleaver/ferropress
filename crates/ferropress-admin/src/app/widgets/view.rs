//! The Widgets screen's markup: the area list (left), the open area's widgets with
//! their editors, and the tray of kinds to add (right).

use ferropress_form_view::{OnFormChange, SchemaForm};
use rinch::prelude::*;

use super::model::{
    INACTIVE_AREA, Step, area_choices, area_class, area_hint, area_label, area_note, can_step,
    hint_class, in_area, kind_label, kind_of, placed_count, widget_count,
};
use super::{Load, WidgetsScreen, api};

/// The whole Widgets view.
#[component]
pub(in super::super) fn widgets_view(screen: WidgetsScreen) -> NodeHandle {
    let WidgetsScreen {
        load,
        areas,
        widgets,
        current,
        notice,
        ..
    } = screen;
    // The open area's row, when it exists.
    let current_area = move || {
        let key = current.get();
        areas.with(|a| a.iter().find(|a| a.key == key).cloned())
    };
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Widgets" }
                    span { class: "masthead__spacer" }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 { class: "galley__title", "Widgets" }
                    span { class: "galley__count",
                        {move || match load.get() {
                            Load::Ready => placed_count(&areas.get(), &widgets.get()),
                            _ => String::new(),
                        }}
                    }
                }
                if !notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || notice.get()} }
                }
                if matches!(load.get(), Load::Loading) {
                    div { class: "galley__state", "Loading widget areas\u{2026}" }
                }
                if matches!(load.get(), Load::Error) {
                    div { class: "galley__state err", "Widgets are unavailable right now." }
                }
                if matches!(load.get(), Load::Ready) {
                    div { class: "wlayout",
                        nav { aria-label: "Widget areas",
                            ul { class: "case",
                                for a in areas.get() {
                                    li { key: a.key.clone(),
                                        {area_button(__scope, screen, a)}
                                    }
                                }
                            }
                            p { class: "case__note",
                                "Areas come from the active theme. Widgets in Inactive are kept but not shown."
                            }
                        }
                        section { aria-labelledby: "widgets-area-title",
                            if let Some(a) = current_area() {
                                {area_stack(__scope, screen, a)}
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The open area: its heading, its widgets, and (for a live or parking area) the tray.
#[component]
fn area_stack(screen: WidgetsScreen, a: api::WidgetAreaRow) -> NodeHandle {
    let WidgetsScreen {
        widgets,
        kinds,
        current,
        ..
    } = screen;
    let label = area_label(&a);
    let add_head = format!("Add to {label}");
    let hint = area_hint(&a);
    let can_add = a.declared || a.system;
    rsx! {
        div {
            div { class: "stack__head",
                h2 { class: "stack__title", id: "widgets-area-title",
                    {label.clone()}
                }
                span { class: "galley__count",
                    {move || widget_count(in_area(&widgets.get(), &current.get()).len())}
                }
            }
            p { class: hint_class(&a), {hint} }
            if in_area(&widgets.get(), &current.get()).is_empty() {
                div { class: "emptytree", "No widgets here yet. Add one below." }
            }
            ol { class: "wlist",
                for w in in_area(&widgets.get(), &current.get()) {
                    li {
                        // A save changes `rev`, so the row is rebuilt with
                        // its new title; a move keeps it.
                        key: format!("{}:{}", w.id, w.rev),
                        class: {
                            let id = w.id;
                            move || if screen.open_id.get() == Some(id) { "wrow is-open" } else { "wrow" }
                        },
                        {widget_row(__scope, screen, w)}
                    }
                }
            }
            if can_add {
                div { class: "tray",
                    h3 { class: "tray__head", {add_head.clone()} }
                    div { class: "tray__grid",
                        for k in kinds.get() {
                            button {
                                key: k.id.clone(),
                                r#type: "button",
                                class: "kind",
                                disabled: {move || screen.busy.get()},
                                onclick: {
                                    let id = k.id.clone();
                                    move || screen.add(id.clone())
                                },
                                span { class: "kind__name", {k.label.clone()} }
                                span { class: "kind__desc", {k.description.clone()} }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One entry in the area list.
#[component]
fn area_button(screen: WidgetsScreen, a: api::WidgetAreaRow) -> NodeHandle {
    let WidgetsScreen {
        widgets, current, ..
    } = screen;
    let key = a.key.clone();
    let count_key = a.key.clone();
    let current_key = a.key.clone();
    let class = area_class(&a);
    let label = area_label(&a);
    let note = area_note(&a);
    rsx! {
        button {
            r#type: "button",
            class: class,
            aria-current: {move || if current.get() == current_key { "true" } else { "false" }},
            onclick: move || screen.select_area(key.clone()),
            span {
                span { class: "case__name", {label} }
                span { class: "case__key", {note} }
            }
            span { class: "case__count",
                {move || in_area(&widgets.get(), &count_key).len().to_string()}
            }
        }
    }
}

/// One widget: its line (reorder, kind, title, Edit, Remove) and, when open, its editor.
#[component]
fn widget_row(screen: WidgetsScreen, w: api::WidgetRow) -> NodeHandle {
    let WidgetsScreen {
        widgets,
        kinds,
        current,
        open_id,
        busy,
        ..
    } = screen;
    let id = w.id;
    let kind = kinds.with(|k| kind_label(k, &w.kind));
    let known = kinds.with(|k| kind_of(k, &w.kind).is_some());
    let title = w.title.trim().to_owned();
    let name = if title.is_empty() {
        kind.clone()
    } else {
        title.clone()
    };
    let (aria_up, aria_down, aria_rm) = (
        format!("Move {name} up"),
        format!("Move {name} down"),
        format!("Remove {name}"),
    );
    let movable =
        move |step| !busy.get() && widgets.with(|ws| can_step(ws, &current.get(), id, step));
    let rbtn = move |ok: bool| if ok { "rbtn" } else { "rbtn is-off" };
    rsx! {
        div {
            div { class: "wrow__line",
                span { class: "wrow__reorder",
                    button {
                        r#type: "button",
                        class: {move || rbtn(movable(Step::Up))},
                        aria-label: aria_up,
                        aria-disabled: {move || (!movable(Step::Up)).to_string()},
                        onclick: move || screen.step(id, Step::Up),
                        "\u{25B2}"
                    }
                    button {
                        r#type: "button",
                        class: {move || rbtn(movable(Step::Down))},
                        aria-label: aria_down,
                        aria-disabled: {move || (!movable(Step::Down)).to_string()},
                        onclick: move || screen.step(id, Step::Down),
                        "\u{25BC}"
                    }
                }
                span { class: "wrow__body",
                    span { class: "tag tag--kind", {kind.clone()} }
                    if title.is_empty() {
                        span { class: "wrow__title wrow__title--none", "No title" }
                    } else {
                        span { class: "wrow__title", {title.clone()} }
                    }
                    if !known {
                        span { class: "wrow__warn", "This kind isn\u{2019}t available in this version." }
                    }
                }
                span { class: "wrow__actions",
                    if known {
                        button {
                            r#type: "button",
                            class: "btn btn--quiet",
                            aria-expanded: {move || (open_id.get() == Some(id)).to_string()},
                            onclick: move || screen.toggle_editor(id),
                            {move || if open_id.get() == Some(id) { "Close" } else { "Edit" }}
                        }
                    }
                    button {
                        r#type: "button",
                        class: "xbtn",
                        aria-label: aria_rm,
                        disabled: {move || busy.get()},
                        onclick: move || screen.remove(id),
                        "\u{2715}"
                    }
                }
            }
            if open_id.get() == Some(id) {
                {widget_editor(__scope, screen, w.kind.clone())}
            }
        }
    }
}

/// The open widget's editor: title, its kind's settings form, and area.
#[component]
fn widget_editor(screen: WidgetsScreen, kind: String) -> NodeHandle {
    let WidgetsScreen {
        areas,
        kinds,
        refs,
        edit_title,
        edit_values,
        edit_area,
        dirty,
        busy,
        on_pick_media,
        ..
    } = screen;
    let schema = kinds.with(|k| kind_of(k, &kind).map(|k| k.schema.clone()));
    let choices: Vec<SelectOption> = areas.with(|a| {
        area_choices(a, &edit_area.get())
            .into_iter()
            .map(|(key, label)| SelectOption::new(key, label))
            .collect()
    });
    rsx! {
        div { class: "wedit",
            div { class: "field field--wide",
                TextInput {
                    label: "Title",
                    placeholder: "No title",
                    value_fn: move || edit_title.get(),
                    oninput: move |v: String| { edit_title.set(v); dirty.set(true); },
                }
            }
            div { class: "wedit__form",
                match (schema.clone(), edit_values.get()) {
                    (Some(schema), Some(values)) => SchemaForm {
                        schema: schema,
                        values: values,
                        refs: refs.get(),
                        media_picker: on_pick_media.get(),
                        notify: OnFormChange::new(move || dirty.set(true)),
                    },
                    _ => span {},
                }
            }
            div { class: "field",
                Select {
                    label: "Area",
                    data: choices,
                    value_fn: move || edit_area.get(),
                    onchange: move |v: String| { edit_area.set(v); dirty.set(true); },
                }
            }
            div { class: "wedit__foot",
                button {
                    r#type: "button",
                    class: "btn btn--primary",
                    disabled: {move || busy.get()},
                    onclick: move || screen.save(),
                    {move || if busy.get() { "Saving\u{2026}" } else { "Save widget" }}
                }
                button {
                    r#type: "button",
                    class: "btn btn--ghost",
                    onclick: move || screen.cancel_edit(),
                    "Cancel"
                }
                if dirty.get() {
                    span { class: "dirty", "\u{25CF} unsaved changes" }
                }
                if edit_area.get() == INACTIVE_AREA {
                    span { class: "wedit__note", "Saved to Inactive: kept, but not shown on the site." }
                }
            }
        }
    }
}
