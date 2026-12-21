//! The single source of truth for the Ferropress on-disk schema.
//!
//! The whole content model is expressed as ONE rhypedb SDL string and parsed
//! via `rhypedb_schema::parser::parse_schema` (the only supported constructor —
//! there is no builder/macro). `parsed_schema()` both parses and validates.
//!
//! VERIFIED rhypedb constraints baked into this SDL (checked against source at
//! the pinned rev `2a9bf28`):
//!   * Working scalar types are String/u32/u64/i32/i64/f32/f64/Bool/Bytes plus
//!     `Json` and `DateTime`, both write-capable since rev `2a9bf28` (formerly
//!     parse-only). We use `Json` for JSON blobs (block_tree, meta, seo) and
//!     `DateTime` (i64 epoch-millis, UTC) for timestamps.
//!   * `DateTime` carries an ordered secondary index, so `@indexed` on it gives
//!     range pushdown (archive ranges, scheduled-publish scans). `Json` has NO
//!     total order — the parser REJECTS `@indexed`/`@unique` on a `Json` field —
//!     so every `Json` field here is unindexed.
//!   * `@vectorize`'s source must be a `String`; the per-entity `plaintext`
//!     field stays `String` for exactly that reason (never `Json`).
//!   * `@indexed` is the scalar secondary-index directive (NOT `@index`).
//!     `@index(hnsw, ...)` is the VECTOR-index directive and is rejected on a
//!     scalar. Each entity's `search` Vector field carries `@index(hnsw, ...)`;
//!     every scalar secondary index uses `@indexed`.
//!   * `@vectorize(source: "<f>", model: "<m>")` requires a `Vector<N>` field and
//!     a `String` source field. Each content entity has exactly one `plaintext`
//!     String feeding one `search: Vector<384>`.
//!   * `[T]` is ALWAYS a to-many relation (never a scalar list). Edge fields go
//!     in `{ ... }` and must be scalar.
//!   * `@inverse(Type.field)` back-relations are virtual (read-only); the named
//!     target `Type.field` must exist.
//!   * Field names may not contain `__` (engine sidecar reservation).
//!   * `@on_delete(remove|cascade|deny)` sets referential delete policy.
//!
//! Single-site: there are NO tenant/tenancy columns. Custom post types (CPTs)
//! ride the `Post.post_type` discriminator (an `@indexed` scalar), not per-CPT
//! SDL types. Auth is stateless signed tokens — there is no `Session` entity —
//! but `User` carries `password_reset_token` (@indexed) + `password_reset_expires`
//! for the reset flow, and `session_gen` (u64), which every session token
//! carries and the server compares on each request so logout and a password
//! change can revoke the stateless tokens (a row without it reads as 0; the
//! embedded store's additive open-time reconcile adds the field, while a remote
//! rhypedb server, whose schema must match exactly, needs `session_gen` added to
//! its schema before this build connects). `Redirect.manual` (Bool) was added the
//! same way: `true` on a row an administrator made through the Redirects API, and a
//! row without it (every row from before that API) reads as an automatic one,
//! recorded when content moved (`ferropress_core::redirects::RedirectOrigin`); a
//! remote server needs `manual: Bool` added to its `Redirect` type before this build
//! connects. `Redirect.escaped_paths` (Bool) was added the same way: `true` on a
//! row whose `from_path` and `to_path` are written in the escaped form, and a row
//! without it holds the decoded paths it was written with
//! (`ferropress_core::redirects::StoredPaths`); a remote server needs
//! `escaped_paths: Bool` added before this build connects. `ApiToken` (per-user bearer credentials, `ferropress_core::api_tokens`)
//! is a whole new type added the same additive way: a remote server needs it added
//! before this build connects. `ThemeChange` (the theme-editing audit trail,
//! `ferropress_core::theme_audit`) is new the same way, and so are the stored-theme
//! records (`ThemeRevision`, `ThemeState`, `ThemeDraft`, `ThemeBase`, `ThemeObject`;
//! `docs/design/theme-editing-history.md`, section 11.2, and
//! `ferropress_serve::themes::stored`). `ThemeActivation` (a theme id's activation token,
//! which a theme's delete and a settings save that makes it the site's theme both bump, so
//! the site never names a deleted theme; `ferropress_serve::themes::stored`'s `active`
//! module) is new in 0.5.0 the same way: a remote server needs it added before this build
//! connects. `MediaAlias` (a legacy URL path a media item used to be served at,
//! `ferropress_core::media_aliases`) is new in 0.7.0 the same way, together with its
//! `@inverse` on `Media` (`aliases: [MediaAlias] @inverse(MediaAlias.media)`): a remote
//! server needs both added before this build connects. `ImportRecord` (what an import made
//! of each object it read, and the fingerprint and stamp a re-run compares,
//! `docs/import.md`) is new in 0.7.0 the same way. In 0.10.0 it gains
//! `converter: u64` and `lossy_codes: String` (which converter made a post's or page's
//! body, and the codes it reported, so a re-run after an upgrade reconverts what a newer
//! converter carries over better); a row without them reads as version 0, the oldest
//! converter. The embedded store's open-time reconcile adds both fields; a remote server
//! needs them added to its `ImportRecord` type before this build connects. A `Comment` attaches to EITHER a
//! `Post` OR a `Page`: it
//! holds BOTH `post` and `page` relations (mirroring `Revision`'s dual
//! `parent_post`/`parent_page`); the mutual exclusion is enforced app-level.
//!
//! `IdFence` keeps the id of every hard-deleted object (a post or page deleted for
//! good, and any deleted media item, term, menu or menu item, user, comment, widget,
//! redirect, site file or API token) from being handed out again (`ferropress_core::id_fence`). It
//! is additive the same way: the embedded store's open-time reconcile adds it, and a
//! remote rhypedb server needs it added before this build connects.
//!
//! One type is not content: `FeedHeartbeat` is plumbing for the networked
//! store adapter's change-feed canary (see [`FEED_HEARTBEAT_TYPE`]). It is part
//! of the canonical schema so every server Ferropress connects to accepts it, and
//! nothing outside that adapter reads or writes it. Its `stale_at` field
//! (`DateTime @indexed`: when the row counts as a dead feed's, set from the
//! writing instance's own staleness window so instances with different canary
//! settings stop sweeping each other's live rows) is new in 0.8.0 the same
//! additive way: a remote server needs it added to `FeedHeartbeat` before this
//! build connects.
//!
//! The media delete guard (`ferropress_core::media_usage`) is new in
//! 0.8.0 too. `Post.featured_media`, `Page.featured_media` and `User.avatar_media` are
//! `@on_delete(deny)` (they were `remove`), so the store refuses to delete media still
//! linked; and `MediaUsage` is a new type, one row per post, page, widget or setting that
//! uses media through plain data, linked to its holder (`@on_delete(cascade)`) and to each
//! media item it uses (`@on_delete(deny)`). A delete policy is not part of the embedded
//! catalog's digest, so the embedded store needs no migration for the policy change, and
//! its open-time reconcile adds `MediaUsage`; a remote server needs both before this build
//! connects. The index is filled in for existing content at the server's next boot.
//!
//! Forms (`docs/design/forms.md`, 3.1) are new in 0.12.0, the same
//! additive way: five new types, `Form` (a form: its body, settings, actions and status;
//! `rev` is the save counter its optimistic-concurrency check guards on), `FormDefinition`
//! (one immutable version of a form's field list, keyed `"<form uuid>:<version>"`: every
//! version was checked on save to fit the fixed intake budget, 1 MiB and 1,112 keys,
//! `ferropress_core::FORM_BODY_MAX` and `FORM_KEYS_MAX`, which never go down),
//! `FormSubmission`, `FormDelivery` and `FormUsage` (the form usage index, which mirrors
//! `MediaUsage`: deleting a form a post, page or widget embeds is refused). No form type is
//! vectorized, and none reaches the change-feed hook bridge. A form's body may hold images,
//! so `MediaUsage` gains a sixth relation, `form: Form @on_delete(cascade)`: a form is a
//! media holder like a post. The embedded store's open-time reconcile adds them; a remote
//! server needs all five types and the new `MediaUsage.form` added before this build
//! connects.
//!
//! The same release adds `StoredSecret` (`docs/design/forms.md`, 4.6): one sealed secret
//! per slot (a plugin's `secret` setting, `plugin:<id>:<key>`), encrypted under a key
//! derived from the server secret (`ferropress_auth::sealed`), so a database dump alone
//! doesn't reveal it. It is a type of its own, not a `Setting` row, so nothing that reads
//! settings (the settings screens, the plugin settings reader, the change-feed hook
//! bridge) ever sees it. The embedded store's open-time reconcile adds it; a remote server
//! needs it added before this build connects.
//!
//! `SiteFile` (a file the site owner publishes at a path of their own, such as `/tool.html`,
//! `ferropress_core::site_files`) is new in 0.12.0, the same additive
//! way: one row per file (`path: String @unique`, `blob_key: String @unique`,
//! `content_type: String`, `byte_size: u64`, `sha256: String`,
//! `created_at: DateTime @indexed`, `updated_at: DateTime`), its bytes in the blob store
//! under `site-files/`. The embedded store's open-time reconcile adds it; a remote server
//! needs it added before this build connects.
//!
//! `Media` gains three back-relations in 0.13.0, the same additive way:
//! `used_in: [MediaUsage] @inverse(MediaUsage.media)`,
//! `featured_by_posts: [Post] @inverse(Post.featured_media)` and
//! `featured_by_pages: [Page] @inverse(Page.featured_media)`, which tell what uses an image
//! without a scan. They are virtual, so no row changes, and the links they read back were
//! always indexed both ways. A remote server needs them added before this build connects.
//!
//! `Form` gains a back-relation in 0.14.0, the same additive way:
//! `usages: [FormUsage] @inverse(FormUsage.forms)`, which finds the posts, pages and widgets
//! that embed a form with one indexed traversal, so saving a form re-renders those pages. It
//! is virtual, so no row changes. A remote server needs it added before this build connects.
//!
//! `Post.comments_open` and `Page.comments_open` (Bool) are added in 0.14.0,
//! the same additive way: `false` when an author closed comments on that entry
//! (`ferropress_core::comments_open`). Rows written before have no value and read as open. A
//! remote server needs `comments_open: Bool` added to both types before this build connects.
//!
//! `User.author_slug` (String, `@unique`) is added in the release after 0.14.0, the same
//! additive way: the public name in the user's author archive address, `/author/<slug>`
//! (`ferropress_core::author_slug`), apart from the login name in `User.slug`. Rows written
//! before have none; start-up gives every account one. A remote server needs
//! `author_slug: String @unique` added to `User` before this build connects.
//!
//! Embedding model/dim: `all-MiniLM-L6-v2` @ 384 dims. This is a DEPLOY-TIME
//! decision baked into every `@index(hnsw)` at first open and effectively
//! immutable (changing it is a re-index migration): change it before the first
//! production open.

