//! # ferropress-http
//!
//! The owned, in-process HTTP server (axum). Ferropress NEVER delegates public
//! delivery to a host's static hosting — serving is owned, which is the hard
//! portability rule. This crate:
//!   * serves rendered HTML pages (v1: SSR-on-demand via [`ferropress_serve`];
//!     the prerendered-from-[`BlobStore`] hot path is a later increment),
//!   * exposes the small rhypedb-backed **island API** (see [`island`]): semantic
//!     search via [`RhypeStore::vector_search`] and live comments over the
//!     `Comment` entity.
//!
//! INVARIANT (#6): routing / static serving / the island API are OWNED in
//! process — there is no port trait for HTTP. Only the data side ([`RhypeStore`],
//! [`BlobStore`]) is injected, plus the render/theme collaborators carried on
//! [`AppState`].

use std::net::SocketAddr;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeader;

use ferropress_core::error::CoreError;
#[cfg(doc)]
use ferropress_core::{ports::BlobStore, store::RhypeStore};
use ferropress_serve::{Resolved, TaxonomyHandle};

pub mod admin;
mod author_links;
mod comment_fields;
mod core_scripts;
mod error_pages;
pub mod feed;
mod fields;
mod forms;
mod health;
pub mod import;
pub mod island;
pub mod mcp;
pub mod media;
mod public_doc;
mod route_paths;
mod search_results;
pub mod seo;
mod site_files;
mod state;
mod theme_assets;
pub mod theme_preview;
mod wordpress_links;

pub use admin::AdminConfig;
pub use admin::reconcile_media_usage;
pub use forms::{FormIntake, TrustedProxy};
pub use state::AppState;

/// The HTTP server. Constructed from [`AppState`], then [`HttpServer::serve`]d.
pub struct HttpServer {
    state: AppState,
}

impl HttpServer {
    pub fn new(state: AppState) -> Self {
        Self { state }
    }

    /// Bind `addr` and serve until shutdown.
    ///
    /// Both failure points cross into [`ferropress_core::error::Result`], which
    /// has no `From<std::io::Error>` / `From<axum>` impl, so each is mapped into a
    /// [`CoreError`] explicitly: a bind failure is a misconfigured port
    /// ([`CoreError::Unavailable`]); a mid-serve failure is a backend fault
    /// ([`CoreError::Store`]).
    pub async fn serve(self, addr: SocketAddr) -> ferropress_core::error::Result<()> {
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| CoreError::Unavailable(format!("binding {addr}: {e}")))?;
        // The address bound, not the one asked for: with port 0 the system picks the port,
        // and this line is how a caller (the server's own end-to-end tests) learns it.
        let addr = listener
            .local_addr()
            .map_err(|e| CoreError::Unavailable(format!("reading the bound address: {e}")))?;

        tracing::info!(%addr, "ferropress-http listening");

        serve_listener(listener, router(self.state)).await
    }
}

/// Run the serve loop for `app` on an already-bound `listener` until shutdown.
/// [`HttpServer::serve`] binds and then delegates here; a test binds an ephemeral
/// port and drives the real loop over a socket.
pub async fn serve_listener(
    listener: tokio::net::TcpListener,
    app: Router,
) -> ferropress_core::error::Result<()> {
    // The peer's address reaches the handlers: form intake counts posts by client.
    let app = app.into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .await
        .map_err(|e| CoreError::Store(format!("http serve loop failed: {e}")))
}

/// Convenience free function mirroring the composition-root call shape
/// (`http::serve(state, addr)`).
pub async fn serve(state: AppState, addr: SocketAddr) -> ferropress_core::error::Result<()> {
    HttpServer::new(state).serve(addr).await
}

