//! Admin API integration tests — drive the EXACT [`router`](crate::router) the
//! server serves, against a REAL embedded store, via `tower`'s `oneshot` (no
//! socket). They cover the full authenticated round-trip (login → cookie → me →
//! list → get → save → re-read), the auth gate (no/invalid session → 401), the
//! capability gate (a low-role session → 403), and save validation.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt; // for `oneshot`

use ferropress_auth::SigningKey;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value, now_millis};
use ferropress_core::{
    Block, BlockKind, BlockTree, Edge, InlineRun, MEDIA_TYPE, PAGE_TYPE, POST_TYPE, REDIRECT_TYPE,
    SETTING_TYPE, Status, USER_TYPE, WIDGET_TYPE,
};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_store_embedded::EmbeddedStore;

use crate::admin::AdminConfig;
use crate::{AppState, router};

/// Bug #5: slug-from-title derivation and field-attributed errors.
mod seed_terms;
pub(crate) use seed_terms::{seed_taxonomy, seed_term};
mod slug_and_fields;

/// Media: upload, serving, and the library (list, detail + usage, alt edit, delete).
pub(crate) mod media;

/// The media library: paged list, detail + usage, alt edit, delete.
mod media_library;

/// Upload size limits: over axum's 2 MiB default accepted; over the cap a JSON error.
mod upload_limits;

/// Responsive variants: an upload makes them, a delete removes them.
mod media_variant_uploads;

/// Media held as plain data (site setting, plugin setting, widget) blocks delete.
mod media_in_use;

/// A save embedding a missing or trashed form is refused before any of it is written.
mod form_embeds;

/// Login, logout, the session gate (401) and the capability gate (403).
mod auth;

/// The session through the real extractor: revocation (demotion, deletion, logout,
/// password change), token validity, `Cookie` parsing, and the cookie set.
mod session;

/// Users (Administrator-only): create, role change, password reset, delete, guards.
mod users;

/// Your own profile: display name and password.
mod profile;

// API tokens: mint / list / revoke, and bearer authentication.
mod api_tokens;
/// Theme editing's gate (`ManageThemes`, by session or token alike) and the audit trail
/// naming each change's author and token.
mod theme_access;

/// Posts: list/get/save round-trip, featured media, create, and save/create validation.
mod posts;

/// The publish date: stamped on first publish, kept after, and what public listings order by.
mod publish_date;

/// The editable publish date: backdating, scheduling, validation and its role gate.
mod publish_date_edit;

/// Per-author ownership scoping (EditOwnContent / Publish* gating / author backfill).
mod role_scoping;

/// A save that starts using media and a delete of that media, raced at each point.
mod media_race;
/// The posts page setting: its schema field, its save rules and the trash confirm's flag.
mod posts_page_setting;
/// A store that runs another writer's write at a chosen point of a request.
mod racing_store;
/// Site settings (GET/PUT /admin/api/settings — ManageSettings).
mod settings;
/// The settings save's retry loop, raced against a delete and another save.
mod settings_race;

/// Theme options (GET/PUT /admin/api/appearance/settings and /admin/api/themes/{id}/settings).
pub(crate) mod theme_settings;

/// Draft preview (GET /admin/preview/{id}) — WordPress-style new-tab preview.
mod preview;

/// Plugin config (GET /admin/api/plugins, GET/PUT /admin/api/plugins/{id}/settings
/// — ManagePlugins). Uses a fake PluginCatalog so the tests need no built wasm.
pub(crate) mod plugin_config;

/// Pages: hierarchy, cascade + redirects, cross-entity uniqueness, preview.
mod pages;

/// Theme-declared block styles: listed, and kept on a block through a save.
pub(crate) mod block_styles;
mod colors;
mod font_sizes;
/// Theme-declared page templates: listed, validated, kept and flagged.
pub(crate) mod page_templates;

/// Every other hard delete retires its id too: media, terms, menus and their items,
/// users, comments, widgets, redirects and API tokens.
mod retired_ids;
/// The trash: trash, restore, delete permanently, and save's refusals around it.
mod trash;
/// Deleting for good: what goes along, who may, the link check and the retired id.
mod trash_refs;

/// The excerpt and the reported permalink.
mod excerpt_permalink;

/// Nav menus: CRUD + whole-tree reconcile, guards, link candidates, resolved sidecar.
mod menus;

/// Nav menus: the auto-add-new-pages hook (Increment 4, F3).
mod menu_auto_add;

/// Nav menus: the whole-tree save's required `rev` (missing → 400, stale → 409, nothing written).
mod menu_rev;

/// Taxonomy terms: CRUD + hierarchy, write gates, listing (counts, `q`, limit), stale-rev guard.
mod terms;

/// Taxonomy terms on posts: save-time reconcile, validation, inline new tags.
mod term_assignment;