use rhypedb_schema::{Schema, SchemaResult};

mod introspect;
pub use introspect::{
    FieldKind, RelationShape, ScalarKind, edge_field_kind, field_kind, has_type, relation,
    schema_mismatches,
};

/// The embedding model used by every `@vectorize` field.
pub const EMBEDDING_MODEL: &str = "all-MiniLM-L6-v2";
/// The embedding dimension; must match `EMBEDDING_MODEL`.
pub const EMBEDDING_DIM: u32 = 384;

/// The type of the networked store adapter's change-feed heartbeat rows.
///
/// Each live remote change feed owns one row (keyed by a random `feed` token)
/// and rewrites it periodically; the write's change event must then arrive on
/// that feed's own subscription, which proves the subscription still delivers.
/// The adapter drops every event of this type before its consumers see one, and
/// deletes rows whose `stale_at` has passed (feeds of instances that died
/// without cleaning up); each beat sets `stale_at` from the writing instance's
/// own staleness window, so instances configured differently agree on it. A
/// row without `stale_at` (written before the field existed) is judged by its
/// `beat_at`. No other code reads or writes the type.
pub const FEED_HEARTBEAT_TYPE: &str = "FeedHeartbeat";

/// The complete Ferropress content schema, as rhypedb SDL.
pub const SCHEMA_SDL: &str = r#"
type User {
    uuid: String @unique
    slug: String @unique
    author_slug: String @unique
    display_name: String
    email: String @unique
    role: String @indexed
    password_hash: String
    password_reset_token: String @indexed
    password_reset_expires: DateTime
    session_gen: u64
    url: String
    bio: String
    plaintext: String
    activation_key: String
    created_at: DateTime @indexed
    meta: Json

    search: Vector<384>
        @vectorize(source: "plaintext", model: "all-MiniLM-L6-v2")
        @index(hnsw, metric: cosine, quantization: turboquant_3bit)

    avatar_media: Media @on_delete(deny)
}

