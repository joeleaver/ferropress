//! The term editor (`View::TermEditor`): creating, editing and deleting one
//! category, tag or custom-taxonomy term. Taxonomy MANAGEMENT, a separate
//! surface from `TaxonomyPanel` (the post editor's assignment checklist and
//! tags). SF14e: every visible string comes from `TaxonomyDto.label`, never
//! the literal "Term"/"Terms".

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::term_form::{TERM_SLUG_FIELD_ID, term_fields};
use super::terms_list::{TERMS_HEADING_ID, load_term_list, open_terms_view, taxonomy_label};
use super::{
    TermsViewCtx, View, api, confirm, focus_field, invalidate_vocab, load_vocab, singularize,
};

/// Whether the taxonomy currently open in the editor is hierarchical — gates
/// the Parent field (SF10: a flat taxonomy's terms have none).
pub(super) fn term_editor_taxonomy_hierarchical(tv: TermsViewCtx) -> bool {
    let key = tv.edit_taxonomy.get();
    tv.terms
        .taxonomies
        .get()
        .iter()
        .any(|t| t.key == key && t.hierarchical)
}

/// Open the create form for the currently active taxonomy (SF11: CREATE mode
/// — an empty slug field with the "auto from name" placeholder).
pub(super) fn new_term_editor(tv: TermsViewCtx) {
    tv.notice.set(String::new());
    tv.edit_id.set(None);
    tv.edit_taxonomy.set(tv.active_taxonomy.get());
    tv.edit_name.set(String::new());
    tv.edit_slug.set(String::new());
    tv.edit_description.set(String::new());
    tv.edit_parent.set(None);
    tv.edit_rev.set(0);
    tv.dirty.set(false);
    tv.begin_visit();
    tv.view.set(View::TermEditor);
}

/// Open the edit form for one existing term, looked up fresh from the loaded
/// list by id (SF11: EDIT mode — the slug field is pre-filled + controlled,
/// never re-derived from a changed name).
pub(super) fn open_term_editor_by_id(tv: TermsViewCtx, id: u64) {
    let Some(term) = tv.list.get().into_iter().find(|t| t.id == id) else {
        return;
    };
    tv.notice.set(String::new());
    tv.edit_id.set(Some(term.id));
    tv.edit_taxonomy.set(tv.active_taxonomy.get());
    tv.edit_name.set(term.name);
    tv.edit_slug.set(term.slug);
    tv.edit_description.set(term.description);
    tv.edit_parent.set(term.parent);
    tv.edit_rev.set(term.rev);
    tv.dirty.set(false);
    tv.begin_visit();
    tv.view.set(View::TermEditor);
}

/// Leave the term editor, confirming first if there are unsaved changes
/// (mirrors `leave_menu_editor`) — a full reload of the Categories cabinet.
fn leave_term_editor(tv: TermsViewCtx) {
    if term_editor_may_leave(tv) {
        open_terms_view(tv);
    }
}

/// The term editor's leave guard, shared by its back button and the nav: an
/// unsaved term asks first. `true` (and the form no longer dirty) means leave.
pub(super) fn term_editor_may_leave(tv: TermsViewCtx) -> bool {
    if tv.dirty.get() {
        // SF14e: the noun names the taxonomy actually being edited (a Tag
        // form must not say "category").
        let noun = singularize(&taxonomy_label(
            &tv.terms.taxonomies.get(),
            &tv.edit_taxonomy.get(),
        ));
        let noun = if noun.is_empty() {
            "item".to_owned()
        } else {
            noun
        };
        if !confirm(&format!(
            "Leave without saving? Your changes to this {noun} will be lost."
        )) {
            return false;
        }
    }
    tv.dirty.set(false);
    true
}

