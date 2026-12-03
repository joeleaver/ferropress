//! A hierarchical taxonomy's panel (Categories): the assigned chips, a filter box,
//! the checklist of every term, and — for roles that manage terms — an inline form
//! to add a new one.
//!
//! Each checklist row is a native checkbox inside its own `<label>`. Its `oninput`
//! reports the state the control now shows (`"true"`/`"false"`), and the row SETS
//! that state ([`set_term_assigned`]) while a `checked:` binding mirrors the
//! assignment back onto the control. Control and state therefore can't disagree.
//! (rinch's `Checkbox` component runs its handler on the press and then lets the
//! click's own activation toggle the native input after the handler already set
//! it, so the box always showed the opposite of the assignment: rinch#3169.)

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::assign::set_term_assigned;
use super::new_term::{NewTermForm, can_add_terms};
use super::view_model::*;
use super::{TermsCtx, VocabLoad};
use crate::api;

/// A hierarchical taxonomy's checklist panel.
#[component]
pub(in crate::app) fn CategoryChecklist(tax: api::TaxonomyDto, terms: TermsCtx) -> NodeHandle {
    // Every `move` closure below takes its own copy of what it reads: at a
    // component's top level `rsx!` clones nothing for you (it only shadows
    // captures inside repeatable `if`/`for` bodies).
    let legend = tax.label.clone();
    let chipline_label = panel_chipline_label(&tax);
    let filter_note = panel_filter_note(&tax);
    let key = tax.key.clone();
    let (key_chips, key_search, key_list, key_note) =
        (key.clone(), key.clone(), key.clone(), key.clone());
    let filter_label = panel_filter_label(&tax);
    let filter_placeholder = panel_filter_placeholder(&tax);
    let (key_value, key_input) = (key.clone(), key.clone());
    let loading_text = panel_loading_text(&tax);
    let error_text = panel_error_text(&tax);
    let no_match_text = panel_no_match_text(&tax);
    let tax_empty = tax.clone();
    let tax_form = tax;
    rsx! {
        fieldset { class: "termcheck",
            legend { class: "termcheck__legend", {legend} }
            div { class: "chipline", aria-label: chipline_label,
                for chip in chip_vms(&terms.selected_ids.get(), &terms.hierarchical_terms.get(), &terms.sidecar.get(), &key_chips, true, &terms.backspace_selected.get()) {
                    // The handler's own copy: `aria-label` also moves `chip.name`
                    // into its effect (rinch#3127).
                    let name = chip.name.clone();
                    span { key: chip.id, class: {if chip.oov { "chip chip--oov" } else { "chip" }},
                        {chip.name.clone()}
                        if chip.oov {
                            small { "(unavailable)" }
                        }
                        button {
                            class: "chip__x",
                            aria-label: format!("Remove {}", chip.name),
                            onclick: move || {
                                terms.selected_ids.update(|s| { s.remove(&chip.id); });
                                terms.terms_gen.update(|g| *g += 1);
                                // C15/B7/Q5: announce the outcome.
                                terms.live_announce.set(format!("Removed {name}"));
                            },
                            "\u{2715}"
                        }
                    }
                }
            }
            // The filter only earns its place once there is something to filter.
            if !taxonomy_vocab_is_empty(terms, &key_search) {
                div { class: "termcheck__search",
                    // A plain input: named by `aria-label` with no visible label,
                    // which `TextInput` can't express.
                    input {
                        class: "input", r#type: "search",
                        aria-label: filter_label.clone(),
                        placeholder: filter_placeholder.clone(),
                        value: {|| filter_raw_text(terms, &key_value)},
                        // C17 (owner's explicit debounce requirement, Q8): the box's
                        // OWN text updates immediately (`checklist_filter_raw`); only
                        // the propagation into `checklist_filter` (what the keyed row
                        // filtering reads) is debounced. A rapid second keystroke
                        // bumps the per-taxonomy generation, so the first one's
                        // pending timer drops its write instead of clobbering the
                        // newer one out of order.
                        oninput: move |v: String| {
                            let tax_key = key_input.clone();
                            terms.checklist_filter_raw.update(|m| { m.insert(tax_key.clone(), v.clone()); });
                            let filter_gen = terms.checklist_filter_gen.get().get(&tax_key).copied().unwrap_or(0) + 1;
                            terms.checklist_filter_gen.update(|m| { m.insert(tax_key.clone(), filter_gen); });
                            spawn_local(async move {
                                TimeoutFuture::new(250).await;
                                if terms.checklist_filter_gen.get().get(&tax_key).copied() != Some(filter_gen) {
                                    return;
                                }
                                terms.checklist_filter.update(|m| { m.insert(tax_key, v); });
                            });
                        },
                    }
                }
            }
            // Four mutually-exclusive states (C14: an empty vocabulary is a
            // different fact from a non-empty one whose filter matches nothing).
            if matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                p { class: "panelstate", {loading_text.clone()} }
            } else if matches!(terms.vocab_load.get(), VocabLoad::Error) {
                p { class: "panelerror", role: "alert", {error_text.clone()} }
            } else if taxonomy_vocab_is_empty(terms, &key_list) {
                p { class: "panelstate", {panel_empty_text(&tax_empty, can_add_terms(terms))} }
            } else if checklist_is_empty(terms, &key_list) {
                p { class: "panelstate", {no_match_text.clone()} }
            } else {
                div { class: "termcheck__scroll",
                    for row in checklist_row_vms(&hier_vocab(terms, &key_list), &filter_text(terms, &key_list)) {
                        // The handler's own copy (rinch#3127): the row text also
                        // reads `row.name`, and the handler outlives this
                        // iteration's borrow of `tax`.
                        let term = api::TermRefDto {
                            id: row.id, name: row.name.clone(), slug: row.slug.clone(), taxonomy: key_list.clone(),
                        };
                        label {
                            key: row.id,
                            class: {if row.is_match { "termcheck__row termcheck__row--match" } else { "termcheck__row termcheck__row--ctx" }},
                            style: format!("padding-left:{}rem", 0.5 + row.depth as f32 * 1.15),
                            input {
                                r#type: "checkbox",
                                class: "termcheck__box",
                                checked: {|| terms.selected_ids.get().contains(&row.id)},
                                oninput: move |v: String| set_term_assigned(terms, term.clone(), v == "true"),
                            }
                            span { class: "termcheck__name", {row.name.clone()} }
                        }
                    }
                }
            }
            if !filter_text(terms, &key_note).is_empty() && !checklist_is_empty(terms, &key_note) {
                p { class: "panel__note", {filter_note.clone()} }
            }
            if can_add_terms(terms) {
                NewTermForm { tax: tax_form.clone(), terms: terms }
            }
        }
    }
}