type Media {
    uuid: String @unique
    slug: String @indexed
    filename: String
    mime_type: String @indexed
    byte_size: u64
    width: u32
    height: u32
    alt_text: String
    caption: String
    description: String
    blob_key: String @unique
    plaintext: String
    focal_x: f32
    focal_y: f32
    created_at: DateTime @indexed
    meta: Json

    search: Vector<384>
        @vectorize(source: "plaintext", model: "all-MiniLM-L6-v2")
        @index(hnsw, metric: cosine, quantization: turboquant_3bit)

    uploaded_by: User @on_delete(remove)
    aliases: [MediaAlias] @inverse(MediaAlias.media)
    used_in: [MediaUsage] @inverse(MediaUsage.media)
    featured_by_posts: [Post] @inverse(Post.featured_media)
    featured_by_pages: [Page] @inverse(Page.featured_media)
}

type MediaAlias {
    path: String @unique

    media: Media @on_delete(cascade)
}

type Taxonomy {
    key: String @unique
    label: String
    hierarchical: Bool
    multiple: Bool
    meta: Json
}

type Term {
    slug: String @indexed
    name: String
    description: String
    plaintext: String
    count: u32
    meta: Json

    search: Vector<384>
        @vectorize(source: "plaintext", model: "all-MiniLM-L6-v2")
        @index(hnsw, metric: cosine, quantization: turboquant_3bit)

    taxonomy: Taxonomy @on_delete(cascade)
    parent: Term @on_delete(remove)
    objects: [Post] @inverse(Post.terms)
}

