//! The open document's term assignment: committing typed tags, seeding it when a
//! document opens, and reseeding it from a save's authoritative response.

use std::collections::{HashMap, HashSet};

use rinch::prelude::*;

use super::view_model::{is_reserved_term_slug, singularize};
use super::{StagedTag, TermsCtx};
use crate::api;
use crate::app::EntityKind;
use crate::app::terms_list::taxonomy_label;

/// Commit one tag-buffer SEGMENT (already comma-split) as a chip: a match against
/// the taxonomy's current (already server-fetched) suggestion list, by the server's
/// own rule ([`ferropress_core::reusable_term`]), reuses that term's REAL id (SF2 —
/// never a staged/dashed chip for something that already exists); anything else
/// stages a new chip, deduped case-insensitively by slug against what's already
/// staged (B9). Silently no-ops when `raw` slugifies to nothing (a stray comma, or
/// an all-symbol scrap) — that is normal typing noise here, not the save-blocking
/// condition (see [`commit_buffers_for_save`]).
pub(in crate::app) fn commit_one_tag(terms: TermsCtx, taxonomy: &str, raw: &str) {
    let Some(slug) = ferropress_core::slugify(raw) else {
        return;
    };
    // The server's own reuse rule (`reusable_term`: stored slug first, else the
    // same name), over the root terms it would consider.
    let reuse = terms.suggestions.get().get(taxonomy).and_then(|list| {
        let id = ferropress_core::reusable_term(
            raw.trim(),
            &slug,
            list.iter()
                .filter(|t| t.parent.is_none())
                .map(|t| (t.id, t.slug.as_str(), t.name.as_str())),
        )?;
        list.iter().find(|t| t.id == id).cloned()
    });
    match reuse {
        Some(t) => {
            // C15/Q5: an EXISTING term reused verbatim — announce it plainly,
            // matching the checklist checkbox's own "Added X" wording.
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
        }
        None => {
            let already_staged = terms.staged.get().iter().any(|s| {
                s.taxonomy == taxonomy
                    && ferropress_core::slugify(&s.name).as_deref() == Some(slug.as_str())
            });
            if !already_staged {
                let cid = terms.next_staged_cid.get();
                terms.next_staged_cid.set(cid + 1);
                let name = raw.trim().to_owned();
                // C15/Q5: the ruling's own quoted example wording —
                // distinct from "Added X" since nothing exists server-side
                // yet.
                terms
                    .live_announce
                    .set(format!("New tag {name} will be created when you save."));
                terms.staged.update(|v| {
                    v.push(StagedTag {
                        cid,
                        taxonomy: taxonomy.to_owned(),
                        name,
                        rejected: false,
                    })
                });
            }
        }
    }
    terms.terms_gen.update(|g| *g += 1);
}

/// Comma-splits `text` and commits each segment through [`commit_one_tag`] — the
/// B7(i) live-typing path (`oninput` scans the buffer for `,`) and the shared tail
/// of an Enter/blur/save commit alike.
pub(in crate::app) fn commit_tag_text(terms: TermsCtx, taxonomy: &str, text: &str) {
    for segment in text.split(',') {
        commit_one_tag(terms, taxonomy, segment.trim());
    }
}

/// Leaving the post/page editor (its back button or the nav). B8: the panel is
/// about to be torn down — best-effort-commit any uncommitted tag text so it
/// isn't silently discarded (unlike Save, leaving never BLOCKS on an invalid
/// buffer: the user is abandoning the edit, not persisting it).
pub(in crate::app) fn before_leaving_editor(kind: Signal<EntityKind>, terms: TermsCtx) {
    if matches!(kind.get(), EntityKind::Post) {
        let _ = commit_buffers_for_save(terms);
    }
}

/// B8: commit EVERY taxonomy's uncommitted tag buffer before a save/preview
/// snapshot (or before a view switch tears the panel down) — the same path an
/// in-progress Enter would take, so unsent text is never silently discarded. First
/// validates every non-empty buffer (must slugify to something, must not land on a
/// reserved term slug); on the FIRST failure, returns its message and commits
/// NOTHING (so a later-failing buffer can't have already mutated `staged` by the
/// time the caller aborts the save). Only once every buffer passes does it actually
/// commit them all and clear.
pub(in crate::app) fn commit_buffers_for_save(terms: TermsCtx) -> Result<(), String> {
    let buffers = terms.tag_buffer.get();
    for text in buffers.values() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        match ferropress_core::slugify(trimmed) {
            None => {
                return Err(format!(
                    "\u{201C}{trimmed}\u{201D} isn't a usable tag \u{2014} clear it or finish typing before saving."
                ));
            }
            Some(slug) if is_reserved_term_slug(&slug) => {
                return Err(format!(
                    "\u{201C}{trimmed}\u{201D} can't be used as a tag name \u{2014} clear it or finish typing before saving."
                ));
            }
            Some(_) => {}
        }
    }
    for (taxonomy, text) in buffers {
        if !text.trim().is_empty() {
            commit_tag_text(terms, &taxonomy, &text);
        }
    }
    terms.tag_buffer.set(HashMap::new());
    Ok(())
}