/// Build the axum [`Router`]: the liveness and readiness probes, the (deferred) island API, and a
/// fallback that resolves + SSR-renders the requested page.
///
/// Exposed (not private) so an integration test can drive the EXACT same handler
/// graph the server serves, without binding a socket (via `tower::ServiceExt`
/// `oneshot`).
///
/// Static *media* (user content) is served from the [`BlobStore`] via the
/// [`media::serve`] handler (not `ServeDir`) so the port stays the single source of
/// content bytes. The island bundle below is different: it is a *build artifact* (the
/// `wasm-bindgen` output), not content, so it is served straight from the build dir
/// via [`ServeDir`].
pub fn router(state: AppState) -> Router {
    // Every public route before the fallback — health, the island APIs, media originals,
    // feeds and the search-engine documents — comes from the ONE table in
    // [`route_paths`], which is also what the admin Redirects API reads to refuse a redirect
    // that could never fire. Add a public route THERE, never with a `.route(…)` here.
    let mut app = Router::new();
    for route in route_paths::PublicRoute::ALL {
        app = app.route(&route.pattern(), route.handler());
    }
    let mut app = app
        // Static-first hot path is the fallback: it consults the prerender
        // BlobStore cache first (via `ferropress_serve::serve_path`) and only
        // falls through to an on-demand SSR render — populating the cache — on a
        // miss.
        .fallback(serve_page);

    // Serve the built wasm island bundle (JS + `_bg.wasm`) at `/_fp/islands` when
    // a bundle dir is configured. `ServeDir`'s mime_guess returns the right
    // `text/javascript` + `application/wasm` content types for ESM + wasm loading.
    // Theme static assets, from the in-memory theme registry (see [`theme_assets`]).
    app = app.route(
        &format!(
            "{}/{{id}}/{{version}}/{{*path}}",
            route_paths::THEME_ASSETS_MOUNT
        ),
        get(theme_assets::serve),
    );

    if let Some(dir) = &state.islands_dir {
        // The islands load as module scripts, which a sandboxed theme preview (an opaque
        // origin) can only fetch with CORS; they are public files, so any origin may read
        // them (theme-editing design, section 4.3).
        app = app.nest_service(
            route_paths::ISLANDS_MOUNT,
            SetResponseHeader::overriding(
                ServeDir::new(dir),
                axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN,
                axum::http::HeaderValue::from_static("*"),
            ),
        );
    }

    // Admin API + SPA (and MCP), only when configured. The API (login/session-guarded posts)
    // is always available once an `AdminConfig` is present; the SPA shell + wasm
    // bundle are additionally gated on a built bundle dir, so the API is testable
    // without a wasm build.
    if let Some(admin_cfg) = &state.admin {
        app = app.merge(admin::api_routes());
        // MCP at `/mcp`: the admin's abilities for agents, behind per-user API tokens.
        app = app.merge(mcp::routes(&state));
        // The sandboxed theme preview frame: authenticated by its token, signed with the
        // admin's key (see [`theme_preview`]).
        app = app.merge(theme_preview::routes());
        if let Some(dir) = &admin_cfg.bundle_dir {
            app = app
                // `/admin` is the ONE canonical admin URL (the session cookie is scoped to it
                // and every link points there); `/admin/` 301s to it rather than serving a
                // second copy of the shell. The SPA keeps its screens in memory, not in the
                // URL, so there are no deeper client routes to serve the shell for.
                .route(route_paths::ADMIN_SHELL, get(admin::shell))
                .route(
                    &format!("{}/", route_paths::ADMIN_SHELL),
                    get(admin::redirect_to_shell),
                )
                .nest_service(route_paths::ADMIN_BUNDLE_MOUNT, ServeDir::new(dir));
        }
    }

    // A ROUTED path hit with a method it doesn't serve answers 405 in its namespace's format
    // (JSON under the APIs, HTML elsewhere); axum keeps the `Allow` header. Registered LAST:
    // it applies to the routes present when it is called.
    app.method_not_allowed_fallback(error_pages::method_not_allowed)
        .with_state(state)
}