type Post {
    uuid: String @unique
    slug: String @indexed
    title: String
    status: String @indexed
    post_type: String @indexed
    block_tree: Json
    plaintext: String
    excerpt: String
    seo: Json
    meta: Json
    created_at: DateTime @indexed
    updated_at: DateTime
    published_at: DateTime @indexed
    deleted_at: DateTime @indexed
    content_hash: String @indexed
    comments_open: Bool

    search: Vector<384>
        @vectorize(source: "plaintext", model: "all-MiniLM-L6-v2")
        @index(hnsw, metric: cosine, quantization: turboquant_3bit)

    author: User @on_delete(deny)
    featured_media: Media @on_delete(deny)
    terms: [Term] @on_delete(remove)
    comments: [Comment] @inverse(Comment.post)
    revisions: [Revision] @inverse(Revision.parent_post)
}

type Page {
    uuid: String @unique
    slug: String @indexed
    path: String @indexed
    title: String
    status: String @indexed
    block_tree: Json
    plaintext: String
    excerpt: String
    seo: Json
    meta: Json
    menu_order: i32 @indexed
    template: String
    created_at: DateTime @indexed
    updated_at: DateTime
    published_at: DateTime @indexed
    deleted_at: DateTime @indexed
    content_hash: String @indexed
    comments_open: Bool

    search: Vector<384>
        @vectorize(source: "plaintext", model: "all-MiniLM-L6-v2")
        @index(hnsw, metric: cosine, quantization: turboquant_3bit)

    author: User @on_delete(deny)
    parent: Page @on_delete(remove)
    children: [Page] @inverse(Page.parent)
    featured_media: Media @on_delete(deny)
    comments: [Comment] @inverse(Comment.page)
    revisions: [Revision] @inverse(Revision.parent_page)
}

type Comment {
    status: String @indexed
    block_tree: Json
    body: String
    plaintext: String
    author_name: String
    author_email: String
    author_url: String
    author_ip: String
    user_agent: String
    created_at: DateTime @indexed
    meta: Json

    post: Post @on_delete(cascade)
    page: Page @on_delete(cascade)
    author: User @on_delete(remove)
    parent: Comment @on_delete(cascade)
}

