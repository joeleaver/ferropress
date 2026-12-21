//! # ferropress-core
//!
//! The rhypedb-agnostic heart of Ferropress. Everything here is pure data and
//! trait definitions — **no I/O, no database engine, no GUI**. This crate is the
//! one place that must stay portable: it names no rhypedb type, no rinch type,
//! and no jkbase type (CI enforces this). The embedded storage adapter
//! (`ferropress-store-embedded`) is the *only* crate that knows rhypedb exists,
//! and it translates to/from the engine-shaped value types defined here.
//!
//! Key surfaces:
//! - **Domain entities** (`entity::*`): `Post`, `Page`, `Media`, `Taxonomy`,
//!   `Term`, `User`, `Comment`, `Menu`, `MenuItem`, `MenuLocation`, `Setting`,
//!   `Revision`, `Redirect`, `Widget` — the typed WordPress content model.
//! - **Value objects**: `BlockTree` (typed JSON block tree, a native `Value::Json`),
//!   `Status` / `CommentStatus` state machines, `Role` / `Capability`,
//!   `Slug`, `SchemaVersion`, `Seo`.
//! - **The `RhypeStore` port** (`store`): an async trait mirroring rhypedb's
//!   engine verbs in *core's own* value types. This is the seam that keeps
//!   rhypedb out of the public API.
//! - **Edge ports** (`ports`): `SecretStore`, `BlobStore`, `Scheduler`,
//!   `CertSource` — each with exactly one baseline adapter in the workspace.

pub mod actor;
pub mod api_tokens;
pub mod author_slug;
pub mod block;
pub mod bootstrap;
pub mod comments_open;
pub mod email;
pub mod embed;
pub mod entity;
pub mod error;
pub mod form_usage;
pub mod forms;
pub mod hook;
pub mod id_fence;
pub mod ids;
pub mod import_records;
pub mod input;
pub mod media_aliases;
pub mod media_usage;
pub mod plugin_caps;
pub mod ports;
pub mod publish;
pub mod query;
pub mod redirects;
pub mod role;
pub mod sanitize;
pub mod seed;
pub mod seo;
pub mod session;
pub mod site_files;
pub mod status;
pub mod store;
pub mod stored_secrets;
pub mod theme_audit;
pub mod theme_conflict_markers;
pub mod theme_editor;
pub mod txn;
pub mod typography;
pub mod url;
pub mod users;
pub mod value;

pub use block::{
    BLOCK_SCHEMA_VERSION, BUTTON_ALIGNMENTS, Block, BlockKind, BlockTree, COLOR_NAME_MAX, CssSize,
    ENLARGE_SCRIPT_PATH, FORM_BODY_MAX, FORM_KEYS_MAX, FieldControl, FormBodyBudget,
    GALLERY_COLUMNS_RANGE, IMAGE_ALIGNMENTS, IMAGE_WIDTH_RANGE, InlineRun, LAYOUT_ALIGN,
    LAYOUT_CELLS_RANGE, LAYOUT_DEPTH_MAX, LAYOUT_JUSTIFY, LAYOUT_STACK, LAYOUT_STACK_DEFAULT,
    LAYOUT_WIDTHS, MORE_TEXT_MAX, MORE_TEXT_RULE, STYLE_NAME_MAX, STYLED_KINDS, SizeUse,
    TEXT_ALIGNMENTS, TextColor, exact_css_color, form_body_worst_case, is_color_name,
    is_font_size_name, is_hex_color, is_more_text, is_style_name, is_text_color, takes_style,
};
pub use entity::*;
pub use error::{CoreError, Result};
pub use hook::{HookDispatcher, HookEvent, HookKind, NoHooks};
pub use ids::{SchemaVersion, Slug};
pub use plugin_caps::{ContentReader, ContentWriter, PluginSettingsReader, PublishedRef};
pub use ports::{
    BlobKey, BlobStore, BoxFuture, CellVersion, CellWrite, CertSource, Certificate,
    PrefixInvalidation, ScheduleId, ScheduledJob, Scheduler, SecretRef, SecretStore,
};
pub use query::{
    Change, ChangeKind, Compare, Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter,
    VectorQuery,
};
pub use role::{Capability, Role};
pub use sanitize::{SANDBOX_TOKENS, sanitize_widget_html};
pub use seo::{Robots, Seo};
pub use status::{CommentStatus, Status};
pub use store::RhypeStore;
pub use url::{
    decode_request_path, encode_path, is_safe_href, reusable_term, same_term_name, slugify,
    term_search_key,
};
pub use value::{FieldMap, Object, ObjectId, TypeName, Value};