/// The B6 post-save reseed: applies the server's AUTHORITATIVE term list after a
/// save/preview/create completes (the caller has already dropped a STALE response —
/// a different document now open — before calling this). When `terms_gen_moved` is
/// true (the user ticked another box or committed another chip while the request was
/// in flight): MERGE — union the response's real ids into the live selection (a
/// concurrent uncheck during the flight is preserved, since this only ADDS) and drop
/// only the staged entries that were PART OF THIS SAVE (`sent_staged`) and whose slug
/// the response confirms is now real, leaving anything typed during the flight
/// alone. Otherwise (the common case, no interleaved edit): reseed wholesale from the
/// response. Either way, `sidecar`/`terms_snapshot` always become the response's own
/// (they describe "what IS assigned now", never a merge target).
pub(in crate::app) fn reseed_terms(
    terms: TermsCtx,
    terms_gen_moved: bool,
    sent_staged: &[StagedTag],
    resp: &[api::TermRefDto],
) {
    let resp_ids: HashSet<u64> = resp.iter().map(|t| t.id).collect();
    // Every slug a sent chip may have resolved to: each term's name slug, and its
    // stored slug (the server's reuse rule matches that first).
    let resp_slugs: HashSet<String> = resp
        .iter()
        .flat_map(|t| {
            ferropress_core::slugify(&t.name)
                .into_iter()
                .chain([t.slug.clone()])
        })
        .collect();
    if terms_gen_moved {
        terms.selected_ids.update(|s| {
            s.extend(resp_ids.iter().copied());
        });
        let sent_cids: HashSet<u64> = sent_staged.iter().map(|s| s.cid).collect();
        terms.staged.update(|v| {
            v.retain(|t| {
                !sent_cids.contains(&t.cid)
                    || !ferropress_core::slugify(&t.name)
                        .is_some_and(|slug| resp_slugs.contains(&slug))
            });
        });
    } else {
        terms.selected_ids.set(resp_ids.clone());
        let sent_cids: HashSet<u64> = sent_staged.iter().map(|s| s.cid).collect();
        terms
            .staged
            .update(|v| v.retain(|t| !sent_cids.contains(&t.cid)));
    }
    terms.sidecar.update(|m| {
        for t in resp {
            m.insert(t.id, t.clone());
        }
    });
    terms.terms_snapshot.set(resp_ids.into_iter().collect());
    terms.missing_term_notice.set(None);
}

/// Review C10/Q3(c): translates the server's per-taxonomy `multiple=false` cap 400
/// (`ferropress-http::admin::posts::check_multiple_cap`: `taxonomy "{key}" accepts a
/// single term per post; got {members}`) into human copy — an author must never see
/// that raw string verbatim. `None` when `message` isn't this shape (surfaces
/// verbatim, same as any other unrecognized failure). Unreachable today with the
/// tooling this repo ships (no taxonomy is ever created `multiple: false`), but the
/// design ruling frames this as forward-looking, not something to skip because it
/// can't be exercised yet.
pub(in crate::app) fn multiple_cap_message(
    message: &str,
    taxonomies: &[api::TaxonomyDto],
) -> Option<String> {
    let rest = message.strip_prefix("taxonomy \"")?;
    let (key, rest) = rest.split_once('"')?;
    if !rest.starts_with(" accepts a single term per post; got ") {
        return None;
    }
    let label = taxonomy_label(taxonomies, key);
    let noun = {
        let s = singularize(&label);
        if s.is_empty() { "item".to_owned() } else { s }
    };
    Some(format!(
        "Only one {noun} can be assigned to this post \u{2014} uncheck the extras and save again."
    ))
}

/// Extracts the term id from the server's `"term {id} does not exist"` 400 (B10b) —
/// the ONE error shape this needs to recognize to offer the removed-it-for-you
/// recovery. Any other message (including the sibling "term {id} has no taxonomy" —
/// genuinely corrupt data with no client-side fix) surfaces verbatim, no special
/// handling.
pub(in crate::app) fn missing_term_id(message: &str) -> Option<u64> {
    message
        .strip_prefix("term ")
        .and_then(|rest| rest.strip_suffix(" does not exist"))
        .and_then(|id_str| id_str.parse().ok())
}

/// SF13: the inline-tag archive-path 409 (`ferropress-http::admin::posts::plan_terms`,
/// `the archive path "{taxonomy}/{slug}" is already used by a post or page`) names
/// the offending SLUG — extract it so the failure can be mapped back to ONE staged
/// chip and marked rejected in place, distinct from `missing_term_id`'s "term N does
/// not exist" shape (a different failure entirely: this one names a slug, that one
/// an id).
pub(in crate::app) fn rejected_tag_slug(message: &str) -> Option<String> {
    let rest = message.strip_prefix("the archive path \"")?;
    let path = rest.split('"').next()?;
    path.rsplit_once('/').map(|(_, slug)| slug.to_owned())
}

