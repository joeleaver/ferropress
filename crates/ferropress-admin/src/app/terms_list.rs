//! The Categories cabinet (`View::Terms`): the taxonomy switcher, the active
//! taxonomy's term list, and how that list is loaded.
//!
//! Every visible name comes from the taxonomy itself (`TaxonomyDto.label`, SF14e).
//! A name can only be shown once a taxonomy is resolved, so what the screen shows
//! is decided first, as one [`TermsScreen`], from the shared vocabulary's load
//! state and the active key. The vocabulary can be still loading, failed, loaded
//! with no taxonomies at all, or loaded without the active key; each of those has
//! its own heading and message, and only a resolved taxonomy gets the term list
//! and the "+ New" button. Interpolating an unresolved taxonomy's name is what
//! once rendered a blank heading over "No  yet.".

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{
    Load, TermsViewCtx, View, VocabLoad, api, fetch_hierarchical_trees, new_term_editor,
    open_term_editor_by_id, singularize,
};

/// The heading's element id; a save or delete moves focus back to it.
pub(super) const TERMS_HEADING_ID: &str = "terms-heading";

/// What the Categories cabinet is showing.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum TermsScreen {
    /// The taxonomy vocabulary is still being fetched.
    Loading,
    /// The vocabulary fetch failed.
    Unavailable,
    /// The vocabulary loaded and the site has no taxonomies.
    NoTaxonomies,
    /// The vocabulary loaded but has no taxonomy with the active key (it was
    /// removed since it was opened). The switcher still offers every taxonomy.
    Unresolved,
    /// One taxonomy, resolved.
    Taxonomy(api::TaxonomyDto),
}

/// Decide the screen. A resolved active taxonomy wins whatever the load state,
/// so the screen falls back to a load state only while no taxonomy resolves.
/// (A term save or delete runs `invalidate_vocab`, which empties `taxonomies`,
/// so the screen reads `Loading` until the refetch lands.)
pub(super) fn terms_screen(
    vocab: VocabLoad,
    taxonomies: &[api::TaxonomyDto],
    active: &str,
) -> TermsScreen {
    if let Some(tax) = taxonomies.iter().find(|t| t.key == active) {
        return TermsScreen::Taxonomy(tax.clone());
    }
    match vocab {
        VocabLoad::Loading => TermsScreen::Loading,
        VocabLoad::Error => TermsScreen::Unavailable,
        VocabLoad::Ready if taxonomies.is_empty() => TermsScreen::NoTaxonomies,
        VocabLoad::Ready => TermsScreen::Unresolved,
    }
}

impl TermsScreen {
    /// The heading (and masthead location) text. Never empty.
    pub(super) fn title(&self) -> String {
        match self {
            TermsScreen::Taxonomy(tax) => display_label(tax),
            TermsScreen::Unresolved => "Taxonomy not found".to_owned(),
            _ => "Taxonomies".to_owned(),
        }
    }

    /// The message shown in place of a term list, if any.
    pub(super) fn message(&self) -> Option<&'static str> {
        match self {
            TermsScreen::Loading => Some("Loading taxonomies\u{2026}"),
            TermsScreen::Unavailable => Some("Taxonomies couldn\u{2019}t be loaded."),
            TermsScreen::NoTaxonomies => Some(
                "No taxonomies yet. This site has no categories, tags or other \
                 taxonomies to sort posts by.",
            ),
            TermsScreen::Unresolved => {
                Some("The taxonomy that was showing no longer exists. Pick another one above.")
            }
            TermsScreen::Taxonomy(_) => None,
        }
    }

    /// The "+ New …" button's text, only when there is a taxonomy to add to.
    pub(super) fn new_term_label(&self) -> Option<String> {
        match self {
            TermsScreen::Taxonomy(tax) => {
                Some(format!("\u{002B} New {}", singularize(&display_label(tax))))
            }
            _ => None,
        }
    }

    fn is_unavailable(&self) -> bool {
        matches!(self, TermsScreen::Unavailable)
    }
}

