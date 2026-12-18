//! The post editor's document lifecycle: open a post, start a new one, and save or
//! preview it. Pages have their own in [`super::page_editor`]; what both share is
//! in [`super::editor_send`].

use wasm_bindgen_futures::spawn_local;

use super::editor_fields::EditorField;
use super::editor_screen::discussion::comments_open_to_send;
use super::editor_screen::save_state::{self, Snapshot};
use super::editor_send::{
    Common, Stored, flash_saved, load_document, open_preview_tab, preview_failed, read_sheet,
    rejection_or_login, saved, seed_common, settle_slug, show_loaded, show_new, show_rejection,
    show_server_rejection, slug_to_send, start_blank, start_sending, steer_preview,
};
use super::publish_date::{self, DateSaved, DateSent};
use super::{
    EditorCtx, StagedTag, api, commit_buffers_for_save, invalidate_vocab, load_vocab,
    mark_rejected_staged_tag, missing_term_id, multiple_cap_message, reseed_terms, seed_terms,
};

/// Open a post in the editor: fetch it, populate the meta fields, bridge its
/// `BlockTree` into the editor, then switch to the editor view. A bridge failure
/// loads an EMPTY document and surfaces a warning rather than corrupting content.
pub(super) fn open_post(id: u64, ectx: EditorCtx) {
    let EditorCtx {
        editor_session,
        terms,
        notice,
        auth,
        ..
    } = ectx;
    notice.set(String::new());
    load_vocab(terms, auth);
    // B5: bump the OPEN generation SYNCHRONOUSLY, before the fetch even starts — a
    // second rapid click (a different post, or "New post") must invalidate this
    // fetch's eventual arrival by generation, not just race it.
    editor_session.update(|g| *g += 1);
    let open_gen = editor_session.get();
    spawn_local(async move {
        match api::get_post(id).await {
            Ok(detail) => {
                // A newer open (or a save that landed and moved the generation)
                // superseded this one while it was in flight: drop it entirely
                // rather than writing a stale document's fields over the current one.
                if editor_session.get() != open_gen {
                    return;
                }
                // Every field lands in this SAME synchronous block (no `.await`
                // between them) — an observer can never see e.g. the new title with
                // the old terms, or vice versa (B5's atomic-seed requirement).
                seed_common(
                    ectx,
                    Common {
                        id: detail.id,
                        title: detail.title,
                        slug: detail.slug,
                        status: detail.status,
                        featured: detail.featured_media,
                        publish_date: detail.publish_date,
                        timezone: detail.timezone,
                        excerpt: detail.excerpt,
                        comments_open: detail.comments_open,
                    },
                );
                seed_terms(terms, &detail.terms);
                load_document(ectx, &detail.block_tree, "post");
                show_loaded(
                    ectx,
                    Stored {
                        updated_at: detail.updated_at,
                        permalink: detail.permalink,
                    },
                );
            }
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                if editor_session.get() == open_gen {
                    notice.set(format!("Couldn't open that post: {e}"));
                }
            }
        }
    });
}

/// Start a brand-new post: a blank Draft whose slug follows its title, an empty
/// document, and no terms. `current_id` is `None` so the first Save creates it.
pub(super) fn new_post(ectx: EditorCtx) {
    start_blank(ectx);
    load_vocab(ectx.terms, ectx.auth);
    seed_terms(ectx.terms, &[]);
    show_new(ectx);
}

/// Everything one post save or preview sends, read from the editor in the click.
struct PostSend {
    existing: Option<u64>,
    /// The slug field as the author left it, to tell after the save whether it
    /// changed meanwhile.
    raw_slug: String,
    request: api::SaveRequest,
    /// The publish date and status it sent, to show what the server stored.
    date: DateSent,
    /// The staged inline tags sent as `new_terms`, for the B6 reseed.
    sent_staged: Vec<StagedTag>,
    /// The document this send belongs to (`editor_session`) and the assignment
    /// generation it read (`terms_gen`) — B6's two independent staleness axes. A
    /// DIFFERENT document supersedes everything; the SAME document with a later
    /// assignment edit merges instead of overwriting.
    save_gen: u64,
    terms_gen: u64,
    /// The entry as sent, for the saved-state line.
    sent: Snapshot,
}

/// What a landed post save reports back.
struct PostSaved {
    id: u64,
    slug: String,
    terms: Vec<api::TermRefDto>,
    date: DateSaved,
    stored: Stored,
}

