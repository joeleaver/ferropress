//! The settings panel's last section (`design/revamp/editor.html`'s
//! `.trashbtn`): move the open entry to the trash. It leaves the site at once and
//! the editor goes back to the list, whose notice offers Undo. A new entry the
//! server doesn't have yet has nothing to trash, so the section isn't shown.

//!
//! It asks first when something would be lost or left behind: unsaved changes
//! (a trashed entry can't be edited, and Restore brings back what was stored), and
//! for a page, being the homepage or having child pages that stay live. A page's
//! standing is fetched fresh at the click, so the question is never stale.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::content_trash::{page_trash_warning, quoted, trash_question};
use super::super::taxonomy::before_leaving_editor;
use super::super::{EntityKind, Icon, View, api, dom, icon};
use super::EditorCtx;
use super::save_state::{forget, is_dirty};

/// Ask (when there is something to say), then move the open entry to the trash and
/// go back to its list. Nothing is touched before the author agrees.
fn trash_open_entry(ectx: EditorCtx) {
    let Some(id) = ectx.current_id.get() else {
        return;
    };
    let kind = ectx.kind.get();
    let session = ectx.editor_session.get();
    let title = ectx
        .save_state
        .baseline
        .get()
        .map(|b| b.fields.title)
        .unwrap_or_else(|| ectx.title.get());
    spawn_local(async move {
        let warning = match kind {
            EntityKind::Post => None,
            EntityKind::Page => match api::get_page(id).await {
                Ok(page) => {
                    page_trash_warning(page.is_front_page, page.is_posts_page, page.live_children)
                }
                Err(e) => {
                    let what = format!("Couldn't move {} to the trash", quoted(&title));
                    ectx.trash.failed(e, what);
                    return;
                }
            },
        };
        // The author moved on to another entry while the page was fetched.
        if ectx.editor_session.get() != session {
            return;
        }
        if let Some(question) = trash_question(&title, is_dirty(ectx), warning.as_deref())
            && !dom::confirm(&question)
        {
            return;
        }
        before_leaving_editor(ectx.kind, ectx.terms);
        move_open_entry(ectx, kind, id, title);
    });
}

/// Move the open entry to the trash, then leave the editor for the list.
fn move_open_entry(ectx: EditorCtx, kind: EntityKind, id: u64, title: String) {
    ectx.trash.move_to_trash(kind, id, title, move || {
        // The entry is gone from the editor: a save still in flight for it must
        // not write back, and nothing here is unsaved any more.
        ectx.editor_session.update(|g| *g += 1);
        forget(ectx);
        ectx.notice.set(String::new());
        ectx.auth.view.set(View::List);
    });
}

/// The "Move to trash" section, for an entry the server has.
#[component]
pub(super) fn trash_section(ectx: EditorCtx) -> NodeHandle {
    let current_id = ectx.current_id;
    rsx! {
        div {
            if current_id.get().is_some() {
                section { class: "sect sect--last",
                    button {
                        class: "btn btn--quiet danger trashbtn",
                        r#type: "button",
                        onclick: move || trash_open_entry(ectx),
                        {icon(__scope, Icon::Trash)}
                        "Move to trash"
                    }
                    p { class: "hint", "It leaves the site at once. You can restore it from the trash." }
                }
            }
        }
    }
}
