//! The per-taxonomy panel in the post editor: a category checklist (hierarchical
//! taxonomies) or a tag token field (flat ones).

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::tag_keys::{tag_buffer_blur, tag_buffer_key};
use super::view_model::*;
use super::vocab::load_suggestions;
use super::{TermsCtx, VocabLoad, commit_tag_text};
use crate::api;

/// One taxonomy's assignment panel — a Categories checklist when `tax.hierarchical`,
/// else a Tags token-input. Called once per TAXONOMY (1-2 times) with the whole
/// `TermsCtx` bundle as a prop; a checklist row, rendered tens of times in the `for`
/// below, stays inline (SF15a: no per-ROW component).
#[component]
pub(in crate::app) fn TaxonomyPanel(tax: api::TaxonomyDto, terms: TermsCtx) -> NodeHandle {
    rsx! {
        div { class: "panel",
            if tax.hierarchical {
                fieldset { class: "termcheck",
                    legend { class: "termcheck__legend", {tax.label.clone()} }
                    div { class: "chipline", aria-label: panel_chipline_label(&tax),
                        for chip in chip_vms(&terms.selected_ids.get(), &terms.hierarchical_terms.get(), &terms.sidecar.get(), &tax.key, true, &terms.backspace_selected.get()) {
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
                    div { class: "termcheck__search",
                        // A plain input: named by `aria-label` with no visible label,
                        // which `TextInput` can't express.
                        input {
                            class: "input", r#type: "search",
                            aria-label: panel_filter_label(&tax),
                            placeholder: panel_filter_placeholder(&tax),
                            value: {|| filter_raw_text(terms, &tax.key)},
                            // C17 (owner's explicit debounce requirement, Q8):
                            // the box's OWN displayed text updates
                            // immediately (`checklist_filter_raw`, read by
                            // `value:` above) — only the propagation into
                            // `checklist_filter` (what the actual keyed
                            // row-filtering reads) is debounced. A rapid
                            // second keystroke bumps the per-taxonomy
                            // generation, so the FIRST keystroke's still-
                            // pending timer sees it's been superseded and
                            // drops its own write instead of clobbering the
                            // newer one out of order.
                            oninput: move |v: String| {
                                let tax_key = tax.key.clone();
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
                    // Four mutually-exclusive states (C14: an empty vocabulary is a
                    // different fact from a non-empty one whose filter matches nothing).
                    if matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                        p { class: "panelstate", {panel_loading_text(&tax)} }
                    } else if matches!(terms.vocab_load.get(), VocabLoad::Error) {
                        p { class: "panelerror", role: "alert", {panel_error_text(&tax)} }
                    } else if taxonomy_vocab_is_empty(terms, &tax.key) {
                        p { class: "panelstate", {panel_empty_text(&tax)} }
                    } else if checklist_is_empty(terms, &tax.key) {
                        p { class: "panelstate", {panel_no_match_text(&tax)} }
                    } else {
                        div { class: "termcheck__scroll",
                            for row in checklist_row_vms(&hier_vocab(terms, &tax.key), &filter_text(terms, &tax.key)) {
                                // The handler's own copies (rinch#3127): the checkbox's
                                // label also reads `row.name`, and the handler outlives
                                // this iteration's borrow of `tax`.
                                let name = row.name.clone();
                                let taxonomy = tax.key.clone();
                                Checkbox {
                                    key: row.id,
                                    class: {if row.is_match { "termcheck__row termcheck__row--match" } else { "termcheck__row termcheck__row--ctx" }},
                                    style: format!("padding-left:{}rem", 0.5 + row.depth as f32 * 1.15),
                                    label: row.name.clone(),
                                    checked_fn: move || terms.selected_ids.get().contains(&row.id),
                                    onchange: move || {
                                        let id = row.id;
                                        let mut removed = false;
                                        terms.selected_ids.update(|s| {
                                            removed = s.remove(&id);
                                            if !removed { s.insert(id); }
                                        });
                                        terms.sidecar.update(|m| {
                                            m.insert(id, api::TermRefDto {
                                                id, name: name.clone(), slug: String::new(), taxonomy: taxonomy.clone(),
                                            });
                                        });
                                        terms.terms_gen.update(|g| *g += 1);
                                        // C15/Q5: announce the outcome.
                                        terms.live_announce.set(if removed {
                                            format!("Removed {name}")
                                        } else {
                                            format!("Added {name}")
                                        });
                                    },
                                }
                            }
                        }
                    }
                    p { class: "panel__note",
                        "Ancestors of a match stay visible so the hierarchy still reads."
                    }
                }
            } else {
                fieldset { class: "termcheck",
                    legend { class: "termcheck__legend", {tax.label.clone()} }
                    div { class: "tokenfield",
                        div { class: "chipline", aria-label: panel_chipline_label(&tax),
                            // C12: `pending_remove` is baked into the VM by the
                            // iter_expr (which reads `terms.backspace_selected`, so
                            // the keyed `for` rebuilds a row whose flag flips).
                            for chip in chip_vms(&terms.selected_ids.get(), &terms.hierarchical_terms.get(), &terms.sidecar.get(), &tax.key, false, &terms.backspace_selected.get()) {
                                // The handler's own copy: `aria-label` also moves `chip.name`
                                // into its effect (rinch#3127).
                                let name = chip.name.clone();
                                span { key: chip.id, class: {if chip.pending_remove { "chip chip--pending-remove" } else { "chip" }},
                                    {chip.name.clone()}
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
                            for staged in staged_chip_vms(&terms.staged.get(), &tax.key, &terms.backspace_selected.get()) {
                                // The handler's own copy (rinch#3127).
                                let name = staged.name.clone();
                                span {
                                    key: format!("s{}", staged.cid),
                                    class: {
                                        if staged.rejected {
                                            "chip chip--rejected"
                                        } else if staged.pending_remove {
                                            "chip chip--pending-remove"
                                        } else {
                                            "chip chip--new"
                                        }
                                    },
                                    {staged.name.clone()}
                                    small { {if staged.rejected { "couldn't add \u{2014} try again" } else { "will be created" }} }
                                    button {
                                        class: "chip__x",
                                        aria-label: format!("Remove {}", staged.name),
                                        onclick: move || {
                                            terms.staged.update(|v| v.retain(|s| s.cid != staged.cid));
                                            terms.terms_gen.update(|g| *g += 1);
                                            // C15/B7/Q5: announce the outcome.
                                            terms.live_announce.set(format!("Removed {name}"));
                                        },
                                        "\u{2715}"
                                    }
                                }
                            }
                        }
                        // A plain input: it is the token field's ARIA combobox (role,
                        // aria-expanded/-activedescendant) with its own key handling,
                        // none of which `TextInput` passes through to its input.
                        input {
                            class: "input input--mono tokenfield__input",
                            role: "combobox",
                            // B7/B8 (`tag_keys`): this field's own key and blur events.
                            onkeydown: move |k: &KeyEventData| tag_buffer_key(terms, &tax.key, &k.key),
                            onblur: move || tag_buffer_blur(terms, &tax.key),
                            aria-label: panel_tag_label(&tax),
                            placeholder: panel_tag_placeholder(&tax),
                            // SF16/#11 a11y: the combobox pattern's own ARIA attributes.
                            aria-expanded: {|| {
                                let open = terms.suggestions.get().get(&tax.key).is_some_and(|v| !v.is_empty());
                                if open { "true" } else { "false" }
                            }},
                            aria-controls: suggest_listbox_id(&tax.key),
                            aria-activedescendant: {|| {
                                let active = terms.suggest_active.get().get(&tax.key).copied();
                                active
                                    .and_then(|i| terms.suggestions.get().get(&tax.key).and_then(|list| list.get(i).map(|t| t.id)))
                                    .map(suggest_option_id)
                                    .unwrap_or_default()
                            }},
                            value: {|| buffer_text(terms, &tax.key)},
                            oninput: move |v: String| {
                                let tax_key = tax.key.clone();
                                if let Some(comma_pos) = v.rfind(',') {
                                    let to_commit = v[..comma_pos].to_owned();
                                    let remainder = v[comma_pos + 1..].to_owned();
                                    commit_tag_text(terms, &tax_key, &to_commit);
                                    terms.tag_buffer.update(|m| { m.insert(tax_key.clone(), remainder.clone()); });
                                    load_suggestions(terms, tax_key, remainder, terms.auth);
                                } else {
                                    terms.tag_buffer.update(|m| { m.insert(tax_key.clone(), v.clone()); });
                                    load_suggestions(terms, tax_key, v, terms.auth);
                                }
                            },
                        }
                        if terms.suggestions.get().get(&tax.key).is_some_and(|v| !v.is_empty()) {
                            ul { class: "combobox__list", role: "listbox", id: suggest_listbox_id(&tax.key),
                                for s in suggest_vms(&terms.suggestions.get().get(&tax.key).cloned().unwrap_or_default()) {
                                    // The handler's own copy (rinch#3127): the row text also reads `s.name`.
                                    let name = s.name.clone();
                                    // C6: the active-row highlight reads
                                    // `terms.suggest_active` fresh against THIS row's
                                    // stable `s.index` — never a baked-in `is_active`
                                    // the keyed `for` would treat as the row's data
                                    // changing.
                                    li {
                                        key: s.id,
                                        id: suggest_option_id(s.id),
                                        class: {|| if terms.suggest_active.get().get(&tax.key) == Some(&s.index) { "combobox__opt is-active" } else { "combobox__opt" }},
                                        role: "option",
                                        aria-selected: {|| if terms.suggest_active.get().get(&tax.key) == Some(&s.index) { "true" } else { "false" }},
                                        onclick: move || {
                                            let tax_key = tax.key.clone();
                                            terms.selected_ids.update(|sel| { sel.insert(s.id); });
                                            terms.sidecar.update(|m| {
                                                m.insert(s.id, api::TermRefDto { id: s.id, name: name.clone(), slug: s.slug.clone(), taxonomy: tax_key.clone() });
                                            });
                                            terms.tag_buffer.update(|m| { m.remove(&tax_key); });
                                            terms.suggestions.update(|m| { m.remove(&tax_key); });
                                            terms.terms_gen.update(|g| *g += 1);
                                            // C15/Q5: announce the outcome.
                                            terms.live_announce.set(format!("Added {name}"));
                                        },
                                        {s.name.clone()}
                                        span { class: "combobox__hint", "Enter to add" }
                                    }
                                }
                            }
                        }
                    }
                    p { class: "panel__note",
                        "Comma or Enter commits the buffer; unmatched text stages a chip that's created when you save."
                    }
                }
            }
        }
    }
}