/// Slugs derived from non-ASCII names and titles: accent folding, other scripts
/// kept, and inline tags reusing a term slugged before accent folding.
mod slug_accents;

/// Term names among siblings: inline tags of one save sharing a slug, tag suggestions
/// matching names (not their slug form), and a rename onto a sibling's name (#176).
mod term_names;

/// Taxonomy archive paths: reserved slugs, page/archive path collisions, and the
/// redirect shadow-guard's write-time touch point (Slice D1).
mod term_paths;

/// `reconcile_to_one`, the shared to-one link idiom, against the real store.
mod reconcile;

/// Comment moderation: gates, the status-filtered list, actions, trash-only delete.
mod closed_comments;
mod comments;

/// Widgets (split write contract, Increment 1 backend, S4): CRUD, capability gate,
/// stale-rev guard, unknown-kind rows, and create/update input hygiene.
mod widgets;

/// Widgets: the order PUT (validation, concurrent adds, cross-area and inactive moves).
mod widget_order;

/// Widgets: config documents (custom-HTML size + sanitizing, schema defaults,
/// replace-not-merge) and the composite GET's `refs`.
mod widget_config;

/// Redirect origins: content can't take an administrator's redirect's path, and still
/// retires an automatic one.
mod redirect_origin;
/// Redirect paths: the one escaped form they are written in, through every write and read,
/// and rows stored before it.
mod redirect_paths;

/// Redirect bookkeeping seen from the store: scans per term move, faults on create.
mod redirect_bookkeeping_store;
/// Redirects: Administrator-only CRUD, every validation rule's status and field, and the
/// automatic moved-page rows.
mod redirects;
/// Theme editing: who may, and edit → validate → publish → history → diff → revert.
pub(crate) mod themes_api;
/// Binary theme assets: upload, publish and serve an image and a font; the refusals.
mod themes_api_assets;
/// The built-in theme's files, read-only (it is edited only by forking).
mod themes_api_builtin;
/// Theme editing's three-way read of each conflicted file.
mod themes_api_conflict_sides;
/// Theme editing's refusals: stale drafts, a pending deploy, the gate, bad values.
mod themes_api_conflicts;
/// Deleting and restoring a store-owned theme, and the refusals.
mod themes_api_delete;
/// Theme editing's export download: the patch, its headers, and its refusals.
mod themes_api_export;
/// Forks of the built-in and of a file theme, their lineage, and diffs across themes.
mod themes_api_fork;
/// A reverted deploy ("older" files) and the default target of a rebase with none given.
pub(crate) mod themes_api_redeploy;
/// What this instance serves for each theme: `list_themes`' `this_server`.
pub(crate) mod themes_api_this_server;
/// Themes as zip archives: import one as a store-owned theme, export one, the refusals.
pub(crate) mod themes_api_zip;
/// The theme preview: its page, tokens, frame sandbox and refusals.
mod themes_preview;

/// Who may import: Administrators only, from every entry point's shared check.
mod import_access;
/// The services an import writes through: author override, `private` first, comment create/edit.
pub(crate) mod import_apply;
/// The Import API: uploads, jobs, only Administrators may start and see them.
pub(crate) mod import_archives;
/// Re-runs by another Administrator update the imported authors' posts.
mod import_authorship;
/// Cancelling an import, and the busy answer naming the running one.
mod import_cancel;
/// A cancel as the last entry is written: reported in the step after the entries.
mod import_cancel_last;
/// The cards fixture end to end: cards with buttons, button groups, and a re-run.
mod import_cards;
mod import_comment_count;
mod import_comment_status;
/// The Divi fixture end to end: Divi Builder pages as layouts, a dry run, and a re-run.
mod import_divi;
/// Images from other sites, fetched into the media library on request.
mod import_external;
/// Forms in an export: each reported as `form_found`, in dry and real runs.
mod import_files;
mod import_font_sizes;
mod import_forms;
/// The importer's guards: deleted authors, refused media hosts.
mod import_hardening;
mod import_jobs;
mod import_media_text;
/// WordPress page templates on import: mapped to the theme's own, or reported.
mod import_page_templates;
/// The posts page an import is told: set through the Settings service, or reported.
mod import_posts_page;
/// Re-runs after an upgrade: older conversions converted again, and `reconvert`.
mod import_reconvert;
mod import_services;
/// Comment ids shared by two comments of one source: rebuilt sites, moved comments.
mod import_shared_ids;
mod import_styles;
/// The typography default an import sets: curled quotes, unless the owner chose.
mod import_typography;

/// Booting the app and driving its router.
mod harness;
pub(crate) use self::harness::*;
/// Seeded content and the per-area helpers.
mod fixtures;
pub(crate) use self::fixtures::*;
