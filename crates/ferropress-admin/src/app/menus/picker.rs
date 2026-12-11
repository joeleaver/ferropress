use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::modal::{close_on_escape, keep_focus_inside};
use super::super::terms_list::taxonomy_label;
use super::super::{Load, TermsCtx, VocabLoad, api, focus_first_modal_input, load_vocab};

use super::{MenuCtx, MenuRow, PickerTab, RowEdit, RowKind};

/// The link-candidate picker (on the media-modal chrome). The editor mounts it only while
/// `menu.picker_open`, inside its own view, so leaving the editor (navigation, session expiry)
/// dismisses it.
#[component]
pub(super) fn picker_modal(menu: MenuCtx, terms: TermsCtx) -> NodeHandle {
    let root = rsx! {
        // The overlay covers the viewport and is focusable (`tabindex=-1`), so a
        // click anywhere in it keeps the focus inside. Escape and the focus are
        // armed below, on rinch's dismiss stack (`super::super::modal`).
        div { class: "media-modal", tabindex: "-1",
            div { class: "media-modal__plate", role: "dialog", aria-modal: "true", aria-label: "Add a menu item",
                div { class: "media-modal__head",
                    h3 { class: "media-modal__title", "Add a menu item" }
                    button { class: "btn btn--quiet", onclick: move || close_picker(menu), "\u{2715}" }
                }
                div { class: "media-modal__body",
                    div { class: "tabs",
                        button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Pages)}, onclick: move || switch_picker_tab(menu, PickerTab::Pages), "Pages" }
                        button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Posts)}, onclick: move || switch_picker_tab(menu, PickerTab::Posts), "Posts" }
                        button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Categories)}, onclick: move || switch_picker_tab(menu, PickerTab::Categories), "Categories" }
                        button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Tags)}, onclick: move || switch_picker_tab(menu, PickerTab::Tags), "Tags" }
                        button { class: {move || tab_class(menu.picker_tab.get(), PickerTab::Custom)}, onclick: move || switch_picker_tab(menu, PickerTab::Custom), "Custom link" }
                    }
                    // Search box (every tab but Custom) — the SAME `reload_candidates`
                    // every searchable tab shares; the server's own `q` does the
                    // filtering (never a client-side re-filter, B3/SF8).
                    if menu.picker_tab.get().is_searchable() {
                        div { class: "pickerfield",
                            // A plain input: it is named by `aria-label` with no
                            // visible label, which `TextInput` can't express.
                            input {
                                class: "input", r#type: "search", placeholder: "Search\u{2026}",
                                aria-label: "Search menu targets",
                                value: {move || menu.picker_query.get()},
                                oninput: move |v: String| { menu.picker_query.set(v); reload_candidates(menu); },
                            }
                        }
                    }
                    if matches!(menu.candidates_state.get(), Load::Loading) && menu.picker_tab.get().is_searchable() {
                        div { class: "media-modal__state", "Loading targets\u{2026}" }
                    }
                    // Every searchable tab: click a candidate to TOGGLE its checkbox (the
                    // picker stays open); "Add N selected" in the footer commits them all
                    // at once. An EXHAUSTIVE match — no wildcard arm, so a new PickerTab
                    // variant is a compile error here until it's given real handling.
                    match menu.picker_tab.get() {
                        PickerTab::Pages => div {
                            for c in menu.candidates.get().pages {
                                CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: String::new() }
                            }
                            if matches!(menu.candidates_state.get(), Load::Ready) && menu.candidates.get().pages.is_empty() {
                                div { class: "truncnote", "No matching pages." }
                            }
                        },
                        PickerTab::Posts => div {
                            for c in menu.candidates.get().posts {
                                CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: String::new() }
                            }
                            if menu.candidates.get().posts_truncated {
                                div { class: "truncnote", "More posts exist \u{2014} refine your search." }
                            }
                            if matches!(menu.candidates_state.get(), Load::Ready) && menu.candidates.get().posts.is_empty() {
                                div { class: "truncnote", "No matching posts." }
                            }
                        },
                        // B3/SF8: Categories/Tags both browse `LinkCandidates::terms`,
                        // split by whether the candidate's OWNING taxonomy is
                        // hierarchical — looked up against the shared vocabulary
                        // (`terms.taxonomies`), never a hardcoded "category"/"tag" key.
                        // C1's fix: these two arms are the ONLY ones that also depend
                        // on a SECOND, independently-fetched DTO (`terms.taxonomies`,
                        // via `load_vocab`) rather than just `menu.candidates`
                        // (`reload_candidates`) — the two fetches are never joined, and
                        // the vocab fetch is 2+ sequential round trips vs. the
                        // candidates fetch's 1, so it is the COMMON case, not a rare
                        // one, for `candidates_state` to reach `Ready` while
                        // `terms.taxonomies` is still unresolved. Classifying a term's
                        // taxonomy while the vocab is unresolved defaults every term to
                        // "flat" (`taxonomy_is_hierarchical`'s own documented fallback),
                        // so real categories would misfile under Tags and Categories
                        // would falsely claim "No matching categories." — a display gate
                        // on `terms.vocab_load` is the proportionate fix (the blast-radius
                        // lens found the underlying `LinkTarget::Term{id}` write is
                        // unaffected either way, so this is purely about not showing the
                        // user a wrong picture while it settles).
                        PickerTab::Categories => div {
                            if matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                div { class: "media-modal__state", "Loading categories\u{2026}" }
                            }
                            if !matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                for c in term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), true) {
                                    let ind = format!("padding-left: {:.2}rem", 0.25 + c.depth.unwrap_or(0) as f32 * 1.25);
                                    CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: ind }
                                }
                                if matches!(menu.candidates_state.get(), Load::Ready) && term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), true).is_empty() {
                                    div { class: "truncnote", "No matching categories." }
                                }
                            }
                        },
                        PickerTab::Tags => div {
                            if matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                div { class: "media-modal__state", "Loading tags\u{2026}" }
                            }
                            if !matches!(terms.vocab_load.get(), VocabLoad::Loading) {
                                for c in term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), false) {
                                    CandidateRow { key: c.id, cand: c, selected: menu.picker_selected, tree: menu.tree, indent: String::new() }
                                }
                                if matches!(menu.candidates_state.get(), Load::Ready) && term_candidates_for_tab(&menu.candidates.get().terms, &terms.taxonomies.get(), false).is_empty() {
                                    div { class: "truncnote", "No matching tags." }
                                }
                            }
                        },
                        PickerTab::Custom => div {
                            div { class: "pickerfield",
                                TextInput {
                                    label: "URL", class: "field__mono",
                                    placeholder: "/free-reads or https://\u{2026}",
                                    spellcheck: false, inputmode: "url",
                                    value_fn: move || menu.custom_url.get(),
                                    oninput: move |v: String| menu.custom_url.set(v),
                                    onsubmit: move || add_custom_item(menu),
                                }
                            }
                            div { class: "pickerfield",
                                TextInput {
                                    label: "Label", placeholder: "Free Reads",
                                    value_fn: move || menu.custom_label.get(),
                                    oninput: move |v: String| menu.custom_label.set(v),
                                    onsubmit: move || add_custom_item(menu),
                                }
                            }
                            if !menu.picker_err.get().is_empty() {
                                p { class: "note", {move || menu.picker_err.get()} }
                            }
                            button { class: "btn btn--primary", style: "width:auto", onclick: move || add_custom_item(menu), "Add custom link" }
                        },
                    }
                }
                div { class: "media-modal__foot",
                    // Bulk "Add to menu" for every searchable tab (the Custom tab has its
                    // own "Add custom link" button in its form).
                    if menu.picker_tab.get().is_searchable() {
                        button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || add_selected_items(menu, terms),
                            {move || { let n = menu.picker_selected.get().len(); if n == 0 { "Add to menu".to_owned() } else { format!("Add {n} selected") } }}
                        }
                    }
                    button { class: "btn btn--quiet", style: "width:auto", onclick: move || close_picker(menu), "Done" }
                }
            }
        }
    };
    // Mounted only while open, so the Escape entry has no closed state to decline in.
    close_on_escape(__scope, &root, || true, move || close_picker(menu));
    keep_focus_inside(__scope, &root);
    root
}

