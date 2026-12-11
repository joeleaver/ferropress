//! Fetching the taxonomy vocabulary the panels render, and the tag field's live
//! suggestions.

use std::collections::{HashMap, HashSet};

use wasm_bindgen_futures::spawn_local;

use super::{TermsCtx, VocabLoad};
use crate::api;
use crate::app::AuthCtx;

/// that turns out to have already become real (a partial `apply_terms` failure can
/// leave an earlier tag created-but-unassigned) re-renders solid on the next load,
/// and View::Terms (S3) shows the truth. Resets `vocab_load` back to its
/// never-fetched default (C2's fix — see `load_vocab`'s guard) — the SAME signal
/// `load_vocab`'s idempotency check now reads — so the very next call
/// (`open_post`/`new_post`/`open_posts_list`) re-fetches for real, not a no-op.
/// (`taxonomies`/`hierarchical_terms` are cleared too, purely so a panel rendered
/// between this call and the immediately-following `load_vocab` never shows a
/// stale vocabulary; `vocab_load` alone is what the guard reads.)
pub(in crate::app) fn invalidate_vocab(terms: TermsCtx) {
    terms.taxonomies.set(Vec::new());
    terms.hierarchical_terms.set(HashMap::new());
    terms.vocab_load.set(VocabLoad::default());
}

/// Fetch every HIERARCHICAL taxonomy's full term tree (`?counts=0`) for a given
/// taxonomy list — the one place this loop is written, shared by `load_vocab`'s
/// own fetch and `open_terms_view`'s (review C3: two independently-written
/// producers of `taxonomies`/`hierarchical_terms` is exactly what let one of them
/// forget to populate the second field — never again duplicate this loop).
pub(in crate::app) async fn fetch_hierarchical_trees(
    taxonomies: &[api::TaxonomyDto],
) -> Result<HashMap<String, Vec<api::TermDto>>, api::ApiError> {
    let mut trees: HashMap<String, Vec<api::TermDto>> = HashMap::new();
    for tax in taxonomies.iter().filter(|t| t.hierarchical) {
        let resp = api::list_terms(&tax.key, false, None, None).await?;
        trees.insert(tax.key.clone(), resp.terms);
    }
    Ok(trees)
}

/// Fetch the shared taxonomy vocabulary into `terms`: every taxonomy, plus each
/// HIERARCHICAL one's full term tree (`?counts=0` — the panels never show the live
/// count). Idempotent (skips when already loaded OR already loading — the
/// `load_templates` discipline, widened with a Loading check since this fires from
/// three independent entry points) and `vocab_gen`-guarded against a slow response
/// racing a later call. Fired from `open_posts_list` and idempotently from
/// `open_post`/`new_post` (Q2) — eager, not lazy-on-panel-expand, so the
/// always-visible checklist never races its own seed. A FLAT taxonomy's terms are
/// deliberately never bulk-loaded here (see [`TermsCtx::hierarchical_terms`]).
/// SF17: after ANY failed save, invalidate the shared vocabulary so a staged chip
pub(in crate::app) fn load_vocab(terms: TermsCtx, auth: AuthCtx) {
    // C2 fix: guard on `vocab_load == Ready`, NOT `taxonomies.get().is_empty()`.
    // The Vec-emptiness guard collapsed "never fetched" with "fetched and
    // genuinely empty" (a real, reachable state — SF3's zero-taxonomies bootstrap
    // case): a successful-but-empty fetch left `taxonomies` exactly as it
    // started, so the OLD guard never engaged and every later call site
    // (`open_post`/`new_post`/`open_posts_list`/`open_picker`) re-issued the
    // fetch from scratch, flashing the panel to "Loading…" and back on every
    // single post open for the rest of the session. `VocabLoad::Ready` is set
    // ONLY on a genuine success (empty or not) and is never the signal's default
    // (`Loading` is), so this guard correctly lets the very FIRST-EVER call
    // through, correctly short-circuits every call after a real success, and
    // correctly ALLOWS A RETRY after a failure (`Error` is not `Ready` either) —
    // `invalidate_vocab` resets this same field for exactly this reason.
    if terms.vocab_load.get() == VocabLoad::Ready {
        return;
    }
    terms.vocab_load.set(VocabLoad::Loading);
    fetch_vocab(terms, auth);
}

/// Re-fetch the vocabulary after this editor itself changed it (a category added
/// from the panel), WITHOUT dropping back to "Loading…": the checklist keeps showing
/// what it has until the fresh copy lands. It also supersedes any load already in
/// flight, which may have been answered before the change.
pub(in crate::app) fn refresh_vocab(terms: TermsCtx, auth: AuthCtx) {
    fetch_vocab(terms, auth);
}

