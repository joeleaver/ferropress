use time::macros::datetime;

use super::*;

pub(crate) const SAMPLE: &str = include_str!("../../tests/fixtures/sample.wxr");

fn item(export: &Export, id: u64) -> &Item {
    export
        .items
        .iter()
        .find(|i| i.id == id)
        .expect("item in fixture")
}

#[test]
fn reads_the_channel_authors_and_terms() {
    let export = parse(SAMPLE).unwrap();
    assert_eq!(export.wxr_version, "1.2");
    assert_eq!(export.title, "Example Notebook");
    assert_eq!(export.base_site_url, "https://www.example.org");
    assert_eq!(export.authors.len(), 2);
    assert_eq!(export.authors[0].login, "ada");
    assert_eq!(export.authors[0].email, "ada@example.org");
    assert_eq!(export.authors[0].display_name, "Ada Example");
    assert_eq!(export.authors[1].id, Some(2));

    let trains = export.terms.iter().find(|t| t.slug == "trains").unwrap();
    assert_eq!(trains.taxonomy, "category");
    // CDATA keeps the entity as written; WordPress stores term names escaped.
    assert_eq!(trains.name, "Trains &amp; Rails");
    assert_eq!(trains.parent_slug, "travel");
    let tag = export
        .terms
        .iter()
        .find(|t| t.taxonomy == "post_tag")
        .unwrap();
    assert_eq!((tag.slug.as_str(), tag.name.as_str()), ("night", "Night"));
    let menu = export
        .terms
        .iter()
        .find(|t| t.taxonomy == "nav_menu")
        .unwrap();
    assert_eq!(menu.name, "Main");
}

#[test]
fn reads_items_with_dates_terms_meta_and_comments() {
    let export = parse(SAMPLE).unwrap();
    let post = item(&export, 10);
    assert_eq!(post.title, "Night train north");
    assert_eq!(post.post_type, "post");
    assert_eq!(post.status, "publish");
    assert_eq!(post.slug, "night-train-north");
    assert_eq!(post.creator, "ada");
    assert!(post.sticky);
    assert_eq!(post.excerpt, "A <em>night</em> train.");
    assert_eq!(post.date.local, Some(datetime!(2024-03-05 11:30:00)));
    assert_eq!(post.date.gmt, Some(datetime!(2024-03-05 10:30:00)));
    assert!(post.content.starts_with("<!-- wp:paragraph -->"));
    assert_eq!(post.meta("_thumbnail_id"), Some("20"));
    assert_eq!(
        post.meta_all("_wp_old_slug").collect::<Vec<_>>(),
        vec!["sleeper-train"]
    );
    assert_eq!(post.terms.len(), 2);
    assert_eq!(post.terms[0].domain, "category");
    assert_eq!(post.terms[1].slug, "night");

    assert_eq!(post.comments.len(), 4);
    let reply = &post.comments[1];
    assert_eq!((reply.id, reply.parent, reply.user_id), (101, 100, 1));
    assert_eq!(post.comments[0].author_url, "https://cy.example.net");
    assert!(post.comments[0].content.contains("\n\nTwo paragraphs"));
    assert_eq!(post.comments[2].approved, "spam");
    assert_eq!(post.comments[3].comment_type, "pingback");
}

#[test]
fn zero_dates_are_none_and_passwords_attachments_are_read() {
    let export = parse(SAMPLE).unwrap();
    let draft = item(&export, 50);
    assert_eq!(draft.status, "draft");
    assert_eq!(draft.date.gmt, None);
    assert!(draft.date.local.is_some());
    assert_eq!(item(&export, 51).password, "hunter2");
    let cat = item(&export, 20);
    assert_eq!(cat.post_type, "attachment");
    assert_eq!(cat.parent, 10);
    assert!(cat.attachment_url.ends_with("/2024/03/cat-scaled.jpg"));
    assert_eq!(item(&export, 21).menu_order, 1);
}

#[test]
fn refuses_what_is_not_a_wordpress_export() {
    assert!(matches!(parse("<html/>"), Err(ParseError::NotWxr(_))));
    assert!(matches!(
        parse("<rss><channel><title>t</title></channel></rss>"),
        Err(ParseError::NotWxr(_))
    ));
    assert!(matches!(parse("<rss"), Err(ParseError::Xml(_))));
    // No DTD: entity expansion is shut out.
    let bomb = r#"<!DOCTYPE rss [<!ENTITY a "aaaa">]><rss><channel>&a;</channel></rss>"#;
    assert!(matches!(parse(bomb), Err(ParseError::Xml(_))));
}

#[test]
fn a_malformed_field_names_the_item() {
    let xml = SAMPLE.replacen(
        "<wp:post_parent>0</wp:post_parent>",
        "<wp:post_parent>x</wp:post_parent>",
        1,
    );
    let err = parse(&xml).unwrap_err();
    assert!(err.to_string().contains("item 10"), "{err}");
}

#[test]
fn older_export_namespaces_are_read() {
    let xml = SAMPLE.replace(
        "http://wordpress.org/export/1.2/",
        "http://wordpress.org/export/1.1/",
    );
    let export = parse(&xml).unwrap();
    assert_eq!(export.items.len(), parse(SAMPLE).unwrap().items.len());
    assert_eq!(item(&export, 10).excerpt, "A <em>night</em> train.");
}

/// WordPress's own theme test data binds its namespaces over `https`.
#[test]
fn https_export_namespaces_are_read() {
    let xml = SAMPLE.replace(
        "http://wordpress.org/export/",
        "https://wordpress.org/export/",
    );
    let export = parse(&xml).unwrap();
    assert_eq!(export.items.len(), parse(SAMPLE).unwrap().items.len());
    assert_eq!(item(&export, 10).excerpt, "A <em>night</em> train.");
}

#[test]
fn comment_status_maps_as_wordpress_reads_it() {
    let with = |status: &str| Item {
        comment_status: status.to_owned(),
        ..Item::default()
    };
    assert_eq!(with("open").comments_open(), Some(true));
    assert_eq!(with("closed").comments_open(), Some(false));
    // WordPress takes comments only on `open`; any other word closes them.
    assert_eq!(with("registered_only").comments_open(), Some(false));
    assert_eq!(with("").comments_open(), None, "no status says nothing");
    assert_eq!(with(" open\n").comments_open(), Some(true));
}
