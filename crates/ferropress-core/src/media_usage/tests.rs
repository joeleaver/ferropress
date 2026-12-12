use serde_json::json;

use super::*;
use crate::value::{FieldMap, Value};

fn content(block_tree: serde_json::Value, seo: Option<serde_json::Value>) -> FieldMap {
    let mut fields = FieldMap::from([("block_tree".to_owned(), Value::Json(block_tree))]);
    if let Some(seo) = seo {
        fields.insert("seo".to_owned(), Value::Json(seo));
    }
    fields
}

fn image(uid: &str, uuid: &str) -> serde_json::Value {
    json!({"uid": uid, "kind": {"type": "image", "media": uuid, "alt": ""}})
}

#[test]
fn content_refs_cover_images_galleries_custom_blocks_and_the_og_image() {
    let tree = json!({
        "schema_version": 1,
        "blocks": [
            image("top", "0a"),
            {"uid": "g", "kind": {"type": "gallery"}, "children": [image("in", "0b")]},
            {"uid": "c", "kind": {"type": "custom", "plugin": "slides", "name": "deck",
                "data": {"title": "x", "fp_media": "0c",
                         "slides": [{"fp_media": ["0d", "0e"]}, {"media": "0f0f"}]}},
             "children": [image("under", "0f")]},
        ]
    });
    let refs = MediaRefs::of_content(&content(tree, Some(json!({"og_image_media_id": 9}))));
    let uuids: Vec<&str> = refs.uuids.iter().map(String::as_str).collect();
    assert_eq!(uuids, ["0a", "0b", "0c", "0d", "0e", "0f"]);
    assert_eq!(refs.ids.iter().copied().collect::<Vec<_>>(), [9]);
}

/// The editor writes `""` for an image pasted from outside the library, and a plugin may
/// put anything under `fp_media`: what could not be a media token names no media, so it
/// is neither a use nor a missing reference a save would be refused for.
#[test]
fn a_ref_that_could_not_be_a_media_token_names_nothing() {
    let tree = json!({
        "schema_version": 1,
        "blocks": [
            image("pasted", ""),
            image("odd", "https://example.com/x.png"),
            {"uid": "c", "kind": {"type": "custom", "plugin": "slides", "name": "deck",
                "data": {"fp_media": ["", "not a token", "0a"]}}},
        ]
    });
    let refs = MediaRefs::of_content(&content(tree, None));
    let uuids: Vec<&str> = refs.uuids.iter().map(String::as_str).collect();
    assert_eq!(uuids, ["0a"]);
    let custom = MediaRefs::of_custom(&json!({"fp_media": ""}));
    assert!(custom.is_empty());
}

#[test]
fn a_tree_that_does_not_parse_and_an_empty_seo_hold_nothing() {
    let refs = MediaRefs::of_content(&content(json!({"blocks": "nope"}), Some(json!({}))));
    assert!(refs.is_empty());
    assert!(MediaRefs::of_content(&FieldMap::new()).is_empty());
}

#[test]
fn added_since_keeps_only_what_is_new() {
    let before = MediaRefs {
        uuids: ["a".to_owned()].into(),
        ids: [1].into(),
    };
    let after = MediaRefs {
        uuids: ["a".to_owned(), "b".to_owned()].into(),
        ids: [1, 2].into(),
    };
    let added = after.added_since(&before);
    assert_eq!(added.uuids.len(), 1);
    assert!(added.uuids.contains("b"));
    assert_eq!(added.ids.iter().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(added.describe(), "image \"b\", media #2");
}

#[test]
fn keys_name_the_holder() {
    assert_eq!(row_key(HolderKind::Post, ObjectId(12)), "post:12");
    assert_eq!(row_key(HolderKind::Widget, ObjectId(3)), "widget:3");
    assert_eq!(setting_key("site.logo"), "setting:site.logo");
}
