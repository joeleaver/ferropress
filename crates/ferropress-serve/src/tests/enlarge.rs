//! Enlarge on click on RENDERED pages: a gallery that enlarges bakes each picture as a link to
//! its own full-size file around the usual media-rewritten `<img>` (so the plain link is what a
//! visitor without JavaScript gets), names the overlay script once after the grid, and leaves
//! a picture with a link of its own alone; a page with no such picture never loads the script.

use super::seo_meta::render;
use super::*;

const ONE: &str = "11111111-2222-4333-8444-aaaaaaaaaaaa";
const TWO: &str = "11111111-2222-4333-8444-bbbbbbbbbbbb";
const LINKED: &str = "11111111-2222-4333-8444-cccccccccccc";
const SCRIPT: &str = "<script type=\"module\" src=\"/_fp/enlarge.js\"></script>";

fn image(uid: &str, media: &str, href: Option<&str>) -> Block {
    Block {
        uid: uid.to_owned(),
        kind: BlockKind::Image {
            media: media.to_owned(),
            alt: format!("picture {media}"),
            caption: Vec::new(),
            align: None,
            href: href.map(str::to_owned),
            width: None,
            enlarge: false,
        },
        children: Vec::new(),
        style: None,
    }
}

fn gallery(enlarge: bool) -> serde_json::Value {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000GALL".to_owned(),
        kind: BlockKind::Gallery {
            columns: Some(3),
            enlarge,
        },
        children: vec![
            image("01J0000000000000000000IMG1", ONE, None),
            image("01J0000000000000000000IMG2", TWO, None),
            image("01J0000000000000000000IMG3", LINKED, Some("/about/")),
        ],
        style: None,
    }]);
    tree.validate().expect("a valid gallery");
    tree.to_json_value().expect("block tree serializes")
}

#[tokio::test]
async fn an_enlarging_gallery_links_each_picture_to_its_full_size_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_post_with_block_tree(&store, SLUG, Status::Published, gallery(true)).await;
    let page = render(
        &store,
        &blobs,
        &theme,
        &SiteSettings::defaults(),
        &format!("/{SLUG}"),
    )
    .await;

    for media in [ONE, TWO] {
        let link = format!(
            "<a class=\"fp-enlarge\" href=\"/media/{media}\" data-fp-enlarge>\
             <img src=\"/media/{media}\" data-media-id=\"{media}\""
        );
        assert!(
            page.contains(&link),
            "enlarge link for {media} missing:\n{page}"
        );
    }
    // A picture with a link of its own keeps it.
    assert!(
        page.contains(&format!("<a href=\"/about/\"><img src=\"/media/{LINKED}\"")),
        "{page}"
    );
    assert!(
        !page.contains(&format!("href=\"/media/{LINKED}\"")),
        "{page}"
    );
    // The script, once, after the grid.
    assert_eq!(page.matches(SCRIPT).count(), 1, "{page}");
    assert!(
        page.contains(&format!("</figure></figure>{SCRIPT}")),
        "{page}"
    );
}

#[tokio::test]
async fn a_page_with_no_enlarging_picture_loads_no_script() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_post_with_block_tree(&store, SLUG, Status::Published, gallery(false)).await;
    let page = render(
        &store,
        &blobs,
        &theme,
        &SiteSettings::defaults(),
        &format!("/{SLUG}"),
    )
    .await;

    assert!(
        page.contains(&format!("<img src=\"/media/{ONE}\"")),
        "{page}"
    );
    assert!(!page.contains("fp-enlarge"), "{page}");
    assert!(!page.contains("/_fp/enlarge.js"), "{page}");
}
