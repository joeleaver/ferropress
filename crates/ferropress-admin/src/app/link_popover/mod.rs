//! The toolbar's link editor: the "Link" button and the in-app popover it opens
//! (rinch `Popover` + `TextInput`).
//!
//! Opening captures the range the link applies to — the selection, or, for a caret
//! inside a link, that link's whole span — and pre-fills the field with the link
//! already there, and the "Open in new tab" box with whether it does. Apply (or Enter)
//! validates the URL with the renderer's own [`ferropress_core::is_safe_href`] policy,
//! then replaces any link on the range with the new one ([`edit`]); an empty URL unlinks. Remove unlinks; Cancel, Escape or a click
//! outside close it unchanged. Every exit hands the keyboard back to the editor.

use rinch::prelude::*;
use rinch_editor_core::Selection;
use rinch_web::EditorHandle;

use super::{Icon, icon, select_field};

mod edit;

/// The URL field's element id, so opening can move the keyboard into it.
const HREF_FIELD_ID: &str = "fp-link-href";

/// What the author typed, judged before anything in the document changes.
#[derive(Debug, PartialEq)]
pub(super) enum HrefVerdict {
    /// Link the range to this (trimmed) URL.
    Link(String),
    /// The field is empty: take the link off the range.
    Unlink,
    /// Refused, with the message to show.
    Invalid(&'static str),
}

/// Judge a typed link URL. A whitespace/control fault is reported apart from a bad
/// scheme, so an otherwise-valid http(s) URL with an embedded space isn't called
/// "the wrong scheme".
pub(super) fn judge_href(raw: &str) -> HrefVerdict {
    let href = raw.trim();
    if href.is_empty() {
        return HrefVerdict::Unlink;
    }
    if href.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return HrefVerdict::Invalid("A link address can't contain spaces.");
    }
    if !ferropress_core::is_safe_href(href) {
        return HrefVerdict::Invalid(
            "A link must start with https://, http:// or mailto:, or be a page on this site such as /about.",
        );
    }
    HrefVerdict::Link(href.to_owned())
}

/// The range a link edit applies to: the selection, or — for a caret inside a link —
/// that link's whole span (rinch links are non-inclusive, so a caret at either edge
/// is outside it). `None` when there is nothing to link: a bare caret outside a link.
fn link_target(handle: &EditorHandle) -> Option<Selection> {
    let sel = handle.selection();
    if !sel.is_empty() {
        return Some(sel);
    }
    handle.active_link_href()?;
    let span = handle.link_at(sel.head())?;
    Some(Selection::text(span.from, span.to))
}

/// The "Link" toolbar button plus its popover. `tick` is the toolbar's
/// selection/document change counter, read so the button's on-state stays current.
#[component]
pub(super) fn link_popover(
    editor: Signal<EditorHandle>,
    notice: Signal<String>,
    tick: Signal<u64>,
) -> NodeHandle {
    let open = Signal::new(false);
    let href = Signal::new(String::new());
    let new_tab = Signal::new(false);
    let error = Signal::new(String::new());
    // Whether the range already carries a link (shows Remove).
    let has_link = Signal::new(false);
    let target = Signal::new(Option::<Selection>::None);

    let close = move || {
        open.set(false);
        error.set(String::new());
        editor.get().focus();
    };
    let open_it = move || {
        if open.get() {
            close();
            return;
        }
        let handle = editor.get();
        let Some(range) = link_target(&handle) else {
            notice.set("Select the text you want to link first.".to_owned());
            return;
        };
        let current = handle.active_link_href();
        has_link.set(current.is_some());
        href.set(current.unwrap_or_default());
        new_tab.set(edit::opens_new_tab(&handle.doc(), &range));
        error.set(String::new());
        target.set(Some(range));
        open.set(true);
        select_field(HREF_FIELD_ID);
    };
    let apply = move || {
        let Some(range) = target.get() else {
            return close();
        };
        let handle = editor.get();
        match judge_href(&href.get()) {
            HrefVerdict::Invalid(message) => error.set(message.to_owned()),
            HrefVerdict::Unlink => {
                handle.set_selection(range);
                handle.command("removeLink");
                close();
            }
            HrefVerdict::Link(url) => {
                handle.set_selection(range);
                if handle.update(|state| edit::link(state, &url, new_tab.get())) {
                    close();
                } else {
                    error.set("Couldn't add the link \u{2014} select the text again.".to_owned());
                }
            }
        }
    };
    let remove = move || {
        if let Some(range) = target.get() {
            let handle = editor.get();
            handle.set_selection(range);
            handle.command("removeLink");
        }
        close();
    };

    rsx! {
        Popover {
            opened_fn: move || open.get(),
            onclose: close,
            position: "bottom-start",
            width: "22rem",
            PopoverTarget {
                button {
                    class: {move || {
                        tick.get();
                        if editor.get().is_mark_active("link") { "tool is-on" } else { "tool" }
                    }},
                    title: "Link",
                    aria-label: "Link",
                    aria-haspopup: "dialog",
                    aria-expanded: {move || if open.get() { "true" } else { "false" }},
                    onclick: open_it,
                    {icon(__scope, Icon::Link)}
                }
            }
            PopoverDropdown {
                div { class: "popform", role: "dialog", aria-label: "Edit link",
                    TextInput {
                        id: HREF_FIELD_ID,
                        label: "Link URL",
                        class: "popform__url",
                        placeholder: "https://\u{2026} or /a-page",
                        spellcheck: false,
                        autocomplete: "off",
                        inputmode: "url",
                        value_fn: move || href.get(),
                        oninput: move |v: String| {
                            href.set(v);
                            error.set(String::new());
                        },
                        onsubmit: apply,
                    }
                    label { class: "popform__check",
                        input {
                            r#type: "checkbox",
                            checked: {move || new_tab.get()},
                            oninput: move |v: String| new_tab.set(v == "true"),
                        }
                        "Open in new tab"
                    }
                    if !error.get().is_empty() {
                        p { class: "popform__error", role: "alert", {move || error.get()} }
                    }
                    div { class: "popform__actions",
                        if has_link.get() {
                            button { class: "btn btn--quiet", style: "width:auto", onclick: remove, "Remove" }
                        }
                        span { class: "popform__spacer" }
                        button { class: "btn btn--quiet", style: "width:auto", onclick: close, "Cancel" }
                        button { class: "btn btn--primary", style: "width:auto", onclick: apply, "Apply" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HrefVerdict, judge_href};

    #[test]
    fn a_safe_url_is_trimmed_and_linked() {
        assert_eq!(
            judge_href("  https://example.com/a  "),
            HrefVerdict::Link("https://example.com/a".to_owned())
        );
        assert_eq!(judge_href("/about"), HrefVerdict::Link("/about".to_owned()));
        assert_eq!(
            judge_href("mailto:ed@example.com"),
            HrefVerdict::Link("mailto:ed@example.com".to_owned())
        );
    }

    #[test]
    fn an_empty_field_unlinks() {
        assert_eq!(judge_href(""), HrefVerdict::Unlink);
        assert_eq!(judge_href("   "), HrefVerdict::Unlink);
    }

    #[test]
    fn whitespace_is_reported_apart_from_a_bad_scheme() {
        assert_eq!(
            judge_href("https://exa mple.com"),
            HrefVerdict::Invalid("A link address can't contain spaces.")
        );
        assert_eq!(
            judge_href("javascript:alert(1)"),
            HrefVerdict::Invalid(
                "A link must start with https://, http:// or mailto:, or be a page on this site such as /about."
            )
        );
    }
}
