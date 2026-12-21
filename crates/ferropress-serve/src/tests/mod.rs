//! Tests for the static-first prerender cache + the regen write-through.
//!
//! These drive the REAL collaborators — a `tempfile`-isolated [`EmbeddedStore`]
//! and a [`LocalFsBlobStore`] over the same crate's `default_theme()` — so the
//! cache read-through, the cache hit, and the regen write-through/eviction are
//! proven against actual store + blob backends, not mocks.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use ferropress_core::hook::{HookDispatcher, HookEvent, HookKind};
use ferropress_core::ports::BlobStore;
use ferropress_core::query::{Change, ChangeKind, Edge};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{
    Block, BlockKind, BlockTree, COMMENT_TYPE, InlineRun, PAGE_TYPE, POST_TYPE, REDIRECT_TYPE,
    SETTING_TYPE, Status, USER_TYPE,
};
use ferropress_render_form::SiteSettings;

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_store_embedded::EmbeddedStore;
use ferropress_theme::ThemeEngine;

use ferropress_render::NoCustomBlocks;

use crate::{
    AuthorDirectory, AuthorsHandle, PrerenderCache, ServeEngine, SettingsHandle, cache_key,
    content, serve_path,
};

const PARAGRAPH_TEXT: &str = "Hello from the Ferropress cache test.";
const SLUG: &str = "hello-world";

/// The block-tree JSON for a one-paragraph body. Built via the domain types so
/// it round-trips through `BlockTree::from_json_value` exactly.
fn paragraph_block_tree_json() -> serde_json::Value {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000TEST".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: PARAGRAPH_TEXT.to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }]);
    tree.to_json_value().expect("block tree serializes to JSON")
}

/// Boot a real embedded store + local-FS blobs + the shared default theme into a
/// `tempfile` dir. Returns the three handles the cache/regen paths take.
fn boot(dir: &Path) -> (Arc<dyn RhypeStore>, Arc<dyn BlobStore>, Arc<ThemeEngine>) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = Arc::new(content::default_theme().expect("default theme builds"));
    (store, blobs, theme)
}

/// Seed one Post with the given slug + status + a single-paragraph body; return
/// its id (so a test can `update` its status later). Only the fields the serve
/// path reads are populated.
async fn seed_post(store: &Arc<dyn RhypeStore>, slug: &str, status: Status) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("Hello World".to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );

    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seeding a post must succeed")
}

/// A synthetic change matching what the embedded adapter publishes: the right
/// kind/type/id, and `fields: None` (the regen loop must re-`get` to read the
/// slug, exactly as in production).
fn change(kind: ChangeKind, id: ObjectId) -> Change {
    Change {
        version: 1,
        kind,
        type_name: TypeName::from(POST_TYPE),
        object_id: id,
        fields: None,
        origin: None,
    }
}

/// Seed one `Setting` row, matching how the admin API stores them: `value` is a
/// JSON-encoded String (so a string setting is passed here quoted, e.g. `"\"x\""`).
/// Returns the new row's id so a test can later `delete` it (most callers ignore it).
async fn seed_setting(
    store: &Arc<dyn RhypeStore>,
    key: &str,
    json_encoded_value: &str,
) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("key".to_owned(), Value::String(key.to_owned()));
    fields.insert(
        "value".to_owned(),
        Value::String(json_encoded_value.to_owned()),
    );
    fields.insert("autoload".to_owned(), Value::Bool(true));
    store
        .create(&TypeName::from(SETTING_TYPE), fields)
        .await
        .expect("seeding a setting must succeed")
}

/// Seed one Page with the given slug + status + a single-paragraph body carrying
/// `text`, so a test can tell the page's render apart from the galley. Returns its id.
async fn seed_page(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    status: Status,
    text: &str,
) -> ObjectId {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000PAGE".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }]);
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert(
        "title".to_owned(),
        Value::String("About the Press".to_owned()),
    );
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(tree.to_json_value().expect("page block tree serializes")),
    );
    store
        .create(&TypeName::from(PAGE_TYPE), fields)
        .await
        .expect("seeding a page must succeed")
}