/// Read a post send from the editor, or show why it can't go (another send in
/// flight, a document the bridge can't convert, an uncommitted tag that fails
/// validation).
fn begin_post_send(ectx: EditorCtx) -> Option<PostSend> {
    let terms = ectx.terms;
    if ectx.saving.get() {
        return None;
    }
    let block_tree = read_sheet(ectx)?;
    // B8: an uncommitted tag buffer must never be silently dropped by a save — it
    // is committed through the SAME path as Enter, synchronously, before the
    // payload is even built. A buffer that fails local validation BLOCKS the save
    // rather than 400-ing the whole save on the server's own checks.
    if let Err(msg) = commit_buffers_for_save(terms) {
        show_rejection(ectx, Some(EditorField::Terms), msg);
        return None;
    }
    let date = match publish_date::begin(ectx) {
        Ok(date) => date,
        Err(msg) => {
            show_rejection(ectx, Some(EditorField::PublishDate), msg);
            return None;
        }
    };
    let (raw_slug, slug) = slug_to_send(ectx);
    // SF1 dirty-send: only send a `terms` field when the live selection actually
    // differs from the last-known-persisted snapshot — an untouched panel must
    // never clear (or even touch) a post's categories/tags on a body-only save.
    let current_ids: Vec<u64> = terms.selected_ids.get().into_iter().collect();
    let terms_arg = api::dirty_terms(&current_ids, &terms.terms_snapshot.get());
    // Read after the buffers are committed, as the save sends them.
    let sent = save_state::snapshot(ectx);
    let sent_staged = terms.staged.get();
    let new_terms = (!sent_staged.is_empty()).then(|| {
        sent_staged
            .iter()
            .map(|s| api::NewTermRequest {
                taxonomy: s.taxonomy.clone(),
                name: s.name.clone(),
            })
            .collect()
    });
    Some(PostSend {
        existing: ectx.current_id.get(),
        raw_slug,
        request: api::SaveRequest {
            title: ectx.title.get(),
            slug,
            status: ectx.status.get(),
            block_tree,
            featured_media: ectx.featured.get().map(|f| f.id),
            terms: terms_arg,
            new_terms,
            publish_date: date.field.clone(),
            excerpt: Some(ectx.excerpt.get()),
            comments_open: comments_open_to_send(ectx),
        },
        date,
        sent_staged,
        save_gen: ectx.editor_session.get(),
        terms_gen: terms.terms_gen.get(),
        sent,
    })
}

/// Persist a post: CREATE (`POST`) when it has no id yet, else UPDATE (`PUT`).
async fn persist_post(
    existing: Option<u64>,
    req: api::SaveRequest,
) -> Result<PostSaved, api::SaveError> {
    match existing {
        Some(id) => api::save_post(id, &req).await.map(|r| PostSaved {
            id: r.id,
            slug: r.slug,
            terms: r.terms,
            date: DateSaved {
                status: r.status,
                publish_date: r.publish_date,
                timezone: r.timezone,
            },
            stored: Stored {
                updated_at: r.updated_at,
                permalink: r.permalink,
            },
        }),
        None => api::create_post(&api::CreateRequest {
            title: req.title,
            slug: req.slug,
            status: req.status,
            block_tree: req.block_tree,
            featured_media: req.featured_media,
            terms: req.terms,
            new_terms: req.new_terms,
            publish_date: req.publish_date,
            excerpt: req.excerpt,
            comments_open: req.comments_open,
        })
        .await
        .map(|r| PostSaved {
            id: r.id,
            slug: r.slug,
            terms: r.terms,
            date: DateSaved {
                status: r.status,
                publish_date: r.publish_date,
                timezone: r.timezone,
            },
            stored: Stored {
                updated_at: r.updated_at,
                permalink: r.permalink,
            },
        }),
    }
}

/// Send `send` and, if it landed on the post still open, record the id the server
/// assigned (so the next save UPDATES in place), the slug it stored, and the
/// authoritative terms. `Ok(None)`: it landed but the editor has moved on to
/// another document. A failure on a superseded document is dropped too
/// (`Err(None)`).
async fn send_post(ectx: EditorCtx, send: PostSend) -> Result<Option<u64>, Option<api::SaveError>> {
    let status = send.request.status.clone();
    let result = persist_post(send.existing, send.request).await;
    let stale = ectx.editor_session.get() != send.save_gen;
    let terms_gen_moved = ectx.terms.terms_gen.get() != send.terms_gen;
    ectx.saving.set(false);
    match result {
        Ok(_) if stale => Ok(None),
        Ok(landed) => {
            let unchanged = save_state::snapshot(ectx) == send.sent;
            if send.existing.is_none() {
                ectx.current_id.set(Some(landed.id));
            }
            settle_slug(ectx, &send.raw_slug, landed.slug, &status);
            publish_date::settle(ectx, &send.date, landed.date);
            reseed_terms(
                ectx.terms,
                terms_gen_moved,
                &send.sent_staged,
                &landed.terms,
            );
            saved(ectx, send.sent, unchanged, landed.stored);
            Ok(Some(landed.id))
        }
        // A 401 is auth-wide: it routes to login whichever document is open.
        Err(api::SaveError::Unauthorized) => Err(Some(api::SaveError::Unauthorized)),
        Err(_) if stale => Err(None),
        Err(e) => Err(Some(e)),
    }
}

