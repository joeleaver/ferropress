use std::collections::HashMap;

use super::*;
use crate::value::{ObjectId, TypeName};

const TOKEN: &str = "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90";

fn media(mime: &str, width: u32, height: u32, meta: serde_json::Value) -> Object {
    let mut fields = HashMap::new();
    fields.insert("mime_type".to_owned(), Value::String(mime.to_owned()));
    fields.insert("width".to_owned(), Value::U32(width));
    fields.insert("height".to_owned(), Value::U32(height));
    fields.insert("meta".to_owned(), Value::Json(meta));
    Object {
        type_name: TypeName::from("Media"),
        id: ObjectId(1),
        fields,
    }
}

#[test]
fn widths_are_the_ladder_steps_below_the_original() {
    assert_eq!(variant_widths(3000, 2000), vec![320, 640, 1024, 1600]);
    assert_eq!(variant_widths(1024, 768), vec![320, 640]); // never the original's own width
    assert_eq!(variant_widths(1025, 768), vec![320, 640, 1024]);
    assert!(variant_widths(320, 200).is_empty()); // nothing narrower to make
    assert!(variant_widths(0, 0).is_empty()); // no size on record
}

#[test]
fn an_original_too_large_to_decode_gets_no_variants() {
    // 10000 × 5000 = the cap exactly: still decoded.
    assert_eq!(variant_widths(10_000, 5_000).len(), 4);
    assert!(variant_widths(10_000, 5_001).is_empty());
}

#[test]
fn variant_urls_round_trip_and_nothing_else_parses() {
    for w in MEDIA_VARIANT_WIDTHS {
        let url = media_variant_url(TOKEN, w);
        let segment = url.strip_prefix(MEDIA_URL_PREFIX).unwrap();
        assert_eq!(parse_media_variant(segment), Some((TOKEN, Some(w))));
    }
    assert_eq!(parse_media_variant(TOKEN), Some((TOKEN, None)));
    for bad in [
        format!("{TOKEN}.321w"),   // off the ladder
        format!("{TOKEN}.0320w"),  // not the canonical spelling
        format!("{TOKEN}.+320w"),  // a sign
        format!("{TOKEN}.320"),    // no `w`
        format!("{TOKEN}.w"),      // no digits
        format!("{TOKEN}.320w.x"), // trailing junk
        "a/b.320w".to_owned(),     // not a token
        ".320w".to_owned(),        // empty token
    ] {
        assert_eq!(parse_media_variant(&bad), None, "{bad}");
    }
}

#[test]
fn srcset_lists_each_variant_then_the_original() {
    let src = variant_source(&media("image/jpeg", 1200, 1500, serde_json::json!({}))).unwrap();
    assert_eq!(
        media_srcset(TOKEN, &src).unwrap(),
        format!(
            "/media/{TOKEN}.320w 320w, /media/{TOKEN}.640w 640w, /media/{TOKEN}.1024w 1024w, \
             /media/{TOKEN} 1200w"
        )
    );
}

#[test]
fn an_original_browsers_cannot_show_is_left_out_of_the_srcset() {
    let src = variant_source(&media("image/tiff", 700, 500, serde_json::json!({}))).unwrap();
    assert_eq!(
        media_srcset(TOKEN, &src).unwrap(),
        format!("/media/{TOKEN}.320w 320w, /media/{TOKEN}.640w 640w")
    );
}

#[test]
fn items_without_variants_have_no_source() {
    // A GIF (usually animated), an SVG-like unknown type, a small image, a marked item.
    assert_eq!(
        variant_source(&media("image/gif", 2000, 2000, serde_json::json!({}))),
        None
    );
    assert_eq!(
        variant_source(&media("image/svg+xml", 2000, 2000, serde_json::json!({}))),
        None
    );
    assert_eq!(
        variant_source(&media("image/png", 300, 300, serde_json::json!({}))),
        None
    );
    assert_eq!(
        variant_source(&media(
            "image/png",
            2000,
            2000,
            serde_json::json!({ MEDIA_META_NO_VARIANTS: true })
        )),
        None
    );
}

#[test]
fn variant_keys_live_in_one_subtree_per_item() {
    let key = media_variant_key(TOKEN, 640);
    assert!(key.starts_with(&format!("{}/", media_variant_prefix(TOKEN))));
    assert!(!key.starts_with("media/")); // apart from the originals' keys
}