/// Save the create/edit form. SF11: CREATE derives the slug server-side when
/// the field is empty; EDIT always sends the field's live value — an edit's
/// empty slug means "keep the stored slug" server-side (`update_term`'s own
/// doc comment), so a cleared field would silently NOT do what it visually
/// shows and is refused client-side instead. SF12: an edit echoes the loaded
/// `rev` as `expected_rev`, so a save that lost a race with another session's
/// edit 409s instead of silently reverting it. SF13: a sibling-slug 409 moves
/// focus to the Slug field (a string match on the server's own message text —
/// the only signal a `{ error }` string body gives the client).
fn save_term(tv: TermsViewCtx) {
    if tv.saving.get() {
        return;
    }
    let name = tv.edit_name.get();
    if name.trim().is_empty() {
        tv.notice.set("A name is required.".to_owned());
        return;
    }
    let id = tv.edit_id.get();
    let slug_trimmed = tv.edit_slug.get().trim().to_owned();
    if id.is_some() && slug_trimmed.is_empty() {
        tv.notice.set("A slug is required.".to_owned());
        focus_field(TERM_SLUG_FIELD_ID);
        return;
    }
    let slug_arg = if slug_trimmed.is_empty() {
        None
    } else {
        Some(slug_trimmed)
    };
    let taxonomy = tv.edit_taxonomy.get();
    let description = tv.edit_description.get();
    let parent = tv.edit_parent.get();
    let expected_rev = id.map(|_| tv.edit_rev.get());
    let visit = tv.visit.get();
    tv.notice.set(String::new());
    tv.saving.set(true);
    spawn_local(async move {
        let result = match id {
            Some(id) => {
                api::update_term(
                    id,
                    &name,
                    slug_arg.as_deref(),
                    &description,
                    parent,
                    expected_rev,
                )
                .await
            }
            None => {
                api::create_term(&taxonomy, &name, slug_arg.as_deref(), &description, parent).await
            }
        };
        tv.saving.set(false);
        match result {
            Ok(_) => {
                // `invalidate_vocab` blanks the SAME shared `taxonomies` cache
                // the term screen and the nav read (Q2) — it exists so the
                // post editor's checklist re-fetches on its NEXT open, but
                // the screens showing now need it repopulated right away,
                // not left empty until some unrelated code path happens to
                // call `load_vocab`. `load_vocab` is the one function that
                // refills both `taxonomies` and `hierarchical_terms`
                // together (they share one fetch), so fire it immediately
                // rather than duplicating its fetch.
                invalidate_vocab(tv.terms);
                load_vocab(tv.terms, tv.auth);
                if !tv.on_visit(visit) {
                    // The user left this form while it saved: stay where
                    // they went (refreshing the term list if that's it).
                    refresh_terms_if_showing(tv).await;
                    return;
                }
                tv.dirty.set(false);
                tv.view.set(View::Terms);
                let key = tv.active_taxonomy.get();
                load_term_list(tv, key).await;
                focus_field(TERMS_HEADING_ID);
                tv.toast.set(true);
                TimeoutFuture::new(1600).await;
                tv.toast.set(false);
            }
            Err(api::ApiError::Unauthorized) => tv.auth.session_expired(),
            // A failure for a form the user has since left is dropped: its
            // message would land on an unrelated screen.
            Err(api::ApiError::Message(_)) if !tv.on_visit(visit) => {}
            Err(api::ApiError::Message(e)) => {
                if e.to_lowercase().contains("slug") {
                    focus_field(TERM_SLUG_FIELD_ID);
                }
                tv.notice.set(e);
                // C9/SF10: a re-parent 400/409 must "surface verbatim AND
                // trigger a term-list reload before retry" — without this,
                // the Parent <select>'s option set (and, if the user backs
                // out to Delete instead, the blast-radius child-count/
                // destination text) stays frozen at whatever `tv.list` was
                // when the form opened, through any number of failed
                // retries, silently inviting a re-pick of the same stale
                // (now-invalid) option. Stays ON TermEditor — never the
                // success path's `view.set(View::Terms)` navigation — a
                // background reload of the SAME taxonomy's list.
                let key = tv.edit_taxonomy.get();
                load_term_list(tv, key).await;
            }
        }
    });
}

/// Delete one term (SF9): a native `confirm()` naming the REAL blast radius —
/// its direct children's new parent (WP's own `wp_delete_term` re-homing: they
/// move under the deleted term's OWN parent, or become top-level; there is no
/// "Uncategorized" fallback here) and that posts in it lose the category
/// outright (never re-assigned — this codebase has nowhere to re-home them
/// to). The server re-checks the same per-sibling-slug/archive-path invariants
/// a re-parent would and 409s (naming the offending child) rather than
/// silently breaking them; that message is surfaced verbatim (SF13).
/// Review C8/C11: the delete-confirm dialog's label and "moves to X" text must
/// describe the term's ACTUAL STORED name/parent — `list` (already loaded,
/// authoritative) — never a live, possibly-unsaved form signal. The server's
/// own re-home logic reads the term's real DB-stored parent, completely
/// unaffected by any unsaved client-side edit, so building the confirm text
/// from the live signal can make the dialog and the server's real action name
/// two different destinations for the exact same delete. Pulled out as a pure
/// function (a Vec lookup, no signals) so this exact resolution rule is
/// directly unit-testable without a DOM/`confirm()` harness. Falls back to the
/// live values ONLY if the term has somehow fallen out of the loaded list (a
/// stale-list edge case, not the normal path) — there is no other
/// authoritative source then, and showing something is better than a blank.
fn resolve_delete_term_identity(
    id: u64,
    list: &[api::TermDto],
    live_name: String,
    live_parent: Option<u64>,
) -> (String, Option<u64>) {
    match list.iter().find(|t| t.id == id) {
        Some(stored) => (stored.name.clone(), stored.parent),
        None => (live_name, live_parent),
    }
}