/// A taxonomy's name for display: its label, or its key if the label is blank.
fn display_label(tax: &api::TaxonomyDto) -> String {
    let label = tax.label.trim();
    if label.is_empty() {
        tax.key.clone()
    } else {
        label.to_owned()
    }
}

/// The resolved taxonomy's display label, or "" while none resolves. For text
/// that only renders beside a resolved taxonomy (the term editor's chrome, the
/// menu picker's row tags).
pub(super) fn taxonomy_label(taxonomies: &[api::TaxonomyDto], key: &str) -> String {
    taxonomies
        .iter()
        .find(|t| t.key == key)
        .map(display_label)
        .unwrap_or_default()
}

/// The empty-list text for a resolved taxonomy with no terms.
fn empty_terms_text(tax: &api::TaxonomyDto) -> String {
    format!("No {} yet.", display_label(tax).to_lowercase())
}

/// SF9's "Published" column note, worded for the taxonomy showing (SF14e —
/// never a hardcoded "category"): a flat taxonomy has no parent rollup to
/// mention, so that sentence is left out.
fn published_count_note(tax: &api::TaxonomyDto) -> String {
    let noun = singularize(&display_label(tax));
    let mut note = format!(
        "\u{201c}Published\u{201d} counts this {noun}'s own direct posts (drafts excluded)."
    );
    if tax.hierarchical {
        note.push_str(" A parent's public archive additionally rolls up its descendants.");
    }
    note
}

/// One term row's presentation fields (mirrors `PageRowVm`). `indent` comes
/// from `TermDto.depth` (a flat taxonomy's rows are always depth 0).
/// `count_label` names SF9's "Published" column honestly: `TermDto.count` is the
/// live DIRECT published-post count. Carries only `id`, not the whole term: the
/// row's click handler looks the term up again in `TermsViewCtx::list`, so it
/// always acts on the current term.
#[derive(Clone, PartialEq)]
struct TermRowVm {
    id: u64,
    name: String,
    slug: String,
    count_label: String,
    indent: String,
}

fn term_row_vms(terms: &[api::TermDto]) -> Vec<TermRowVm> {
    terms
        .iter()
        .map(|t| TermRowVm {
            id: t.id,
            name: if t.name.trim().is_empty() {
                "(untitled)".to_owned()
            } else {
                t.name.clone()
            },
            slug: t.slug.clone(),
            count_label: format!("{} published", t.count),
            indent: format!("padding-left: {:.2}rem", 0.25 + t.depth as f32 * 1.25),
        })
        .collect()
}

/// The active taxonomy key to show: the one already showing if it still exists,
/// else the first.
fn pick_active(taxonomies: &[api::TaxonomyDto], keep: String) -> String {
    if taxonomies.iter().any(|t| t.key == keep) {
        keep
    } else {
        taxonomies
            .first()
            .map(|t| t.key.clone())
            .unwrap_or_default()
    }
}

