//! An embedded form, end to end through the serve path: a post bakes the form's markup (in its
//! body and in a layout cell), saving the form evicts exactly the pages that embed it, and a
//! trashed form's embed renders nothing.

use serde_json::json;

use ferropress_core::forms::{FORM_TYPE, FormSettings, FormStatus};
use ferropress_core::media_usage::{self, HolderKind, MediaRefs};
use ferropress_core::value::FieldMap;

use super::hook_bridge::change_of;
use super::*;
use crate::forms::{FormInput, create_form, restore_form, save_form, trash_form};
use crate::{Chrome, WidgetBoard};

fn form_input(submit: &str) -> FormInput {
    let body = BlockTree::from_json_value(json!({"schema_version": 1, "blocks": [
        {"uid": "f-email", "kind": {"type": "form_field", "name": "email", "label": "Your email",
            "control": {"type": "email"}}},
        {"uid": "go", "kind": {"type": "form_submit", "label": submit}},
    ]}))
    .expect("form body");
    FormInput {
        title: "Newsletter".to_owned(),
        status: FormStatus::Open,
        body,
        settings: FormSettings::default(),
    }
}

/// A post body embedding `uuid` twice: at the top level, and in a layout's cell.
fn embedding_tree(uuid: &str) -> serde_json::Value {
    let embed = |uid: &str| Block {
        uid: uid.to_owned(),
        kind: BlockKind::FormEmbed {
            form: uuid.to_owned(),
        },
        style: None,
        children: Vec::new(),
    };
    let cell = Block {
        uid: "cell".to_owned(),
        kind: BlockKind::cell(),
        style: None,
        children: vec![embed("in-cell")],
    };
    BlockTree::from_blocks(vec![
        embed("top"),
        Block {
            uid: "row".to_owned(),
            kind: BlockKind::layout(),
            style: None,
            children: vec![cell],
        },
    ])
    .to_json_value()
    .expect("tree serializes")
}

/// Create a published post through the holder path, so its form usage is recorded.
async fn seed_holder(store: &Arc<dyn RhypeStore>, slug: &str, tree: serde_json::Value) -> ObjectId {
    let row: FieldMap = FieldMap::from([
        ("slug".to_owned(), Value::String(slug.to_owned())),
        (
            "status".to_owned(),
            Value::String(Status::Published.as_str().to_owned()),
        ),
        ("title".to_owned(), Value::String(slug.to_owned())),
        ("post_type".to_owned(), Value::String("post".to_owned())),
        ("block_tree".to_owned(), Value::Json(tree)),
    ]);
    media_usage::create_holder(store.as_ref(), HolderKind::Post, row, MediaRefs::of_content)
        .await
        .expect("seed holder")
}

async fn serve(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    path: &str,
) -> String {
    serve_with(store, blobs, theme, &SiteSettings::defaults(), path).await
}

async fn serve_with(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    settings: &SiteSettings,
    path: &str,
) -> String {
    let cache = PrerenderCache::new(Arc::clone(blobs));
    serve_from(store, &cache, theme, settings, path).await
}

/// Serve `path` through `cache`.
async fn serve_from(
    store: &Arc<dyn RhypeStore>,
    cache: &PrerenderCache,
    theme: &ThemeEngine,
    settings: &SiteSettings,
    path: &str,
) -> String {
    let ticket = cache.begin_render();
    let (authors, menus) = (AuthorDirectory::default(), crate::MenuSet::default());
    let (index, taxonomies) = (
        crate::ContentIndex::default(),
        crate::TaxonomySet::default(),
    );
    let widgets = WidgetBoard::default();
    let chrome = Chrome {
        now: 0,
        settings,
        authors: &authors,
        menus: &menus,
        index: &index,
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &taxonomies,
        widgets: &widgets,
        features: crate::Features::default(),
    };
    match serve_path(store, &ticket, theme, &NoCustomBlocks, &chrome, path).await {
        crate::Resolved::Found(html) => html,
        other => panic!("expected Found at {path}, got {other:?}"),
    }
}

