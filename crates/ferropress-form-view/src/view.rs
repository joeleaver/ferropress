//! THE `FormSchema -> rinch edit-UI` renderer. The single widget dispatch in the
//! whole system is the plain-Rust `match` in [`FieldRow`] (marker
//! `FERROPRESS-FORM-DISPATCH`); it must not be duplicated at any call site. Mirrors
//! `ferropress-render`'s one block->HTML dispatch, on the editing side.
//!
//! Reactivity model (see the rinch skill): a rinch component runs ONCE and builds the
//! DOM; dynamic bits are `{|| ...}` closures that surgically update. The tree is
//! `SchemaForm` → `SectionPanel` → `FieldRow` (+ `RadioOption` per radio button); a
//! component body runs once, so it can freely destructure owned props and run a
//! plain-Rust `match` (each arm returns an `rsx!{…}` control node embedded as a
//! `NodeHandle` child). Static optionals (a section note, help text) are built as an
//! `Option<NodeHandle>` rather than a reactive `if let`, since they never change.
//!
//! The controls are rinch's form components (`TextInput`, `Textarea`, `NumberInput`,
//! `Switch`, `Select`, `RadioGroup` + `Radio`), skinned by the admin's stylesheet. Each
//! carries the field's label itself, so the control is named for assistive tech; the
//! row's visible label column shows it for sight, and the skin hides the component's
//! own copy visually. Text, textarea, select, toggle and radio controls are
//! CONTROLLED: their `value_fn`/`checked_fn` reads the field's `Signal<Value>`, which
//! every edit writes alongside the [`FormValues`] map. `Select`/`EntityRef` option
//! lists come from [`crate::options`], which keeps a stored value that is no longer
//! among the candidates representable. `Number` is the deliberate exception — it
//! stays UNCONTROLLED (seeded once via `value`): a controlled numeric field would
//! round-trip the in-progress text through a numeric `Value`, which can't preserve
//! what the user is typing (a half-typed "1." would snap to "1"), and this form never
//! re-seeds a field externally, so controlled buys it nothing.
//! The other reactive part, a `visible_when` row's hidden class, reads the
//! controlling field's signal the same way.

use std::collections::HashMap;
use std::rc::Rc;

use rinch::prelude::*;
use serde_json::Value;

use ferropress_render_form::{
    ControlKind, Field, FormSchema, FormSection, SettingRefs, TextFormat,
};

use crate::options::{choice_options, entity_none_label, entity_options, entity_value};
use crate::values::{FormValues, OnFormChange};

/// The sink the host invokes with a picked media's `(object id, /media/{uuid} URL)`.
pub type MediaChosen = Rc<dyn Fn(u64, String)>;

/// A host-provided media picker. The `MediaPicker` widget can't open a file dialog or
/// upload — this crate is deliberately free of `web-sys`/`gloo-net` (see the crate
/// doc) — so the admin supplies this: given a [`MediaChosen`] sink, it opens its
/// picker (library + upload) and calls the sink with the chosen media's id + URL.
/// Threading it as a prop is what keeps form-view a pure DOM projection.
///
/// It is a plain struct — not a bare `Rc<dyn Fn>` and never wrapped in `Option` as a
/// prop — because `rsx!` routes both callable and `Option<_>` prop values through an
/// event-handler coercion that recurses without terminating. A default (no-op) picker
/// stands in for "no host picker" so the prop can stay a non-`Option` struct.
#[derive(Clone)]
pub struct OnPickMedia(Rc<dyn Fn(MediaChosen)>);

impl OnPickMedia {
    /// Wrap a picker closure (called with the field's sink when the user clicks Choose).
    pub fn new(open_picker: impl Fn(MediaChosen) + 'static) -> Self {
        Self(Rc::new(open_picker))
    }

    /// Open the picker for `sink` (invoked by the `MediaPicker` widget on Choose).
    fn open(&self, sink: MediaChosen) {
        (self.0)(sink)
    }
}

impl Default for OnPickMedia {
    /// A no-op picker: the `MediaPicker` "Choose" button does nothing. Used when a form
    /// is mounted without a host picker (a test, or a schema that has no `MediaPicker`).
    fn default() -> Self {
        Self(Rc::new(|_sink| {}))
    }
}

