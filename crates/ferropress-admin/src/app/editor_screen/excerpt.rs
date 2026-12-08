//! The settings panel's Excerpt section (`design/revamp/editor.html`): the
//! author's own summary, in plain text, with how much of the limit it uses.
//! Listings, feeds, search results and the meta description show it; left empty,
//! they use the start of the entry.

use rinch::prelude::*;

use super::super::EntityKind;
use super::super::editor_fields::{self, EditorField};
use super::EditorCtx;

/// The most characters an excerpt may have (the server's limit too).
pub(in crate::app) const EXCERPT_MAX: usize = 1000;

/// The hint under the field's id.
const EXCERPT_HINT_ID: &str = "fp-excerpt-hint";

/// The count under the field (`85 / 1000`), in characters as the server counts
/// them, and whether it is over the limit.
pub(super) fn count(excerpt: &str) -> (String, bool) {
    let n = excerpt.chars().count();
    (format!("{n} / {EXCERPT_MAX}"), n > EXCERPT_MAX)
}

/// What the hint says the excerpt is for, per kind: a page isn't in listings or
/// feeds, only search results and its meta description.
fn hint(kind: EntityKind) -> &'static str {
    match kind {
        EntityKind::Post => {
            "Listings, feeds and search results show this. Leave it empty to use the start of the post."
        }
        EntityKind::Page => {
            "Search results and link previews show this. Leave it empty to use the start of the page."
        }
    }
}

/// The Excerpt section.
#[component]
pub(super) fn excerpt_field(ectx: EditorCtx) -> NodeHandle {
    let EditorCtx {
        kind,
        excerpt,
        invalid,
        notice,
        ..
    } = ectx;
    let is_invalid = move || editor_fields::is_invalid(invalid, notice, EditorField::Excerpt);
    rsx! {
        section { class: "sect",
            div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Excerpt, "field")},
            h3 { label { r#for: editor_fields::EXCERPT_ID, "Excerpt" } }
            textarea {
                id: editor_fields::EXCERPT_ID,
                class: "ctl ctl--area",
                rows: "4",
                maxlength: "1000",
                value: {move || excerpt.get()},
                aria-invalid: {move || if is_invalid() { "true" } else { "false" }},
                aria-describedby: {move || if is_invalid() { editor_fields::ERROR_BANNER_ID } else { EXCERPT_HINT_ID }},
                oninput: move |v: String| excerpt.set(v),
            }
            p { class: "hint hint--split", id: EXCERPT_HINT_ID,
                span { {move || hint(kind.get())} }
                span {
                    class: {move || if count(&excerpt.get()).1 { "count count--over" } else { "count" }},
                    {move || count(&excerpt.get()).0}
                }
            }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_is_in_characters_and_flags_going_over() {
        assert_eq!(count(""), ("0 / 1000".to_owned(), false));
        assert_eq!(count("caf\u{00E9}"), ("4 / 1000".to_owned(), false));
        let long = "a".repeat(EXCERPT_MAX + 1);
        assert_eq!(count(&long), ("1001 / 1000".to_owned(), true));
    }

    #[test]
    fn the_hint_fits_the_kind() {
        assert!(hint(EntityKind::Post).contains("feeds"));
        assert!(!hint(EntityKind::Page).contains("feeds"));
    }
}