type Menu {
    slug: String @unique
    name: String
    meta: Json

    items: [MenuItem] @inverse(MenuItem.menu)
}

type MenuItem {
    label: String
    item_order: i32 @indexed
    target: String
    meta: Json

    menu: Menu @on_delete(cascade)
    parent: MenuItem @on_delete(cascade)
    children: [MenuItem] @inverse(MenuItem.parent)
}

type MenuLocation {
    location: String @unique

    menu: Menu @on_delete(cascade)
}

type Setting {
    key: String @unique
    value: String
    autoload: Bool @indexed
}

type Revision {
    kind: String @indexed
    title: String
    block_tree: Json
    plaintext: String
    created_at: DateTime @indexed

    parent_post: Post @on_delete(cascade)
    parent_page: Page @on_delete(cascade)
    author: User @on_delete(remove)
}

type Redirect {
    from_path: String @unique
    to_path: String
    status_code: u32
    manual: Bool
    escaped_paths: Bool
}

type SiteFile {
    path: String @unique
    blob_key: String @unique
    content_type: String
    byte_size: u64
    sha256: String
    created_at: DateTime @indexed
    updated_at: DateTime
}

type Widget {
    area: String @indexed
    widget_order: i32 @indexed
    kind: String @indexed
    title: String
    config: Json
    meta: Json
}

type ApiToken {
    token_digest: String @unique
    name: String
    hint: String
    created_at: DateTime @indexed
    last_used_at: DateTime

    user: User @on_delete(cascade)
}

type ThemeChange {
    theme_id: String @indexed
    at: DateTime @indexed
    action: String
    paths: Json
    revision: u64
    draft: u64 @indexed
    author_name: String
    via_token: String

    author: User @on_delete(remove)
}

type ThemeRevision {
    key: String @unique
    theme_id: String @indexed
    number: u64
    parent: u64
    source: String @indexed
    tree: Json
    tree_hash: String @indexed
    base_hash: String
    changes: Json
    message: String
    created_at: DateTime @indexed
    author_name: String
    via_token: String
    reverted_to: u64
    revert_mode: String
    deploy: Json
    forked_from_theme: String @indexed
    forked_from: Json
    resolutions: Json

    author: User @on_delete(remove)
}

type ThemeState {
    theme_id: String @unique
    origin: String
    name: String
    head: u64
    live: u64
    newest_base: String
    newest_built_at: DateTime
    pending_rebase: Json
    runtime_failures: Json
    failures_rev: u64
    deleted_at: DateTime
    rev: u64
}

type ThemeDraft {
    theme_id: String @unique
    version: u64
    from_revision: u64
    from_base: String
    chosen_base: String
    newest_at_choice: String
    revert: Json
    tree: Json
    conflicts: Json
    resolutions: Json
}

type ThemeBase {
    tree_hash: String @unique
    theme_id: String @indexed
    tree: Json
    first_seen: DateTime
    newest_since: DateTime
    built_at: DateTime
}

type ThemeObject {
    sha256: String @unique
    refs: u64
    deleting: Bool
}

type ThemeActivation {
    theme_id: String @unique
    n: u64
}

type ImportRecord {
    key: String @unique
    source: String @indexed
    kind: String
    target_type: String
    target_id: u64
    fingerprint: String
    stamp: String
    adopted: Bool
    imported_at: DateTime
    converter: u64
    lossy_codes: String
}

type MediaUsage {
    holder: String @unique

    post: Post @on_delete(cascade)
    page: Page @on_delete(cascade)
    widget: Widget @on_delete(cascade)
    setting: Setting @on_delete(cascade)
    form: Form @on_delete(cascade)
    media: [Media] @on_delete(deny)
}

type Form {
    uuid: String @unique
    title: String
    status: String @indexed
    block_tree: Json
    settings: Json
    actions: Json
    definition_version: u32
    rev: u64
    created_at: DateTime @indexed
    updated_at: DateTime
    trashed_at: DateTime
    meta: Json

    definitions: [FormDefinition] @inverse(FormDefinition.form)
    submissions: [FormSubmission] @inverse(FormSubmission.form)
    usages: [FormUsage] @inverse(FormUsage.forms)
}