/// Seed one Media row with the given uuid (a valid media token), enough for the logo
/// resolution to map its id -> `/media/{uuid}`. Returns its id.
async fn seed_media(store: &Arc<dyn RhypeStore>, uuid: &str) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(uuid.to_owned()));
    fields.insert(
        "blob_key".to_owned(),
        Value::String(format!("media/{uuid}.png")),
    );
    fields.insert(
        "mime_type".to_owned(),
        Value::String("image/png".to_owned()),
    );
    store
        .create(&TypeName::from("Media"), fields)
        .await
        .expect("seeding a media must succeed")
}

/// A one-block body whose single block is a `Custom` block owned by `plugin` (a
/// callout, say) — so a test post/page's block tree references that plugin id and
/// `BlockTree::referenced_plugin_ids` picks it up. The `NoCustomBlocks` renderer bakes
/// a placeholder for it, which is irrelevant to eviction (eviction reads the block TREE
/// from the store, not the rendered body).
fn custom_block_tree_json(plugin: &str) -> serde_json::Value {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000CUST".to_owned(),
        kind: BlockKind::Custom {
            plugin: plugin.to_owned(),
            name: plugin.to_owned(),
            data: serde_json::json!({ "text": "hi" }),
        },
        children: Vec::new(),
        style: None,
    }]);
    tree.to_json_value().expect("custom block tree serializes")
}

/// Seed a Post with an explicit block tree (so a test can give it a `Custom` block).
async fn seed_post_with_block_tree(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    status: Status,
    block_tree: serde_json::Value,
) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("Callout Post".to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert("block_tree".to_owned(), Value::Json(block_tree));
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seeding a post must succeed")
}

/// Seed a Page with an explicit block tree AND a materialized `path` (a Page's cache key
/// derives from `path`, not `slug`), so a test can evict its permalink by path.
async fn seed_page_with_block_tree(
    store: &Arc<dyn RhypeStore>,
    path: &str,
    status: Status,
    block_tree: serde_json::Value,
) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(path.to_owned()));
    fields.insert("path".to_owned(), Value::String(path.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("Callout Page".to_owned()));
    fields.insert("block_tree".to_owned(), Value::Json(block_tree));
    store
        .create(&TypeName::from(PAGE_TYPE), fields)
        .await
        .expect("seeding a page must succeed")
}

/// A `Setting`-typed change carrying its row `key` on the change fields — matching what the
/// engine publishes (the full merged scalar snapshot). The regen loop reads `key` to decide
/// whether the changed setting reshapes the cached front page.
fn setting_change_with_key(kind: ChangeKind, key: &str) -> Change {
    Change {
        version: 1,
        kind,
        type_name: TypeName::from(SETTING_TYPE),
        object_id: ObjectId(0),
        fields: Some(serde_json::json!({ "key": key })),
        origin: None,
    }
}

mod archive_feeds;
mod body_format;
mod cache_race;
mod closed_comments;
mod comment_counts;
mod contract_check_wiring;
mod counting_store;
mod current_year;
mod date_archives;
mod enlarge;
mod entry_comment_feeds;
mod external_theme;
mod external_theme_rows;
mod external_theme_settings;
mod feeds;
mod form_embeds;
mod home_cache;
mod home_rebuild;
mod hook_bridge;
mod listing_bodies;
mod listing_excerpts;
mod listing_leads;
mod live_regen;
mod live_site;
mod live_terms;
mod media_alias_feed;
mod page_kinds;
mod pages;
mod pagination;
mod pagination_evictions;
mod permalink_cache;
mod posts_page;
mod posts_page_menu;
mod prev_next;
mod preview_and_bylines;
mod recent_posts;
mod redirect_feed;
mod responsive_images;
mod search_feature;
mod search_results;
mod seo_meta;
mod settings_theme;
mod sitemap;
mod term_archives;
mod terms;
mod theme_gate;
mod theme_gate_host;
mod theme_gate_terms;
mod typography;
mod video_embeds;
mod widgets;
mod widgets_archives;
mod widgets_live;

// Fixtures defined beside the tests that introduced them, shared with the other test modules.
use self::feeds::seed_feed_post;
use self::hook_bridge::change_of;
use self::pages::{link_parent, page_change};
use self::preview_and_bylines::{link_author, seed_user, user_change};
use self::term_archives::seed_titled_post;
use self::terms::{link_term, seed_child_term, seed_term, seed_term_beside};
