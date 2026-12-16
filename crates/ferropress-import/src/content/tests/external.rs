//! Images from other sites: listed in `external_images`, and shown from the media
//! library when the resolver answers for them.

use super::*;

/// Answers only the image at `cdn.example.net/a.jpg`, as fetched.
struct Fetched;

impl Resolve for Fetched {
    fn media(&self, _attachment: u64) -> Option<String> {
        None
    }
    fn upload(&self, _file: &str) -> Option<String> {
        None
    }
    fn item_path(&self, _item: u64) -> Option<String> {
        None
    }
    fn external(&self, url: &str) -> Option<String> {
        (url == "https://cdn.example.net/a.jpg").then(|| "bbbb0001".to_owned())
    }
}

fn convert_with(f: &Fixture, resolve: &dyn Resolve, body: &str) -> Converted {
    let ctx = Context {
        urls: &f.urls,
        resolve,
        attachments: &f.attachments,
        reusable: &f.reusable,
        item: 1,
        footnotes: None,
        styles: &crate::content::NoStyles,
    };
    let out = convert(body, &ctx);
    out.tree.validate().expect("a converted tree is valid");
    out
}

const BODY: &str = "<p><img src=\"https://cdn.example.net/a.jpg\" alt=\"A\"></p>\
    <p><img src=\"//cdn.example.net/b.png\" alt=\"B\"></p>\
    <p><img src=\"https://cdn.example.net/a.jpg\" alt=\"A again\"></p>\
    <p><img src=\"https://ads.example.net/p.gif\" width=\"1\" height=\"1\"></p>\
    <p><img src=\"/wp-content/uploads/relative.jpg\" alt=\"R\"></p>";

#[test]
fn each_image_from_another_site_is_listed_once_in_order() {
    let out = Fixture::new().convert_str(BODY, 1);
    // `//` is taken as https; a tracking pixel and a path on the old site are not listed.
    assert_eq!(
        out.external_images,
        vec![
            "https://cdn.example.net/a.jpg".to_owned(),
            "https://cdn.example.net/b.png".to_owned(),
        ]
    );
    // Without an answer, each stays a link to where it is.
    assert!(!codes(&out).contains(&"external_image_fetched"));
    assert!(codes(&out).contains(&"external_image"));
}

#[test]
fn an_image_the_resolver_fetched_is_shown_from_the_media_library() {
    let f = Fixture::new();
    let out = convert_with(&f, &Fetched, BODY);
    let images: Vec<_> = out
        .tree
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Image { media, alt, .. } => Some((media.clone(), alt.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 2, "{:?}", out.tree.blocks);
    for (media, _) in &images {
        assert_eq!(media, "bbbb0001");
    }
    let fetched: Vec<_> = out
        .issues
        .iter()
        .filter(|i| i.code == "external_image_fetched")
        .collect();
    assert_eq!(fetched.len(), 2, "{:?}", out.issues);
    assert!(
        fetched
            .iter()
            .all(|i| i.level == crate::report::Level::Note)
    );
    assert_eq!(
        fetched[0].detail.as_deref(),
        Some("https://cdn.example.net/a.jpg")
    );
    // The one not fetched is still reported as a link.
    let linked: Vec<_> = out
        .issues
        .iter()
        .filter(|i| i.code == "external_image")
        .collect();
    assert_eq!(linked.len(), 1, "{:?}", out.issues);
    // Both are still listed: what the run looks for does not depend on its answers.
    assert_eq!(out.external_images.len(), 2);
}

#[test]
fn an_address_that_is_not_safe_or_too_long_is_not_listed() {
    let long = format!(
        "https://cdn.example.net/{}.jpg",
        "a".repeat(MAX_EXTERNAL_URL)
    );
    let body = format!(
        "<p><img src=\"{long}\"></p><p><img src=\"javascript:alert(1)\"></p>\
         <p><img src=\"data:image/png;base64,AAAA\"></p>"
    );
    let out = Fixture::new().convert_str(&body, 1);
    assert!(out.external_images.is_empty(), "{:?}", out.external_images);
}