#[tokio::test]
async fn saving_a_form_evicts_the_pages_that_embed_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let form = create_form(store.as_ref(), form_input("Subscribe"), 1)
        .await
        .expect("create form");
    seed_holder(&store, "join", embedding_tree(&form.uuid)).await;
    seed_holder(&store, "plain", paragraph_block_tree_json()).await;

    let page = serve(&store, &blobs, &theme, "/join").await;
    let marker = format!("data-fp-form=\"{}\"", form.uuid);
    assert_eq!(
        page.matches(&marker).count(),
        2,
        "both embeds render:\n{page}"
    );
    assert!(
        page.contains("<div class=\"fp-cell\"><form class=\"fp-form\""),
        "the cell's form renders inside the cell:\n{page}"
    );
    assert!(page.contains("<input type=\"hidden\" name=\"fp_from\" value=\"/join\">"));
    assert!(page.contains(">Subscribe</button>"));
    serve(&store, &blobs, &theme, "/plain").await;
    assert!(blobs.exists(&cache_key("/join")).await.unwrap());
    assert!(blobs.exists(&cache_key("/plain")).await.unwrap());

    let saved = save_form(
        store.as_ref(),
        &form.uuid,
        form.rev,
        form_input("Sign me up"),
        2,
    )
    .await
    .expect("save form");
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));
    engine
        .apply_change(&change_of(ChangeKind::Update, FORM_TYPE, saved.id.0, 10))
        .await
        .expect("form change applies");

    assert!(
        !blobs.exists(&cache_key("/join")).await.unwrap(),
        "the page embedding the form is evicted"
    );
    assert!(
        blobs.exists(&cache_key("/plain")).await.unwrap(),
        "a page not embedding it survives"
    );
    let page = serve(&store, &blobs, &theme, "/join").await;
    assert!(page.contains(">Sign me up</button>"), "{page}");
    assert!(page.contains(&format!("data-fp-form-v=\"{}\"", saved.definition_version)));

    // Trashed, its embeds render nothing.
    let trashed = trash_form(store.as_ref(), &form.uuid, 3)
        .await
        .expect("trash");
    engine
        .apply_change(&change_of(ChangeKind::Update, FORM_TYPE, trashed.id.0, 11))
        .await
        .expect("form change applies");
    let page = serve(&store, &blobs, &theme, "/join").await;
    assert!(
        !page.contains(&marker) && !page.contains("/_fp/forms.js"),
        "a trashed form renders nothing:\n{page}"
    );

    // Restored, they show it again.
    let restored = restore_form(store.as_ref(), &form.uuid, 4)
        .await
        .expect("restore");
    engine
        .apply_change(&change_of(ChangeKind::Update, FORM_TYPE, restored.id.0, 12))
        .await
        .expect("form change applies");
    let page = serve(&store, &blobs, &theme, "/join").await;
    assert_eq!(page.matches(&marker).count(), 2, "{page}");
}

/// The front page bakes its rows' bodies, forms included: each row's form posts the post's own
/// address and has ids of its own, even where two posts' embed blocks share a uid; and saving
/// the form evicts the listing.
#[tokio::test]
async fn a_listing_rows_form_has_its_own_ids_and_way_back_and_follows_a_save() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let form = create_form(store.as_ref(), form_input("Subscribe"), 1)
        .await
        .expect("create form");
    let one = seed_holder(&store, "one", embedding_tree(&form.uuid)).await;
    let two = seed_holder(&store, "two", embedding_tree(&form.uuid)).await;
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));

    serve(&store, &blobs, &theme, "/").await;
    let cached = blobs
        .get(&cache_key("/"))
        .await
        .expect("the cached listing");
    let listing = String::from_utf8(cached.to_vec()).expect("an envelope is JSON");
    for (slug, id) in [("one", one), ("two", two)] {
        let own_id = format!("id=\\\"f-{}-top-email\\\"", id.0);
        assert_eq!(listing.matches(&own_id).count(), 1, "{own_id}\n{listing}");
        let from = format!("name=\\\"fp_from\\\" value=\\\"/{slug}\\\"");
        assert_eq!(listing.matches(&from).count(), 2, "{from}\n{listing}");
    }

    let mut closed = form_input("Subscribe");
    closed.status = FormStatus::Closed;
    let saved = save_form(store.as_ref(), &form.uuid, form.rev, closed, 2)
        .await
        .expect("close form");
    engine
        .apply_change(&change_of(ChangeKind::Update, FORM_TYPE, saved.id.0, 10))
        .await
        .expect("form change applies");
    assert!(
        !blobs.exists(&cache_key("/")).await.unwrap(),
        "the listing showing the form is evicted"
    );
}

/// A plugin's config change evicts the pages that embed a form whose body holds that
/// plugin's block: the form's markup, the block's output included, is baked into each.
#[tokio::test]
async fn a_plugin_change_evicts_pages_embedding_a_form_that_uses_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let mut input = form_input("Send");
    let callout = BlockTree::from_json_value(custom_block_tree_json("callout"))
        .expect("callout tree")
        .blocks;
    input.body.blocks.splice(0..0, callout);
    let form = create_form(store.as_ref(), input, 1)
        .await
        .expect("a form may hold a plugin's block");
    seed_holder(&store, "join", embedding_tree(&form.uuid)).await;
    seed_holder(&store, "plain", paragraph_block_tree_json()).await;
    serve(&store, &blobs, &theme, "/join").await;
    serve(&store, &blobs, &theme, "/plain").await;

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("plugin-setting change applies");

    assert!(
        !blobs.exists(&cache_key("/join")).await.unwrap(),
        "a page embedding a form that bakes the plugin's block is evicted"
    );
    assert!(
        blobs.exists(&cache_key("/plain")).await.unwrap(),
        "a page using neither survives"
    );
}

