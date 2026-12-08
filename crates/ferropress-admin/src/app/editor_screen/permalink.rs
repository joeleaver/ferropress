//! The permalink line under the title (`design/revamp/editor.html`'s
//! `.permalink`): the entry's public address on this site, with its slug editable
//! in place. It links to the live page when the entry is published and the address
//! shown is the one the server stored; while the slug or parent has changed and
//! isn't saved yet, it is the address the entry will have.

use rinch::prelude::*;

use super::super::editor_fields;
use super::super::page_editor::PageMeta;
use super::super::{EntityKind, api, focus_field};
use super::EditorCtx;

/// The inline slug input's id (focused when Edit opens it).
const PERMALINK_INPUT_ID: &str = "fp-permalink-input";

/// The slug the address uses: the field, or what the server will derive from the
/// title while the field is empty.
pub(super) fn shown_slug(slug: &str, title: &str) -> String {
    let slug = slug.trim();
    if slug.is_empty() {
        editor_fields::slug_for_title(title)
    } else {
        slug.to_owned()
    }
}

/// The root-relative address an entry with `slug` has: a post at `/slug`, a page
/// under its parent's path (`parent_path` is the parent's own, `about/team`).
pub(super) fn address(kind: EntityKind, slug: &str, parent_path: Option<&str>) -> String {
    match (kind, parent_path) {
        (EntityKind::Page, Some(parent)) if !parent.is_empty() => {
            format!("/{}/{slug}", parent.trim_matches('/'))
        }
        _ => format!("/{slug}"),
    }
}

/// The site's host as the browser reached the admin (`joeleaver.com`): the admin
/// is served by the site itself.
fn site_host() -> String {
    web_sys::window()
        .and_then(|w| w.location().host().ok())
        .unwrap_or_default()
}

/// Whether the line links to the live page: the stored entry is published and the
/// address shown is the one it was stored under.
pub(super) fn links_live(saved_status: Option<&str>, stored: Option<&str>, shown: &str) -> bool {
    saved_status == Some("published") && stored == Some(shown)
}

/// The permalink line. `page_list` resolves a page's parent path.
#[component]
pub(super) fn permalink_line(
    ectx: EditorCtx,
    page_meta: PageMeta,
    page_list: Signal<Vec<api::PageSummary>>,
) -> NodeHandle {
    let EditorCtx {
        kind,
        title,
        slug,
        slug_follows,
        save_state,
        ..
    } = ectx;
    let editing = Signal::new(false);
    let slug_now = Memo::new(move || shown_slug(&slug.get(), &title.get()));
    let path = Memo::new(move || {
        let parent_path = match kind.get() {
            EntityKind::Page => page_meta.parent.get().and_then(|id| {
                page_list
                    .get()
                    .into_iter()
                    .find(|p| p.id == id)
                    .map(|p| p.path)
            }),
            EntityKind::Post => None,
        };
        let shown = slug_now.get();
        let full = address(kind.get(), &shown, parent_path.as_deref());
        // The part before the slug, so the slug alone can be set apart.
        let prefix = full[..full.len() - shown.len()].to_owned();
        (prefix, shown, full)
    });
    let live = Memo::new(move || {
        let saved_status = save_state
            .baseline
            .get()
            .map(|b| b.fields.status)
            .filter(|_| ectx.current_id.get().is_some());
        links_live(
            saved_status.as_deref(),
            save_state.permalink.get().as_deref(),
            &path.get().2,
        )
    });
    let open_edit = move || {
        editing.set(true);
        focus_field(PERMALINK_INPUT_ID);
    };
    let host = site_host();
    let host_b = host.clone();
    let host_c = host.clone();
    let host_d = host.clone();
    rsx! {
        div { class: "permalink",
            if !editing.get() {
                // A title with nothing to make a slug from (empty, or only
                // punctuation): the slug is still the author's to set.
                if slug_now.get().is_empty() {
                    span { class: "permalink__link",
                        {host_d.clone()}
                        {move || path.get().0}
                        em { "no slug yet" }
                    }
                } else if live.get() {
                    a {
                        class: "permalink__link",
                        href: {move || path.get().2},
                        target: "_blank",
                        rel: "noopener",
                        {host.clone()}
                        {move || path.get().0}
                        code { {move || path.get().1} }
                    }
                } else {
                    span { class: "permalink__link",
                        {host_b.clone()}
                        {move || path.get().0}
                        code { {move || path.get().1} }
                    }
                }
                button {
                    r#type: "button",
                    aria-label: "Edit the permalink",
                    onclick: open_edit,
                    "Edit"
                }
            }
            if editing.get() {
                span { class: "permalink__edit",
                    {host_c.clone()}
                    {move || path.get().0}
                    input {
                        id: PERMALINK_INPUT_ID,
                        class: "permalink__input",
                        aria-label: "Slug",
                        spellcheck: "false",
                        value: {move || slug.get()},
                        placeholder: {move || editor_fields::slug_for_title(&title.get())},
                        oninput: move |v: String| editor_fields::edit_slug(slug, slug_follows, v),
                        onkeydown: move |k: &KeyEventData| {
                            if k.key != "Enter" && k.key != "Escape" {
                                return false;
                            }
                            editing.set(false);
                            true
                        },
                    }
                    button {
                        class: "permalink__done",
                        r#type: "button",
                        onclick: move || editing.set(false),
                        "Done"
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
    fn the_slug_falls_back_to_the_titles() {
        assert_eq!(shown_slug(" my-post ", "Ignored"), "my-post");
        assert_eq!(shown_slug("", "Hello World"), "hello-world");
    }

    #[test]
    fn a_post_sits_at_the_root_and_a_page_under_its_parent() {
        assert_eq!(address(EntityKind::Post, "hello", Some("about")), "/hello");
        assert_eq!(
            address(EntityKind::Page, "team", Some("about")),
            "/about/team"
        );
        assert_eq!(
            address(EntityKind::Page, "team", Some("/about/x/")),
            "/about/x/team"
        );
        assert_eq!(address(EntityKind::Page, "about", None), "/about");
    }

    #[test]
    fn it_links_only_to_a_published_address_as_stored() {
        assert!(links_live(Some("published"), Some("/hello"), "/hello"));
        assert!(!links_live(Some("published"), Some("/hello"), "/hello-2"));
        assert!(!links_live(Some("draft"), Some("/hello"), "/hello"));
        assert!(!links_live(None, None, "/hello"));
    }
}