/// Apply `rejected_tag_slug`'s result: mark the ONE staged chip whose slugified name
/// matches as rejected (SF13 — "never a global message plus N indistinguishable
/// chips"), leaving every other staged chip untouched so a retry doesn't have to
/// re-type them. A no-op when the message doesn't name this shape of failure, or
/// names a slug no currently-staged chip produces (already resolved/removed).
pub(in crate::app) fn mark_rejected_staged_tag(terms: TermsCtx, message: &str) {
    let Some(slug) = rejected_tag_slug(message) else {
        return;
    };
    terms.staged.update(|v| {
        for s in v.iter_mut() {
            if ferropress_core::slugify(&s.name).as_deref() == Some(slug.as_str()) {
                s.rejected = true;
            }
        }
    });
}

/// Reset `terms`' per-document assignment half from an authoritative term list — the
/// SAME seeding [`open_post`] uses on load and [`new_post`] uses to go blank
/// (`terms: &[]`). Clears every staged/filter/buffer/suggestion signal too: none of
/// that transient UI state can belong to whatever document was open a moment ago.
pub(in crate::app) fn seed_terms(terms: TermsCtx, seed: &[api::TermRefDto]) {
    terms
        .selected_ids
        .set(seed.iter().map(|t| t.id).collect::<HashSet<u64>>());
    terms.sidecar.set(
        seed.iter()
            .map(|t| (t.id, t.clone()))
            .collect::<HashMap<u64, api::TermRefDto>>(),
    );
    terms
        .terms_snapshot
        .set(seed.iter().map(|t| t.id).collect());
    terms.staged.set(Vec::new());
    terms.tag_buffer.set(HashMap::new());
    terms.checklist_filter.set(HashMap::new());
    terms.suggestions.set(HashMap::new());
    terms.suggest_active.set(HashMap::new());
    terms.missing_term_notice.set(None);
    // Found live while verifying C4's own fix (a genuine, if narrower, sibling
    // of the same bug class — cross-document transient-state leakage):
    // `backspace_selected` (C12) is keyed by TAXONOMY, not by document, so a
    // chip "selected" (first Backspace press, not yet removed) on the post
    // being navigated AWAY from would otherwise survive into the new
    // document. Since a candidate is re-validated fresh against THIS
    // document's own `staged`/`sidecar` before acting, this can't silently
    // remove the WRONG term in general — except a term id is a server-global
    // identity, so if the new document's own last-assigned term HAPPENS to
    // share the same id (the same popular tag assigned to both posts, an
    // entirely realistic case), a single Backspace press here would read as
    // "already selected" and remove it immediately — a real one-press
    // surprise removal, not merely a stale highlight.
    terms.backspace_selected.set(HashMap::new());
    // Same reasoning, lower stakes but still wrong: `live_announce` (C15) is
    // the shared live-region text — without resetting it, an announcement
    // set on the OLD document (e.g. via B8's commit-on-blur firing during
    // this very navigation) reads out an action for a document that is no
    // longer open, to whoever is listening on the NEW one.
    terms.live_announce.set(String::new());
    terms.terms_gen.update(|g| *g += 1);
    terms.document.update(|d| *d += 1);
    // C4 fix: `load_suggestions` only guards a fetch against a SLOWER/OUT-OF-
    // ORDER response for the SAME document (`suggest_gen`) — it has no way to
    // know the document itself changed underneath it. Without this bump, a
    // suggestion fetch started on the post being navigated AWAY from can land
    // after this reseed and silently repopulate (and be clickable into) the
    // NEW document's Tags panel, attaching a term nobody typed here to the
    // wrong post. Bumping here — on every document switch, not just every
    // keystroke — invalidates any such in-flight fetch immediately.
    terms.suggest_gen.update(|g| *g += 1);
}

/// Assign (`assigned`) or unassign one term, as a checklist row's control now
/// shows it. It SETS the state the control reports rather than toggling: a toggle
/// inverts whenever the control and the state disagree, or one change reaches the
/// handler twice — the checkbox desync this replaced. A no-op when the term is
/// already in that state (nothing to announce, nothing dirty).
pub(in crate::app) fn set_term_assigned(terms: TermsCtx, term: api::TermRefDto, assigned: bool) {
    let id = term.id;
    let mut changed = false;
    terms.selected_ids.update(|s| {
        changed = if assigned {
            s.insert(id)
        } else {
            s.remove(&id)
        };
    });
    if !changed {
        return;
    }
    let name = term.name.clone();
    if assigned {
        terms.sidecar.update(|m| {
            m.insert(id, term);
        });
    }
    terms.terms_gen.update(|g| *g += 1);
    // C15/Q5: announce the outcome.
    terms.live_announce.set(if assigned {
        format!("Added {name}")
    } else {
        format!("Removed {name}")
    });
}