/// Switch to the Categories cabinet (Q2): make sure the shared taxonomy
/// vocabulary is loaded (the SAME `terms.taxonomies`/`vocab_load` cache the
/// post editor's assignment panels read), pick the active taxonomy, and load
/// that taxonomy's WHOLE term list WITH counts. Unlike the post editor's cheap
/// `?counts=0` checklist mode, this screen's whole point is the "Published"
/// column (SF9). Also the Retry after a failed vocabulary load.
pub(super) fn open_terms_view(tv: TermsViewCtx) {
    tv.notice.set(String::new());
    tv.list_state.set(Load::Loading);
    if tv.terms.vocab_load.get() == VocabLoad::Ready {
        // Resolve the active taxonomy before the view shows, so it never
        // renders a stale key.
        let key = pick_active(&tv.terms.taxonomies.get(), tv.active_taxonomy.get());
        tv.active_taxonomy.set(key.clone());
        tv.view.set(View::Terms);
        spawn_local(async move { load_term_list_or_empty(tv, key).await });
        return;
    }
    // The fetch below supersedes any `load_vocab` in flight (the `vocab_gen`
    // idiom), and marks the vocabulary Loading so a Retry after a failure shows
    // as loading, not as the old failure.
    let load_gen = tv.terms.vocab_gen.get() + 1;
    tv.terms.vocab_gen.set(load_gen);
    tv.terms.vocab_load.set(VocabLoad::Loading);
    tv.view.set(View::Terms);
    spawn_local(async move {
        // C3/C2: mirrors `load_vocab` (the SAME `fetch_hierarchical_trees`
        // call), so `hierarchical_terms` is always filled alongside
        // `taxonomies`.
        let fetched = match api::list_taxonomies().await {
            Ok(v) => fetch_hierarchical_trees(&v).await.map(|trees| (v, trees)),
            Err(e) => Err(e),
        };
        // Superseded by a later `load_vocab`. Only the post list and editor
        // call that, so the user has left this view; coming back runs
        // `open_terms_view` again, which picks the active taxonomy afresh.
        if tv.terms.vocab_gen.get() != load_gen {
            return;
        }
        let taxonomies = match fetched {
            Ok((v, trees)) => {
                tv.terms.taxonomies.set(v.clone());
                tv.terms.hierarchical_terms.set(trees);
                tv.terms.vocab_load.set(VocabLoad::Ready);
                v
            }
            Err(api::ApiError::Unauthorized) => {
                tv.auth.session_expired();
                return;
            }
            Err(api::ApiError::Message(e)) => {
                tv.terms.vocab_load.set(VocabLoad::Error);
                tv.list_state.set(Load::Error);
                tv.notice.set(e);
                return;
            }
        };
        let key = pick_active(&taxonomies, tv.active_taxonomy.get());
        tv.active_taxonomy.set(key.clone());
        load_term_list_or_empty(tv, key).await;
    });
}

/// Load `key`'s term list, or settle on an empty one when there is no taxonomy
/// to load (the screen then reads [`TermsScreen::NoTaxonomies`]).
async fn load_term_list_or_empty(tv: TermsViewCtx, key: String) {
    if key.is_empty() {
        tv.term_list_gen.update(|g| *g += 1);
        tv.list.set(Vec::new());
        tv.list_state.set(Load::Ready);
        return;
    }
    load_term_list(tv, key).await;
}

/// Fetch one taxonomy's full term list WITH counts and apply it — the shared
/// body behind `open_terms_view`'s initial load, a tab switch, and the
/// post-mutation refresh. C5's fix: bumps + captures `term_list_gen` BEFORE
/// the fetch and re-checks it after. Two of these can be in flight together (a
/// fast tab switch firing request B before request A resolves); without the
/// guard, whichever RESOLVES LAST wins regardless of which taxonomy is active
/// by then, mislabeling `tv.list` under the wrong taxonomy's heading. The bump
/// lives HERE (not at each call site) so every caller gets the guard.
pub(super) async fn load_term_list(tv: TermsViewCtx, key: String) {
    let load_gen = tv.term_list_gen.get() + 1;
    tv.term_list_gen.set(load_gen);
    match api::list_terms(&key, true, None, None).await {
        Ok(resp) => {
            if tv.term_list_gen.get() != load_gen {
                return;
            }
            tv.list.set(resp.terms);
            tv.list_state.set(Load::Ready);
        }
        Err(api::ApiError::Unauthorized) => tv.auth.session_expired(),
        Err(api::ApiError::Message(e)) => {
            if tv.term_list_gen.get() != load_gen {
                return;
            }
            tv.notice.set(e);
            tv.list_state.set(Load::Error);
        }
    }
}

/// Switch the active taxonomy (the Posts/Pages-toggle idiom, SF14d).
fn switch_taxonomy(tv: TermsViewCtx, key: String) {
    if tv.active_taxonomy.get() == key {
        return;
    }
    tv.notice.set(String::new());
    tv.active_taxonomy.set(key.clone());
    tv.list_state.set(Load::Loading);
    spawn_local(async move { load_term_list(tv, key).await });
}

