//! The typography setting (`formatting.texturize`): with it on, a page's body, title and
//! document `<title>`, its listing row and its feed entry show quotes and dashes curled, as
//! WordPress does, while code and attribute values stay as typed; with it off, all of it is
//! as typed. A change of the setting evicts every cached page.

use super::*;
use crate::{Chrome, WidgetBoard};

const TITLE: &str = "\"Quoted\" title";
const SAID: &str = "\"Hello,\" she said -- it's 5'10\" tall...";
const SAID_CURLED: &str =
    "\u{201c}Hello,\u{201d} she said \u{2014} it\u{2019}s 5\u{2019}10\u{201d} tall\u{2026}";
const CODE_RUN: &str = "\"run\"";
const CODE_BLOCK: &str = "let s = \"block\"; -- 'x'";

/// A body with a paragraph (plain text, then a code-marked run) and a code block.
fn quoted_tree() -> serde_json::Value {
    let run = |text: &str, marks: &[&str]| InlineRun {
        text: text.to_owned(),
        marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        href: None,
        new_window: false,
        color: None,
    };
    let block = |uid: &str, kind| Block {
        uid: uid.to_owned(),
        kind,
        children: Vec::new(),
        style: None,
    };
    BlockTree::from_blocks(vec![
        block(
            "01J000000000000000000QUOTE",
            BlockKind::Paragraph {
                runs: vec![run(SAID, &[]), run(" ", &[]), run(CODE_RUN, &["code"])],
                align: None,
                font_size: None,
            },
        ),
        block(
            "01J0000000000000000000CODE",
            BlockKind::Code {
                language: None,
                source: CODE_BLOCK.to_owned(),
            },
        ),
    ])
    .to_json_value()
    .expect("block tree serializes")
}

/// Seed the published post at `/SLUG` with [`TITLE`], an excerpt and [`quoted_tree`].
async fn seed_quoted_post(store: &Arc<dyn RhypeStore>) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    for (key, value) in [
        ("slug", SLUG),
        ("status", Status::Published.as_str()),
        ("title", TITLE),
        ("excerpt", "It's -- briefly -- here"),
        ("uuid", "uuid-typography"),
        ("post_type", "post"),
    ] {
        fields.insert(key.to_owned(), Value::String(value.to_owned()));
    }
    fields.insert("block_tree".to_owned(), Value::Json(quoted_tree()));
    fields.insert("published_at".to_owned(), Value::DateTime(1_000));
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seeding the post")
}

fn settings(texturize: bool) -> SiteSettings {
    let mut s = SiteSettings::defaults();
    s.texturize = texturize;
    s
}

/// Serve `path` through the cache-first read path with `settings`.
async fn serve(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    settings: &SiteSettings,
    path: &str,
) -> String {
    let chrome = Chrome {
        now: 0,
        settings,
        authors: &AuthorDirectory::default(),
        menus: &crate::MenuSet::default(),
        index: &crate::ContentIndex::default(),
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &crate::TaxonomySet::default(),
        widgets: &WidgetBoard::default(),
        features: crate::Features::default(),
    };
    let ticket = PrerenderCache::new(Arc::clone(blobs)).begin_render();
    match serve_path(store, &ticket, theme, &NoCustomBlocks, &chrome, path).await {
        crate::Resolved::Found(html) => html,
        other => panic!("expected {path}, got {other:?}"),
    }
}

/// The served page's code: the inline code run and the code block, as rendered.
fn assert_code_as_typed(html: &str) {
    assert!(
        html.contains(&format!("<code>{CODE_RUN}</code>")),
        "an inline code run stays as typed:\n{html}"
    );
    assert!(
        !html.contains("\u{201c}block\u{201d}") && !html.contains("\u{2018}x\u{2019}"),
        "a code block stays as typed:\n{html}"
    );
}

