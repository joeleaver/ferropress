//! [`api_routes`]: every admin API route, in one place. The MCP parity table is
//! checked against this file's source (`mcp/parity/tests.rs`), so keep every route here.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post, put};

use super::*;
use crate::AppState;

/// The admin API sub-router (no static serving; that is mounted separately, gated
/// on a bundle dir). Merged into the main router before `with_state`.
pub fn api_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/api/login", post(auth::login))
        .route("/admin/api/logout", post(auth::logout))
        .route("/admin/api/me", get(auth::me))
        // Your own profile (any role): display name, and password (needs the current one).
        .route("/admin/api/profile", put(profile::update))
        .route("/admin/api/profile/password", put(profile::change_password))
        // Your API tokens (bearer credentials for MCP clients): any role, own tokens only.
        .route(
            "/admin/api/profile/tokens",
            get(api_tokens::list).post(api_tokens::create),
        )
        .route(
            "/admin/api/profile/tokens/{id}",
            axum::routing::delete(api_tokens::revoke),
        )
        // Users (WP's Users screen): all `ManageUsers` (Administrator).
        .route("/admin/api/users", get(users::list).post(users::create))
        .route(
            "/admin/api/users/{id}",
            put(users::update).delete(users::delete),
        )
        .route("/admin/api/users/{id}/password", put(users::set_password))
        .route("/admin/api/posts", get(posts::list).post(posts::create))
        // The trash: a static segment, so axum prefers it to `/posts/{id}`.
        .route("/admin/api/posts/trash", get(posts::list_trash))
        .route(
            "/admin/api/posts/{id}",
            get(posts::get_one)
                .put(posts::save)
                .delete(posts::delete_permanently),
        )
        .route("/admin/api/posts/{id}/trash", post(posts::trash))
        .route("/admin/api/posts/{id}/restore", post(posts::restore))
        // Pages: the hierarchical content editor surface (nested permalinks + templates).
        .route("/admin/api/pages", get(pages::list).post(pages::create))
        .route("/admin/api/pages/trash", get(pages::list_trash))
        .route(
            "/admin/api/pages/{id}",
            get(pages::get_one)
                .put(pages::save)
                .delete(pages::delete_permanently),
        )
        .route("/admin/api/pages/{id}/trash", post(pages::trash))
        .route("/admin/api/pages/{id}/restore", post(pages::restore))
        // The theme's page templates, for the editor's Template picker.
        .route("/admin/api/templates", get(pages::templates))
        // Nav menus: CRUD a menu, then reconcile its whole item tree in one PUT. All
        // gated on `ManageMenus` (Editor+).
        .route("/admin/api/menus", get(menus::list).post(menus::create))
        // Static `menus/*` segments (locations, link-candidates) sit alongside the
        // `/menus/{id}` param route: axum's router always prefers a static segment over a
        // `{id}` param REGARDLESS of registration order, so these are never shadowed.
        .route("/admin/api/menus/locations", get(menus::locations))
        .route(
            "/admin/api/menus/locations/{location}",
            put(menus::assign_location),
        )
        // Published Post/Page targets for the admin menu editor's "add item" picker.
        .route(
            "/admin/api/menus/link-candidates",
            get(menus::link_candidates),
        )
        .route(
            "/admin/api/menus/{id}",
            get(menus::get_one).put(menus::update).delete(menus::delete),
        )
        .route("/admin/api/menus/{id}/items", put(menus::save_items))
        // Redirects (WP's Redirection plugin): list/add/edit/delete, the automatic
        // moved-page rows included. All `ManageRedirects` (Administrator).
        .route(
            "/admin/api/redirects",
            get(redirects::list).post(redirects::create),
        )
        .route(
            "/admin/api/redirects/{id}",
            put(redirects::update).delete(redirects::delete),
        )
        // WordPress import (Tools › Import): upload an export, run it as a job, watch
        // the job. Administrators only (`Importer`); see [`import`].
        .route(
            "/admin/api/import/uploads",
            post(import::upload).layer(DefaultBodyLimit::max(import::MAX_EXPORT_BYTES + (1 << 20))),
        )
        .route(
            "/admin/api/import/jobs",
            get(import::list).post(import::start),
        )
        .route("/admin/api/import/jobs/{id}", get(import::get))
        .route("/admin/api/import/jobs/{id}/cancel", post(import::cancel))
        // Taxonomies + terms (WP Categories/Tags). Reads are open to any content
        // editor (the assignment panel needs the vocabulary); term writes are
        // `ManageTerms` (Editor+). Taxonomy rows have NO create/delete endpoint —
        // they are provisioned by the `ferropress-schema` migrate tool.
        .route("/admin/api/taxonomies", get(terms::list_taxonomies))
        .route("/admin/api/terms", get(terms::list).post(terms::create))
        .route(
            "/admin/api/terms/{id}",
            put(terms::update).delete(terms::delete),
        )
        // Site settings: read the schema + values, write a validated submission.
        // Both gated on `ManageSettings` (Administrator).
        .route("/admin/api/settings", get(settings::get).put(settings::put))
        // Plugin config: list installed plugins, and read/write a plugin's settings
        // through the same declarative FormSchema. All gated on `ManagePlugins`.
        .route("/admin/api/plugins", get(plugins::list))
        .route(
            "/admin/api/plugins/{id}/settings",
            get(plugins::get).put(plugins::put),
        )
        // Theme options: the active theme's (the Appearance screen), or any registered
        // theme's by id.
        .route(
            "/admin/api/appearance/settings",
            get(theme_settings::get_active).put(theme_settings::put_active),
        )
        .route(
            "/admin/api/themes/{id}/settings",
            get(theme_settings::get).put(theme_settings::put),
        )
        // Theme editing (`docs/design/theme-editing-surface.md` section 7.1): every route
        // `ManageThemes` (Administrator), reads included. A draft write carries whole
        // files, so it lifts axum's 2 MiB default to let the stored service's own limits
        // answer with a precise `problems` list (see `themes::routes`).
        .route("/admin/api/themes", get(themes::routes::list))
        .route("/admin/api/themes/{id}/files", get(themes::routes::files))
        .route(
            "/admin/api/themes/{id}/files/{*path}",
            get(themes::routes::file),
        )
        .route(
            "/admin/api/themes/{id}/draft",
            put(themes::routes::write_draft)
                .delete(themes::routes::discard_draft)
                .layer(DefaultBodyLimit::max(themes::routes::MAX_DRAFT_WRITE_BYTES)),
        )
        .route(
            "/admin/api/themes/{id}/draft/reset",
            post(themes::routes::reset_draft),
        )
        .route(
            "/admin/api/themes/{id}/draft/resolve",
            post(themes::routes::resolve_draft),
        )
        .route(
            "/admin/api/themes/{id}/validate",
            post(themes::routes::validate),
        )
        .route(
            "/admin/api/themes/{id}/publish",
            post(themes::routes::publish),
        )
        .route(
            "/admin/api/themes/{id}/revisions",
            get(themes::routes::revisions),
        )
        .route(
            "/admin/api/themes/{id}/revisions/{n}",
            get(themes::routes::revision),
        )
        .route("/admin/api/themes/{id}/diff", get(themes::routes::diff))
        .route(
            "/admin/api/themes/{id}/conflicts",
            get(themes::routes::conflicts),
        )
        .route(
            "/admin/api/themes/{id}/revert",
            post(themes::routes::revert),
        )
        .route(
            "/admin/api/themes/{id}/rebase",
            post(themes::routes::rebase),
        )
        .route("/admin/api/themes/{id}/export", get(themes::routes::export))
        .route("/admin/api/themes/{id}/fork", post(themes::routes::fork))
        .route(
            "/admin/api/themes/{id}/lineage",
            get(themes::routes::lineage),
        )
        .route(
            "/admin/api/themes/{id}",
            axum::routing::delete(themes::routes::delete),
        )
        .route(
            "/admin/api/themes/{id}/restore",
            post(themes::routes::restore),
        )
        // `deleted` and `import` are fixed paths beside `{id}`, and the router matches a
        // fixed path first, so each also takes the delete of a theme with that id.
        .route(
            "/admin/api/themes/deleted",
            get(themes::routes::deleted).delete(themes::routes::delete_theme_named_deleted),
        )
        // A theme import's body is a whole zip archive, so it lifts the limit to the
        // largest archive that can hold an admissible theme.
        .route(
            "/admin/api/themes/import",
            post(themes::routes::import)
                .layer(DefaultBodyLimit::max(
                    themes::routes::MAX_IMPORT_ARCHIVE_BYTES,
                ))
                .delete(themes::routes::delete_theme_named_import),
        )
        // The theme preview page: an HTML admin page (under `/admin` so the session cookie
        // is sent) that mints a preview token and frames the sandboxed preview.
        .route("/admin/theme-preview/{id}", get(themes::preview_page::page))
        // WordPress-style draft preview: render a (possibly unpublished) post through
        // the REAL public theme, uncached, in a new tab. Under `/admin` so the session
        // cookie (Path=/admin) is sent; returns HTML (not JSON). See [`preview`].
        .route("/admin/preview/{id}", get(preview::preview))
        // Page draft preview (nested/templated), same authed + no-store/noindex contract.
        .route("/admin/preview/page/{id}", get(preview::preview_page))
        // Media: `GET` a page of the library, `POST` a multipart upload. axum's
        // default 2 MiB body limit would reject a real image, so this route carries
        // its own limit sized to the handler's per-file cap plus multipart-framing
        // headroom (harmless on the bodyless GET). One item: details + usage, alt
        // edit, delete (refused while in use) — see [`media`].
        .route(
            "/admin/api/media",
            get(media::list)
                .post(media::upload)
                .layer(DefaultBodyLimit::max(media::MAX_UPLOAD_BYTES + (1 << 20))),
        )
        .route(
            "/admin/api/media/{id}",
            get(media::get).put(media::update).delete(media::delete),
        )
        .route("/admin/api/media/{id}/aliases", put(media::set_aliases))
        // Widgets: the composite cold-session GET + the split write contract (per-
        // widget create/update/delete, one whole-board order PUT). Gated on
        // `ManageWidgets` (Editor+). `MAX_WIDGET_CONFIG_BYTES` (128 KiB) and every
        // other write's payload (an id-list order PUT, a single widget's title+
        // config) sit comfortably under axum's default 2 MiB body limit, so — unlike
        // media above — no route-level `DefaultBodyLimit` override is needed here.
        .route(
            "/admin/api/widgets",
            get(widgets::composite_get).post(widgets::create),
        )
        .route("/admin/api/widgets/order", put(widgets::reorder))
        // Forms and their inbox (`ManageForms`, but the embed picker: any author).
        .route("/admin/api/forms", get(forms::list).post(forms::create))
        .route("/admin/api/forms/trash", get(forms::list_trash))
        .route("/admin/api/forms/embeddable", get(forms::embeddable))
        .route(
            "/admin/api/forms/{uuid}",
            get(forms::get_one)
                .put(forms::save)
                .delete(forms::delete_permanently),
        )
        .route("/admin/api/forms/{uuid}/trash", post(forms::trash))
        .route("/admin/api/forms/{uuid}/restore", post(forms::restore))
        .route("/admin/api/forms/{uuid}/duplicate", post(forms::duplicate))
        .route("/admin/api/form-submissions", get(forms::submissions))
        .route("/admin/api/form-submissions/export", get(forms::export))
        .route("/admin/api/form-submissions/mark", post(forms::mark))
        .route(
            "/admin/api/form-submissions/delete",
            post(forms::delete_submissions),
        )
        .route("/admin/api/form-submissions/{uuid}", get(forms::submission))
        .route("/admin/api/comments", get(comments::list))
        .route("/admin/api/comments/counts", get(comments::counts))
        .route(
            "/admin/api/comments/{id}",
            axum::routing::delete(comments::delete),
        )
        .route(
            "/admin/api/comments/{id}/{action}",
            post(comments::moderate),
        )
        .route(
            "/admin/api/widgets/{id}",
            put(widgets::update).delete(widgets::delete),
        )
}