/// A closed form renders disabled, with its closed message; on a
/// site that curls its text, the form's text is curled with the rest of the body.
#[tokio::test]
async fn a_closed_form_renders_disabled_and_its_text_follows_the_typography_setting() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let mut input = form_input("Let's go");
    input.status = FormStatus::Closed;
    input.settings.closed_message = "We're \"full\"".to_owned();
    let form = create_form(store.as_ref(), input, 1)
        .await
        .expect("create form");
    seed_holder(&store, "join", embedding_tree(&form.uuid)).await;
    let mut settings = SiteSettings::defaults();

    settings.texturize = true;
    let page = serve_with(&store, &blobs, &theme, &settings, "/join").await;
    assert!(
        page.contains("<form class=\"fp-form fp-form--closed\""),
        "{page}"
    );
    assert!(!page.contains("action=\"/_fp/forms/") && !page.contains("/_fp/forms.js"));
    assert!(
        page.contains("type=\"submit\" disabled>Let\u{2019}s go</button>"),
        "{page}"
    );
    assert!(
        page.contains(">We\u{2019}re \u{201c}full\u{201d}</div></form>"),
        "{page}"
    );
}

/// On a server that can't take posts (no server secret), an open form is shown closed
/// rather than as one that only ever answers 503. A server restarted with or without the
/// secret over the same blob store never shows a page the other kind cached, in either
/// direction, and each kind's own pages are still cached and evicted.
#[tokio::test]
async fn an_open_form_is_shown_closed_where_the_server_takes_no_posts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let form = create_form(store.as_ref(), form_input("Subscribe"), 1)
        .await
        .expect("create form");
    seed_holder(&store, "join", embedding_tree(&form.uuid)).await;
    let key = crate::cache_key("/join");
    for unavailable in [false, true, false, true] {
        let mut settings = SiteSettings::defaults();
        settings.forms_unavailable = unavailable;
        let engine = ServeEngine::new(
            Arc::clone(&store),
            Arc::clone(&blobs),
            Arc::new(NoCustomBlocks),
        )
        .with_settings(SettingsHandle::new(settings.clone()));
        let cache = engine.prerender_cache();
        let page = serve_from(&store, cache, &theme, &settings, "/join").await;
        assert!(page.contains("<form class=\"fp-form"), "{page}");
        let closed = page.contains("<form class=\"fp-form fp-form--closed\"");
        assert_eq!(closed, unavailable, "{page}");
        let posts = page.contains("action=\"/_fp/forms/");
        assert_eq!(posts, !unavailable, "{page}");
        let cached = cache.begin_render().get(&key).await;
        assert!(cached.is_ok(), "the page is cached: {cached:?}");
    }
    let closed_cache = PrerenderCache::new(Arc::clone(&blobs)).for_forms_closed(true);
    closed_cache.evict_now(&key).await.expect("evict");
    assert!(closed_cache.begin_render().get(&key).await.is_err());
    let main = PrerenderCache::new(Arc::clone(&blobs));
    assert!(main.begin_render().get(&key).await.is_ok());
}

/// A form's result page is a public page like any other: its title and message follow the
/// typography setting, and it carries the site's analytics snippet.
#[tokio::test]
async fn a_result_page_has_the_sites_typography_and_analytics() {
    let mut settings = SiteSettings::defaults();
    settings.texturize = true;
    settings.analytics = ferropress_render_form::Analytics::from_values(
        json!({"analytics.provider": "ga4", "analytics.id": "G-ABC123"})
            .as_object()
            .expect("an object"),
    );
    assert!(settings.analytics.is_some());
    let result = crate::FormResult {
        status: crate::FormResultStatus::Invalid,
        message: "It's not \"right\"".to_owned(),
        form_html: ferropress_render::Html("<form><input value=\"it's\"></form>".to_owned()),
        back_url: "/join".to_owned(),
        form_title: "Joe's list".to_owned(),
    };
    let chrome = Chrome {
        now: 0,
        settings: &settings,
        authors: &AuthorDirectory::default(),
        menus: &crate::MenuSet::default(),
        index: &crate::ContentIndex::default(),
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &crate::TaxonomySet::default(),
        widgets: &WidgetBoard::default(),
        features: crate::Features::default(),
    };
    let themed = crate::default_theme_handle()
        .expect("built-in theme")
        .serving()
        .render_form_result(&chrome, "/_fp/forms/x", &result)
        .await;
    let fallback = crate::content::form_result_fallback(&settings, &result);
    for page in [&themed, &fallback] {
        assert!(
            page.contains("It\u{2019}s not \u{201c}right\u{201d}"),
            "{page}"
        );
        assert!(page.contains("Joe\u{2019}s list</h1>"), "{page}");
        assert!(page.contains("<title>Joe\u{2019}s list"), "{page}");
        assert!(page.contains("<input value=\"it's\">"), "{page}");
    }
    assert!(themed.contains("data-fp-analytics=\"ga4\""), "{themed}");
}