fn delete_term_clicked(tv: TermsViewCtx) {
    if tv.saving.get() {
        return;
    }
    let Some(id) = tv.edit_id.get() else {
        return;
    };
    let list = tv.list.get();
    // Review C8/C11 (one root cause): the confirm dialog's label AND its
    // "moves to X" destination must reflect the term's ACTUAL STORED
    // name/parent, never the LIVE `tv.edit_name`/`tv.edit_parent` form
    // signals an unsaved in-progress edit (change Parent, then click Delete
    // instead of Save) would otherwise leak in — the server re-homes
    // children to the term's REAL stored parent regardless, so a confirm
    // built from the dirty edit would promise a destination the delete
    // won't actually honor. See `resolve_delete_term_identity`'s own doc.
    let (name, parent) =
        resolve_delete_term_identity(id, &list, tv.edit_name.get(), tv.edit_parent.get());
    // SF14e: name the taxonomy actually being deleted — a Tag's confirm must
    // not say "category". The taxonomy's OWN `label` is already its natural
    // plural (WP convention — "Categories"/"Tags"), so the plural noun is
    // just that lowercased; only the singular needs `singularize`.
    let tax_label = taxonomy_label(&tv.terms.taxonomies.get(), &tv.edit_taxonomy.get());
    let noun_singular = {
        let s = singularize(&tax_label);
        if s.is_empty() { "item".to_owned() } else { s }
    };
    let noun_plural = {
        let p = tax_label.to_lowercase();
        if p.is_empty() { "items".to_owned() } else { p }
    };
    let child_count = list.iter().filter(|t| t.parent == Some(id)).count();
    let label = if name.trim().is_empty() {
        format!("this {noun_singular}")
    } else {
        format!("\u{201c}{name}\u{201d}")
    };
    let mut msg = format!("Delete {label}?");
    if child_count > 0 {
        let word = if child_count == 1 {
            noun_singular.clone()
        } else {
            noun_plural.clone()
        };
        let verb = if child_count == 1 { "moves" } else { "move" };
        let dest = match parent {
            Some(pid) => list
                .iter()
                .find(|t| t.id == pid)
                .map(|t| format!("\u{201c}{}\u{201d}", t.name))
                .unwrap_or_else(|| "its parent".to_owned()),
            None => "the top level".to_owned(),
        };
        msg.push_str(&format!(
            " Its {child_count} child {word} {verb} to {dest}."
        ));
    }
    msg.push_str(&format!(
        " Posts in it lose this {noun_singular} (they will not be re-assigned)."
    ));
    if !confirm(&msg) {
        return;
    }
    let visit = tv.visit.get();
    tv.notice.set(String::new());
    tv.saving.set(true);
    spawn_local(async move {
        match api::delete_term(id).await {
            Ok(()) => {
                tv.saving.set(false);
                // B10(a): purge the deleted id from the SHARED assignment
                // state — `terms.selected_ids`/`sidecar` is the SAME
                // `TermsCtx` the post editor's own checklist/chips read
                // (there is one app-wide `terms`, not a per-view copy), so a
                // post left open with this term checked before navigating
                // here must come back with it UNCHECKED, not merely absent
                // from a reloaded vocabulary — otherwise the next Save
                // still sends the now-nonexistent id and hard-400s (the
                // exact failure `missing_term_id`'s B10(b) path recovers
                // from reactively; this is the SAME cleanup, done proactively
                // since we already know the id here).
                tv.terms.selected_ids.update(|s| {
                    s.remove(&id);
                });
                tv.terms.sidecar.update(|m| {
                    m.remove(&id);
                });
                tv.terms.terms_gen.update(|g| *g += 1);
                // See the identical comment in `save_term` — `invalidate_vocab`
                // blanks the SAME `taxonomies` cache the term screen and the
                // nav read, so refill it right away via `load_vocab`.
                invalidate_vocab(tv.terms);
                load_vocab(tv.terms, tv.auth);
                if !tv.on_visit(visit) {
                    // Left while deleting (see `save_term`).
                    refresh_terms_if_showing(tv).await;
                    return;
                }
                tv.dirty.set(false);
                tv.view.set(View::Terms);
                let key = tv.active_taxonomy.get();
                load_term_list(tv, key).await;
                focus_field(TERMS_HEADING_ID);
                tv.toast.set(true);
                TimeoutFuture::new(1600).await;
                tv.toast.set(false);
            }
            Err(api::ApiError::Unauthorized) => {
                tv.saving.set(false);
                tv.auth.session_expired();
            }
            Err(api::ApiError::Message(e)) => {
                tv.saving.set(false);
                if tv.on_visit(visit) {
                    tv.notice.set(e);
                }
            }
        }
    });
}

