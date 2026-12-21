//! The search island: a query box that calls `GET /api/search` and lists the
//! matching published posts and pages (title links to the entry; excerpt below).
//! The server answers by meaning where its store can, by keyword otherwise.
//!
//! Search runs on Enter in the box or on the button. The page mounts this island
//! where the theme's `features.search` says search is offered; a search that
//! still fails shows a graceful "unavailable" state.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{self, SearchHit};

/// What the results area is currently showing.
#[derive(Clone, Copy, PartialEq)]
enum State {
    /// No search run yet.
    Idle,
    Searching,
    Results,
    Empty,
    Error,
}

/// One search result (extracted so each item owns its strings — same rinch
/// per-item rendering idiom as the comment rows). The excerpt is optional.
#[component]
fn ResultItem(url: String, title: String, excerpt: String) -> NodeHandle {
    let has_excerpt = !excerpt.is_empty();
    // `excerpt` is read inside the reactive `if`, so hold it in a `Copy` Signal
    // (Rule 4); `url`/`title` are one-shot outside any conditional. `url` is the
    // server-encoded permalink, never a path built here from the slug.
    let excerpt = Signal::new(excerpt);
    // A post with a blank title still needs link text to see, click and announce.
    let title = if title.trim().is_empty() {
        "(no title)".to_owned()
    } else {
        title
    };
    rsx! {
        li { class: "fp-result",
            a { href: url, {title} }
            if has_excerpt {
                span { class: "fp-excerpt", {move || excerpt.get()} }
            }
        }
    }
}

#[component]
pub fn search_island() -> NodeHandle {
    let query = Signal::new(String::new());
    let results = Signal::new(Vec::<SearchHit>::new());
    let state = Signal::new(State::Idle);

    // Run the typed query (Enter in the box and the button share it). A blank query
    // clears the results; a second run while one is in flight is ignored.
    let run = move || {
        let q = query.get().trim().to_owned();
        if q.is_empty() {
            state.set(State::Idle);
            results.set(Vec::new());
            return;
        }
        if matches!(state.get(), State::Searching) {
            return;
        }
        state.set(State::Searching);
        spawn_local(async move {
            match api::fetch_search(&q).await {
                Ok(hits) => {
                    let empty = hits.is_empty();
                    results.set(hits);
                    state.set(if empty { State::Empty } else { State::Results });
                }
                Err(_) => state.set(State::Error),
            }
        });
    };

    rsx! {
        section { class: "fp-island",
            h2 { class: "fp-h2", "Search" }
            div { class: "fp-search-bar",
                input {
                    class: "fp-input",
                    r#type: "search",
                    placeholder: "Search the site…",
                    aria-label: "Search the site",
                    oninput: move |v: String| query.set(v),
                    // Enter searches (consumed, so no form or browser default acts on it).
                    onkeydown: move |k: &KeyEventData| {
                        if k.key != "Enter" {
                            return false;
                        }
                        run();
                        true
                    },
                }
                button {
                    class: "fp-btn",
                    // No reactive `disabled` (see the comments island): the handler
                    // guards against a concurrent search and the label swaps to
                    // "Searching…" for feedback.
                    onclick: run,
                    {move || if matches!(state.get(), State::Searching) { "Searching…" } else { "Search" }}
                }
            }

            if matches!(state.get(), State::Searching) {
                p { class: "fp-state", "Searching…" }
            }
            if matches!(state.get(), State::Empty) {
                p { class: "fp-state", {move || format!("No results for “{}”.", query.get().trim())} }
            }
            if matches!(state.get(), State::Error) {
                p { class: "fp-state err", "Search is unavailable right now." }
            }

            ul { class: "fp-results",
                for hit in results.get() {
                    // Keyed by its URL: a post and a page can share an id, never a URL.
                    ResultItem {
                        key: hit.url.clone(),
                        url: hit.url,
                        title: hit.title,
                        excerpt: hit.excerpt,
                    }
                }
            }
        }
    }
}
