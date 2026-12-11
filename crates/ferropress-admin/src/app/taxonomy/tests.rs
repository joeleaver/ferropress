//! Unit tests for the taxonomy picker's pure helpers and seeding.

use super::assign::rejected_tag_slug;
use super::assign::set_term_assigned;
use super::{TermsCtx, VocabLoad, multiple_cap_message, seed_terms};
use crate::api;

fn taxonomy(id: u64, key: &str, label: &str) -> api::TaxonomyDto {
    api::TaxonomyDto {
        id,
        key: key.to_owned(),
        label: label.to_owned(),
        hierarchical: false,
        multiple: false,
    }
}
// SF13/#12: this 409's live trigger needs a page WHOSE OWN materialized path
// happens to collide with a NOT-YET-EXISTING tag's archive path — real but
// awkward to stage end-to-end (a nested page under a "tag"-slugged parent,
// then an inline-tag save naming exactly that child's slug). The parser
// itself is a pure function, covered directly here per the design ruling's
// stated fallback ("cover the code path with a unit test... say so
// explicitly") — `mark_rejected_staged_tag`'s own body is a single `Vec`
// iteration + slug compare, verified by reading rather than by a live 409.

#[test]
fn rejected_tag_slug_extracts_the_slug_from_the_real_server_message() {
    let msg = "the archive path \"tag/sea-glass\" is already used by a post or page";
    assert_eq!(rejected_tag_slug(msg).as_deref(), Some("sea-glass"));
}

#[test]
fn rejected_tag_slug_reads_a_slug_with_combining_marks_back_as_its_chip_slugifies() {
    // The server quotes the path literally (Debug would escape the virama), so the
    // slug read back is the one the chip's own name gives.
    let msg = "the archive path \"tag/हिन्दी\" is already used by a post or page";
    assert_eq!(rejected_tag_slug(msg), ferropress_core::slugify("हिन्दी"));
}

#[test]
fn rejected_tag_slug_handles_a_hierarchical_taxonomy_key_too() {
    // Not the tags-only inline path in practice, but the parser itself
    // doesn't assume a specific taxonomy key — only the trailing
    // slash-segment.
    let msg = "the archive path \"category/sea-stories\" is already used by a post or page";
    assert_eq!(rejected_tag_slug(msg).as_deref(), Some("sea-stories"));
}

#[test]
fn rejected_tag_slug_is_none_for_an_unrelated_message() {
    assert_eq!(rejected_tag_slug("term 5 does not exist"), None);
    assert_eq!(
        rejected_tag_slug("a sibling term with the slug \"x\" already exists"),
        None
    );
    assert_eq!(rejected_tag_slug(""), None);
}

// Review C4: `seed_terms` runs on EVERY document switch (`open_post`/
// `new_post`) and must invalidate any suggestion fetch still in flight
// for the PREVIOUS document — `load_suggestions` only guards against a
// slower response for the SAME document (`suggest_gen` unchanged), so a
// reseed that forgot to bump it would let a stale "myst" response for
// Post A silently populate (and be clickable into) Post B's Tags panel.
#[test]
fn seed_terms_bumps_suggest_gen_so_a_stale_fetch_cannot_attach_to_the_new_document() {
    let terms = TermsCtx::default();
    terms.suggest_gen.set(5);
    seed_terms(terms, &[]);
    assert_ne!(
        terms.suggest_gen.get(),
        5,
        "seed_terms must bump suggest_gen on every document switch"
    );
}

// Review C2: `load_vocab`'s idempotency guard reads `vocab_load ==
// Ready`, never the taxonomies Vec's emptiness — the fix depends on
// `VocabLoad`'s default NOT being `Ready` (else the guard would
// wrongly skip the very first-ever fetch) and on `Ready` being reachable
// only via a genuine successful load. This pins that invariant down so a
// future edit to the enum's `#[default]` fails a test, not silently
// reintroduces the never-fetched-vs-empty bug.
#[test]
fn vocab_load_default_is_not_ready() {
    assert_ne!(VocabLoad::default(), VocabLoad::Ready);
}

// Review C10/Q3(c): the raw server string must never reach an author
// verbatim — this is the ONE recognized shape that gets translated.
#[test]
fn multiple_cap_message_translates_the_exact_server_shape() {
    let taxonomies = vec![taxonomy(1, "category", "Categories")];
    let msg = multiple_cap_message(
        "taxonomy \"category\" accepts a single term per post; got 2",
        &taxonomies,
    );
    assert_eq!(
        msg.as_deref(),
        Some(
            "Only one category can be assigned to this post \u{2014} uncheck the extras and save again."
        )
    );
}

#[test]
fn multiple_cap_message_falls_back_to_one_for_an_unknown_taxonomy_key() {
    let msg = multiple_cap_message(
        "taxonomy \"mystery\" accepts a single term per post; got 3",
        &[],
    );
    assert_eq!(
        msg.as_deref(),
        Some(
            "Only one item can be assigned to this post \u{2014} uncheck the extras and save again."
        )
    );
}

#[test]
fn multiple_cap_message_is_none_for_an_unrelated_message() {
    assert_eq!(multiple_cap_message("term 5 does not exist", &[]), None);
    assert_eq!(
        multiple_cap_message(
            "the archive path \"tag/sea-glass\" is already used by a post or page",
            &[]
        ),
        None
    );
    assert_eq!(multiple_cap_message("", &[]), None);
}

fn term_ref(id: u64, name: &str) -> api::TermRefDto {
    api::TermRefDto {
        id,
        name: name.to_owned(),
        slug: name.to_lowercase(),
        taxonomy: "category".to_owned(),
    }
}

// The checklist row reports the state its control now shows, and the assignment is
// SET to it — never toggled. A toggle is what let the box and the assignment drift
// apart (the box showed the opposite): a repeated or late report must not flip it.
#[test]
fn a_checklist_row_sets_the_assignment_its_control_reports() {
    let terms = TermsCtx::default();
    set_term_assigned(terms, term_ref(5, "News"), true);
    assert!(terms.selected_ids.get().contains(&5));
    assert_eq!(
        terms
            .sidecar
            .get()
            .get(&5)
            .map(|t| t.name.clone())
            .as_deref(),
        Some("News")
    );
    assert_eq!(terms.live_announce.get(), "Added News");
    let after_first = terms.terms_gen.get();

    // The same report again changes nothing: still assigned, not dirtied again.
    set_term_assigned(terms, term_ref(5, "News"), true);
    assert!(terms.selected_ids.get().contains(&5));
    assert_eq!(terms.terms_gen.get(), after_first);

    set_term_assigned(terms, term_ref(5, "News"), false);
    assert!(!terms.selected_ids.get().contains(&5));
    assert_eq!(terms.live_announce.get(), "Removed News");
    assert_ne!(terms.terms_gen.get(), after_first);

    set_term_assigned(terms, term_ref(5, "News"), false);
    assert!(!terms.selected_ids.get().contains(&5));
}

// A category created from the panel is ticked only on the document it was asked
// for: `seed_terms` (every document switch) moves `document` on.
#[test]
fn seed_terms_marks_a_new_document() {
    let terms = TermsCtx::default();
    let before = terms.document.get();
    seed_terms(terms, &[]);
    assert_ne!(terms.document.get(), before);
}