/// After a term save/delete whose form the user has left: if they are on the
/// term list, reload it (the change may show there); anywhere else, leave
/// the screen alone.
async fn refresh_terms_if_showing(tv: TermsViewCtx) {
    if tv.view.get() == View::Terms {
        let key = tv.active_taxonomy.get();
        load_term_list(tv, key).await;
    }
}

/// The term editor view. `edit_id: None` = create (SF11: empty slug field,
/// "auto from name" placeholder); `Some` = edit (slug pre-filled +
/// controlled — an edit's empty slug means "keep the stored slug"
/// server-side, so a cleared field blocks Save rather than silently lying
/// about what it shows).
#[component]
pub(super) fn term_editor_view(terms_view: TermsViewCtx) -> NodeHandle {
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    button {
                        class: "btn btn--quiet",
                        onclick: move || leave_term_editor(terms_view),
                        {move || format!(
                            "\u{2190} {}",
                            taxonomy_label(&terms_view.terms.taxonomies.get(), &terms_view.edit_taxonomy.get()),
                        )}
                    }
                    span { class: "masthead__sep", "\u{00B7}" }
                    span { class: "masthead__here",
                        {move || { let n = terms_view.edit_name.get(); if n.trim().is_empty() { "Untitled".to_owned() } else { n } }}
                    }
                    span { class: "masthead__spacer" }
                    button {
                        class: "btn btn--primary", style: "width:auto",
                        onclick: move || save_term(terms_view),
                        {move || if terms_view.saving.get() { "Saving\u{2026}" } else { "Save" }}
                    }
                }
            }
            div { class: "wrap",
                if !terms_view.notice.get().is_empty() {
                    div { class: "editor__error", role: "alert", {move || terms_view.notice.get()} }
                }
                {term_fields(__scope, terms_view)}
                div { class: "savebar",
                    if terms_view.edit_id.get().is_some() {
                        button {
                            class: "btn btn--danger",
                            onclick: move || delete_term_clicked(terms_view),
                            {move || format!(
                                "Delete {}",
                                singularize(&taxonomy_label(&terms_view.terms.taxonomies.get(), &terms_view.edit_taxonomy.get())),
                            )}
                        }
                    }
                    if terms_view.dirty.get() {
                        span { class: "dirtydot", "\u{25CF} unsaved changes" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{api, resolve_delete_term_identity};

    fn term(id: u64, name: &str, parent: Option<u64>) -> api::TermDto {
        api::TermDto {
            id,
            slug: String::new(),
            name: name.to_owned(),
            description: String::new(),
            parent,
            depth: 0,
            count: 0,
            rev: 0,
        }
    }

    // Review C8/C11: the delete-confirm's name/destination must come from the
    // term's STORED data, never a live, possibly-unsaved edit — even when the
    // live values differ from what's stored (the exact dirty-then-delete
    // sequence the finding describes).
    #[test]
    fn delete_term_identity_prefers_stored_over_a_dirty_live_edit() {
        let list = vec![
            term(1, "Fiction", None),
            term(2, "Engine Room", None),
            term(3, "Sea Stories", Some(1)),
        ];
        // The user changed the Name field and the Parent dropdown to id 2
        // ("Engine Room") but never clicked Save — the term's REAL stored
        // name/parent (what the server will actually re-home children under)
        // is still "Sea Stories" / id 1 ("Fiction").
        let (name, parent) =
            resolve_delete_term_identity(3, &list, "Renamed In Progress".to_owned(), Some(2));
        assert_eq!(name, "Sea Stories");
        assert_eq!(parent, Some(1));
    }

    #[test]
    fn delete_term_identity_falls_back_to_live_when_the_term_is_not_in_the_loaded_list() {
        let list = vec![term(1, "Fiction", None)];
        let (name, parent) =
            resolve_delete_term_identity(99, &list, "Only Known Locally".to_owned(), Some(1));
        assert_eq!(name, "Only Known Locally");
        assert_eq!(parent, Some(1));
    }
}
