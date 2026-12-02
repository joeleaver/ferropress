//! Browsing the media library a page at a time: the state the Media screen and the
//! picker's "Media library" tab share ([`Browser`]), how a page is fetched, and the
//! pieces both render — the search box, the grid of proofs and the pager
//! (`design/media-mockup.html`).
//!
//! A proof is a thumbnail button. The one that is selected gets printer's crop marks
//! (`aria-pressed="true"`, styled in `styles/media.rs`).

use std::rc::Rc;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{AuthCtx, Load, api};

/// Proofs per page.
pub(super) const PER_PAGE: usize = 40;

/// One page of the library, its query, and which proof is selected. All signals, so
/// it is `Copy` and every closure can hold it.
#[derive(Clone, Copy)]
pub(super) struct Browser {
    pub(super) items: Signal<Vec<api::MediaSummary>>,
    /// Matching media across every page.
    pub(super) total: Signal<usize>,
    /// The page showing, 1-based.
    pub(super) page: Signal<usize>,
    pub(super) page_count: Signal<usize>,
    /// The search text the showing page was fetched for.
    pub(super) query: Signal<String>,
    pub(super) load: Signal<Load>,
    pub(super) selected: Signal<Option<u64>>,
    /// Bumped per fetch, so only the newest answer lands (typing a search fires
    /// several, and they can come back out of order).
    generation: Signal<u64>,
}

impl Browser {
    pub(super) fn new() -> Self {
        Browser {
            items: Signal::new(Vec::new()),
            total: Signal::new(0),
            page: Signal::new(1),
            page_count: Signal::new(1),
            query: Signal::new(String::new()),
            load: Signal::new(Load::Loading),
            selected: Signal::new(None),
            generation: Signal::new(0),
        }
    }

    /// Start over: no search, the first page, nothing selected; then fetch it.
    pub(super) fn open(self, auth: AuthCtx) {
        self.query.set(String::new());
        self.selected.set(None);
        self.items.set(Vec::new());
        self.go(1, auth);
    }

    /// Search for `q` from its first page.
    pub(super) fn search(self, q: String, auth: AuthCtx) {
        self.query.set(q);
        self.go(1, auth);
    }

    /// Fetch `page` of the current query. A page past the end (the last image on the
    /// last page was just deleted) falls back to the last page there is.
    pub(super) fn go(self, page: usize, auth: AuthCtx) {
        self.generation.update(|g| *g += 1);
        let generation = self.generation.get();
        self.load.set(Load::Loading);
        spawn_local(async move {
            let q = self.query.get();
            let mut result = api::list_media(page, PER_PAGE, &q).await;
            if let Ok(p) = &result
                && p.items.is_empty()
                && page > p.page_count()
            {
                result = api::list_media(p.page_count(), PER_PAGE, &q).await;
            }
            if self.generation.get() != generation {
                return;
            }
            match result {
                Ok(p) => {
                    self.page.set(p.page);
                    self.page_count.set(p.page_count());
                    self.total.set(p.total);
                    self.items.set(p.items);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(_)) => self.load.set(Load::Error),
            }
        });
    }

    /// Fetch the showing page again (after an upload, an alt edit or a delete).
    pub(super) fn reload(self, auth: AuthCtx) {
        self.go(self.page.get(), auth);
    }

    /// The selected item, if it is on the showing page.
    pub(super) fn selected_item(self) -> Option<api::MediaSummary> {
        let id = self.selected.get()?;
        self.items
            .with(|items| items.iter().find(|m| m.id == id).cloned())
    }
}

/// A proof's caption: the file name, or the id when the upload had none.
pub(super) fn proof_name(item: &api::MediaSummary) -> String {
    if item.filename.trim().is_empty() {
        format!("Image {}", item.id)
    } else {
        item.filename.clone()
    }
}

/// The galley count: "1 image", "14 images", and "No images" for none.
pub(super) fn count_label(total: usize) -> String {
    match total {
        0 => "No images".to_owned(),
        1 => "1 image".to_owned(),
        n => format!("{n} images"),
    }
}

