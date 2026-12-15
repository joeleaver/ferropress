//! A form field's card (`design/revamp/forms.html`): a proof of the field as a
//! visitor meets it (its label, required mark, help and a drawn blank), its kind and
//! machine name stamped in the margin, and, under Settings, every setting of the field
//! (`ferropress_editor_bridge::form_edit`). Text settings are kept when they lose focus
//! (or on Enter), so each is one undo step.

use std::rc::Rc;

use ferropress_editor_bridge::form_edit::{
    ChoiceShape, FieldEdit, FieldType, FieldView, edit_field, field_view, name_follows_label,
};
use rinch::prelude::*;
use rinch_web::NodeViewCtx;

use super::{Body, apply, current};

/// The field's settings now, or `None` while it can't be read.
fn view(ctx: &NodeViewCtx) -> Option<FieldView> {
    current(ctx).as_ref().and_then(field_view)
}

/// What the field's blank shows, drawn as the visitor would meet it.
fn blank_class(view: &FieldView) -> &'static str {
    match view.ty {
        FieldType::Textarea => "fmcard__blank fmcard__blank--area",
        FieldType::Hidden => "fmcard__blank fmcard__blank--hidden",
        _ => "fmcard__blank",
    }
}

/// The blank's text: the placeholder, or for a hidden field the value it stores.
fn blank_text(view: &FieldView) -> String {
    match view.ty {
        FieldType::Hidden if view.hidden_value.is_empty() => "Stores nothing".to_owned(),
        FieldType::Hidden => format!("Stores \u{201c}{}\u{201d}", view.hidden_value),
        _ => view.placeholder.clone(),
    }
}

type Edit = Rc<dyn Fn(FieldEdit)>;