/// The signature a [`FieldAside`] wraps: given the render scope, a field, and that
/// field's live value signal, build the extra line under the field's row, or nothing.
type AsideFn = dyn Fn(&mut RenderScope, &Field, Signal<Value>) -> Option<NodeHandle>;

/// A host-provided extra line under each field's row: what the host knows about a field
/// that the schema does not carry, with any actions on it. The admin's Appearance screen
/// uses it for a theme option's "saved or default" line and its "Reset to default"
/// button; the site and plugin forms pass the default, which adds nothing.
///
/// It is called once per field when the row is built, with the field's live value
/// signal, so the line it returns can track unsaved edits reactively. A plain struct,
/// never `Option<_>` or a bare `Rc<dyn Fn>` as a prop, and passed under a field name that
/// does not start with `on`, for the `rsx!` coercion reasons [`OnPickMedia`] gives.
#[derive(Clone)]
pub struct FieldAside(Rc<AsideFn>);

impl FieldAside {
    /// Wrap a builder for the extra line (`None` = nothing under this field).
    pub fn new(
        build: impl Fn(&mut RenderScope, &Field, Signal<Value>) -> Option<NodeHandle> + 'static,
    ) -> Self {
        Self(Rc::new(build))
    }

    fn build(
        &self,
        scope: &mut RenderScope,
        field: &Field,
        state: Signal<Value>,
    ) -> Option<NodeHandle> {
        (self.0)(scope, field, state)
    }
}

impl Default for FieldAside {
    /// Nothing under any field: the site settings and plugin forms.
    fn default() -> Self {
        Self(Rc::new(|_scope, _field, _state| None))
    }
}

/// Shared context handed to every field row.
#[derive(Clone, Default)]
struct FormContext {
    /// The authoritative value map the caller reads on submit (writes on input).
    values: FormValues,
    /// One reactive `Signal<Value>` per field key, mirroring the live value so the
    /// reactive controls can track it without re-rendering text inputs.
    states: Rc<HashMap<String, Signal<Value>>>,
    /// Resolved references for the id-valued widgets: `EntityRef` dropdown options
    /// and `MediaPicker` thumbnail URLs (see [`SettingRefs`]).
    refs: Rc<SettingRefs>,
    /// The host's media picker; drives the `MediaPicker` "Choose" button (a no-op
    /// default when the host provides none). NOT named `on_*` — `rsx!` treats any
    /// `on*` prop as an event handler and mis-coerces it.
    media_picker: OnPickMedia,
    /// The host's extra line under each row (nothing by default; see [`FieldAside`]).
    aside: FieldAside,
}

/// Render a whole declarative form. Mount this in the admin SPA with the schema,
/// current values, and resolved `refs` from `GET /admin/api/settings`; read
/// `values.snapshot()` on Save. `on_pick_media` wires the `MediaPicker` widget to the
/// host's file-dialog + upload + library modal (see [`OnPickMedia`]); pass `None`
/// when a schema uses no `MediaPicker` (the button then no-ops). `notify` (MF15) fires
/// on every field write — a host wires it into an unsaved-changes ("dirty") `Signal`;
/// pass [`OnFormChange::default`] when a form doesn't need one. `aside` adds a host line
/// under each field ([`FieldAside`]); omit it (the default) for none.
#[component]
pub fn SchemaForm(
    schema: FormSchema,
    values: FormValues,
    refs: SettingRefs,
    media_picker: OnPickMedia,
    notify: OnFormChange,
    aside: FieldAside,
) -> NodeHandle {
    // Install the change-notify listener on THIS mount's `FormValues` handle —
    // `set` (the single write choke point every field ends up calling) fires it on
    // every subsequent write. Plain setup code, not reactive: the component body
    // runs once, so this runs once, before any field ever writes.
    values.set_notify(notify);

    // One reactive state signal per field, seeded from the current value. Created at
    // build time (a component body is a reactive scope). Drives radio/toggle checked
    // and visible_when WITHOUT making text inputs reactive.
    let mut states = HashMap::new();
    for field in schema.fields() {
        states.insert(field.key.clone(), Signal::new(values.get(&field.key)));
    }
    let ctx = FormContext {
        values,
        states: Rc::new(states),
        refs: Rc::new(refs),
        media_picker,
        aside,
    };

    rsx! {
        div { class: "settings-form",
            for section in schema.sections.clone() {
                SectionPanel { key: section.id.clone(), section: section, ctx: ctx.clone() }
            }
        }
    }
}

