//! The post editor's taxonomy picker: the per-taxonomy panel (a category checklist
//! for hierarchical taxonomies, a tag token field for flat ones), the shared
//! vocabulary it reads, and the document's live term assignment.
//!
//! * [`TermsCtx`] (here) — the vocabulary + assignment signals, threaded whole.
//! * `vocab` — fetching the vocabulary and tag suggestions.
//! * `view_model` — pure helpers deriving what the panels render.
//! * `assign` — committing tags, seeding/reseeding the assignment around a save.
//! * `panel` — the `TaxonomyPanel` component, which renders one of:
//!   * `checklist` — a hierarchical taxonomy's checklist, with `new_term`'s
//!     inline "+ New category" form;
//!   * `tag_field` — a flat taxonomy's tag token field.
//! * `tag_keys` — the tag field's keyboard and blur behaviour.

use std::collections::{HashMap, HashSet};

use rinch::prelude::*;

use super::AuthCtx;
use crate::api;

mod assign;
mod checklist;
mod new_term;
mod panel;
mod tag_field;
mod tag_keys;
mod view_model;
mod vocab;

#[cfg(test)]
mod tests;

use assign::commit_tag_text;
pub(in crate::app) use assign::{
    before_leaving_editor, commit_buffers_for_save, mark_rejected_staged_tag, missing_term_id,
    multiple_cap_message, reseed_terms, seed_terms,
};
pub(in crate::app) use panel::TaxonomyPanel;
pub(in crate::app) use tag_keys::StagedOrAssigned;
pub(in crate::app) use view_model::singularize;
pub(in crate::app) use vocab::{
    fetch_hierarchical_trees, invalidate_vocab, load_vocab, refresh_vocab,
};

/// Load state for the shared taxonomy vocabulary (SF3/B4): distinguishes "still
/// fetching" from "fetch failed" from "loaded" so a slow/failed load never reads as
/// "no categories exist" — an empty Vec is genuinely ambiguous with a not-yet-loaded
/// one. Never gates the chips already assigned to the open post (SF3): those render
/// from `PostDetail.terms`/a save response regardless of this state.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(in crate::app) enum VocabLoad {
    #[default]
    Loading,
    Ready,
    Error,
}

/// A pending new-tag chip (B9): flat taxonomies only, riding the save/preview
/// payload's `new_terms` — create-or-reuse happens server-side, atomically with the
/// rest of the save. `cid` is a client-only identity that outlives the chip's own
/// text and is what the `for` keys on (namespaced `s{cid}`, vs. an assigned term's
/// `t{id}` — SF7/B9: a tag literally named "42" can never collide with term id 42).
#[derive(Clone, PartialEq)]
pub(in crate::app) struct StagedTag {
    pub(in crate::app) cid: u64,
    pub(in crate::app) taxonomy: String,
    pub(in crate::app) name: String,
    /// Set when a save's 400 named this exact chip (its slug clashes with a term
    /// archive path — `admin/posts/terms.rs`'s inline-tag 409, SF13): renders `.chip--rejected`
    /// in place, not a global notice plus indistinguishable chips.
    pub(in crate::app) rejected: bool,
}

