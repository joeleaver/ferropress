//! WordPress page templates (`_wp_page_template`) on import: one the active theme offers is
//! applied, one it lacks is reported and not applied.

use super::import_apply::{SAMPLE, apply, by_field, field, site};
use super::*;
use crate::import::Options;
use ferropress_import::wxr::{self, Export};

/// The sample with the About page naming WordPress page template `raw`.
fn sample_with_page_template(raw: &str) -> Export {
    let meta = format!(
        "<wp:postmeta><wp:meta_key><![CDATA[_wp_page_template]]></wp:meta_key>\
         <wp:meta_value><![CDATA[{raw}]]></wp:meta_value></wp:postmeta>\n\t\t<wp:post_type><![CDATA[page]]></wp:post_type>"
    );
    let text = SAMPLE.replacen("<wp:post_type><![CDATA[page]]></wp:post_type>", &meta, 1);
    assert_ne!(text, SAMPLE, "the sample has a page");
    wxr::parse(&text).expect("parses")
}

#[tokio::test]
async fn a_wordpress_page_template_maps_to_the_theme_s_own() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    // WordPress's `page-wide.php` is the built-in Full width every theme has.
    let o = apply(
        &state,
        &who,
        &sample_with_page_template("templates/page-wide.php"),
        &Options::default(),
    )
    .await;
    let about = by_field(&store, PAGE_TYPE, "slug", "about")
        .await
        .expect("the page");
    assert_eq!(
        field(&store, PAGE_TYPE, about, "template").await,
        Some(Value::String("page-wide".to_owned()))
    );
    assert!(
        !o.report
            .findings
            .iter()
            .any(|f| f.code == "page_template_unmatched"),
        "{:?}",
        o.report.findings
    );
}

#[tokio::test]
async fn a_wordpress_page_template_the_theme_lacks_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let o = apply(
        &state,
        &who,
        &sample_with_page_template("page-gallery.php"),
        &Options::default(),
    )
    .await;
    let about = by_field(&store, PAGE_TYPE, "slug", "about")
        .await
        .expect("the page");
    let template = field(&store, PAGE_TYPE, about, "template").await;
    assert!(
        matches!(&template, None | Some(Value::Null))
            || template == Some(Value::String(String::new())),
        "the default: {template:?}"
    );
    let found: Vec<_> = o
        .report
        .findings
        .iter()
        .filter(|f| f.code == "page_template_unmatched")
        .collect();
    assert_eq!(found.len(), 1, "{:?}", o.report.findings);
    assert!(
        found[0].message.contains("\"gallery\""),
        "{}",
        found[0].message
    );
}
