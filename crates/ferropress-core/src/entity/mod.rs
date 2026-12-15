//! Domain entities — the typed WordPress content model.
//!
//! Each entity here is a plain Rust struct (the in-memory domain form). Its
//! mapping to a rhypedb object type (field names, scalar types, relations,
//! `@vectorize`) is defined ONCE in `ferropress-schema-sdl` and materialized by
//! `ferropress-store-embedded`. The `*_TYPE` constants below are the single
//! source of truth for the type-name strings used at the store boundary, so a
//! typo can't silently address the wrong type.
//!
//! Cross-cutting fields present on every content entity (Post/Page/Media/Term/
//! Comment/Revision):
//!   - `block_tree: BlockTree` — canonical body (native `Value::Json` at rest).
//!   - `plaintext: String` — server-derived, the SINGLE `@vectorize` source
//!     feeding that entity's `search` Vector field (stays `String` — the
//!     vectorizer requires a `String` source).
//!   - `slug`, `status`; `created_at`/`updated_at`/`published_at` (native
//!     `DateTime`, epoch-millis at rest).
//!   - `meta: serde_json::Value` — Tier-1 plugin meta (namespaced native
//!     `Value::Json` at rest).
//!   - `seo: Seo` — first-class SEO (native `Value::Json` at rest).

pub mod comment;
pub mod media;
pub mod media_variants;
pub mod menu;
pub mod page;
pub mod post;
pub mod redirect;
pub mod revision;
pub mod setting;
pub mod taxonomy;
pub mod user;
pub mod widget;

pub use comment::Comment;
pub use media::{
    MEDIA_ID_ATTR, MEDIA_URL_PREFIX, Media, is_media_token, media_token_from_url, media_url,
};
pub use media_variants::{
    MAX_VARIANT_SOURCE_PIXELS, MEDIA_META_NO_VARIANTS, MEDIA_VARIANT_WIDTHS, VariantSource,
    has_no_variants_mark, is_resizable_mime, media_srcset, media_variant_key, media_variant_prefix,
    media_variant_url, parse_media_variant, variant_source, variant_widths,
};
pub use menu::{LinkTarget, Menu, MenuItem, MenuLocation, sanitize_href};
pub use page::Page;
pub use post::Post;
pub use redirect::Redirect;
pub use revision::{Revision, RevisionKind};
pub use setting::{
    Setting, is_valid_plugin_id, plugin_id_from_setting_key, plugin_setting_key,
    plugin_setting_prefix, theme_setting_key, theme_setting_prefix,
};
pub use taxonomy::{Taxonomy, Term};
pub use user::User;
pub use widget::Widget;

/// Canonical store type-name constants. These MUST match the SDL type names in
/// `ferropress-schema-sdl`.
pub const POST_TYPE: &str = "Post";
pub const PAGE_TYPE: &str = "Page";
pub const MEDIA_TYPE: &str = "Media";
/// A legacy URL path a media item used to be served at ([`crate::media_aliases`]).
pub const MEDIA_ALIAS_TYPE: &str = "MediaAlias";
pub const TAXONOMY_TYPE: &str = "Taxonomy";
pub const TERM_TYPE: &str = "Term";
pub const USER_TYPE: &str = "User";
pub const COMMENT_TYPE: &str = "Comment";
pub const MENU_TYPE: &str = "Menu";
pub const MENU_ITEM_TYPE: &str = "MenuItem";
pub const MENU_LOCATION_TYPE: &str = "MenuLocation";
pub const SETTING_TYPE: &str = "Setting";
pub const REVISION_TYPE: &str = "Revision";
pub const REDIRECT_TYPE: &str = "Redirect";
/// A file the site owner publishes at a path of their own ([`crate::site_files`]).
pub const SITE_FILE_TYPE: &str = "SiteFile";
pub const WIDGET_TYPE: &str = "Widget";
pub const API_TOKEN_TYPE: &str = "ApiToken";
pub const THEME_CHANGE_TYPE: &str = "ThemeChange";
/// What an import made of each object it read ([`crate::import_records`]).
pub const IMPORT_RECORD_TYPE: &str = "ImportRecord";
/// The media usage index: which media each post, page, widget or setting uses beyond its
/// typed links ([`crate::media_usage`]).
pub const MEDIA_USAGE_TYPE: &str = "MediaUsage";
/// The rows that keep deleted ids from coming back ([`crate::id_fence`]).
pub const ID_FENCE_TYPE: &str = "IdFence";