#[component]
pub(super) fn field_card(ctx: NodeViewCtx, body: Body) -> NodeHandle {
    let error = Signal::new(String::new());
    let open = Signal::new(false);
    let read_only = ctx.read_only;
    let selected = ctx.selected;
    let fv = {
        let ctx = ctx.clone();
        Memo::new(move || view(&ctx))
    };
    let edit: Edit = {
        let ctx = ctx.clone();
        Rc::new(move |e: FieldEdit| apply(&ctx, error, |b| edit_field(b, e)))
    };
    let remover = ctx.clone();
    // Saved fields keep their names; a new one's follows its label while it is
    // still the proposed one.
    let saved = move |name: &str| match body {
        Body::Form(form) => form.saved.with(|s| s.iter().any(|n| n == name)),
        Body::Entry(_) => true,
    };
    let relabel = {
        let edit = edit.clone();
        move |label: String| {
            let Some(v) = fv.get() else { return };
            let follow = !saved(&v.name) && name_follows_label(&v.name, &v.label);
            edit(FieldEdit::Label { label, follow });
        }
    };
    let name_hint = Memo::new(move || {
        let name = fv.get().map(|v| v.name).unwrap_or_default();
        if saved(&name) {
            "Values are stored under this name. Changing it starts a new column."
        } else {
            "Made from the label until you change it here or save the form."
        }
    });
    let text = |e: fn(String) -> FieldEdit| {
        let edit = edit.clone();
        move |v: String| edit(e(v))
    };
    let check = |e: fn(bool) -> FieldEdit| {
        let edit = edit.clone();
        move |v: String| edit(e(v == "true"))
    };

    let set_kind = {
        let edit = edit.clone();
        move |v: String| {
            if let Some(t) = FieldType::ALL.into_iter().find(|t| t.label() == v) {
                edit(FieldEdit::Type(t));
            }
        }
    };
    let (e_name, e_help, e_ph, e_max, e_rows) = (
        text(FieldEdit::Name),
        text(FieldEdit::Help),
        text(FieldEdit::Placeholder),
        text(FieldEdit::MaxLen),
        text(FieldEdit::Rows),
    );
    let (e_min, e_hi, e_step, e_hidden) = (
        text(FieldEdit::Min),
        text(FieldEdit::Max),
        text(FieldEdit::Step),
        text(FieldEdit::HiddenValue),
    );
    let (e_req, e_hide) = (check(FieldEdit::Required), check(FieldEdit::LabelHidden));
    let is = move |t: FieldType| fv.get().is_some_and(|v| v.ty == t);
    let has = move |f: fn(&FieldView) -> bool| fv.get().as_ref().is_some_and(f);
    let get = move |f: fn(&FieldView) -> String| fv.get().as_ref().map(f).unwrap_or_default();
    let e_opts = edit.clone();

    rsx! {
        figure { class: "figcard fmcard",
            data-selected: {move || if selected.get() { "true" } else { "false" }},
            if fv.get().is_none() {
                div { class: "figcard__missing", "This field couldn\u{2019}t be read; remove it and add it again." }
            } else {
                div { class: "fmcard__proof",
                    span {
                        class: {move || if is(FieldType::Checkbox) { "fmcard__label fmcard__tick" } else { "fmcard__label" }},
                        data-hidden: {move || if has(|v| v.label_hidden) { "true" } else { "false" }},
                        {move || get(|v| v.label.clone())}
                        if has(|v| v.required) {
                            span { class: "fmcard__req", aria-label: "required", "*" }
                        }
                    }
                    span { class: "fmcard__mark",
                        {move || format!("{} \u{00b7} ", get(|v| v.ty.label().to_owned()))}
                        b { {move || get(|v| v.name.clone())} }
                    }
                    if !get(|v| v.help.clone()).is_empty() {
                        p { class: "fmcard__help", {move || get(|v| v.help.clone())} }
                    }
                    if is(FieldType::Choice) {
                        ul { class: "fmcard__opts",
                            data-shape: {move || match fv.get().map(|v| v.shape) {
                                Some(ChoiceShape::Boxes) => "box",
                                Some(ChoiceShape::List | ChoiceShape::ListMany) => "select",
                                _ => "radio",
                            }},
                            for o in fv.get().map(|v| v.options).unwrap_or_default() {
                                li { key: o.value.clone(), {o.label.clone()} }
                            }
                        }
                    } else if !is(FieldType::Checkbox) {
                        div { class: {move || fv.get().as_ref().map(blank_class).unwrap_or("fmcard__blank")},
                            {move || fv.get().as_ref().map(blank_text).unwrap_or_default()}
                        }
                    }
                }
            }
            div { class: "fmcard__bar",
                span { class: "figcard__spacer" }
                button { class: "figcard__link", r#type: "button",
                    aria-expanded: {move || if open.get() { "true" } else { "false" }},
                    onclick: move || open.update(|o| *o = !*o),
                    "Field settings" }
                button { class: "figcard__link figcard__link--danger", r#type: "button",
                    disabled: {move || read_only.get()},
                    onclick: move || { remover.delete(); }, "Remove field" }
            }
            if open.get() && fv.get().is_some() {
                div { class: "fmcard__panel", role: "group", aria-label: "Field settings",
                    div { class: "lycard__grid",
                        label { class: "lyfield", "Label"
                            input { r#type: "text", disabled: {move || read_only.get()},
                                value: {move || get(|v| v.label.clone())},
                                onchange: relabel.clone() }
                        }
                        label { class: "lyfield", "Name"
                            input { r#type: "text", class: "is-size", spellcheck: "false",
                                disabled: {move || read_only.get()},
                                value: {move || get(|v| v.name.clone())},
                                onchange: e_name.clone() }
                            span { class: "lyfield__hint", {move || name_hint.get()} }
                        }
                        label { class: "lyfield", "Kind"
                            select { disabled: {move || read_only.get()},
                                value: {move || get(|v| v.ty.label().to_owned())},
                                oninput: set_kind.clone(),
                                for t in FieldType::ALL {
                                    option { key: t.label(), value: t.label(), {t.label()} }
                                }
                            }
                        }
                        label { class: "lyfield", "Help text"
                            input { r#type: "text", disabled: {move || read_only.get()},
                                value: {move || get(|v| v.help.clone())},
                                onchange: e_help.clone() }
                        }
                        if !is(FieldType::Hidden) {
                            label { class: "lyfield lyfield--check",
                                input { r#type: "checkbox", disabled: {move || read_only.get()},
                                    checked: {move || has(|v| v.required)},
                                    oninput: e_req.clone() }
                                {move || if is(FieldType::Checkbox) { "Must be ticked" } else { "Required" }}
                            }
                        }
                        label { class: "lyfield lyfield--check",
                            input { r#type: "checkbox", disabled: {move || read_only.get()},
                                checked: {move || has(|v| v.label_hidden)},
                                oninput: e_hide.clone() }
                            "Hide the label (screen readers still read it)"
                        }
                        if has(|v| v.has_placeholder) {
                            label { class: "lyfield", "Placeholder"
                                input { r#type: "text", disabled: {move || read_only.get()},
                                    value: {move || get(|v| v.placeholder.clone())},
                                    onchange: e_ph.clone() }
                            }
                        }
                        if has(|v| v.has_max_len) {
                            label { class: "lyfield", "Longest answer (characters)"
                                input { r#type: "text", class: "is-size", inputmode: "numeric",
                                    placeholder: "Default", disabled: {move || read_only.get()},
                                    value: {move || get(|v| v.max_len.clone())},
                                    onchange: e_max.clone() }
                            }
                        }
                        if is(FieldType::Textarea) {
                            label { class: "lyfield", "Rows"
                                input { r#type: "text", class: "is-size", inputmode: "numeric",
                                    placeholder: "Theme\u{2019}s", disabled: {move || read_only.get()},
                                    value: {move || get(|v| v.rows.clone())},
                                    onchange: e_rows.clone() }
                            }
                        }
                        if is(FieldType::Number) || is(FieldType::Date) {
                            label { class: "lyfield", {move || if is(FieldType::Date) { "Earliest" } else { "Lowest" }}
                                input { r#type: "text", class: "is-size",
                                    placeholder: {move || if is(FieldType::Date) { "2026-01-01" } else { "None" }},
                                    disabled: {move || read_only.get()},
                                    value: {move || get(|v| v.min.clone())},
                                    onchange: e_min.clone() }
                            }
                            label { class: "lyfield", {move || if is(FieldType::Date) { "Latest" } else { "Highest" }}
                                input { r#type: "text", class: "is-size",
                                    placeholder: {move || if is(FieldType::Date) { "2026-12-31" } else { "None" }},
                                    disabled: {move || read_only.get()},
                                    value: {move || get(|v| v.max.clone())},
                                    onchange: e_hi.clone() }
                            }
                        }
                        if is(FieldType::Number) {
                            label { class: "lyfield", "Step"
                                input { r#type: "text", class: "is-size", placeholder: "Any",
                                    disabled: {move || read_only.get()},
                                    value: {move || get(|v| v.step.clone())},
                                    onchange: e_step.clone() }
                                span { class: "lyfield__hint", "1 for whole numbers, 0.01 for cents." }
                            }
                        }
                        if is(FieldType::Hidden) {
                            label { class: "lyfield", "Stored value"
                                input { r#type: "text", disabled: {move || read_only.get()},
                                    value: {move || get(|v| v.hidden_value.clone())},
                                    onchange: e_hidden.clone() }
                                span { class: "lyfield__hint", "Saved with every submission; visitors don\u{2019}t see it." }
                            }
                        }
                    }
                    if is(FieldType::Choice) {
                        {choice_options(__scope, read_only, fv, e_opts.clone())}
                    }
                }
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}

/// A choice's shape and its options: each one's label and stored value, Remove, and
/// Add an option.
fn choice_options(
    scope: &mut RenderScope,
    read_only: Memo<bool>,
    fv: Memo<Option<FieldView>>,
    edit: Edit,
) -> NodeHandle {
    let __scope = scope;
    let set_shape = {
        let edit = edit.clone();
        move |v: String| {
            if let Some(s) = ChoiceShape::ALL.into_iter().find(|s| s.label() == v) {
                edit(FieldEdit::Shape(s));
            }
        }
    };
    let add = edit.clone();
    // Keyed by position and what it holds, so a row redraws when it changes.
    let rows = move || {
        fv.get()
            .map(|v| v.options.into_iter().enumerate().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    rsx! {
        div { class: "fmcard__options", style: "margin-top:.7rem",
            label { class: "lyfield", "Show as"
                select { disabled: {move || read_only.get()},
                    value: {move || fv.get().map(|v| v.shape.label()).unwrap_or_default()},
                    oninput: set_shape,
                    for s in ChoiceShape::ALL {
                        option { key: s.label(), value: s.label(), {s.label()} }
                    }
                }
            }
            for (i, o) in rows() {
                div { key: format!("{i}:{}:{}", o.value, o.label), class: "fmcard__option lyfield",
                    input { r#type: "text", aria-label: {format!("Option {} label", i + 1)},
                        disabled: {move || read_only.get()},
                        value: o.label.clone(),
                        onchange: {
                            let edit = edit.clone();
                            move |v: String| edit(FieldEdit::OptionLabel(i, v))
                        } }
                    input { r#type: "text", class: "is-size", spellcheck: "false",
                        aria-label: {format!("Option {} stored value", i + 1)},
                        disabled: {move || read_only.get()},
                        value: o.value.clone(),
                        onchange: {
                            let edit = edit.clone();
                            move |v: String| edit(FieldEdit::OptionValue(i, v))
                        } }
                    button { class: "figcard__link figcard__link--danger", r#type: "button",
                        disabled: {move || read_only.get()},
                        onclick: {
                            let edit = edit.clone();
                            move || edit(FieldEdit::RemoveOption(i))
                        },
                        "Remove" }
                }
            }
            button { class: "figcard__link", r#type: "button", style: "justify-self:start",
                disabled: {move || read_only.get()},
                onclick: move || add(FieldEdit::AddOption), "Add an option" }
        }
    }
}
