//! The flat-taxonomy tag token-input's keyboard and blur behaviour (B7/B8).
//!
//! Both are element events on the token-input itself (`onkeydown`/`onblur` in
//! `TaxonomyPanel`, rinch#1678/#2731), so they only ever see that one field's keys and
//! know its taxonomy from the closure, not from a DOM attribute. The logic is plain
//! Rust over [`TermsCtx`] signals, so it is unit-tested natively below.

use super::{TermsCtx, commit_tag_text};
use crate::api;

/// Which side of the assignment a Backspace-on-empty-buffer removes: the most
/// recently staged new chip for this taxonomy, else the highest-id assigned term
/// (a stable, if arbitrary, "most recent" proxy — assignment order isn't tracked).
/// `Copy`/`PartialEq` (review C12): a taxonomy's `backspace_selected` entry is
/// this same value, compared against the freshly-recomputed "last chip" on the
/// SECOND press to confirm it's still the same chip before removing it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum StagedOrAssigned {
    Staged(u64),
    Assigned(u64),
}

/// Handle one key pressed in `taxonomy`'s tag buffer. Returns whether the key was
/// consumed (rinch then prevents its default and stops it propagating); keys this
/// field doesn't own are left alone.
///
/// * Enter — accepts the active suggestion if one is highlighted, else commits the
///   whole typed buffer as a chip (comma-splitting it too, in case of a paste that
///   never fired `oninput`'s own scan).
/// * ArrowDown/ArrowUp — moves the active suggestion index (wraps at the ends);
///   not consumed when the suggestion list is empty.
/// * Backspace on an EMPTY buffer — two-step (Gutenberg behaviour): the first press
///   selects (highlights) the last chip, a second consecutive press removes it. This
///   is the keyboard route to chip removal; the chip's `×` is the pointer route.
/// * Escape — closes the suggestion list and KEEPS the buffer text (Escape must not
///   double as "discard what I typed"); not consumed when no list is open.
pub(in crate::app) fn tag_buffer_key(terms: TermsCtx, taxonomy: &str, key: &str) -> bool {
    // C12: any key OTHER than Backspace cancels a pending "chip selected for
    // removal" state (B7's two-step mandate is specifically Backspace-Backspace;
    // typing a character, committing via Enter, arrowing through suggestions, or
    // Escaping must never leave a stale selection that a LATER, unrelated
    // Backspace press could go on to remove).
    if key != "Backspace" {
        terms.backspace_selected.update(|m| {
            m.remove(taxonomy);
        });
    }
    match key {
        "Enter" => {
            enter(terms, taxonomy);
            true
        }
        "Backspace" => backspace(terms, taxonomy),
        "ArrowDown" | "ArrowUp" => arrow(terms, taxonomy, key == "ArrowDown"),
        "Escape" => {
            if !terms.suggestions.get().contains_key(taxonomy) {
                return false;
            }
            terms.suggestions.update(|m| {
                m.remove(taxonomy);
            });
            terms.suggest_active.update(|m| {
                m.remove(taxonomy);
            });
            // The buffer text is deliberately left untouched.
            true
        }
        _ => false,
    }
}

/// B8's blur leg: leaving `taxonomy`'s tag buffer commits any typed text as chips,
/// closes its suggestion list, and drops a pending Backspace selection.
pub(in crate::app) fn tag_buffer_blur(terms: TermsCtx, taxonomy: &str) {
    let buf = terms
        .tag_buffer
        .get()
        .get(taxonomy)
        .cloned()
        .unwrap_or_default();
    if !buf.trim().is_empty() {
        commit_tag_text(terms, taxonomy, &buf);
        terms.tag_buffer.update(|m| {
            m.remove(taxonomy);
        });
    }
    terms.suggestions.update(|m| {
        m.remove(taxonomy);
    });
    terms.suggest_active.update(|m| {
        m.remove(taxonomy);
    });
    // C12 hygiene: leaving the field entirely clears a pending "chip selected for
    // removal" too — coming back later and pressing Backspace again should always
    // start a fresh first press, never silently remove a chip the user selected in a
    // previous visit.
    terms.backspace_selected.update(|m| {
        m.remove(taxonomy);
    });
}