/// The pager's middle text.
pub(super) fn pager_label(page: usize, page_count: usize) -> String {
    format!("Page {page} of {page_count}")
}

/// The search box. Each keystroke searches from page 1 (stale answers are dropped by
/// [`Browser::go`]).
#[component]
pub(super) fn media_search(browser: Browser, auth: AuthCtx) -> NodeHandle {
    rsx! {
        input {
            class: "input library__search",
            r#type: "search",
            placeholder: "Search by file name or alt text",
            aria-label: "Search media",
            value: {move || browser.query.get()},
            oninput: move |q: String| browser.search(q, auth),
        }
    }
}

/// The grid of proofs for the showing page, its loading and empty states, and the
/// pager. Clicking a proof selects it and calls `on_select` with its id.
#[component]
pub(super) fn proof_grid(
    browser: Browser,
    auth: AuthCtx,
    on_select: Rc<dyn Fn(u64)>,
    empty_text: &'static str,
) -> NodeHandle {
    rsx! {
        div {
            if matches!(browser.load.get(), Load::Error) {
                div { class: "galley__state err", "The media library couldn\u{2019}t be loaded." }
            }
            if matches!(browser.load.get(), Load::Loading) && browser.items.with(Vec::is_empty) {
                div { class: "galley__state", "Loading images\u{2026}" }
            }
            // With no search, an empty library is the caller's to describe (the Media
            // screen has its own empty state); `empty_text` is shown only when given.
            if matches!(browser.load.get(), Load::Ready)
                && browser.items.with(Vec::is_empty)
                && !(browser.query.get().trim().is_empty() && empty_text.is_empty())
            {
                div { class: "galley__state",
                    {move || if browser.query.get().trim().is_empty() {
                        empty_text.to_owned()
                    } else {
                        format!("No images match \u{201c}{}\u{201d}.", browser.query.get().trim())
                    }}
                }
            }
            ul { class: "proofs",
                for item in browser.items.get() {
                    li { key: item.id,
                        {proof(__scope, browser, item.clone(), on_select.clone())}
                    }
                }
            }
            if browser.page_count.get() > 1 {
                nav { class: "pager", aria-label: "Pages",
                    button {
                        class: "btn btn--ghost",
                        disabled: {move || browser.page.get() <= 1},
                        onclick: move || browser.go(browser.page.get().saturating_sub(1).max(1), auth),
                        "Previous"
                    }
                    span { {move || pager_label(browser.page.get(), browser.page_count.get())} }
                    button {
                        class: "btn btn--ghost",
                        disabled: {move || browser.page.get() >= browser.page_count.get()},
                        onclick: move || browser.go(browser.page.get() + 1, auth),
                        "Next"
                    }
                }
            }
        }
    }
}

/// One proof: the thumbnail, its name, and a "No alt text" note when it has none.
#[component]
fn proof(browser: Browser, item: api::MediaSummary, on_select: Rc<dyn Fn(u64)>) -> NodeHandle {
    let id = item.id;
    let name = proof_name(&item);
    let no_alt = item.alt.trim().is_empty();
    let title = name.clone();
    let src = item.url.clone();
    rsx! {
        button {
            class: "proof",
            title: title,
            aria-pressed: {move || if browser.selected.get() == Some(id) { "true" } else { "false" }},
            onclick: move || {
                browser.selected.set(Some(id));
                on_select(id);
            },
            img { class: "proof__img", src: src, alt: "", loading: "lazy" }
            span { class: "proof__name", {name} }
            if no_alt {
                span { class: "proof__noalt", "No alt text" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proof_without_a_file_name_is_named_by_its_id() {
        let item = |filename: &str| api::MediaSummary {
            id: 7,
            filename: filename.to_owned(),
            ..Default::default()
        };
        assert_eq!(proof_name(&item("cat.png")), "cat.png");
        assert_eq!(proof_name(&item("  ")), "Image 7");
    }

    #[test]
    fn counts_and_pages_read_as_words() {
        assert_eq!(count_label(0), "No images");
        assert_eq!(count_label(1), "1 image");
        assert_eq!(count_label(14), "14 images");
        assert_eq!(pager_label(2, 3), "Page 2 of 3");
    }
}