/// One schema section = a titled panel of field rows.
#[component]
fn SectionPanel(section: FormSection, ctx: FormContext) -> NodeHandle {
    let title = section.title.clone();
    // A static optional child: an `Option<NodeHandle>` embeds directly.
    let note = section
        .help
        .clone()
        .map(|n| rsx! { p { class: "panel__note", {n} } });
    rsx! {
        section { class: "panel",
            h3 { class: "panel__title", {title} }
            {note}
            for field in section.fields.clone() {
                FieldRow { key: field.key.clone(), field: field, ctx: ctx.clone() }
            }
        }
    }
}

/// One field: a two-column set line (label/help + control), optionally hidden by a
/// `visible_when` condition. Holds the SINGLE widget dispatch.
#[component]
fn FieldRow(field: Field, ctx: FormContext) -> NodeHandle {
    // This field's own live-value signal (present for every field).
    let state = *ctx
        .states
        .get(&field.key)
        .expect("every field has a state signal");

    // The controlling signal + target value for a visible_when field (if any).
    let vis: Option<(Signal<Value>, Value)> = field
        .visible_when
        .as_ref()
        .and_then(|c| ctx.states.get(&c.key).map(|s| (*s, c.equals.clone())));

    let label = field.label.clone();
    let help = field
        .help
        .clone()
        .map(|h| rsx! { p { class: "setrow__help", {h} } });
    // The host's line under the row, built before the dispatch moves `field.widget`.
    let aside = ctx.aside.build(__scope, &field, state);

    // FERROPRESS-FORM-DISPATCH — the one and only ControlKind -> edit-control match.
    // A plain-Rust match (so each arm may use `let`) returning the control node. Moved
    // by value (a partial move of `field.widget`) — the arms only ever read `field.key`
    // afterward, so no clone of the widget's option vectors is needed.
    let control: NodeHandle = match field.widget {
        ControlKind::Text { format } => {
            let key = field.key.clone();
            let values = ctx.values.clone();
            // Email/URL read as code and hint their on-screen keyboard; every format
            // stores a plain string.
            let (class, input_type, inputmode) = match format {
                TextFormat::Email => ("field__mono", "email", "email"),
                TextFormat::Url => ("field__mono", "url", "url"),
                TextFormat::Plain | TextFormat::Slug => ("", "text", ""),
            };
            rsx! {
                TextInput {
                    label: field.label.clone(),
                    class: class,
                    input_type: input_type,
                    inputmode: inputmode,
                    spellcheck: false,
                    value_fn: move || state.get().as_str().unwrap_or_default().to_owned(),
                    oninput: move |v: String| {
                        let val = Value::String(v);
                        state.set(val.clone());
                        values.set(&key, val);
                    },
                }
            }
        }
        ControlKind::TextArea => {
            let key = field.key.clone();
            let values = ctx.values.clone();
            rsx! {
                Textarea {
                    label: field.label.clone(),
                    min_rows: 4,
                    value_fn: move || state.get().as_str().unwrap_or_default().to_owned(),
                    oninput: move |v: String| {
                        let val = Value::String(v);
                        state.set(val.clone());
                        values.set(&key, val);
                    },
                }
            }
        }
        ControlKind::Number {
            min,
            max,
            step,
            unit,
        } => {
            let key = field.key.clone();
            let values = ctx.values.clone();
            // Uncontrolled ON PURPOSE (see the module doc): seeded once with `value`,
            // then the field owns its text. A clear or a half-typed number keeps the
            // prior value; the server clamps + integralizes.
            let initial = state.get().as_f64();
            rsx! {
                NumberInput {
                    label: field.label.clone(),
                    value: initial,
                    min: min,
                    max: max,
                    step: step.unwrap_or(1.0),
                    suffix: unit.unwrap_or_default(),
                    hide_controls: true,
                    oninput: move |v: String| {
                        if let Ok(n) = v.trim().parse::<f64>()
                            && let Some(num) = serde_json::Number::from_f64(n)
                        {
                            let val = Value::Number(num);
                            state.set(val.clone());
                            values.set(&key, val);
                        }
                    },
                }
            }
        }
        ControlKind::Toggle { text } => {
            let key = field.key.clone();
            let values = ctx.values.clone();
            // The switch's own text names it; without one the field's label does,
            // visually hidden (the row shows it already).
            let class = if text.is_some() { "" } else { "switch--bare" };
            rsx! {
                Switch {
                    label: text.unwrap_or_else(|| field.label.clone()),
                    class: class,
                    checked_fn: move || state.get() == Value::Bool(true),
                    onchange: move || {
                        let val = Value::Bool(state.get() != Value::Bool(true));
                        state.set(val.clone());
                        values.set(&key, val);
                    },
                }
            }
        }
        ControlKind::Select { options } => {
            let key = field.key.clone();
            let values = ctx.values.clone();
            let current = state.get().as_str().unwrap_or_default().to_owned();
            rsx! {
                Select {
                    label: field.label.clone(),
                    data: choice_options(options, &current),
                    value_fn: move || state.get().as_str().unwrap_or_default().to_owned(),
                    onchange: move |v: String| {
                        let val = Value::String(v);
                        state.set(val.clone());
                        values.set(&key, val);
                    },
                }
            }
        }
        ControlKind::Radio { options } => {
            let key = field.key.clone();
            let values = ctx.values.clone();
            // `RadioGroup`'s own label isn't tied to its `role="radiogroup"`, so the
            // group is named with `aria-label` (the row shows the label already).
            rsx! {
                RadioGroup { aria-label: field.label.clone(),
                    for opt in options.clone() {
                        RadioOption {
                            key: opt.value.clone(),
                            field_key: key.clone(),
                            value: opt.value.clone(),
                            label: opt.label.clone(),
                            state: state,
                            values: values.clone(),
                        }
                    }
                }
            }
        }
        // Picks a Media object id: a thumbnail of the current selection (resolved via
        // `refs.media`) plus Choose/Replace/Remove. The dialog + upload + library live
        // in the host (via `on_pick_media`); this widget only shows + writes the id.
        ControlKind::MediaPicker => {
            // The current selection's thumbnail URL, empty when unset (an `Option` prop
            // trips the rsx event-handler coercion, so "" stands in for "no thumbnail").
            let initial_url = state
                .get()
                .as_u64()
                .and_then(|id| ctx.refs.media_url(id))
                .map(str::to_owned)
                .unwrap_or_default();
            rsx! {
                MediaField {
                    field_key: field.key.clone(),
                    state: state,
                    values: ctx.values.clone(),
                    initial_url: initial_url,
                    media_picker: ctx.media_picker.clone(),
                }
            }
        }
        // Picks an object id of a named entity (`page` or `menu` today) from the
        // candidates the server resolved into `refs.entity_options`. Stores a `u64` id
        // or null (the empty option) — the shape `ControlKind::coerce` validates. ONE
        // shared arm across every entity, so its copy is entity-AWARE (see
        // `options::entity_options`).
        ControlKind::EntityRef { entity } => {
            let key = field.key.clone();
            let values = ctx.values.clone();
            let data = entity_options(&entity, ctx.refs.options_for(&entity), state.get().as_u64());
            rsx! {
                Select {
                    label: field.label.clone(),
                    placeholder: entity_none_label(&entity),
                    data: data,
                    value_fn: move || state.get().as_u64().map(|id| id.to_string()).unwrap_or_default(),
                    onchange: move |v: String| {
                        let val = entity_value(&v);
                        state.set(val.clone());
                        values.set(&key, val);
                    },
                }
            }
        }
        // The rich block-tree body editor isn't mounted through this form (the post
        // editor mounts the rinch editor directly).
        ControlKind::BlockEditor => {
            rsx! { p { class: "setrow__help", "This field type isn\u{2019}t editable here yet." } }
        }
    };

    rsx! {
        div {
            class: {
                // Clone `vis` INTO the reactive closure — a component render is an
                // `FnMut`, so the closure must own a fresh copy, not move the outer one.
                let vis = vis.clone();
                move || match &vis {
                    Some((sig, equals)) if sig.get().ne(equals) => "setrow is-hidden".to_owned(),
                    _ => "setrow".to_owned(),
                }
            },
            div { class: "setrow__label", {label} }
            div { class: "setrow__control", {control} }
            {help}
            {aside}
        }
    }
}

