//! Pure helpers deriving what the taxonomy panels render: checklist rows, chips,
//! suggestions and the panels' copy.

use std::collections::{HashMap, HashSet};

use super::{StagedOrAssigned, StagedTag, TermsCtx};
use crate::api;

/// The checklist rows to render for a hierarchical taxonomy: every term matching
/// `filter` (case-insensitive substring on the name), PLUS every ancestor of a match
/// (so the hierarchy still reads — an orphaned child with no visible parent would be
/// confusing) — same tree DFS order as `vocab` itself, just narrowed. An empty
/// filter matches everything. A PURE function of the vocabulary + filter text ONLY
/// (SF15c) — never `selected_ids`, so a checkbox toggle never touches this list or
/// the keyed `for` it drives.
pub(in crate::app) fn checklist_rows(vocab: &[api::TermDto], filter: &str) -> Vec<api::TermDto> {
    let needle = filter.trim().to_lowercase();
    if needle.is_empty() {
        return vocab.to_vec();
    }
    let by_id: HashMap<u64, &api::TermDto> = vocab.iter().map(|t| (t.id, t)).collect();
    let matched: Vec<u64> = vocab
        .iter()
        .filter(|t| t.name.to_lowercase().contains(&needle))
        .map(|t| t.id)
        .collect();
    let mut keep: HashSet<u64> = matched.iter().copied().collect();
    for id in &matched {
        let mut cur = by_id.get(id).and_then(|t| t.parent);
        while let Some(pid) = cur {
            if !keep.insert(pid) {
                break; // already kept (a shared ancestor chain) — no need to re-walk
            }
            cur = by_id.get(&pid).and_then(|t| t.parent);
        }
    }
    vocab
        .iter()
        .filter(|t| keep.contains(&t.id))
        .cloned()
        .collect()
}

/// Every selected id that belongs to `taxonomy`, sorted for a stable chip order:
/// found either in that taxonomy's loaded vocabulary (hierarchical taxonomies only —
/// a flat taxonomy's vocabulary is never bulk-loaded, see
/// [`TermsCtx::hierarchical_terms`]) or, failing that, in the sidecar (SF3 — an
/// out-of-vocab assignment still renders, attributed by the sidecar's OWN `taxonomy`
/// field, always set correctly at seed/commit time regardless of whether the
/// vocabulary happens to be loaded).
pub(in crate::app) fn chip_ids_for_taxonomy(
    selected: &HashSet<u64>,
    hierarchical_terms: &HashMap<String, Vec<api::TermDto>>,
    sidecar: &HashMap<u64, api::TermRefDto>,
    taxonomy: &str,
) -> Vec<u64> {
    let in_vocab: HashSet<u64> = hierarchical_terms
        .get(taxonomy)
        .map(|v| v.iter().map(|t| t.id).collect())
        .unwrap_or_default();
    let mut ids: Vec<u64> = selected
        .iter()
        .copied()
        .filter(|id| {
            in_vocab.contains(id) || sidecar.get(id).map(|t| t.taxonomy.as_str()) == Some(taxonomy)
        })
        .collect();
    ids.sort_unstable();
    ids
}