/// Enter: accept the highlighted suggestion, else commit the typed buffer; then
/// clear the buffer and close the list.
fn enter(terms: TermsCtx, taxonomy: &str) {
    let active = terms.suggest_active.get().get(taxonomy).copied();
    let picked = active.and_then(|i| {
        terms
            .suggestions
            .get()
            .get(taxonomy)
            .and_then(|list| list.get(i))
            .cloned()
    });
    match picked {
        Some(t) => {
            // C15/Q5: announce the accepted suggestion.
            terms.live_announce.set(format!("Added {}", t.name));
            terms.selected_ids.update(|s| {
                s.insert(t.id);
            });
            terms.sidecar.update(|m| {
                m.insert(
                    t.id,
                    api::TermRefDto {
                        id: t.id,
                        name: t.name,
                        slug: t.slug,
                        taxonomy: taxonomy.to_owned(),
                    },
                );
            });
            terms.terms_gen.update(|g| *g += 1);
        }
        None => {
            let buf = terms
                .tag_buffer
                .get()
                .get(taxonomy)
                .cloned()
                .unwrap_or_default();
            if !buf.trim().is_empty() {
                commit_tag_text(terms, taxonomy, &buf);
            }
        }
    }
    terms.tag_buffer.update(|m| {
        m.remove(taxonomy);
    });
    terms.suggestions.update(|m| {
        m.remove(taxonomy);
    });
    terms.suggest_active.update(|m| {
        m.remove(taxonomy);
    });
}

/// Backspace: only on an empty buffer (otherwise it edits the text as usual). The
/// first press selects the last chip; a second consecutive press on the SAME chip
/// removes it.
fn backspace(terms: TermsCtx, taxonomy: &str) -> bool {
    let empty = terms
        .tag_buffer
        .get()
        .get(taxonomy)
        .is_none_or(|b| b.is_empty());
    if !empty {
        return false;
    }
    let last = terms
        .staged
        .get()
        .iter()
        .rev()
        .find(|s| s.taxonomy == taxonomy)
        .map(|s| s.cid)
        .map(StagedOrAssigned::Staged)
        .or_else(|| {
            let selected = terms.selected_ids.get();
            terms
                .sidecar
                .get()
                .values()
                .filter(|t| t.taxonomy == taxonomy && selected.contains(&t.id))
                .map(|t| t.id)
                .max()
                .map(StagedOrAssigned::Assigned)
        });
    let Some(candidate) = last else {
        // Nothing left to select or remove — also clears any (now-stale, since its
        // chip is gone) prior selection, and leaves the key to the field.
        terms.backspace_selected.update(|m| {
            m.remove(taxonomy);
        });
        return false;
    };
    // Re-derived fresh above, never trusted stale: the second press removes only if
    // the candidate is still the chip the first press selected.
    let candidate_name = backspace_candidate_name(terms, candidate);
    let already_selected = terms.backspace_selected.get().get(taxonomy).copied();
    if already_selected == Some(candidate) {
        match candidate {
            StagedOrAssigned::Staged(cid) => {
                terms.staged.update(|v| v.retain(|s| s.cid != cid));
            }
            StagedOrAssigned::Assigned(id) => {
                terms.selected_ids.update(|s| {
                    s.remove(&id);
                });
            }
        }
        terms.terms_gen.update(|g| *g += 1);
        terms.backspace_selected.update(|m| {
            m.remove(taxonomy);
        });
        // C15/B7: the two-step's FINAL outcome.
        terms.live_announce.set(format!("Removed {candidate_name}"));
    } else {
        terms.backspace_selected.update(|m| {
            m.insert(taxonomy.to_owned(), candidate);
        });
        // C15/B7: the first press — "selected, not yet removed" is itself an outcome
        // the user needs confirmed before they commit to a second press.
        terms.live_announce.set(format!(
            "{candidate_name} selected \u{2014} press Backspace again to remove"
        ));
    }
    true
}