/// The page fallback: serve the request path **cache-first**.
///
/// Delegates to [`ferropress_serve::serve_path`], which tries the prerender
/// [`BlobStore`] cache and only renders-on-demand (then populates the cache) on a
/// miss — so the steady state is a static blob read, not a fresh render. The
/// `Resolved` outcome maps to a status code exactly as before; the cache is
/// best-effort inside `serve_path`, so a blob fault degrades to SSR rather than a
/// 500. The real cause of a 500 is logged but never leaked.
pub(crate) async fn serve_page(State(state): State<AppState>, req: Request) -> Response {
    // The path as the request line carries it (percent-encoded, or raw UTF-8), and the same
    // path decoded exactly once: the form slugs, page paths and term chains are stored and
    // compared in (`ferropress_core::url`'s `request_path` module). Everything below resolves
    // the decoded path; the redirect and media-alias tables take the raw one and key it with
    // the same decoding themselves (`ferropress_core::redirects::lookup_key`). `None` is a
    // path no stored path can equal (bad UTF-8, an encoded `/`, a control character, a dot
    // segment): it is answered as not found once the namespace and method checks have run.
    let raw = req.uri().path().to_owned();
    let decoded = ferropress_core::decode_request_path(&raw);
    let namespace_path = decoded.as_deref().unwrap_or(&raw);

    // An unknown path under a machine-API namespace is a JSON 404 whatever the method — never
    // an HTML page, never routed through the redirect table or the page resolver.
    if error_pages::is_api_path(namespace_path) {
        return error_pages::api_not_found();
    }
    // Pages are read-only: anything but GET/HEAD is a 405 naming the methods that work. This
    // runs BEFORE the redirect table on purpose: a recorded 301 forwards a *page read*, and
    // a POST to a moved page's old path must not be bounced onward as if it were one.
    if !error_pages::is_page_method(req.method()) {
        return error_pages::page_method_not_allowed(&state, namespace_path);
    }
    let Some(path) = decoded else {
        return error_pages::page_not_found(&state, &raw).await;
    };

    // A WordPress ID, date or feed link (`/?p=42`, `/?m=201601`, `/?feed=rss2`) on an imported
    // site, then a search (`/?s=words`), which answers on every site. Only a root request with a query is looked
    // at, so a plain `/` costs nothing more. As in WordPress an ID link wins over a search,
    // and a search over a date link or the site's feed (`wordpress_links` leaves those alone).
    if let Some(query) = req.uri().query()
        && ferropress_serve::slug_from_path(&path).is_empty()
    {
        if let Some(response) = wordpress_links::respond(&state, query).await {
            return response;
        }
        if let Some(response) = search_results::respond(&state, query, &raw).await {
            return response;
        }
    }

    // A site file is answered first: its path was claimed when it was uploaded, so nothing
    // below holds it (`site_files`), and a lookup that misses is one `HashMap` probe.
    if let Some(file) = state.site_files.lookup(&path) {
        return site_files::serve(&state, req.method(), req.headers(), &path, file).await;
    }

    // A structural `/page/1` suffix is redundant — page 1's canonical URL is the bare base
    // (no suffix; `ferropress_serve`'s own routing never even treats "n == 1" as a pagination
    // suffix — see `strip_page_suffix` — so `/page/1` would otherwise just 404 or fall through
    // to nothing). 301 it to the bare base BEFORE the redirect-table lookup below (this is
    // canonical-URL normalization, not a recorded redirect: nothing is written to the
    // `Redirect` table for it). Claim-only-on-resolve extends here too: fire ONLY when the
    // stripped base actually resolves as the front page or a live archive — the reserved
    // `page` top-level slug guarantees no legitimate PERMALINK content can occupy this exact
    // shape, but a base that resolves to NEITHER must still fall through to the ordinary 404
    // flow rather than 301 to a dead page.
    if let Some(base) = strip_bare_page_one_suffix(&path)
        && (base.is_empty()
            || state.taxonomies.term_path_owns(base)
            || is_posts_page_path(&state, base))
    {
        return page_one_to_base(&req, base);
    }

    // Whenever the site has a live posts page (homepage set to a static page, one picked or
    // not), the post listing lives at the posts page (WordPress's `page_for_posts`): the
    // root's own `/page/{n}` is sent to the same page there
    // (`ferropress_serve::root_listing_moved_to`). Canonical-URL normalization like the
    // `/page/1` rule above, so it outranks the redirect table and carries the query across.
    if let Some(("", n)) =
        ferropress_serve::strip_page_suffix(ferropress_serve::slug_from_path(&path))
        && let Some(to) = ferropress_serve::root_listing_moved_to(&state.chrome().chrome(), n)
    {
        return page_one_to_base(&req, to.trim_start_matches('/'));
    }

    // The comments feed and every live term archive's feed are claimed here, before the
    // redirect table (they are system URLs, like the archives they belong to).
    if let Some(route) = ferropress_serve::feed_route(&state.taxonomies.current(), &path) {
        return feed::serve_route(&state, req.headers(), route).await;
    }
    // So is a published post's or page's own comments feed (`<permalink>/feed`).
    if let Some(response) = feed::entry_feed(&state, req.headers(), &path).await {
        return response;
    }

    // A moved URL 301s to its new home BEFORE the cache is consulted, so a renamed/re-parented
    // page's old path forwards instead of serving a stale blob or 404ing. The shadow-guard (the
    // admin handler deletes a redirect when a live page later takes that path) keeps a redirect
    // from masking a real page; the table itself never redirects the site root. A live TERM
    // ARCHIVE is the same kind of shadow-guard win: it always wins over a stale 301 recorded
    // before the archive existed (or before a term reused a once-redirected path), so the
    // redirect table is consulted only when no archive currently claims this path — `serve_path`
    // below resolves the archive branch itself on the fall-through. Ownership is checked on the
    // STRIPPED pagination base (see `path_is_front_or_archive_owned`), not just the raw path —
    // otherwise only an archive's bare page-1 path counted as "owned" and a stale 301 recorded
    // at `{archive}/page/{n}` would shadow the archive's own later pages.
    //
    // The table is kept on its own feed, ahead of the regen loop (`ferropress_serve`'s
    // `redirect_feed`), so a redirect can run ahead of the content it points to: after a rename
    // /a → /b committed while the loop is behind, /a 301s to /b at once but /b can 404 until the
    // loop applies the page's own change. That corrects itself when the loop catches up.
    if !path_is_front_or_archive_owned(&state.taxonomies, &path)
        && !posts_listing_owns(&state, &path)
        && let Some(target) = state.redirects.lookup(&raw)
    {
        let status = StatusCode::from_u16(target.status).unwrap_or(StatusCode::MOVED_PERMANENTLY);
        return (status, [(axum::http::header::LOCATION, target.to)]).into_response();
    }

    // The static front page is shown at `/`, and its own address goes there, as in WordPress.
    // It follows the setting and the page being published, so nothing is recorded; a redirect
    // recorded at the address, and an archive that has it, come first.
    if front_page_owns(&state, &path) {
        return front_page_to_root(&req);
    }

    // A date or author archive ranks below the redirect table (and content), so its
    // `/page/1` → base normalization comes only now: a redirect recorded from
    // `{period}/page/1` wins.
    if let Some(base) = strip_bare_page_one_suffix(&path)
        && (date_archive_owns(&state, base).await || author_links::archive_owns(&state, base).await)
    {
        return page_one_to_base(&req, base);
    }

    // An author's feed ranks as the author's archive does: below the redirect table, and
    // never served while content shadows the archive (it then resolves like any path).
    if let Some(response) = author_links::serve_feed(&state, req.headers(), &path).await {
        return response;
    }

    // The render's cache ticket is taken BEFORE the live snapshots below are read: its tag
    // claims the render saw every change the regen loop had applied by then.
    let render = state.cache.begin_render();
    let chrome = state.chrome();
    // The live theme for this request, its fallback revision included: a page the live
    // revision's templates fail to render is rendered with the fallback (theme editing).
    let theme = state.theme.serving();
    match theme
        .serve_path(
            &state.store,
            &render,
            state.custom.as_ref(),
            &chrome.chrome(),
            &path,
        )
        .await
    {
        Resolved::Found(html) => (StatusCode::OK, Html(html)).into_response(),
        // Nothing at this path. A later page of an archive that moved (`/category/old/page/3`,
        // with `/category/old` redirected to a live archive) goes to the same page there; a
        // moved term records one redirect, not one per page (`RedirectMap::lookup_archive_page`).
        // Asked only now, so it never hides a real page whose path ends in `page/{n}`. Then a
        // media item's old upload path is the last thing tried before the not-found page, so
        // an alias never shadows a route, an archive, a redirect or content
        // (`ferropress_core::media_aliases`, "Precedence").
        Resolved::NotFound => {
            // A moved post's or page's comments feed follows it: `/old/feed` → `/new/feed`.
            if let Some(response) = feed::moved_entry_feed(&state, &raw).await {
                return response;
            }
            // The posts page's listing pages move with it the same way (WordPress's old-slug
            // redirect keeps the page number too): `/old-blog/page/2` → `/blog/page/2`.
            if let Some(target) = state.redirects.lookup_archive_page(&raw, |listing| {
                state.taxonomies.term_path_owns(listing) || posts_listing_owns(&state, listing)
            }) {
                let status =
                    StatusCode::from_u16(target.status).unwrap_or(StatusCode::MOVED_PERMANENTLY);
                return (status, [(axum::http::header::LOCATION, target.to)]).into_response();
            }
            // An imported WordPress author's old address goes to the same place in the
            // author's archive here, asked only now so it never hides anything live.
            if let Some(response) = author_links::old_address(&state, &path, req.uri().query()) {
                return response;
            }
            match state.media_aliases.lookup(&raw) {
                Some(location) => (
                    StatusCode::MOVED_PERMANENTLY,
                    [(axum::http::header::LOCATION, location)],
                )
                    .into_response(),
                None => error_pages::page_not_found(&state, &path).await,
            }
        }
        Resolved::Error(err) => {
            // Log the real cause; return a generic body so internals never leak.
            tracing::error!(%path, error = %err, "page render failed");
            error_pages::page_server_error(&state)
        }
    }
}