/// The taxonomy vocabulary + one open post's live term-assignment state, bundled
/// (the `MenuCtx`/`AuthCtx` discipline — `Copy`, threads through helpers without
/// widening `open_post`'s signature further). Passed WHOLE as a prop to the
/// per-taxonomy `TaxonomyPanel` component (the `MenuLocationView`/`LocCtx`
/// precedent: a small `Default`-bearing ctx per panel, never per row). `Default`
/// (below) exists ONLY for the `#[component]` macro's `..Default::default()`
/// mechanism. Two lifetimes share this struct:
///   * the VOCABULARY half (`taxonomies`/`hierarchical_terms`/`vocab_load`/
///     `vocab_gen`) is SESSION-scoped and shared app-wide (Q2) — loaded once, reused
///     by every post the editor opens. It is never reset by `open_post`/`new_post`.
///   * the ASSIGNMENT half (everything else) belongs to whichever document is
///     currently open — reseeded atomically by `open_post`/`new_post` (B5) and
///     otherwise mutated only by the panels' own interactions or a save's
///     authoritative reseed (B6).
#[derive(Clone, Copy)]
pub(in crate::app) struct TermsCtx {
    // ── vocabulary (Q2, B4) ──
    pub(in crate::app) taxonomies: Signal<Vec<api::TaxonomyDto>>,
    /// Full DFS term trees, HIERARCHICAL taxonomies only (keyed by `TaxonomyDto.key`)
    /// — what the checklist renders. A FLAT taxonomy's terms are never bulk-loaded
    /// here (only bounded suggestions — B2c exists precisely so the tag vocabulary
    /// is never dumped wholesale; see `suggestions`).
    pub(in crate::app) hierarchical_terms: Signal<HashMap<String, Vec<api::TermDto>>>,
    pub(in crate::app) vocab_load: Signal<VocabLoad>,
    /// Guards an in-flight vocab fetch against a slow/duplicate response — the
    /// `candidates_gen` idiom. Vocab has no document identity of its own (it's
    /// shared, not per-post), so it cannot reuse `editor_session`.
    pub(in crate::app) vocab_gen: Signal<u64>,

    // ── this document's live assignment (B5, B6, SF1, SF3) ──
    /// Every assigned term id, pooled across taxonomies (mirrors how the server
    /// stores membership). `HashSet` so a row's `checked` closure is O(1) (SF15d).
    pub(in crate::app) selected_ids: Signal<HashSet<u64>>,
    /// id -> display info for chips/checked rows, seeded from `PostDetail.terms`/a
    /// save response and NEVER derived from the vocabulary (SF3): a deleted- or
    /// renamed-away term still renders here, marked "(unavailable)".
    pub(in crate::app) sidecar: Signal<HashMap<u64, api::TermRefDto>>,
    pub(in crate::app) staged: Signal<Vec<StagedTag>>,
    pub(in crate::app) next_staged_cid: Signal<u64>,
    /// The id set as of the last successful open/create/save — what
    /// [`api::dirty_terms`] compares the live `selected_ids` against (SF1).
    pub(in crate::app) terms_snapshot: Signal<Vec<u64>>,
    /// Bumped by EVERY assignment mutation (checkbox, chip remove, tag commit) — the
    /// B6 in-flight-change detector: a save's completion merges rather than
    /// overwrites when this moved on while the request was in flight.
    pub(in crate::app) terms_gen: Signal<u64>,
    /// Which document this assignment belongs to: bumped by every [`seed_terms`]
    /// (a document opened or created blank). Async work that ends by assigning a
    /// term (a category created from the panel) checks it, so a reply landing after
    /// the author switched posts never ticks that term on the wrong one.
    pub(in crate::app) document: Signal<u64>,

    // ── the tag token-input's transient UI state, keyed by taxonomy key (B7, Q5) ──
    pub(in crate::app) tag_buffer: Signal<HashMap<String, String>>,
    /// Live suggestions for the currently-focused tag buffer (Q5's combobox
    /// contract) — a bounded server query (B2c's `q`+`limit`), never the whole tag
    /// vocabulary.
    pub(in crate::app) suggestions: Signal<HashMap<String, Vec<api::TermDto>>>,
    /// Guards an in-flight suggestion fetch against a slow/out-of-order response.
    pub(in crate::app) suggest_gen: Signal<u64>,
    /// The active (arrow-key-highlighted) suggestion index; absent = no option
    /// active (Enter then commits the typed buffer instead of accepting one).
    pub(in crate::app) suggest_active: Signal<HashMap<String, usize>>,
    /// C12's fix: the chip a first Backspace-on-empty-buffer press SELECTED for
    /// removal, keyed by taxonomy — B7's mandated two-step (Gutenberg
    /// behaviour), since the chip's `×` button is pointer-only and this is
    /// otherwise the ONLY keyboard route to removing one. A second consecutive
    /// Backspace (still empty buffer, still the SAME chip) removes it; any
    /// OTHER key, or the buffer gaining text, clears the selection instead of
    /// removing anything.
    pub(in crate::app) backspace_selected: Signal<HashMap<String, StagedOrAssigned>>,

