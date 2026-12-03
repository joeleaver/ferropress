//! A flat taxonomy's panel (Tags): the assigned and staged chips, and the token
//! field — an ARIA combobox that suggests existing tags and stages new ones, which
//! the save creates.

use rinch::prelude::*;

use super::tag_keys::{tag_buffer_blur, tag_buffer_key};
use super::view_model::*;
use super::vocab::load_suggestions;
use super::{TermsCtx, commit_tag_text};
use crate::api;

/// A flat taxonomy's token-field panel.
#[component]
pub(in crate::app) fn TagField(tax: api::TaxonomyDto, terms: TermsCtx) -> NodeHandle {
    // Every `move` closure below takes its own copy of what it reads: at a
    // component's top level `rsx!` clones nothing for you (it only shadows
    // captures inside repeatable `if`/`for` bodies).
    let legend = tax.label.clone();
    let chipline_label = panel_chipline_label(&tax);
    let tag_label = panel_tag_label(&tax);
    let tag_placeholder = panel_tag_placeholder(&tax);
    let tag_note = panel_tag_note(&tax);
    let listbox_id = suggest_listbox_id(&tax.key);
    let controls_id = listbox_id.clone();
    let key = tax.key;
    let (key_chips, key_staged, key_keys, key_blur) =
        (key.clone(), key.clone(), key.clone(), key.clone());
    let (key_expanded, key_active, key_value, key_input) =
        (key.clone(), key.clone(), key.clone(), key.clone());
    rsx! {
        fieldset { class: "termcheck",
            legend { class: "termcheck__legend", {legend} }
            div { class: "tokenfield",
                div { class: "chipline", aria-label: chipline_label,
                    // C12: `pending_remove` is baked into the VM by the
                    // iter_expr (which reads `terms.backspace_selected`, so
                    // the keyed `for` rebuilds a row whose flag flips).
                    for chip in chip_vms(&terms.selected_ids.get(), &terms.hierarchical_terms.get(), &terms.sidecar.get(), &key_chips, false, &terms.backspace_selected.get()) {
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
                    for staged in staged_chip_vms(&terms.staged.get(), &key_staged, &terms.backspace_selected.get()) {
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
                            small { {if staged.rejected { "name already in use" } else { "new" }} }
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
                    onkeydown: move |k: &KeyEventData| tag_buffer_key(terms, &key_keys, &k.key),
                    onblur: move || tag_buffer_blur(terms, &key_blur),
                    aria-label: tag_label,
                    placeholder: tag_placeholder,
                    // SF16/#11 a11y: the combobox pattern's own ARIA attributes.
                    aria-expanded: {|| {
                        let open = terms.suggestions.get().get(&key_expanded).is_some_and(|v| !v.is_empty());
                        if open { "true" } else { "false" }
                    }},
                    aria-controls: controls_id,
                    aria-activedescendant: {|| {
                        let active = terms.suggest_active.get().get(&key_active).copied();
                        active
                            .and_then(|i| terms.suggestions.get().get(&key_active).and_then(|list| list.get(i).map(|t| t.id)))
                            .map(suggest_option_id)
                            .unwrap_or_default()
                    }},
                    value: {|| buffer_text(terms, &key_value)},
                    oninput: move |v: String| {
                        let tax_key = key_input.clone();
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
                if terms.suggestions.get().get(&key).is_some_and(|v| !v.is_empty()) {
                    ul { class: "combobox__list", role: "listbox", id: listbox_id,
                        for s in suggest_vms(&terms.suggestions.get().get(&key).cloned().unwrap_or_default()) {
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
                                class: {|| if terms.suggest_active.get().get(&key) == Some(&s.index) { "combobox__opt is-active" } else { "combobox__opt" }},
                                role: "option",
                                aria-selected: {|| if terms.suggest_active.get().get(&key) == Some(&s.index) { "true" } else { "false" }},
                                onclick: move || {
                                    let tax_key = key.clone();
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
                {tag_note}
            }
        }
    }
}
