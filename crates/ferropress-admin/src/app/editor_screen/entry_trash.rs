//! The settings panel's last section (`design/revamp/editor.html`'s
//! `.trashbtn`): move the open entry to the trash. It leaves the site at once and
//! the editor goes back to the list, whose notice offers Undo. A new entry the
//! server doesn't have yet has nothing to trash, so the section isn't shown.

use rinch::prelude::*;

use super::super::taxonomy::before_leaving_editor;
use super::super::{EntityKind, Icon, View, dom, icon};
use super::EditorCtx;
use super::save_state::{forget, is_dirty};

/// The question before trashing an entry with unsaved changes (they are lost: a
/// trashed entry can't be edited, and Restore brings back what was stored).
pub(super) fn unsaved_question(noun: &str) -> String {
    format!(
        "Move this {noun} to the trash? Your unsaved changes will be lost; restoring it brings back the last saved version."
    )
}

/// Move the open entry to the trash and go back to its list.
fn trash_open_entry(ectx: EditorCtx) {
    let Some(id) = ectx.current_id.get() else {
        return;
    };
    let kind = ectx.kind.get();
    let noun = match kind {
        EntityKind::Post => "post",
        EntityKind::Page => "page",
    };
    before_leaving_editor(ectx.kind, ectx.terms);
    if is_dirty(ectx) && !dom::confirm(&unsaved_question(noun)) {
        return;
    }
    let title = ectx
        .save_state
        .baseline
        .get()
        .map(|b| b.fields.title)
        .unwrap_or_else(|| ectx.title.get());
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

#[cfg(test)]
mod tests {
    use super::unsaved_question;

    #[test]
    fn the_question_says_unsaved_changes_are_lost() {
        let q = unsaved_question("page");
        assert!(q.starts_with("Move this page to the trash?"), "{q}");
        assert!(q.contains("unsaved changes will be lost"), "{q}");
    }
}
