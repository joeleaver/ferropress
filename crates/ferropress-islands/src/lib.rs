//! # ferropress-islands
//!
//! The public site's interactive **rinch islands** — small, independently-mounted
//! reactive components hydrated into the otherwise-static prerendered HTML. They
//! are the only client-side interactivity on the public site; page chrome +
//! content arrive as prerendered HTML, and each island mounts into its own
//! placeholder element via `rinch_web::mount_selector`.
//!
//! Two islands:
//!   * [`comments::comments_island`] → `#fp-comments` — live comments over
//!     `/api/comments` (list approved + post a pending comment).
//!   * [`search::search_island`] → `#fp-search` (the masthead) and every
//!     `[data-fp-island="search"]` — search over `/api/search` (by meaning or by
//!     keyword, as the server's store allows).
//!
//! Built to a wasm32 `cdylib` by `cargo xtask build-islands` and served at
//! `/_fp/islands`; the page chrome emits the placeholder elements + the ESM
//! `<script>` that calls [`start`]. See the crate `Cargo.toml` for why this lives
//! outside the host workspace. The islands use raw HTML elements + a single
//! injected stylesheet rather than the rinch component library, take their look
//! from the host theme, and inject nothing that restyles the host page (see
//! [`styles`] and `docs/islands.md`).

mod api;
mod comments;
mod search;
mod styles;

use rinch_core::element::ThemeProviderProps;
use wasm_bindgen::prelude::*;

/// WASM entry point: inject the island stylesheet, then mount each island into
/// its placeholder element (a no-op when an element is absent, so a page that
/// omits one island simply doesn't get it).
#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    styles::inject_island_styles();

    let theme = styles::island_theme();
    rinch_web::mount_selector("#fp-search", theme.clone(), search::search_island);
    mount_search_widgets(&theme);
    // A page with no entry of its own (`/` with no static front page) has no thread.
    if let Some(target) = api::current_target() {
        rinch_web::mount_selector("#fp-comments", theme, move |scope| {
            comments::comments_island(scope, target)
        });
    }
}

/// Mount the search island into every Search widget on the page (a sidebar can hold more
/// than one, so this is every match, not the first like `mount_selector`).
fn mount_search_widgets(theme: &ThemeProviderProps) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Ok(hosts) = doc.query_selector_all(r#"[data-fp-island="search"]"#) else {
        return;
    };
    for i in 0..hosts.length() {
        if let Some(host) = hosts
            .item(i)
            .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
        {
            rinch_web::mount_into(&host, theme.clone(), search::search_island);
        }
    }
}
