//! The settings panel's Discussion section (`design/revamp/editor.html`): whether the
//! entry takes new comments. Closing them stops new comments and replies on the public
//! page; the approved ones stay, and moderation goes on as before.

use rinch::prelude::*;

use super::super::EntityKind;
use super::EditorCtx;

/// The hint under the checkbox's id.
const DISCUSSION_HINT_ID: &str = "fp-discussion-hint";

/// What the hint says, for the setting as it is and the entry kind.
fn hint(open: bool, kind: EntityKind) -> &'static str {
    match (open, kind) {
        (true, EntityKind::Post) => {
            "Visitors can comment on this post and reply. Turn it off to close comments; approved ones stay on the page."
        }
        (true, EntityKind::Page) => {
            "Visitors can comment on this page and reply. Turn it off to close comments; approved ones stay on the page."
        }
        (false, _) => {
            "Comments are closed: visitors see the approved ones, and no form. You can still moderate and reply from Comments."
        }
    }
}

/// The Discussion section.
#[component]
pub(super) fn discussion_field(ectx: EditorCtx) -> NodeHandle {
    let EditorCtx {
        kind,
        comments_open,
        ..
    } = ectx;
    rsx! {
        section { class: "sect",
            h3 { "Discussion" }
            label { class: "optcheck",
                input {
                    r#type: "checkbox",
                    checked: {move || comments_open.get()},
                    aria-describedby: DISCUSSION_HINT_ID,
                    oninput: move |v: String| comments_open.set(v == "true"),
                }
                span { "Allow comments" }
            }
            p { class: "hint", id: DISCUSSION_HINT_ID,
                {move || hint(comments_open.get(), kind.get())}
            }
        }
    }
}

/// The setting a save sends: the checkbox's value when the author changed it since the
/// entry was opened or last saved (or the entry is new), else nothing, so the server keeps
/// what it has. A save of other edits then never reopens comments that an agent closed
/// over MCP while the editor was open.
pub(in crate::app) fn comments_open_to_send(ectx: EditorCtx) -> Option<bool> {
    let stored = ectx
        .save_state
        .baseline
        .get()
        .map(|b| b.fields.comments_open);
    changed(stored, ectx.comments_open.get())
}

/// `now`, unless it is what the server already has (`stored`).
fn changed(stored: Option<bool>, now: bool) -> Option<bool> {
    (stored != Some(now)).then_some(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_follows_the_setting() {
        assert!(hint(true, EntityKind::Post).contains("this post"));
        assert!(hint(true, EntityKind::Page).contains("this page"));
        assert!(hint(false, EntityKind::Post).starts_with("Comments are closed"));
    }

    #[test]
    fn only_a_changed_setting_is_sent() {
        assert_eq!(changed(Some(true), true), None);
        assert_eq!(changed(Some(false), false), None);
        assert_eq!(changed(Some(true), false), Some(false));
        assert_eq!(changed(Some(false), true), Some(true));
        assert_eq!(changed(None, true), Some(true), "a new entry sends it");
    }
}
