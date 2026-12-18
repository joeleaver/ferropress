//! The page editor's document lifecycle: open a page, start a new one, and save or
//! preview it. Mirrors [`super::post_editor`] plus the hierarchy fields (parent,
//! order, template), minus taxonomies.

use rinch::prelude::*;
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
use super::{EditorCtx, EntityKind, api};

/// The page-only editor fields: the parent page (None = top-level), the sibling
/// `menu_order` (held as the String the number input shows, parsed on save), and
/// the theme template ("" = default).
#[derive(Clone, Copy)]
pub(super) struct PageMeta {
    pub parent: Signal<Option<u64>>,
    pub menu_order: Signal<String>,
    pub template: Signal<String>,
}

/// Open a page in the editor: fetch it, populate the meta fields (including the
/// hierarchy controls), bridge its `BlockTree` into the editor, set the entity kind
/// to Page, then switch to the editor.
pub(super) fn open_page(id: u64, ectx: EditorCtx, meta: PageMeta) {
    ectx.notice.set(String::new());
    // Bump the session before the fetch starts, as `open_post` does: a second rapid
    // click must invalidate this fetch's arrival, not race it.
    ectx.editor_session.update(|g| *g += 1);
    let open_gen = ectx.editor_session.get();
    spawn_local(async move {
        match api::get_page(id).await {
            Ok(detail) => {
                if ectx.editor_session.get() != open_gen {
                    return;
                }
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
                meta.parent.set(detail.parent);
                meta.menu_order.set(detail.menu_order.to_string());
                meta.template.set(detail.template.unwrap_or_default());
                ectx.kind.set(EntityKind::Page);
                load_document(ectx, &detail.block_tree, "page");
                show_loaded(
                    ectx,
                    Stored {
                        updated_at: detail.updated_at,
                        permalink: detail.permalink,
                    },
                );
            }
            Err(api::ApiError::Unauthorized) => ectx.auth.session_expired(),
            Err(api::ApiError::Message(e)) => {
                if ectx.editor_session.get() == open_gen {
                    ectx.notice.set(format!("Couldn't open that page: {e}"));
                }
            }
        }
    });
}

/// Start a brand-new page: a blank top-level Draft (no parent, order 0, default
/// template) whose slug follows its title. `current_id` is `None` so the first Save
/// creates it.
pub(super) fn new_page(ectx: EditorCtx, meta: PageMeta) {
    start_blank(ectx);
    meta.parent.set(None);
    meta.menu_order.set("0".to_owned());
    meta.template.set(String::new());
    ectx.kind.set(EntityKind::Page);
    show_new(ectx);
}

/// Everything one page save or preview sends, read from the editor in the click.
struct PageSend {
    existing: Option<u64>,
    raw_slug: String,
    request: api::SavePageRequest,
    /// The publish date and status it sent, to show what the server stored.
    date: DateSent,
    save_gen: u64,
    /// The entry as sent, for the saved-state line.
    sent: Snapshot,
}

fn begin_page_send(ectx: EditorCtx, meta: PageMeta) -> Option<PageSend> {
    if ectx.saving.get() {
        return None;
    }
    let block_tree = read_sheet(ectx)?;
    let date = match publish_date::begin(ectx) {
        Ok(date) => date,
        Err(msg) => {
            show_rejection(ectx, Some(EditorField::PublishDate), msg);
            return None;
        }
    };
    let (raw_slug, slug) = slug_to_send(ectx);
    Some(PageSend {
        existing: ectx.current_id.get(),
        raw_slug,
        request: api::SavePageRequest {
            title: ectx.title.get(),
            slug,
            status: ectx.status.get(),
            block_tree,
            featured_media: ectx.featured.get().map(|f| f.id),
            parent: meta.parent.get(),
            menu_order: parse_menu_order(&meta.menu_order.get()),
            template: template_arg(&meta.template.get()),
            publish_date: date.field.clone(),
            excerpt: Some(ectx.excerpt.get()),
            comments_open: comments_open_to_send(ectx),
        },
        date,
        save_gen: ectx.editor_session.get(),
        sent: save_state::snapshot(ectx),
    })
}

