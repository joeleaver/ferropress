//! Enlarge on click on images and galleries: read from a tree written before it existed,
//! written only when on, and never with a link on the same image.

use super::{Block, BlockKind, BlockTree};

fn block(uid: &str, kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: uid.to_owned(),
        kind,
        children,
        style: None,
    }
}

fn enlarging(href: Option<&str>) -> BlockKind {
    let mut kind = BlockKind::image("m", "");
    if let BlockKind::Image {
        enlarge, href: h, ..
    } = &mut kind
    {
        *enlarge = true;
        *h = href.map(str::to_owned);
    }
    kind
}

#[test]
fn a_tree_from_before_reads_as_not_enlarging_and_off_is_not_written() {
    let json = r#"{"schema_version":1,"blocks":[{"uid":"g","kind":{"type":"gallery"},"children":[
        {"uid":"i","kind":{"type":"image","media":"m","alt":""}}]}]}"#;
    let tree: BlockTree = serde_json::from_str(json).unwrap();
    assert_eq!(
        tree.blocks[0].kind,
        BlockKind::Gallery {
            columns: None,
            enlarge: false
        }
    );
    assert!(matches!(
        tree.blocks[0].children[0].kind,
        BlockKind::Image { enlarge: false, .. }
    ));
    assert!(!serde_json::to_string(&tree).unwrap().contains("enlarge"));
}

#[test]
fn on_is_written_and_read_back() {
    let tree = BlockTree::from_blocks(vec![block(
        "g",
        BlockKind::Gallery {
            columns: None,
            enlarge: true,
        },
        vec![block("i", enlarging(None), vec![])],
    )]);
    tree.validate().unwrap();
    let json = serde_json::to_string(&tree).unwrap();
    assert_eq!(json.matches("\"enlarge\":true").count(), 2, "{json}");
    assert_eq!(serde_json::from_str::<BlockTree>(&json).unwrap(), tree);
}

#[test]
fn an_image_that_enlarges_takes_no_link() {
    let err = BlockTree::from_blocks(vec![block(
        "i",
        enlarging(Some("https://example.com/")),
        vec![],
    )])
        .validate()
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("blocks[0] (image)") && err.contains("can't have an href"),
        "{err}"
    );
}

#[test]
fn a_linked_image_may_sit_in_a_gallery_that_enlarges() {
    let mut linked = BlockKind::image("m", "");
    if let BlockKind::Image { href, .. } = &mut linked {
        *href = Some("/about/".to_owned());
    }
    BlockTree::from_blocks(vec![block(
        "g",
        BlockKind::Gallery {
            columns: None,
            enlarge: true,
        },
        vec![block("i", linked, vec![])],
    )])
    .validate()
    .unwrap();
}