type FormDefinition {
    key: String @unique
    version: u32
    fields: Json
    created_at: DateTime

    form: Form @on_delete(cascade)
}

type FormSubmission {
    uuid: String @unique
    created_at: DateTime @indexed
    verdict: String @indexed
    signals: Json
    read: Bool @indexed
    values: Json
    source_path: String
    meta: Json

    form: Form @on_delete(cascade)
    definition: FormDefinition @on_delete(cascade)
    deliveries: [FormDelivery] @inverse(FormDelivery.submission)
}

type FormDelivery {
    key: String @unique
    action: String
    kind: String
    state: String @indexed
    attempts: u32
    next_attempt_at: DateTime @indexed
    lease_until: DateTime
    log: Json
    updated_at: DateTime

    submission: FormSubmission @on_delete(cascade)
}

type FormUsage {
    holder: String @unique

    post: Post @on_delete(cascade)
    page: Page @on_delete(cascade)
    widget: Widget @on_delete(cascade)
    forms: [Form] @on_delete(deny)
}

type StoredSecret {
    slot: String @unique
    sealed: String
    updated_at: DateTime
}

type IdFence {
    retired: u64
}

type FeedHeartbeat {
    feed: String @unique
    beat: u64
    beat_at: DateTime @indexed
    stale_at: DateTime @indexed
}
"#;

/// Parse + validate the canonical schema. Wraps
/// `rhypedb_schema::parser::parse_schema` (not re-exported at the schema crate
/// root, so we reach it by module path).
pub fn parsed_schema() -> SchemaResult<Schema> {
    rhypedb_schema::parser::parse_schema(SCHEMA_SDL)
}

/// The canonical SDL as a `&'static str`. Thin accessor so call sites can read
/// the schema source without naming the const directly (and so the name is
/// stable if the const ever moves behind a build step).
pub fn schema_sdl() -> &'static str {
    SCHEMA_SDL
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The canonical schema must parse + validate. This is the cheapest guard
    /// against an SDL typo (wrong directive, `__` in a field name, unknown
    /// relation target, non-String @vectorize source).
    #[test]
    fn canonical_schema_parses_and_validates() {
        let schema = parsed_schema().expect("Ferropress SDL must parse + validate");
        // Spot-check a few load-bearing facts.
        assert!(schema.get_type("Post").is_some());
        assert!(schema.get_type("Page").is_some());
        assert!(schema.get_type("Comment").is_some());
        assert!(schema.get_type("User").is_some());
        assert!(schema.get_type(FEED_HEARTBEAT_TYPE).is_some());
        assert!(schema.get_type("ApiToken").is_some());
        assert!(schema.get_type("ThemeChange").is_some());
        assert!(schema.get_type("ThemeRevision").is_some());
        assert!(schema.get_type("ThemeBase").is_some());
        assert!(schema.get_type("ThemeActivation").is_some());
        assert!(schema.get_type("IdFence").is_some());
        assert!(schema.get_type("MediaAlias").is_some());
        assert!(schema.get_type("ImportRecord").is_some());
        assert!(schema.get_type("MediaUsage").is_some());
        for form_type in [
            "Form",
            "FormDefinition",
            "FormSubmission",
            "FormDelivery",
            "FormUsage",
        ] {
            assert!(schema.get_type(form_type).is_some(), "{form_type}");
        }
        assert!(schema.get_type("StoredSecret").is_some());
        assert!(schema.get_type("SiteFile").is_some());
        // 14 content types, media aliases, the API tokens, the theme audit trail, the six stored-theme
        // records, the import records, the media usage index, the five form types, the stored
        // secrets, the site files, the id fence and the feed heartbeat; single-site (no
        // tenancy types).
        assert_eq!(schema.types.len(), 34);
    }

    /// Guard the GLOBAL DECISION embedding choice so a stray edit can't silently
    /// change the model/dim baked into every HNSW index.
    #[test]
    fn embedding_model_and_dim_are_pinned() {
        assert_eq!(EMBEDDING_MODEL, "all-MiniLM-L6-v2");
        assert_eq!(EMBEDDING_DIM, 384);
    }
}