/// ArrowDown/ArrowUp: move the active suggestion, wrapping at the ends.
fn arrow(terms: TermsCtx, taxonomy: &str, down: bool) -> bool {
    let len = terms
        .suggestions
        .get()
        .get(taxonomy)
        .map(Vec::len)
        .unwrap_or(0);
    if len == 0 {
        return false;
    }
    let cur = terms.suggest_active.get().get(taxonomy).copied();
    let next = match (down, cur) {
        (true, None) => 0,
        (true, Some(i)) => (i + 1) % len,
        (false, None) => len - 1,
        (false, Some(i)) => (i + len - 1) % len,
    };
    terms.suggest_active.update(|m| {
        m.insert(taxonomy.to_owned(), next);
    });
    true
}

/// C15: the display name for a Backspace-selection candidate, for the live-region
/// announcement. Falls back to a generic word if the id has already fallen out of
/// both maps (it is re-derived from these same maps just before, so this is a
/// stale-announcement guard, not an expected path).
fn backspace_candidate_name(terms: TermsCtx, candidate: StagedOrAssigned) -> String {
    match candidate {
        StagedOrAssigned::Staged(cid) => terms
            .staged
            .get()
            .iter()
            .find(|s| s.cid == cid)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "the tag".to_owned()),
        StagedOrAssigned::Assigned(id) => terms
            .sidecar
            .get()
            .get(&id)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "the tag".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{StagedOrAssigned, tag_buffer_blur, tag_buffer_key};
    use crate::app::{StagedTag, TermsCtx, api};

    const TAGS: &str = "tag";

    fn term(id: u64, name: &str) -> api::TermDto {
        api::TermDto {
            id,
            slug: name.to_lowercase(),
            name: name.to_owned(),
            description: String::new(),
            parent: None,
            depth: 0,
            count: 0,
            rev: 0,
        }
    }

    fn assign(terms: TermsCtx, id: u64, name: &str) {
        terms.selected_ids.update(|s| {
            s.insert(id);
        });
        terms.sidecar.update(|m| {
            m.insert(
                id,
                api::TermRefDto {
                    id,
                    name: name.to_owned(),
                    slug: name.to_lowercase(),
                    taxonomy: TAGS.to_owned(),
                },
            );
        });
    }

    fn type_buffer(terms: TermsCtx, text: &str) {
        terms.tag_buffer.update(|m| {
            m.insert(TAGS.to_owned(), text.to_owned());
        });
    }

    fn show_suggestions(terms: TermsCtx, list: Vec<api::TermDto>) {
        terms.suggestions.update(|m| {
            m.insert(TAGS.to_owned(), list);
        });
    }

    fn staged_names(terms: TermsCtx) -> Vec<String> {
        terms.staged.get().into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn enter_commits_the_typed_buffer_comma_split_and_clears_it() {
        let terms = TermsCtx::default();
        type_buffer(terms, "rust, wasm");
        assert!(tag_buffer_key(terms, TAGS, "Enter"));
        assert_eq!(staged_names(terms), ["rust", "wasm"]);
        assert!(!terms.tag_buffer.get().contains_key(TAGS));
    }

    #[test]
    fn enter_accepts_the_highlighted_suggestion_instead_of_the_buffer() {
        let terms = TermsCtx::default();
        type_buffer(terms, "ru");
        show_suggestions(terms, vec![term(7, "Rust"), term(8, "Ruby")]);
        assert!(tag_buffer_key(terms, TAGS, "ArrowDown"));
        assert!(tag_buffer_key(terms, TAGS, "ArrowDown"));
        assert!(tag_buffer_key(terms, TAGS, "Enter"));
        assert!(terms.selected_ids.get().contains(&8));
        assert!(terms.staged.get().is_empty(), "the buffer is not staged");
        assert!(!terms.suggestions.get().contains_key(TAGS));
    }

    #[test]
    fn arrows_wrap_and_are_not_consumed_without_suggestions() {
        let terms = TermsCtx::default();
        assert!(!tag_buffer_key(terms, TAGS, "ArrowDown"));
        show_suggestions(terms, vec![term(1, "A"), term(2, "B")]);
        assert!(tag_buffer_key(terms, TAGS, "ArrowUp"));
        assert_eq!(terms.suggest_active.get().get(TAGS), Some(&1));
        assert!(tag_buffer_key(terms, TAGS, "ArrowDown"));
        assert_eq!(terms.suggest_active.get().get(TAGS), Some(&0));
    }

    #[test]
    fn backspace_on_empty_selects_then_removes_the_last_chip() {
        let terms = TermsCtx::default();
        assign(terms, 3, "Old");
        terms.staged.update(|v| {
            v.push(StagedTag {
                cid: 0,
                taxonomy: TAGS.to_owned(),
                name: "fresh".to_owned(),
                rejected: false,
            })
        });
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        assert_eq!(
            terms.backspace_selected.get().get(TAGS),
            Some(&StagedOrAssigned::Staged(0))
        );
        assert_eq!(
            staged_names(terms),
            ["fresh"],
            "first press removes nothing"
        );
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        assert!(terms.staged.get().is_empty());
        // Then the assigned chip, again in two presses.
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        assert!(terms.selected_ids.get().contains(&3));
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        assert!(!terms.selected_ids.get().contains(&3));
    }

    // The sidecar keeps display info for a term after its chip's `×` unassigns it;
    // Backspace must not select that invisible chip.
    #[test]
    fn backspace_skips_a_term_no_longer_assigned() {
        let terms = TermsCtx::default();
        assign(terms, 3, "Kept");
        assign(terms, 9, "Removed");
        terms.selected_ids.update(|s| {
            s.remove(&9);
        });
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        assert_eq!(
            terms.backspace_selected.get().get(TAGS),
            Some(&StagedOrAssigned::Assigned(3))
        );
    }

    #[test]
    fn backspace_with_text_is_left_to_the_field() {
        let terms = TermsCtx::default();
        assign(terms, 3, "Old");
        type_buffer(terms, "x");
        assert!(!tag_buffer_key(terms, TAGS, "Backspace"));
        assert!(terms.backspace_selected.get().is_empty());
    }

    #[test]
    fn any_other_key_cancels_a_pending_backspace_selection() {
        let terms = TermsCtx::default();
        assign(terms, 3, "Old");
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        assert!(!tag_buffer_key(terms, TAGS, "a"));
        assert!(terms.backspace_selected.get().is_empty());
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        assert!(
            terms.selected_ids.get().contains(&3),
            "a fresh first press after the cancel only selects"
        );
    }

    #[test]
    fn escape_closes_suggestions_but_keeps_the_buffer() {
        let terms = TermsCtx::default();
        assert!(!tag_buffer_key(terms, TAGS, "Escape"));
        type_buffer(terms, "ru");
        show_suggestions(terms, vec![term(7, "Rust")]);
        assert!(tag_buffer_key(terms, TAGS, "Escape"));
        assert!(!terms.suggestions.get().contains_key(TAGS));
        assert_eq!(
            terms.tag_buffer.get().get(TAGS).map(String::as_str),
            Some("ru")
        );
    }

    #[test]
    fn blur_commits_the_buffer_and_clears_transient_state() {
        let terms = TermsCtx::default();
        assign(terms, 3, "Old");
        assert!(tag_buffer_key(terms, TAGS, "Backspace"));
        type_buffer(terms, "late");
        show_suggestions(terms, vec![term(7, "Rust")]);
        tag_buffer_blur(terms, TAGS);
        assert_eq!(staged_names(terms), ["late"]);
        assert!(!terms.tag_buffer.get().contains_key(TAGS));
        assert!(!terms.suggestions.get().contains_key(TAGS));
        assert!(terms.backspace_selected.get().is_empty());
    }
}