    /// The category checklist's filter text, keyed by taxonomy key (owner call #1:
    /// ships in v1, unconditionally — not gated behind a term-count threshold).
    /// C17: this is the DEBOUNCED value the actual row-filtering
    /// (`filter_text`/`checklist_row_vms`/`checklist_is_empty`) reads —
    /// `checklist_filter_raw` below is what the search box itself is
    /// controlled from, so the box's own displayed text is never delayed,
    /// only the (potentially ~100-term) keyed re-render it drives.
    pub(in crate::app) checklist_filter: Signal<HashMap<String, String>>,
    /// C17's immediate buffer — every keystroke writes here synchronously;
    /// `checklist_filter` only catches up after a debounce pause (owner's
    /// explicit requirement, Q8's rationale: a per-keystroke full
    /// re-derive+reconcile of the checklist scales directly with vocabulary
    /// size).
    pub(in crate::app) checklist_filter_raw: Signal<HashMap<String, String>>,
    /// C17's per-taxonomy debounce generation — a rapid second keystroke
    /// (within the debounce window) invalidates the FIRST keystroke's still-
    /// pending propagation into `checklist_filter`, the `suggest_gen`/
    /// `vocab_gen` idiom applied to a timer instead of a network response.
    pub(in crate::app) checklist_filter_gen: Signal<HashMap<String, u64>>,

    /// A term id a save's 400 just named as no-longer-existing (B10b) — the notice
    /// explains it and the NEXT click of the ordinary Save button already excludes
    /// it (the id is removed from `selected_ids`/`sidecar` as soon as this is set,
    /// so recovery is "read the notice, click Save again", never an auto-retry).
    pub(in crate::app) missing_term_notice: Signal<Option<u64>>,

    /// C15/B7/Q5: the shared taxonomy-panel live region's current text (an
    /// `aria-live="polite"` `.sr-only` div, rendered ONCE per post editor —
    /// see `panelx__terms`). Every chip mutation (checkbox toggle, chip `×`
    /// removal, a suggestion accepted, a new tag staged, the C12 two-step
    /// Backspace) sets this so assistive tech hears the outcome; a purely
    /// visual confirmation was the ONE thing every one of these actions
    /// lacked before this fix (a repo-wide check found zero `aria-live`
    /// attributes anywhere in the admin, only the unrelated, 1.6s-delayed
    /// "Saved" toast's `role="status"`).
    pub(in crate::app) live_announce: Signal<String>,

    pub(in crate::app) auth: AuthCtx,
}

/// `Default` ONLY for the rinch `#[component]` macro's `..Default::default()`
/// mechanism (`TaxonomyPanel` takes this whole bundle as a prop) — every field is a
/// throwaway placeholder Signal, never actually read (the real call site always
/// supplies the live `terms` bundle explicitly).
impl Default for TermsCtx {
    fn default() -> Self {
        TermsCtx {
            taxonomies: Signal::new(Vec::new()),
            hierarchical_terms: Signal::new(HashMap::new()),
            vocab_load: Signal::new(VocabLoad::default()),
            vocab_gen: Signal::new(0),
            selected_ids: Signal::new(HashSet::new()),
            sidecar: Signal::new(HashMap::new()),
            staged: Signal::new(Vec::new()),
            next_staged_cid: Signal::new(0),
            terms_snapshot: Signal::new(Vec::new()),
            terms_gen: Signal::new(0),
            document: Signal::new(0),
            tag_buffer: Signal::new(HashMap::new()),
            suggestions: Signal::new(HashMap::new()),
            suggest_gen: Signal::new(0),
            suggest_active: Signal::new(HashMap::new()),
            backspace_selected: Signal::new(HashMap::new()),
            checklist_filter: Signal::new(HashMap::new()),
            checklist_filter_raw: Signal::new(HashMap::new()),
            checklist_filter_gen: Signal::new(HashMap::new()),
            missing_term_notice: Signal::new(None),
            live_announce: Signal::new(String::new()),
            auth: AuthCtx::default(),
        }
    }
}
