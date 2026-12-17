//! The layout's own settings, under its card when opened: the gap and row gap,
//! how the cells spread and align along the row, whether they wrap, where they
//! stack, and how wide the layout is. And the size field the cell panel shares: a
//! text field in the size grammar that says what is wrong while the author types and
//! keeps the size when it loses focus (or on Enter), with quick picks beside it.

use std::rc::Rc;

use ferropress_core::SizeUse;
use ferropress_editor_bridge::layout_edit::LayoutEdit;
use rinch::prelude::*;

use super::layout::Edit;
use super::layout_model::{
    ALIGN_CHOICES, JUSTIFY_CHOICES, LayoutView, STACK_CHOICES, WIDTH_CHOICES, size_problem,
};
use super::style_menu::{BlockStyles, Placing, SetStyle, style_menu};

/// What a size field shows and does.
#[derive(Clone)]
pub(super) struct SizeField {
    pub label: &'static str,
    /// The line under it while nothing is wrong.
    pub hint: &'static str,
    pub placeholder: &'static str,
    pub use_: SizeUse,
    /// The size now (`""`: unset).
    pub value: Rc<dyn Fn() -> String>,
    /// Keep a size; `Err` says why it can't be.
    pub set: Rc<dyn Fn(String) -> Result<(), String>>,
    /// Quick picks: the value each sets and its label.
    pub picks: &'static [(&'static str, &'static str)],
    pub read_only: Memo<bool>,
}

/// A size field (see the module docs).
#[component]
pub(super) fn size_field(field: SizeField) -> NodeHandle {
    // The text being typed, and the reason the last one was refused.
    let typed = Signal::new(Option::<String>::None);
    let refused = Signal::new(String::new());
    let SizeField {
        label,
        hint,
        placeholder,
        use_,
        value,
        set,
        picks,
        read_only,
    } = field;
    let keep = Rc::new(move |text: String| match set(text) {
        Ok(()) => {
            typed.set(None);
            refused.set(String::new());
        }
        Err(why) => refused.set(why),
    });
    let message = Memo::new(move || {
        let why = refused.get();
        if why.is_empty() {
            typed
                .get()
                .map(|t| size_problem(use_, &t))
                .unwrap_or_default()
        } else {
            why
        }
    });
    // The size now, as a memo so each part of the field can read it.
    let current = Memo::new(move || value());
    let on_change = keep.clone();
    let pick_buttons: Vec<NodeHandle> = picks
        .iter()
        .map(|&(pick, text)| {
            let keep = keep.clone();
            rsx! {
                button { r#type: "button",
                    aria-pressed: {move || if current.get() == pick { "true" } else { "false" }},
                    disabled: {move || read_only.get()},
                    onclick: move || keep(pick.to_owned()),
                    {text}
                }
            }
        })
        .collect();
    let pick_row = (!picks.is_empty()).then(|| rsx! { span { class: "lypicks", {pick_buttons} } });
    rsx! {
        label { class: "lyfield", {label}
            input { r#type: "text", class: "is-size",
                placeholder: placeholder,
                spellcheck: "false",
                aria-invalid: {move || if message.get().is_empty() { "false" } else { "true" }},
                disabled: {move || read_only.get()},
                value: {move || current.get()},
                oninput: move |v: String| {
                    refused.set(String::new());
                    typed.set(Some(v));
                },
                onchange: move |v: String| on_change(v),
            }
            {pick_row}
            if !message.get().is_empty() {
                span { class: "lyfield__err", role: "alert", {move || message.get()} }
            } else if !hint.is_empty() {
                span { class: "lyfield__hint", {hint} }
            }
        }
    }
}

