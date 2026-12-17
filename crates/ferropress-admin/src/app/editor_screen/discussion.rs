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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_follows_the_setting() {
        assert!(hint(true, EntityKind::Post).contains("this post"));
        assert!(hint(true, EntityKind::Page).contains("this page"));
        assert!(hint(false, EntityKind::Post).starts_with("Comments are closed"));
    }
}