/// `TaxonomyPanel`'s copy, each phrased around the taxonomy's own `label`.
pub(in crate::app) fn panel_chipline_label(tax: &api::TaxonomyDto) -> String {
    format!("Assigned {}", tax.label.to_lowercase())
}
pub(in crate::app) fn panel_filter_label(tax: &api::TaxonomyDto) -> String {
    format!("Filter {}", tax.label.to_lowercase())
}
pub(in crate::app) fn panel_filter_placeholder(tax: &api::TaxonomyDto) -> String {
    format!("Filter {}\u{2026}", tax.label.to_lowercase())
}
pub(in crate::app) fn panel_loading_text(tax: &api::TaxonomyDto) -> String {
    format!("Loading {}\u{2026}", tax.label.to_lowercase())
}
pub(in crate::app) fn panel_error_text(tax: &api::TaxonomyDto) -> String {
    let label = tax.label.to_lowercase();
    format!("Couldn't load the list of {label}. The {label} already on this post are kept.")
}
/// An empty taxonomy: point at the way forward — the add form right below for a
/// role that may add terms, else who can.
pub(in crate::app) fn panel_empty_text(tax: &api::TaxonomyDto, can_add: bool) -> String {
    let label = tax.label.to_lowercase();
    if can_add {
        format!("No {label} yet. Add the first one below.")
    } else {
        format!("No {label} yet. An editor or administrator can add them.")
    }
}
/// C14: DISTINCT from `panel_empty_text` — the vocabulary is real and loaded,
/// the current filter text just doesn't match any of it. Conflating this with
/// "no {taxonomy} exist yet" (the SAME predicate, `checklist_is_empty`, used
/// to gate both before this fix) falsely told the author their whole taxonomy
/// was never set up, the moment a search simply missed. Mirrors the picker's
/// OWN "No matching categories."/"No matching tags." wording for the
/// analogous situation.
pub(in crate::app) fn panel_no_match_text(tax: &api::TaxonomyDto) -> String {
    format!("No matching {}.", tax.label.to_lowercase())
}
/// Shown while the checklist is filtered: why some rows are greyed.
pub(in crate::app) fn panel_filter_note(tax: &api::TaxonomyDto) -> String {
    format!(
        "Matching {} are in bold; the ones they sit under are shown in grey.",
        tax.label.to_lowercase()
    )
}
/// How the tag field works, in the author's terms.
pub(in crate::app) fn panel_tag_note(tax: &api::TaxonomyDto) -> String {
    let one = singularize(&tax.label);
    let label = tax.label.to_lowercase();
    format!(
        "Press Enter or type a comma after each {one}. New {label} are added to the site when you save the post."
    )
}
pub(in crate::app) fn panel_tag_label(tax: &api::TaxonomyDto) -> String {
    format!("Add a {}", singularize(&tax.label))
}
pub(in crate::app) fn panel_tag_placeholder(tax: &api::TaxonomyDto) -> String {
    format!("Add a {}\u{2026}", singularize(&tax.label))
}

/// The tag-suggestion listbox's id, keyed by taxonomy — shared by the
/// listbox's own `id:` and the combobox `<input>`'s `aria-controls` (#11).
pub(in crate::app) fn suggest_listbox_id(taxonomy_key: &str) -> String {
    format!("suggest-{taxonomy_key}")
}

/// One suggestion option's id — shared by the `<li role="option">`'s own
/// `id:` and the combobox `<input>`'s `aria-activedescendant` (#11), so a
/// screen reader announces which option is virtually focused as arrow keys
/// move `suggest_active` without moving the DOM focus off the input.
pub(in crate::app) fn suggest_option_id(term_id: u64) -> String {
    format!("suggest-opt-{term_id}")
}

/// `terms.hierarchical_terms.get().get(key)`, owned and defaulted — a small direct
/// accessor to keep the rsx call sites (`for row in hier_vocab(terms, &tax.key)`,
/// the `parent_options`-style precedent) free of intermediate `let`s.
pub(in crate::app) fn hier_vocab(terms: TermsCtx, key: &str) -> Vec<api::TermDto> {
    terms
        .hierarchical_terms
        .get()
        .get(key)
        .cloned()
        .unwrap_or_default()
}

pub(in crate::app) fn filter_text(terms: TermsCtx, key: &str) -> String {
    terms
        .checklist_filter
        .get()
        .get(key)
        .cloned()
        .unwrap_or_default()
}

/// C17: the search box's OWN controlled value — the immediate,
/// never-debounced buffer, so typing never visibly lags even though the
/// actual row-filtering (`filter_text`) only catches up after a pause.
pub(in crate::app) fn filter_raw_text(terms: TermsCtx, key: &str) -> String {
    terms
        .checklist_filter_raw
        .get()
        .get(key)
        .cloned()
        .unwrap_or_default()
}

pub(in crate::app) fn buffer_text(terms: TermsCtx, key: &str) -> String {
    terms.tag_buffer.get().get(key).cloned().unwrap_or_default()
}