/// CREATE (`POST`) or UPDATE (`PUT`) a page.
async fn persist_page(
    existing: Option<u64>,
    req: api::SavePageRequest,
) -> Result<api::PageSaved, api::SaveError> {
    match existing {
        Some(id) => api::save_page(id, &req).await,
        None => {
            api::create_page(&api::CreatePageRequest {
                title: req.title,
                slug: req.slug,
                status: req.status,
                block_tree: req.block_tree,
                featured_media: req.featured_media,
                parent: req.parent,
                menu_order: req.menu_order,
                template: req.template,
                publish_date: req.publish_date,
                excerpt: req.excerpt,
                comments_open: req.comments_open,
            })
            .await
        }
    }
}

/// Send `send` and, if it landed on the page still open, record its id and the
/// slug the server stored. Outcomes as [`super::post_editor`]'s `send_post`.
async fn send_page(ectx: EditorCtx, send: PageSend) -> Result<Option<u64>, Option<api::SaveError>> {
    let status = send.request.status.clone();
    let result = persist_page(send.existing, send.request).await;
    let stale = ectx.editor_session.get() != send.save_gen;
    ectx.saving.set(false);
    match result {
        Ok(_) if stale => Ok(None),
        Ok(landed) => {
            let unchanged = save_state::snapshot(ectx) == send.sent;
            if send.existing.is_none() {
                ectx.current_id.set(Some(landed.id));
            }
            settle_slug(ectx, &send.raw_slug, landed.slug, &status);
            publish_date::settle(
                ectx,
                &send.date,
                DateSaved {
                    status: landed.status,
                    publish_date: landed.publish_date,
                    timezone: landed.timezone,
                },
            );
            saved(
                ectx,
                send.sent,
                unchanged,
                Stored {
                    updated_at: landed.updated_at,
                    permalink: landed.permalink,
                },
            );
            Ok(Some(landed.id))
        }
        Err(api::SaveError::Unauthorized) => Err(Some(api::SaveError::Unauthorized)),
        Err(_) if stale => Err(None),
        Err(e) => Err(Some(e)),
    }
}

/// Persist the current page (create-or-update). The server's rejection (bad
/// slug/parent/template/status, a cycle, a path clash) is shown on the field it
/// names; a "Saved" toast stamps success.
pub(super) fn save_page(ectx: EditorCtx, meta: PageMeta) {
    let Some(send) = begin_page_send(ectx, meta) else {
        return;
    };
    start_sending(ectx);
    spawn_local(async move {
        match send_page(ectx, send).await {
            Ok(Some(_)) => flash_saved(ectx).await,
            Ok(None) | Err(None) => {}
            Err(Some(e)) => {
                if let Some(rejection) = rejection_or_login(ectx, e) {
                    show_server_rejection(ectx, rejection);
                }
            }
        }
    });
}

/// Preview the current page draft in the real public theme (new tab): persist
/// first, then steer the tab opened in this click to `/admin/preview/page/{id}`.
pub(super) fn preview_page(ectx: EditorCtx, meta: PageMeta) {
    let Some(send) = begin_page_send(ectx, meta) else {
        return;
    };
    let Some(win) = open_preview_tab(ectx) else {
        return;
    };
    start_sending(ectx);
    spawn_local(async move {
        match send_page(ectx, send).await {
            Ok(Some(id)) => steer_preview(ectx, &win, &format!("/admin/preview/page/{id}")),
            Ok(None) | Err(None) => {
                let _ = win.close();
            }
            Err(Some(e)) => {
                if let Some(rejection) = preview_failed(ectx, &win, e) {
                    show_server_rejection(ectx, rejection);
                }
            }
        }
    });
}

/// Parse the Order field (WP `menu_order`) leniently: an empty field is 0 (the default),
/// an out-of-range integer saturates to the `i32` bound, and a decimal is truncated — so a
/// mistyped `10.5` or an over-long number is honored near its intent instead of silently
/// collapsing to 0 (which would jump the page to the front of its siblings). Genuine
/// garbage still falls back to 0.
fn parse_menu_order(value: &str) -> i32 {
    let t = value.trim();
    if t.is_empty() {
        return 0;
    }
    if let Ok(n) = t.parse::<i64>() {
        return n.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    }
    // A float parse lets a decimal truncate (and saturate) rather than collapse to 0.
    t.parse::<f64>().map(|f| f as i32).unwrap_or(0)
}

/// Map the Template signal's string to the save request's `Option`: an empty string is
/// the default template (None); any other value is sent as-is (the server validates it
/// against the theme's registered templates).
fn template_arg(value: &str) -> Option<String> {
    let v = value.trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_owned())
    }
}