/// One radio button in a group (a rinch `Radio`). Its own component so the
/// `checked_fn` and `onchange` closures each own a copy of the option value (a
/// reactive `for` body can't move the non-`Copy` value into two closures).
#[component]
fn RadioOption(
    field_key: String,
    value: String,
    label: String,
    state: Signal<Value>,
    values: FormValues,
) -> NodeHandle {
    let checked_value = Value::String(value.clone());
    let chosen = Value::String(value.clone());
    rsx! {
        Radio {
            name: field_key.clone(),
            value: value.clone(),
            label: label.clone(),
            checked_fn: move || state.get() == checked_value,
            onchange: {
                let key = field_key.clone();
                let chosen = chosen.clone();
                let values = values.clone();
                move || {
                    state.set(chosen.clone());
                    values.set(&key, chosen.clone());
                }
            },
        }
    }
}

/// The `MediaPicker` control: a thumbnail of the current selection (or a neutral
/// placeholder) plus Choose/Replace + Remove. Its own component so its click handlers
/// can OWN their non-`Copy` captures (`values`, the field key, the host callback) —
/// the component body runs once, so each is moved into exactly one handler, while the
/// reactive bits (thumbnail visibility + button labels) read only the `Copy` `thumb`
/// signal (mirroring how [`RadioOption`] isolates its captures).
///
/// The stored VALUE is the media object id; `thumb` is the local view of its URL,
/// seeded from the server-resolved `refs` and updated when the host reports a pick.
/// All browser work (file dialog, upload, library) is the host's, reached through
/// [`OnPickMedia`] — this widget only shows the selection and writes the id.
#[component]
fn MediaField(
    field_key: String,
    state: Signal<Value>,
    values: FormValues,
    initial_url: String,
    media_picker: OnPickMedia,
) -> NodeHandle {
    // Local reactive view of the selected media's URL (`None` = unset). A Copy signal,
    // so the reactive class/src/label closures below read it without moving anything.
    let thumb = Signal::new(if initial_url.is_empty() {
        None
    } else {
        Some(initial_url)
    });

    // The sink the host calls after a pick: write the id into both the live value map
    // and this field's state signal, and show the new thumbnail.
    let chosen: MediaChosen = {
        let values = values.clone();
        let key = field_key.clone();
        Rc::new(move |id: u64, url: String| {
            let val = Value::from(id);
            state.set(val.clone());
            values.set(&key, val);
            thumb.set(Some(url));
        })
    };

    // Choose/Replace: hand the host our sink; it opens its picker and calls back (the
    // default picker is a no-op, so this is safe even with no host picker).
    let choose = move || media_picker.open(chosen.clone());

    // Remove: clear the value + state + thumbnail (a null id = "no media").
    let remove = {
        let values = values.clone();
        let key = field_key.clone();
        move || {
            state.set(Value::Null);
            values.set(&key, Value::Null);
            thumb.set(None);
        }
    };

    rsx! {
        div { class: "mediapick",
            // Placeholder (shown when unset) and thumbnail (shown when set) are both
            // present; a reactive class toggles which is visible, so there is never a
            // broken <img> with an empty src.
            span {
                class: {
                    move || if thumb.get().is_some() {
                        "mediapick__thumb is-hidden"
                    } else {
                        "mediapick__thumb is-empty"
                    }
                },
                "\u{2295}"
            }
            img {
                class: {
                    move || if thumb.get().is_some() {
                        "mediapick__thumb"
                    } else {
                        "mediapick__thumb is-hidden"
                    }
                },
                src: { move || thumb.get().unwrap_or_default() },
                alt: "",
            }
            div { class: "mediapick__actions",
                button {
                    class: "btn btn--ghost", style: "width:auto",
                    onclick: choose,
                    { move || if thumb.get().is_some() { "Replace\u{2026}" } else { "Choose image\u{2026}" } }
                }
                button {
                    class: {
                        move || if thumb.get().is_some() {
                            "btn btn--quiet"
                        } else {
                            "btn btn--quiet is-hidden"
                        }
                    },
                    style: "width:auto",
                    onclick: remove,
                    "Remove"
                }
            }
        }
    }
}