/// One rendered chip (SF15c's "view-model precompute" idiom, mirroring `row_vms`):
/// the `for`'s item is a plain data struct, never a bare block, so its body needs no
/// intermediate `let`s. `oov` is only ever true for a hierarchical taxonomy's own
/// chip line (a flat taxonomy's assigned chips are never marked out-of-vocab — its
/// vocabulary is never bulk-loaded, so there is nothing to check against; see
/// [`chip_ids_for_taxonomy`]).
#[derive(Clone, PartialEq)]
pub(in crate::app) struct ChipVm {
    pub(in crate::app) id: u64,
    pub(in crate::app) name: String,
    pub(in crate::app) oov: bool,
    /// C12: true when this chip is what a first Backspace-on-empty-buffer
    /// press SELECTED for removal — baked into the VM (the
    /// `checklist_row_vms` precedent: a for-item's OWN field, populated once
    /// when the Vec is built by the iter_expr, never re-derived inside a
    /// per-row reactive attribute closure) so the chipline's `for` reactively
    /// rebuilds this flag whenever `backspace_selected` changes, simply by
    /// also reading that signal in its OWN iter_expr call.
    pub(in crate::app) pending_remove: bool,
}

pub(in crate::app) fn chip_vms(
    selected: &HashSet<u64>,
    hierarchical_terms: &HashMap<String, Vec<api::TermDto>>,
    sidecar: &HashMap<u64, api::TermRefDto>,
    taxonomy: &str,
    hierarchical: bool,
    backspace_selected: &HashMap<String, StagedOrAssigned>,
) -> Vec<ChipVm> {
    let in_vocab: HashSet<u64> = hierarchical_terms
        .get(taxonomy)
        .map(|v| v.iter().map(|t| t.id).collect())
        .unwrap_or_default();
    let pending = backspace_selected.get(taxonomy).copied();
    chip_ids_for_taxonomy(selected, hierarchical_terms, sidecar, taxonomy)
        .into_iter()
        .map(|id| {
            let name = sidecar
                .get(&id)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| format!("Term #{id}"));
            ChipVm {
                id,
                name,
                oov: hierarchical && !in_vocab.contains(&id),
                pending_remove: pending == Some(StagedOrAssigned::Assigned(id)),
            }
        })
        .collect()
}

/// Whether the (filtered) checklist for `taxonomy` has no rows to show.
pub(in crate::app) fn checklist_is_empty(terms: TermsCtx, taxonomy: &str) -> bool {
    checklist_rows(&hier_vocab(terms, taxonomy), &filter_text(terms, taxonomy)).is_empty()
}

/// C14: whether the RAW vocabulary itself (ignoring any filter text) has no
/// terms — distinct from [`checklist_is_empty`], which also returns `true`
/// when a non-empty vocabulary's filter simply matches nothing. Conflating
/// the two made typing a non-matching search claim "No {taxonomy} exist
/// yet." over a taxonomy that plainly does exist and is loaded.
pub(in crate::app) fn taxonomy_vocab_is_empty(terms: TermsCtx, taxonomy: &str) -> bool {
    hier_vocab(terms, taxonomy).is_empty()
}

/// One checklist row, ready to render (SF15c: still just `TermDto`'s own fields plus
/// one filter-derived `bool` — never anything interaction-derived).
#[derive(Clone, PartialEq)]
pub(in crate::app) struct ChecklistRowVm {
    pub(in crate::app) id: u64,
    pub(in crate::app) name: String,
    pub(in crate::app) slug: String,
    pub(in crate::app) is_match: bool,
    pub(in crate::app) depth: usize,
}

pub(in crate::app) fn checklist_row_vms(
    vocab: &[api::TermDto],
    filter: &str,
) -> Vec<ChecklistRowVm> {
    checklist_rows(vocab, filter)
        .into_iter()
        .map(|t| ChecklistRowVm {
            id: t.id,
            is_match: checklist_row_is_match(&t, filter),
            depth: t.depth,
            name: t.name,
            slug: t.slug,
        })
        .collect()
}

