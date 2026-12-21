//! Responsive images on RENDERED output: a resizable image's featured `<img>` (on its
//! permalink and in the listing) and its body `<img>` carry a `srcset` of the downscaled
//! variants, while an image core does not resize (a GIF) keeps its plain `src`.

use super::seo_meta::{esc, link_featured, render};
use super::*;

const PHOTO: &str = "11111111-2222-4333-8444-666666666666";
const GIF: &str = "11111111-2222-4333-8444-777777777777";

/// A Media row with a size and type, as an upload records it.
async fn seed_sized_media(
    store: &Arc<dyn RhypeStore>,
    uuid: &str,
    mime: &str,
    width: u32,
    height: u32,
) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(uuid.to_owned()));
    fields.insert(
        "blob_key".to_owned(),
        Value::String(format!("media/{uuid}")),
    );
    fields.insert("mime_type".to_owned(), Value::String(mime.to_owned()));
    fields.insert("width".to_owned(), Value::U32(width));
    fields.insert("height".to_owned(), Value::U32(height));
    store
        .create(&TypeName::from("Media"), fields)
        .await
        .expect("seeding a media must succeed")
}

/// A body of one image block showing `media`.
fn image_body(media: &str) -> serde_json::Value {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000IMGE".to_owned(),
        kind: BlockKind::Image {
            media: media.to_owned(),
            alt: "a photo".to_owned(),
            caption: Vec::new(),
            align: None,
            href: None,
            width: None,
            enlarge: false,
        },
        children: Vec::new(),
        style: None,
    }]);
    tree.to_json_value().expect("block tree serializes")
}

/// The `srcset` core builds for `uuid`, unescaped (as the body's markup carries it).
fn srcset_of(uuid: &str, original_width: u32) -> String {
    let widths = [320, 640, 1024, 1600]
        .iter()
        .filter(|w| **w < original_width)
        .map(|w| format!("/media/{uuid}.{w}w {w}w"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{widths}, /media/{uuid} {original_width}w")
}

#[tokio::test]
async fn a_photo_is_offered_at_its_variant_widths_on_the_permalink_and_the_listing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let post = seed_post_with_block_tree(&store, SLUG, Status::Published, image_body(PHOTO)).await;
    let media = seed_sized_media(&store, PHOTO, "image/jpeg", 3000, 2000).await;
    link_featured(&store, post, media).await;
    let settings = SiteSettings::defaults();
    let srcset = srcset_of(PHOTO, 3000);
    // The theme autoescapes the attributes it writes; the body is baked markup, not escaped.
    let escaped = esc(&srcset);

    let page = render(&store, &blobs, &theme, &settings, &format!("/{SLUG}")).await;
    // The featured image: its size and the theme's own `sizes`.
    let hero = format!(
        "width=\"3000\" height=\"2000\" srcset=\"{escaped}\" sizes=\"(max-width: 37rem) 100vw, 34rem\""
    );
    assert!(page.contains(&hero), "featured srcset missing:\n{page}");
    // The body image: core writes `srcset` and `sizes` (capped at the original's width).
    let body = format!("srcset=\"{srcset}\" sizes=\"(max-width: 3000px) 100vw, 3000px\"");
    assert!(page.contains(&body), "body srcset missing:\n{page}");

    let home = render(&store, &blobs, &theme, &settings, "/").await;
    let thumb = format!("srcset=\"{escaped}\" sizes=\"(max-width: 36rem) 100vw, 10rem\"");
    assert!(
        home.contains(&thumb),
        "listing thumbnail srcset missing:\n{home}"
    );
}

#[tokio::test]
async fn a_gif_keeps_its_plain_src() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let post = seed_post_with_block_tree(&store, SLUG, Status::Published, image_body(GIF)).await;
    let media = seed_sized_media(&store, GIF, "image/gif", 3000, 2000).await;
    link_featured(&store, post, media).await;
    let settings = SiteSettings::defaults();

    for path in [format!("/{SLUG}"), "/".to_owned()] {
        let html = render(&store, &blobs, &theme, &settings, &path).await;
        assert!(
            html.contains(&esc(&format!("/media/{GIF}"))),
            "{path}: image missing:\n{html}"
        );
        assert!(
            !html.contains("srcset"),
            "{path}: a GIF has no variants:\n{html}"
        );
    }
}
