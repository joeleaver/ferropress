//! A YouTube embed end to end: the baked page plays it, the feed links to it.

use super::*;
use crate::{Chrome, WidgetBoard};

const VIDEO_URL: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s&si=x";
const FRAME_SRC: &str = "src=\"https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?start=90\"";

/// A published post whose body is one YouTube embed.
async fn seed_video_post(store: &Arc<dyn RhypeStore>) {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "v".to_owned(),
        kind: BlockKind::Embed {
            provider: "youtube".to_owned(),
            url: VIDEO_URL.to_owned(),
        },
        style: None,
        children: Vec::new(),
    }])
    .to_json_value()
    .expect("tree serializes");
    let mut fields: HashMap<String, Value> = HashMap::new();
    for (k, v) in [
        ("slug", "watch"),
        ("status", Status::Published.as_str()),
        ("title", "Watch"),
        ("uuid", "uuid-video"),
        ("post_type", "post"),
    ] {
        fields.insert(k.to_owned(), Value::String(v.to_owned()));
    }
    fields.insert("block_tree".to_owned(), Value::Json(tree));
    fields.insert("published_at".to_owned(), Value::DateTime(1_000));
    fields.insert("updated_at".to_owned(), Value::DateTime(1_000));
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seed the post");
}

#[tokio::test]
async fn the_page_plays_a_video_and_the_feed_links_to_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_video_post(&store).await;
    let settings = SiteSettings::defaults();

    let cache = PrerenderCache::new(Arc::clone(&blobs));
    let ticket = cache.begin_render();
    let (authors, menus) = (AuthorDirectory::default(), crate::MenuSet::default());
    let (index, taxonomies) = (
        crate::ContentIndex::default(),
        crate::TaxonomySet::default(),
    );
    let widgets = WidgetBoard::default();
    let chrome = Chrome {
        now: 0,
        settings: &settings,
        authors: &authors,
        menus: &menus,
        index: &index,
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &taxonomies,
        widgets: &widgets,
        features: crate::Features::default(),
    };
    let page = match serve_path(&store, &ticket, &theme, &NoCustomBlocks, &chrome, "/watch").await {
        crate::Resolved::Found(html) => html,
        other => panic!("expected the post, got {other:?}"),
    };
    assert!(page.contains(FRAME_SRC), "the page plays it: {page}");
    assert!(!page.contains("si=x"), "nothing else of the URL: {page}");

    let feed = crate::feed::build_feed(&store, &NoCustomBlocks, &settings)
        .await
        .expect("build_feed");
    let body = &feed.items[0].content;
    assert!(!body.contains("<iframe"), "the feed has no player: {body}");
    let href = VIDEO_URL.replace('&', "&amp;");
    assert!(
        body.contains(&format!("<a href=\"{href}\"")),
        "the feed links to the video: {body}"
    );
}