/// One tag suggestion, ready to render. Review C6: deliberately carries
/// `index` (this item's stable position in the CURRENT suggestion list), not
/// an `is_active: bool` — the binding design's Q5 answer is explicit that the
/// active-row highlight must be "a per-row `class:` closure, no list
/// rebuild", i.e. driven by an independent reactive read of
/// `terms.suggest_active` at render time, never baked into the VM the
/// keyed `for`'s `PartialEq` reconciliation compares (which would make an
/// arrow-key press — which only changes `suggest_active`, a signal this
/// struct no longer depends on at all — dispose and recreate the (at most
/// two) rows whose highlight flips, instead of patching an attribute in
/// place).
#[derive(Clone, PartialEq)]
pub(in crate::app) struct SuggestVm {
    pub(in crate::app) id: u64,
    pub(in crate::app) name: String,
    pub(in crate::app) slug: String,
    pub(in crate::app) index: usize,
}

pub(in crate::app) fn suggest_vms(list: &[api::TermDto]) -> Vec<SuggestVm> {
    list.iter()
        .enumerate()
        .map(|(i, t)| SuggestVm {
            id: t.id,
            name: t.name.clone(),
            slug: t.slug.clone(),
            index: i,
        })
        .collect()
}

/// The rendering view of one staged chip — `StagedTag` plus C12's
/// `pending_remove` flag, the SAME baked-into-the-VM discipline as
/// [`ChipVm::pending_remove`] (never re-derived inside a per-row reactive
/// attribute closure).
#[derive(Clone, PartialEq)]
pub(in crate::app) struct StagedChipVm {
    pub(in crate::app) cid: u64,
    pub(in crate::app) name: String,
    pub(in crate::app) rejected: bool,
    pub(in crate::app) pending_remove: bool,
}

pub(in crate::app) fn staged_chip_vms(
    staged: &[StagedTag],
    taxonomy: &str,
    backspace_selected: &HashMap<String, StagedOrAssigned>,
) -> Vec<StagedChipVm> {
    let pending = backspace_selected.get(taxonomy).copied();
    staged
        .iter()
        .filter(|s| s.taxonomy == taxonomy)
        .map(|s| StagedChipVm {
            cid: s.cid,
            name: s.name.clone(),
            rejected: s.rejected,
            pending_remove: pending == Some(StagedOrAssigned::Staged(s.cid)),
        })
        .collect()
}

/// Whether `term`'s name/slug itself matches `filter` (as opposed to being kept
/// in-view only as an ancestor of a match) — recomputed per-row from the SAME
/// predicate [`checklist_rows`] used to build the list, rather than threading a
/// derived flag through the `for` item (SF15c: the item stays `TermDto` alone).
pub(in crate::app) fn checklist_row_is_match(term: &api::TermDto, filter: &str) -> bool {
    let needle = filter.trim().to_lowercase();
    needle.is_empty() || term.name.to_lowercase().contains(&needle)
}

/// A crude English singular for a taxonomy label ("Tags" -> "tag") — used only for
/// the token-input's "Add a {…}" placeholder/aria-label. Strips a trailing "es" or
/// "s" and lowercases; falls back to the label verbatim (lowercased) when neither
/// suffix is present. Good enough for the pinned v1 vocabulary ("Tags"); a taxonomy
/// whose plural this mangles just gets a slightly odd placeholder, never a wrong or
/// unsafe one.
pub(in crate::app) fn singularize(label: &str) -> String {
    let lower = label.to_lowercase();
    if let Some(stem) = lower.strip_suffix("ies") {
        // "Categories" -> "category" (this taxonomy's OWN label, not just an
        // edge case) — stripping only "es" left a bare, wrong "categori".
        format!("{stem}y")
    } else if let Some(stem) = lower.strip_suffix("es") {
        stem.to_owned()
    } else if let Some(stem) = lower.strip_suffix('s') {
        stem.to_owned()
    } else {
        lower
    }
}

/// Mirrors `ferropress-http::admin::terms::RESERVED_TERM_SLUGS`. Kept as a small,
/// manually-synced duplicate rather than a core promotion (unlike `slugify`): this
/// is a client-side FAIL-FAST hint, not a decision the two sides must ever agree on
/// bit-for-bit — the server remains the sole authority (SF13's error taxonomy covers
/// the 400 this is purely trying to avoid round-tripping for).
pub(in crate::app) fn is_reserved_term_slug(slug: &str) -> bool {
    matches!(slug, "page" | "feed")
}