/// Show a post save the server refused. `again` names the button to press again
/// ("Save" or "Preview").
fn post_rejected(ectx: EditorCtx, rejection: api::Rejection, again: &str) {
    let terms = ectx.terms;
    // C10/Q3(c): snapshot the vocab BEFORE `invalidate_vocab` blanks it below —
    // `multiple_cap_message` needs the taxonomy's real label to build human copy.
    let taxonomies_snapshot = terms.taxonomies.get();
    // SF17: every failed save invalidates the vocab, regardless of WHY it failed —
    // `apply_terms` mutates one tag at a time, so a partial failure can leave an
    // earlier tag created-but-unassigned; the next load must show the truth.
    // `load_vocab` refills what `invalidate_vocab` cleared, or the whole
    // Categories/Tags UI would vanish for the rest of the editing session.
    invalidate_vocab(terms);
    load_vocab(terms, ectx.auth);
    // B10(b): a term deleted elsewhere between load and save hard-400s the WHOLE
    // save. Recognize that one shape and drop the offending id from the live
    // selection so the SAME button just works on the next click — never an
    // automatic retry, never a preventative prune (B10c).
    if let Some(missing_id) = missing_term_id(&rejection.message) {
        terms.selected_ids.update(|s| {
            s.remove(&missing_id);
        });
        terms.sidecar.update(|m| {
            m.remove(&missing_id);
        });
        terms.terms_gen.update(|g| *g += 1);
        terms.missing_term_notice.set(Some(missing_id));
        show_rejection(
            ectx,
            Some(EditorField::Terms),
            format!(
                "A category or tag on this post has been deleted, so nothing was saved. It's been taken off this post \u{2014} click {again} again."
            ),
        );
        return;
    }
    // SF13: an inline tag whose archive path collided names a SLUG, so it maps back
    // to the ONE offending staged chip.
    mark_rejected_staged_tag(terms, &rejection.message);
    // C10/Q3(c): the multiple=false cap 400 in human copy; anything else verbatim.
    let message =
        multiple_cap_message(&rejection.message, &taxonomies_snapshot).unwrap_or(rejection.message);
    show_server_rejection(
        ectx,
        api::Rejection {
            message,
            field: rejection.field,
        },
    );
}

/// Persist the current post. A post with no id yet is CREATED; the server's
/// rejection is shown on the field it names; a "Saved" toast stamps success.
pub(super) fn save_post(ectx: EditorCtx) {
    let Some(send) = begin_post_send(ectx) else {
        return;
    };
    start_sending(ectx);
    spawn_local(async move {
        match send_post(ectx, send).await {
            Ok(Some(_)) => flash_saved(ectx).await,
            Ok(None) | Err(None) => {}
            Err(Some(e)) => {
                if let Some(rejection) = rejection_or_login(ectx, e) {
                    post_rejected(ectx, rejection, "Save");
                }
            }
        }
    });
}

/// Preview the current draft in the real public theme (WordPress-style, new tab).
///
/// The preview route renders the STORED object, so the sheet is persisted first,
/// exactly like [`save_post`] (B8/SF4: the same buffer commit, so a typed chip is in
/// the preview too). The tab is opened in this click (see
/// [`open_preview_tab`](super::editor_send::open_preview_tab)) and steered to
/// `/admin/preview/{id}` once the save lands; on a stale save or an error it is
/// closed again.
pub(super) fn preview_post(ectx: EditorCtx) {
    let Some(send) = begin_post_send(ectx) else {
        return;
    };
    let Some(win) = open_preview_tab(ectx) else {
        return;
    };
    start_sending(ectx);
    spawn_local(async move {
        match send_post(ectx, send).await {
            Ok(Some(id)) => steer_preview(ectx, &win, &format!("/admin/preview/{id}")),
            // The save landed (or failed) for a document the editor has left:
            // steering the tab into what is now a different post would mislead.
            Ok(None) | Err(None) => {
                let _ = win.close();
            }
            Err(Some(e)) => {
                if let Some(rejection) = preview_failed(ectx, &win, e) {
                    post_rejected(ectx, rejection, "Preview");
                }
            }
        }
    });
}