#[tokio::test]
async fn curled_on_shows_body_title_and_document_title_curled_and_code_as_typed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_quoted_post(&store).await;

    let html = serve(&store, &blobs, &theme, &settings(true), &format!("/{SLUG}")).await;
    assert!(html.contains(SAID_CURLED), "the body is curled:\n{html}");
    assert!(
        html.contains("<title>\u{201c}Quoted\u{201d} title — Ferropress</title>"),
        "the document title is curled:\n{html}"
    );
    assert!(
        html.contains(">\u{201c}Quoted\u{201d} title<"),
        "the page heading is curled:\n{html}"
    );
    assert!(
        html.contains("content=\"&quot;Quoted&quot; title\""),
        "attribute values (og:title) stay as typed:\n{html}"
    );
    assert_code_as_typed(&html);
}

#[tokio::test]
async fn curled_off_shows_everything_as_typed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_quoted_post(&store).await;

    let html = serve(
        &store,
        &blobs,
        &theme,
        &settings(false),
        &format!("/{SLUG}"),
    )
    .await;
    assert!(
        html.contains("&quot;Hello,&quot; she said -- it")
            || html.contains("\"Hello,\" she said -- it"),
        "the body is as typed:\n{html}"
    );
    assert!(
        !html.contains("\u{201c}Hello") && !html.contains("\u{201c}Quoted"),
        "nothing is curled:\n{html}"
    );
    assert!(
        !html.contains("said \u{2014}"),
        "no dash is curled:\n{html}"
    );
    assert_code_as_typed(&html);
}

#[tokio::test]
async fn a_listing_row_shows_its_title_and_excerpt_curled() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_quoted_post(&store).await;

    let html = serve(&store, &blobs, &theme, &settings(true), "/").await;
    assert!(
        html.contains("\u{201c}Quoted\u{201d} title"),
        "the row's title is curled:\n{html}"
    );
    assert!(
        html.contains("It\u{2019}s \u{2014} briefly \u{2014} here"),
        "the row's excerpt is curled:\n{html}"
    );
}

#[tokio::test]
async fn a_feed_entry_shows_its_title_summary_and_body_curled() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    seed_quoted_post(&store).await;

    let rss = crate::serve_feed(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &NoCustomBlocks,
        &settings(true),
        &AuthorDirectory::default(),
        &crate::ContentIndex::default(),
        crate::FeedFormat::Rss,
        Some("https://press.example"),
    )
    .await
    .expect("the feed composes");
    assert!(
        rss.contains("<title>\u{201c}Quoted\u{201d} title</title>"),
        "{rss}"
    );
    assert!(rss.contains("It\u{2019}s \u{2014} briefly"), "{rss}");
    assert!(rss.contains(SAID_CURLED), "{rss}");
}

#[tokio::test]
async fn a_typography_change_evicts_every_cached_page_and_other_settings_do_not() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_quoted_post(&store).await;
    let page = cache_key(&format!("/{SLUG}"));
    let feed = crate::feed::feed_cache_key();

    let warm = |texturize| {
        let (store, blobs, theme) = (Arc::clone(&store), Arc::clone(&blobs), Arc::clone(&theme));
        async move {
            let s = settings(texturize);
            serve(&store, &blobs, &theme, &s, &format!("/{SLUG}")).await;
            crate::serve_feed(
                &store,
                &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
                &NoCustomBlocks,
                &s,
                &AuthorDirectory::default(),
                &crate::ContentIndex::default(),
                crate::FeedFormat::Rss,
                None,
            )
            .await
            .expect("the feed composes");
        }
    };
    warm(false).await;
    assert!(blobs.exists(&page).await.unwrap(), "the page is cached");
    assert!(blobs.exists(&feed).await.unwrap(), "the feed is cached");

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings(false)));
    engine
        .apply_change(&setting_change_with_key(ChangeKind::Update, "site.title"))
        .await
        .expect("site.title change applies");
    assert!(
        blobs.exists(&page).await.unwrap(),
        "a chrome setting evicts nothing"
    );

    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            ferropress_core::typography::TEXTURIZE_SETTING_KEY,
        ))
        .await
        .expect("the typography change applies");
    assert!(
        !blobs.exists(&page).await.unwrap(),
        "the permalink is evicted"
    );
    assert!(!blobs.exists(&feed).await.unwrap(), "the feed is evicted");

    // Rebuilt with the setting on, the page shows its body curled.
    let html = serve(&store, &blobs, &theme, &settings(true), &format!("/{SLUG}")).await;
    assert!(html.contains(SAID_CURLED), "rebuilt curled:\n{html}");
}