/// One vocabulary fetch: every taxonomy plus each hierarchical one's tree, applied
/// only if no later fetch started meanwhile (`vocab_gen`). A failure marks the load
/// failed unless a vocabulary is already showing, which is then kept as it is.
fn fetch_vocab(terms: TermsCtx, auth: AuthCtx) {
    let load_gen = terms.vocab_gen.get() + 1;
    terms.vocab_gen.set(load_gen);
    let failed = move || {
        if terms.vocab_gen.get() == load_gen && terms.vocab_load.get() != VocabLoad::Ready {
            terms.vocab_load.set(VocabLoad::Error);
        }
    };
    spawn_local(async move {
        let taxonomies = match api::list_taxonomies().await {
            Ok(v) => v,
            Err(api::ApiError::Unauthorized) => {
                auth.session_expired();
                return;
            }
            Err(api::ApiError::Message(_)) => {
                failed();
                return;
            }
        };
        let trees = match fetch_hierarchical_trees(&taxonomies).await {
            Ok(t) => t,
            Err(api::ApiError::Unauthorized) => {
                auth.session_expired();
                return;
            }
            Err(api::ApiError::Message(_)) => {
                failed();
                return;
            }
        };
        // A later fetch (e.g. a fast Posts-list -> new-post sequence) already
        // superseded this one — never let a slow response win.
        if terms.vocab_gen.get() != load_gen {
            return;
        }
        terms.taxonomies.set(taxonomies);
        terms.hierarchical_terms.set(trees);
        terms.vocab_load.set(VocabLoad::Ready);
    });
}

/// Fetch bounded tag suggestions for `taxonomy`'s current buffer text (Q5's combobox
/// contract; B2c's `q`+`limit` — never the whole tag vocabulary). An empty buffer
/// clears the suggestion list outright rather than fetching (matches the mockup's
/// "no matching entry -> no list at all" rule at the boundary). Guarded by
/// `suggest_gen` against a slow/out-of-order response, not a timer — a fast typist's
/// intermediate keystrokes each fire a request, but only the LAST one's response is
/// ever applied.
pub(in crate::app) fn load_suggestions(
    terms: TermsCtx,
    taxonomy: String,
    buffer: String,
    auth: AuthCtx,
) {
    let needle = buffer.trim().to_owned();
    if needle.is_empty() {
        terms.suggestions.update(|m| {
            m.remove(&taxonomy);
        });
        terms.suggest_active.update(|m| {
            m.remove(&taxonomy);
        });
        return;
    }
    let fetch_gen = terms.suggest_gen.get() + 1;
    terms.suggest_gen.set(fetch_gen);
    let tax_key = taxonomy;
    spawn_local(async move {
        match api::list_terms(&tax_key, false, Some(&needle), Some(8)).await {
            Ok(resp) => {
                if terms.suggest_gen.get() != fetch_gen {
                    return;
                }
                // A comma-commit can race this SAME fetch and stage a chip
                // for a term that, per THIS response, already exists — the
                // server's own reuse-vs-create decision (`apply_terms`'s
                // DECIDE step, re-read fresh under `taxonomy_lock` at save
                // time) already reuses it regardless, so this is cosmetic,
                // never data-lossy; but a chip lying "will be created" about
                // a term that already exists is worth correcting the
                // instant we learn better, not just at reseed-after-save.
                // Each staged chip is matched by `commit_one_tag`'s own rule —
                // the server's `reusable_term` over this response's root terms
                // (stored slug first, else the same name) —
                // so the promotion names the term the save would reuse.
                let staged_now = terms.staged.get();
                let mut promoted_cids: HashSet<u64> = HashSet::new();
                let mut promoted: Vec<&api::TermDto> = Vec::new();
                for s in staged_now.iter().filter(|s| s.taxonomy == tax_key) {
                    let Some(s_slug) = ferropress_core::slugify(&s.name) else {
                        continue;
                    };
                    let Some(id) = ferropress_core::reusable_term(
                        &s.name,
                        &s_slug,
                        resp.terms
                            .iter()
                            .filter(|t| t.parent.is_none())
                            .map(|t| (t.id, t.slug.as_str(), t.name.as_str())),
                    ) else {
                        continue;
                    };
                    promoted_cids.insert(s.cid);
                    if let Some(t) = resp.terms.iter().find(|t| t.id == id)
                        && !promoted.iter().any(|p| p.id == id)
                    {
                        promoted.push(t);
                    }
                }
                if !promoted_cids.is_empty() {
                    terms
                        .staged
                        .update(|v| v.retain(|s| !promoted_cids.contains(&s.cid)));
                    terms.selected_ids.update(|sel| {
                        sel.extend(promoted.iter().map(|t| t.id));
                    });
                    terms.sidecar.update(|m| {
                        for t in &promoted {
                            m.insert(
                                t.id,
                                api::TermRefDto {
                                    id: t.id,
                                    name: t.name.clone(),
                                    slug: t.slug.clone(),
                                    taxonomy: tax_key.clone(),
                                },
                            );
                        }
                    });
                    terms.terms_gen.update(|g| *g += 1);
                }
                terms.suggestions.update(|m| {
                    m.insert(tax_key.clone(), resp.terms);
                });
                terms.suggest_active.update(|m| {
                    m.remove(&tax_key);
                });
            }
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => {
                if terms.suggest_gen.get() == fetch_gen {
                    terms.suggestions.update(|m| {
                        m.remove(&tax_key);
                    });
                }
            }
        }
    });
}