/// Strip a trailing structural `/page/1` suffix — the exact literal `"page/1"` as the
/// path's last two segments — returning the base beneath it (`""` for the bare
/// `/page/1`). `None` for any other shape, INCLUDING a different page number: `/page/2`
/// must never redirect (n != 1 is a real page), and `/page/1extra` or a non-numeric
/// segment isn't this suffix at all. This is the ONE dedicated "n == 1" case;
/// `ferropress_serve`'s own `strip_page_suffix` deliberately never treats n == 1 as a
/// pagination suffix (this 301 rule is what handles it, one layer up).
fn strip_bare_page_one_suffix(path: &str) -> Option<&str> {
    let trimmed = path.trim_start_matches('/').trim_end_matches('/');
    if trimmed == "page/1" {
        Some("")
    } else {
        trimmed.strip_suffix("/page/1")
    }
}

/// The `301` from a listing's `{base}/page/1` to its own `base` (`""` is the front page).
/// Pure canonical-URL normalization of the SAME resource (never a recorded redirect), so
/// unlike the Redirect-table 301s — which forward to an author-authored DIFFERENT
/// destination, where dropping the query is defensible — the query string is carried
/// across, exactly as WordPress's own canonical redirect does: params (UTM tags, etc.) on
/// `/page/1?utm=...` survive the hop to `/?utm=...`.
///
/// `base` is decoded (a stored term chain, or a decoded request path), so the `Location` is
/// it percent-encoded once ([`ferropress_core::encode_path`]): `/category/café/page/1` goes to
/// `/category/caf%C3%A9`.
fn page_one_to_base(req: &Request, base: &str) -> Response {
    let location = if base.is_empty() {
        "/".to_owned()
    } else {
        ferropress_core::encode_path(&format!("/{base}"))
    };
    let location = match req.uri().query() {
        Some(q) if !q.is_empty() => format!("{location}?{q}"),
        _ => location,
    };
    (
        StatusCode::MOVED_PERMANENTLY,
        [(axum::http::header::LOCATION, location)],
    )
        .into_response()
}