// ── the add-item picker ───────────────────────────────────────────────────────

/// Open the add-item picker and load the candidate targets. `terms` (S4) is the
/// SAME shared taxonomy vocabulary Inc-3's post editor/View::Terms already
/// read — needed here to tell a hierarchical taxonomy's candidates (the
/// Categories tab) from a flat one's (Tags) by the taxonomy's OWN
/// `hierarchical` flag, never by hardcoding "category"/"tag" as magic key
/// strings. `load_vocab` is idempotent (Q2's guard), so this is a no-op on
/// every open AFTER the first — but the picker is reachable straight from
/// View::MenuEditor, which never itself calls `load_vocab` (unlike
/// `open_post`/`open_posts_list`), so a menu-only session opening the picker
/// before ever visiting Posts still gets the vocabulary it needs.
pub(super) fn open_picker(menu: MenuCtx, terms: TermsCtx) {
    if menu.saving.get() {
        return;
    }
    menu.picker_err.set(String::new());
    menu.picker_query.set(String::new());
    menu.picker_selected.set(Vec::new());
    menu.picker_open.set(true);
    load_vocab(terms, menu.auth);
    reload_candidates(menu);
    focus_first_modal_input();
}

/// Close the add-item picker, restoring focus to the opener (the "+ Add item" button) so a
/// keyboard user isn't stranded on `document.body` (F7). Clears any pending bulk selection.
fn close_picker(menu: MenuCtx) {
    menu.picker_selected.set(Vec::new());
    menu.picker_open.set(false);
    focus_add_item_button();
}

