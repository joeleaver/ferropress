//! An embedded form, end to end through the serve path: a post bakes the form's markup (in its
//! body and in a layout cell), saving the form evicts exactly the pages that embed it, and a
//! trashed form's embed renders nothing.

use serde_json::json;

use ferropress_core::forms::{FORM_TYPE, FormSettings, FormStatus};
use ferropress_core::media_usage::{self, HolderKind, MediaRefs};
use ferropress_core::value::FieldMap;

use super::hook_bridge::change_of;
use super::*;
use crate::forms::{FormInput, create_form, save_form, trash_form};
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
    match serve_path(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
    {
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