/// Whether `path` is the own address of the static front page (published, so shown at `/`),
/// and no term archive has it.
fn front_page_owns(state: &AppState, path: &str) -> bool {
    let settings = state.settings.current();
    let path = ferropress_serve::slug_from_path(path);
    state
        .content_index
        .current()
        .front_page_href(settings.front_page_id)
        .is_some_and(|own| ferropress_serve::slug_from_path(own) == path)
        && !state.taxonomies.term_path_owns(path)
}

/// The `301` from the static front page's own address to `/`, its query kept. No browser or
/// CDN may remember it: a 301 is otherwise kept for good, and would still hide the page at
/// its own address after the owner picks another front page.
fn front_page_to_root(req: &Request) -> Response {
    let mut response = page_one_to_base(req, "");
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

/// Whether the trimmed key `base` is a live date archive's page-1 path (see
/// [`ferropress_serve::is_date_archive`]). A store fault answers no: the `/page/1` request
/// then falls through to the ordinary resolution instead of failing.
async fn date_archive_owns(state: &AppState, base: &str) -> bool {
    let index = state.content_index.current();
    let settings = state.settings.current();
    match ferropress_serve::is_date_archive(&state.store, &index, &settings, base).await {
        Ok(owned) => owned,
        Err(e) => {
            tracing::warn!(%base, error = %e, "checking for a date archive failed");
            false
        }
    }
}

/// Whether the live posts page's listing (`reading.page_for_posts`) answers `path`: the posts
/// page's own path, or one of its `/page/{n}` pages. The read path's twin of
/// [`path_is_front_or_archive_owned`]: a redirect recorded at one of these paths is never used,
/// so the table is not consulted for them and the admin refuses to record one. Deliberately
/// NOT part of that function: content moves use it to decide whether to record a move's
/// redirect, and the posts page's OLD path must still get one when the page is renamed.
pub(crate) fn posts_listing_owns(state: &AppState, path: &str) -> bool {
    let term_path = ferropress_serve::slug_from_path(path);
    let base = ferropress_serve::strip_page_suffix(term_path).map_or(term_path, |(base, _)| base);
    !base.is_empty() && state.chrome().chrome().posts_page_at(base).is_some()
}

/// Whether `base` (a path without a page suffix) is the live posts page's own path, so its
/// `/page/1` is the listing's page 1. Exact, unlike [`posts_listing_owns`]: `/blog/page/2/page/1`
/// is no listing page at all and must not be normalized to `/blog/page/2`.
fn is_posts_page_path(state: &AppState, base: &str) -> bool {
    let base = ferropress_serve::slug_from_path(base);
    !base.is_empty() && state.chrome().chrome().posts_page_at(base).is_some()
}

/// Whether `path` is currently claimed by the front page or a live term archive —
/// INCLUDING a paginated `/page/{n}` suffix. Strips the SAME structural suffix
/// [`ferropress_serve::strip_page_suffix`] does before checking ownership of the STRIPPED
/// base, so `/category/fiction/page/2` is recognized as archive-owned exactly like its own
/// page-1 path `/category/fiction` is — closing the asymmetry where only an archive's BARE
/// path counted as "owned" for shadow-guard purposes, letting a stale 301 recorded at
/// `{archive}/page/{n}` mask the archive's own later pages. Falls back to checking the raw
/// path when there is no suffix (the ordinary, unpaginated case) — a non-canonical page-number
/// spelling (rejected by `strip_page_suffix`) is simply treated as an ordinary path here too.
///
/// Shared by both shadow-guard call sites: [`serve_page`]'s redirect-table lookup (serve-time
/// — a live archive/front page always wins over a stale 301) and
/// `admin::content_ops::upsert_redirect` (write-time — never RECORD a redirect FROM a path a
/// live archive/front page currently owns).
pub(crate) fn path_is_front_or_archive_owned(taxonomies: &TaxonomyHandle, path: &str) -> bool {
    // A feed the fallback claims (the comments feed, a live archive's feed) is owned too.
    if ferropress_serve::feed_route(&taxonomies.current(), path).is_some() {
        return true;
    }
    let term_path = ferropress_serve::slug_from_path(path);
    // The bare front page itself — never reachable through `strip_page_suffix` (that only ever
    // matches a `/page/{n}` SUFFIX), and never a real `Redirect::from_path` either (the empty
    // string is not a valid Page path), but always front-owned by definition.
    if term_path.is_empty() {
        return true;
    }
    match ferropress_serve::strip_page_suffix(term_path) {
        Some((base, _n)) => base.is_empty() || taxonomies.term_path_owns(base),
        None => taxonomies.term_path_owns(path),
    }
}

#[cfg(test)]
mod test_hash;
#[cfg(test)]
mod tests;