/// A select over `choices` showing `value()` and making `edit` from the choice.
fn choice_select(
    scope: &mut RenderScope,
    label: &'static str,
    choices: &'static [(&'static str, &'static str)],
    value: impl Fn() -> String + 'static,
    edit: impl Fn(String) + 'static,
    read_only: Memo<bool>,
) -> NodeHandle {
    let __scope = scope;
    let value = Memo::new(value);
    let options: Vec<NodeHandle> = choices
        .iter()
        .map(|&(v, text)| rsx! { option { value: v, {text} } })
        .collect();
    rsx! {
        label { class: "lyfield", {label}
            select {
                disabled: {move || read_only.get()},
                value: {move || value.get()},
                oninput: move |v: String| edit(v),
                {options}
            }
        }
    }
}

/// The layout's settings panel.
#[component]
pub(super) fn options_panel(
    read_only: Memo<bool>,
    lv: Memo<LayoutView>,
    edit: Edit,
    styles: BlockStyles,
) -> NodeHandle {
    let error = Signal::new(String::new());
    let send = {
        let edit = edit.clone();
        move |e: LayoutEdit| match edit(e) {
            Ok(()) => error.set(String::new()),
            Err(why) => error.set(why),
        }
    };
    let gap_field = |label, hint, placeholder, row: bool| {
        let e = edit.clone();
        SizeField {
            label,
            hint,
            placeholder,
            use_: SizeUse::Gap,
            value: Rc::new(move || {
                let v = lv.get();
                if row { v.row_gap } else { v.gap }
            }),
            set: Rc::new(move |text| {
                e(if row {
                    LayoutEdit::RowGap(text)
                } else {
                    LayoutEdit::Gap(text)
                })
            }),
            picks: &[],
            read_only,
        }
    };
    let gap = gap_field(
        "Gap",
        "Between cells; empty: the theme\u{2019}s",
        "Theme\u{2019}s",
        false,
    );
    let row_gap = gap_field(
        "Row gap",
        "Between rows; empty: the gap",
        "Same as gap",
        true,
    );
    let (s1, s2, s3, s4, s5) = (
        send.clone(),
        send.clone(),
        send.clone(),
        send.clone(),
        send.clone(),
    );
    let justify = choice_select(
        __scope,
        "Spread cells",
        &JUSTIFY_CHOICES,
        move || lv.get().justify,
        move |v| s1(LayoutEdit::Justify(Some(v))),
        read_only,
    );
    let align = choice_select(
        __scope,
        "Align cells",
        &ALIGN_CHOICES,
        move || lv.get().align,
        move |v| s2(LayoutEdit::Align(Some(v))),
        read_only,
    );
    let stack = choice_select(
        __scope,
        "Stack cells",
        &STACK_CHOICES,
        move || lv.get().stack,
        move |v| s3(LayoutEdit::Stack(v)),
        read_only,
    );
    let width = choice_select(
        __scope,
        "Layout width",
        &WIDTH_CHOICES,
        move || lv.get().width,
        move |v| s5(LayoutEdit::Width(Some(v))),
        read_only,
    );
    let theme_style = Memo::new(move || lv.get().theme_style);
    let set_style: SetStyle = {
        let s = send.clone();
        Rc::new(move |style| s(LayoutEdit::Style(style)))
    };
    rsx! {
        div { class: "lycard__panel", role: "group", aria-label: "Layout settings",
            div { class: "lycard__grid",
                {size_field(__scope, gap)}
                {size_field(__scope, row_gap)}
                {justify}
                {align}
                {stack}
                {width}
                {style_menu(__scope, Placing::Field, "layout", styles, read_only, theme_style, set_style)}
                label { class: "lyfield lyfield--check",
                    input { r#type: "checkbox",
                        disabled: {move || read_only.get()},
                        checked: {move || lv.get().wrap},
                        oninput: move |v: String| s4(LayoutEdit::Wrap(v == "true")),
                    }
                    "Wrap cells that don\u{2019}t fit"
                }
            }
            if !error.get().is_empty() {
                p { class: "figcard__error", role: "alert", {move || error.get()} }
            }
        }
    }
}