/// Switch the picker tab, clearing the bulk selection so a Pages selection can't leak into Posts.
fn switch_picker_tab(menu: MenuCtx, tab: PickerTab) {
    menu.picker_tab.set(tab);
    menu.picker_selected.set(Vec::new());
}

/// Fetch the link candidates for the current search query. Guards against out-of-order
/// responses: each call bumps a generation and drops its writeback if a newer search has
/// started meanwhile (so a slow "a" can't overwrite a later "ab").
fn reload_candidates(menu: MenuCtx) {
    menu.candidates_state.set(Load::Loading);
    menu.candidates_gen.update(|g| *g += 1);
    let generation = menu.candidates_gen.get();
    let q = menu.picker_query.get();
    spawn_local(async move {
        let result = api::list_link_candidates(Some(&q)).await;
        // A newer search superseded this one — drop the stale response.
        if menu.candidates_gen.get() != generation {
            return;
        }
        match result {
            Ok(c) => {
                menu.candidates.set(c);
                menu.candidates_state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => menu.auth.session_expired(),
            Err(api::ApiError::Message(_)) => menu.candidates_state.set(Load::Error),
        }
    });
}

/// The [`RowKind`] a link candidate implies — an EXHAUSTIVE match over the
/// server's `kind` string (S4: replaces an `if cand.kind == "page" {Page}
/// else {Post}` that silently defaulted every OTHER value, including a
/// genuinely unknown one, to Post). An unrecognized kind is logged and
/// skipped (`None`) — NEVER defaulted to any concrete kind, since guessing
/// wrong here would let the wrong target land in the menu tree silently.
fn candidate_kind(cand: &api::LinkCandidate) -> Option<RowKind> {
    let result = candidate_kind_of(&cand.kind, cand.id);
    if result.is_none() {
        web_sys::console::error_1(
            &format!(
                "link-candidate: unknown kind {:?} (id={}) — skipped, never defaulted to Post",
                cand.kind, cand.id
            )
            .into(),
        );
    }
    result
}

/// The pure decision `candidate_kind` wraps with the log-on-unknown side
/// effect — split out so it's directly unit-testable (`web_sys::console`
/// aborts on a native, non-wasm target, which is how this crate's own tests
/// run; the DECISION itself has no such dependency).
pub(super) fn candidate_kind_of(kind: &str, id: u64) -> Option<RowKind> {
    match kind {
        "page" => Some(RowKind::Page(id)),
        "post" => Some(RowKind::Post(id)),
        "term" => Some(RowKind::Term(id)),
        _ => None,
    }
}

/// Whether `key` names a hierarchical taxonomy, per the SHARED vocabulary
/// (`TermsCtx::taxonomies` — the SAME cache the post editor's checklist and
/// View::Terms already read) — never hardcoded "category"/"tag" strings, so
/// the picker's Categories/Tags split follows whatever the taxonomy's OWN
/// `hierarchical` flag says. An unknown/not-yet-loaded key is conservatively
/// `false` (routes to Tags rather than Categories — a flat listing is the
/// safer default for a taxonomy the picker doesn't yet know about).
fn taxonomy_is_hierarchical(taxonomies: &[api::TaxonomyDto], key: &str) -> bool {
    taxonomies
        .iter()
        .find(|t| t.key == key)
        .is_some_and(|t| t.hierarchical)
}

/// The Categories-tab (`want_hierarchical: true`) or Tags-tab (`false`)
/// candidate slice — `LinkCandidates::terms` filtered by whether each
/// candidate's OWNING taxonomy is hierarchical. A candidate with no
/// `taxonomy` at all (should never happen for `kind == "term"`, but the
/// field is `Option`) is excluded from BOTH tabs rather than guessed into
/// one.
fn term_candidates_for_tab(
    terms_list: &[api::LinkCandidate],
    taxonomies: &[api::TaxonomyDto],
    want_hierarchical: bool,
) -> Vec<api::LinkCandidate> {
    terms_list
        .iter()
        .filter(|c| {
            c.taxonomy
                .as_deref()
                .is_some_and(|key| taxonomy_is_hierarchical(taxonomies, key) == want_hierarchical)
        })
        .cloned()
        .collect()
}

/// Append every checked candidate at the top level in one batch (dedup-guarded against items
/// already in the tree — defensive, since [`CandidateRow`] hides already-added ones), then clear
/// the selection and close the picker. A no-op with nothing selected. `terms` (S4) resolves a
/// Term candidate's taxonomy KEY to its display LABEL for the row's own optimistic sidecar —
/// the NEXT save's re-seed overwrites this with the server's authoritative value regardless, so
/// a not-yet-loaded vocabulary just shows no label for a moment, never a wrong one.
fn add_selected_items(menu: MenuCtx, terms: TermsCtx) {
    let selected = menu.picker_selected.get();
    if selected.is_empty() {
        return;
    }
    let taxonomies = terms.taxonomies.get();
    for cand in selected {
        // An unrecognized kind was already logged by `candidate_kind` itself —
        // dedupe stays KIND-AWARE (an `Option<RowKind>` never collides with a
        // real kind), and there is nothing to add for it.
        let Some(kind) = candidate_kind(&cand) else {
            continue;
        };
        if menu.tree.get().iter().any(|r| r.kind == kind) {
            continue; // already in the menu
        }
        let taxonomy_label = cand
            .taxonomy
            .as_deref()
            .map(|key| taxonomy_label(&taxonomies, key));
        let resolved = Some(api::ResolvedTarget {
            title: cand.title,
            href: Some(cand.href),
            taxonomy_label,
        });
        add_row(menu, kind, resolved, String::new(), String::new());
    }
    close_picker(menu);
}

/// One pickable Post/Page/Term candidate row (every searchable tab). Clicking TOGGLES its
/// checkbox in the bulk `selected` list (the picker stays open); a candidate already in the
/// tree renders as a non-interactive "already in menu" row (dedup at the source, KIND-aware —
/// `candidate_kind`'s `Option` means an unrecognized candidate can never collide with a real
/// one). Its own `#[component]` so the toggle closure can own the non-Copy candidate while the
/// reactive checkbox reads only Copy state. `indent` is a plain inline `padding-left` (the
/// `PageRowVm` idiom) — empty for every tab except Categories, where a child term's `depth`
/// nests it; computed once by the caller, never recomputed here.
#[component]
fn CandidateRow(
    cand: api::LinkCandidate,
    selected: Signal<Vec<api::LinkCandidate>>,
    tree: Signal<Vec<MenuRow>>,
    indent: String,
) -> NodeHandle {
    let id = cand.id;
    let Some(kind) = candidate_kind(&cand) else {
        // Logged by `candidate_kind` already — nothing sane to render.
        return rsx! { div { class: "candidate" } };
    };
    let title = if cand.title.is_empty() {
        cand.href.clone()
    } else {
        cand.title.clone()
    };
    let href = cand.href.clone();
    // Already in the tree? The tree can't change while the picker is open, so a one-shot read.
    if tree.get().iter().any(|r| r.kind == kind) {
        return rsx! {
            div { class: "candidate is-added", style: indent,
                span { class: "candidate__check", "\u{2713}" }
                span { class: "candidate__title", {title} }
                span { class: "candidate__href", "already in menu" }
            }
        };
    }
    // Defensive kind-awareness: `picker_selected` is cleared on every tab
    // switch (B3/SF8 — see `switch_picker_tab`'s own doc comment), so within
    // ONE open tab every candidate already shares the SAME `kind`, and `id`
    // alone happens to be a sufficient key today. Comparing `(id, kind)`
    // together anyway costs nothing and removes the latent hazard outright —
    // a Page and a Term CAN share the same numeric id (different object
    // types), so a future change that ever let selection span kinds would
    // otherwise show one as spuriously "checked" for the other. `cand.kind`
    // (the raw wire string) is the discriminator, not the `RowKind` enum
    // above (a differently-named local here).
    //
    // A NEW rinch gotcha found here (distinct from the documented if/else
    // shared-ancestor one): `create_effect` re-runs its `move` closure on
    // every reactive tick, and the macro desugars a reactive `class:`/text
    // block into an IIFE *inside* that same closure — i.e. `class: {move ||
    // if COND {A} else {B}}` expands to `create_effect(move || { ...
    // &(move || if COND {A} else {B})() ... })`. The INNER `move` there
    // tries to MOVE any non-Copy capture (a `String`) out of the OUTER
    // closure's own environment, on every single tick — which only survives
    // tick #1 (E0507 on tick #2, since it's already gone). `Signal`s and
    // other Copy captures never hit this, because "moving" a Copy value
    // just makes a fresh copy each time. Fix: drop `move` from an IIFE'd
    // inner closure — it's called and discarded synchronously within the
    // outer tick, so it never needs `'static`, and a plain (non-move)
    // closure captures a `String` local by REFERENCE instead, which is
    // freely re-borrowable every tick. `onclick`'s handler is NOT an IIFE
    // (rinch's `register_handler` stores it ONCE via `Rc::new(move || ..)`
    // and calls that SAME instance on every future click), so it genuinely
    // needs `move` + its own owned clone for `'static`.
    let kind_for_class = cand.kind.clone();
    let kind_for_onclick = cand.kind.clone();
    let kind_for_check = cand.kind.clone();
    let cand_toggle = cand.clone();
    rsx! {
        button {
            r#type: "button",
            class: {|| if selected.get().iter().any(|c| c.id == id && c.kind == kind_for_class) { "candidate is-selected" } else { "candidate" }},
            style: indent,
            onclick: move || selected.update(|v| {
                if let Some(pos) = v.iter().position(|c| c.id == id && c.kind == kind_for_onclick) {
                    v.remove(pos);
                } else {
                    v.push(cand_toggle.clone());
                }
            }),
            span { class: "candidate__check", {|| if selected.get().iter().any(|c| c.id == id && c.kind == kind_for_check) { "\u{2611}" } else { "\u{2610}" }} }
            span { class: "candidate__title", {title} }
            span { class: "candidate__href", {href} }
        }
    }
}

/// Validate + append a Custom-link item (an empty label is fine — it falls back to the URL).
fn add_custom_item(menu: MenuCtx) {
    match validate_custom_url(&menu.custom_url.get()) {
        Ok(clean) => {
            add_row(menu, RowKind::Custom, None, menu.custom_label.get(), clean);
            menu.custom_url.set(String::new());
            menu.custom_label.set(String::new());
            menu.picker_err.set(String::new());
            close_picker(menu);
        }
        Err(msg) => menu.picker_err.set(msg),
    }
}

/// Append a new top-level row: create its per-row edit signals, then push the structure.
pub(super) fn add_row(
    menu: MenuCtx,
    kind: RowKind,
    resolved: Option<api::ResolvedTarget>,
    label: String,
    url: String,
) {
    if menu.saving.get() {
        return;
    }
    let k = menu.next_cid.get();
    menu.next_cid.set(k + 1);
    let cid = format!("n{k}");
    let edit = menu.in_state_owner(|| RowEdit {
        label: Signal::new(label),
        url: Signal::new(url),
        new_tab: Signal::new(false),
    });
    // Insert the edit signals BEFORE pushing the row, so the row's MenuRowView (built when
    // the tree `for` re-fires) finds its entry.
    menu.edits.update(|m| {
        m.insert(cid.clone(), edit);
    });
    menu.tree.update(|t| {
        t.push(MenuRow {
            cid,
            server_id: None,
            depth: 0,
            kind,
            resolved,
        });
    });
    menu.dirty.set(true);
}

/// The picker tab's class (highlighted when current).
fn tab_class(current: PickerTab, tab: PickerTab) -> &'static str {
    if current == tab { "tab is-on" } else { "tab" }
}

/// Validate a Custom-link URL for the editor, returning the sanitized value or a message.
/// Distinguishes whitespace from a bad scheme (mirroring the link toolbar) and defers the
/// scheme verdict to [`ferropress_core::sanitize_href`] — the SAME allow-list the server
/// enforces (pure, wasm-safe, can't drift).
pub(super) fn validate_custom_url(raw: &str) -> Result<String, String> {
    let u = raw.trim();
    if u.is_empty() {
        return Err("Enter a URL for the custom link.".to_owned());
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("A URL can\u{2019}t contain spaces.".to_owned());
    }
    match ferropress_core::sanitize_href(u) {
        Some(clean) => Ok(clean),
        None => Err("Use an http(s), mailto, tel, or site-relative (/\u{2026}) link.".to_owned()),
    }
}

/// Focus the "+ Add item" button (the picker opener), restoring focus after the modal closes.
fn focus_add_item_button() {
    use wasm_bindgen::JsCast;
    if let Some(doc) = web_sys::window().and_then(|w| w.document())
        && let Ok(Some(el)) = doc.query_selector(".menubar button")
        && let Ok(html) = el.dyn_into::<web_sys::HtmlElement>()
    {
        let _ = html.focus();
    }
}