/// The Categories cabinet. Mirrors View::Menus (SF14d): "← Posts" back button,
/// `masthead__here` naming the taxonomy, a Posts/Pages-toggle-style switcher,
/// and a primary "+ New {singular}" button.
#[component]
pub(super) fn terms_list(tv: TermsViewCtx) -> NodeHandle {
    let screen = Memo::new(move || {
        terms_screen(
            tv.terms.vocab_load.get(),
            &tv.terms.taxonomies.get(),
            &tv.active_taxonomy.get(),
        )
    });

    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    button {
                        class: "btn btn--quiet",
                        onclick: move || { tv.notice.set(String::new()); tv.view.set(View::List); },
                        "\u{2190} Posts"
                    }
                    span { class: "masthead__sep", "\u{00B7}" }
                    span { class: "masthead__here", {move || screen.get().title()} }
                    span { class: "masthead__spacer" }
                    // One quiet button per OTHER taxonomy (the Posts/Pages
                    // toggle idiom) — never the active one.
                    for tax in tv.terms.taxonomies.get() {
                        if tax.key != tv.active_taxonomy.get() {
                            button {
                                key: tax.key.clone(),
                                class: "btn btn--quiet",
                                onclick: move || switch_taxonomy(tv, tax.key.clone()),
                                {display_label(&tax)}
                            }
                        }
                    }
                    if let Some(label) = screen.get().new_term_label() {
                        button {
                            class: "btn btn--primary", style: "width:auto",
                            onclick: move || new_term_editor(tv),
                            {label}
                        }
                    }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 {
                        id: TERMS_HEADING_ID, tabindex: "-1", class: "galley__title",
                        {move || screen.get().title()}
                    }
                    span { class: "galley__count",
                        {move || match (screen.get(), tv.list_state.get()) {
                            (TermsScreen::Taxonomy(_), Load::Ready) => format!("{} total", tv.list.get().len()),
                            _ => String::new(),
                        }}
                    }
                }
                if !tv.notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || tv.notice.get()} }
                }
                match screen.get() {
                    TermsScreen::Taxonomy(tax) => {
                        let empty_text = empty_terms_text(&tax);
                        div {
                            if matches!(tv.list_state.get(), Load::Loading) {
                                div { class: "galley__state", "Loading\u{2026}" }
                            }
                            if matches!(tv.list_state.get(), Load::Error) {
                                div { class: "galley__state err", "This list is unavailable right now." }
                            }
                            // SF9: name the count column honestly — a DIRECT,
                            // published-only count.
                            p { class: "panel__note", {published_count_note(&tax)} }
                            div { class: "galley__rows",
                                for row in term_row_vms(&tv.list.get()) {
                                    button {
                                        key: row.id,
                                        class: "row", style: "grid-template-columns: 1fr auto auto",
                                        onclick: { let id = row.id; move || open_term_editor_by_id(tv, id) },
                                        span { style: row.indent,
                                            span { class: "row__title", {row.name} }
                                            span { class: "row__slug", {row.slug} }
                                        }
                                        span { class: "row__time", {row.count_label} }
                                        span { class: "row__edit", "Edit \u{2192}" }
                                    }
                                }
                                if matches!(tv.list_state.get(), Load::Ready) && tv.list.get().is_empty() {
                                    div { class: "galley__state", {empty_text.clone()} }
                                }
                            }
                        }
                    },
                    other => {
                        let message = other.message().unwrap_or_default();
                        let class = if other.is_unavailable() { "galley__state err" } else { "galley__state" };
                        div {
                            div { class: class, {message} }
                            if other.is_unavailable() {
                                button {
                                    class: "btn btn--quiet", style: "width:auto",
                                    onclick: move || open_terms_view(tv),
                                    "Try again"
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TermsScreen, VocabLoad, api, empty_terms_text, pick_active, terms_screen};

    fn tax(key: &str, label: &str) -> api::TaxonomyDto {
        api::TaxonomyDto {
            id: 1,
            key: key.to_owned(),
            label: label.to_owned(),
            hierarchical: true,
            multiple: true,
        }
    }

    /// Every user-visible string the screen can show for one state.
    fn visible_text(screen: &TermsScreen) -> Vec<String> {
        let mut text = vec![screen.title()];
        text.extend(screen.message().map(str::to_owned));
        text.extend(screen.new_term_label());
        if let TermsScreen::Taxonomy(t) = screen {
            text.push(empty_terms_text(t));
        }
        text
    }

    /// The bug: no state may render a blank heading or a nameless
    /// "No  yet." — the old screen interpolated an unresolved taxonomy's
    /// name ("") into both.
    #[test]
    fn no_state_renders_a_blank_name() {
        let cats = tax("category", "Categories");
        let all = [cats.clone()];
        let states = [
            terms_screen(VocabLoad::Loading, &[], ""),
            terms_screen(VocabLoad::Error, &[], ""),
            terms_screen(VocabLoad::Ready, &[], ""),
            terms_screen(VocabLoad::Ready, &all, "gone"),
            terms_screen(VocabLoad::Ready, &all, "category"),
            terms_screen(VocabLoad::Ready, &[tax("genre", "  ")], "genre"),
        ];
        for screen in &states {
            for text in visible_text(screen) {
                assert!(!text.trim().is_empty(), "{screen:?} renders a blank string");
                assert!(!text.contains("  "), "{screen:?} renders {text:?}");
                assert!(!text.starts_with("No  "), "{screen:?} renders {text:?}");
            }
        }
    }

    #[test]
    fn no_taxonomies_reads_as_an_empty_site_not_an_empty_taxonomy() {
        let screen = terms_screen(VocabLoad::Ready, &[], "");
        assert_eq!(screen, TermsScreen::NoTaxonomies);
        assert_eq!(screen.title(), "Taxonomies");
        assert!(screen.message().unwrap().starts_with("No taxonomies yet."));
        // Nothing to add a term to.
        assert_eq!(screen.new_term_label(), None);
    }

    #[test]
    fn loading_and_failure_are_their_own_states() {
        let loading = terms_screen(VocabLoad::Loading, &[], "category");
        assert_eq!(loading, TermsScreen::Loading);
        assert_eq!(loading.message(), Some("Loading taxonomies\u{2026}"));
        assert_eq!(loading.new_term_label(), None);

        let failed = terms_screen(VocabLoad::Error, &[], "category");
        assert_eq!(failed, TermsScreen::Unavailable);
        assert!(
            failed
                .message()
                .unwrap()
                .contains("couldn\u{2019}t be loaded")
        );
        assert_eq!(failed.new_term_label(), None);
    }

    #[test]
    fn an_unknown_key_is_not_shown_as_an_empty_taxonomy() {
        let all = [tax("category", "Categories"), tax("tag", "Tags")];
        let screen = terms_screen(VocabLoad::Ready, &all, "gone");
        assert_eq!(screen, TermsScreen::Unresolved);
        assert_eq!(screen.title(), "Taxonomy not found");
        assert_eq!(screen.new_term_label(), None);
    }

    #[test]
    fn a_resolved_taxonomy_is_named_by_its_label() {
        let all = [tax("category", "Categories")];
        // A resolved taxonomy stays on screen through a background refresh.
        for vocab in [VocabLoad::Ready, VocabLoad::Loading, VocabLoad::Error] {
            let screen = terms_screen(vocab, &all, "category");
            assert_eq!(screen.title(), "Categories");
            assert_eq!(screen.message(), None);
            assert_eq!(screen.new_term_label().as_deref(), Some("+ New category"));
        }
        assert_eq!(empty_terms_text(&all[0]), "No categories yet.");
    }

    #[test]
    fn a_blank_label_falls_back_to_the_key() {
        let genre = tax("genre", " ");
        let screen = terms_screen(VocabLoad::Ready, std::slice::from_ref(&genre), "genre");
        assert_eq!(screen.title(), "genre");
        assert_eq!(empty_terms_text(&genre), "No genre yet.");
    }

    #[test]
    fn pick_active_keeps_a_live_key_else_takes_the_first() {
        let all = [tax("category", "Categories"), tax("tag", "Tags")];
        assert_eq!(pick_active(&all, "tag".to_owned()), "tag");
        assert_eq!(pick_active(&all, "gone".to_owned()), "category");
        assert_eq!(pick_active(&[], "gone".to_owned()), "");
    }
}
