//! Comment ids shared by two comments of one source. Two different exports from the
//! same address (a site rebuilt there) number their comments from the same ids: each
//! is its own comment, on its own post, the same in the dry run and the import, and
//! the first's are left alone. A comment WordPress moved to another post is imported
//! there and said to have moved. And a comment recorded by an earlier version, under
//! its id alone, is still found as itself.

use super::import_apply::{SAMPLE, apply, sample, site, snapshot, tally};
use crate::import::Options;
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::value::{FieldMap, TypeName, Value};
use ferropress_core::{COMMENT_TYPE, IMPORT_RECORD_TYPE};
use ferropress_import::report::Level;
use ferropress_import::wxr;

/// Another site at the sample's address (as a site rebuilt there would export): one
/// post whose comments reuse the sample's comment ids 100 and 101, and a new reply
/// (104) to 100.
const OTHER: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<rss version="2.0"
	xmlns:excerpt="http://wordpress.org/export/1.2/excerpt/"
	xmlns:content="http://purl.org/rss/1.0/modules/content/"
	xmlns:dc="http://purl.org/dc/elements/1.1/"
	xmlns:wp="http://wordpress.org/export/1.2/"
>
<channel>
	<title>Example Notebook, rebuilt</title>
	<link>https://www.example.org</link>
	<wp:wxr_version>1.2</wp:wxr_version>
	<wp:base_site_url>https://www.example.org</wp:base_site_url>
	<wp:base_blog_url>https://www.example.org</wp:base_blog_url>
	<wp:author><wp:author_id>1</wp:author_id><wp:author_login><![CDATA[ada]]></wp:author_login><wp:author_email><![CDATA[ada@example.org]]></wp:author_email><wp:author_display_name><![CDATA[Ada Example]]></wp:author_display_name></wp:author>
	<item>
		<title><![CDATA[A new beginning]]></title>
		<link>https://www.example.org/2025/01/02/a-new-beginning/</link>
		<dc:creator><![CDATA[ada]]></dc:creator>
		<content:encoded><![CDATA[<p>Starting over.</p>]]></content:encoded>
		<excerpt:encoded><![CDATA[]]></excerpt:encoded>
		<wp:post_id>70</wp:post_id>
		<wp:post_date><![CDATA[2025-01-02 10:00:00]]></wp:post_date>
		<wp:post_date_gmt><![CDATA[2025-01-02 10:00:00]]></wp:post_date_gmt>
		<wp:comment_status><![CDATA[open]]></wp:comment_status>
		<wp:post_name><![CDATA[a-new-beginning]]></wp:post_name>
		<wp:status><![CDATA[publish]]></wp:status>
		<wp:post_parent>0</wp:post_parent>
		<wp:menu_order>0</wp:menu_order>
		<wp:post_type><![CDATA[post]]></wp:post_type>
		<wp:post_password><![CDATA[]]></wp:post_password>
		<wp:is_sticky>0</wp:is_sticky>
		<wp:comment>
			<wp:comment_id>100</wp:comment_id>
			<wp:comment_author><![CDATA[Dee]]></wp:comment_author>
			<wp:comment_author_email><![CDATA[dee@example.net]]></wp:comment_author_email>
			<wp:comment_date_gmt><![CDATA[2025-01-02 11:00:00]]></wp:comment_date_gmt>
			<wp:comment_content><![CDATA[Welcome back.]]></wp:comment_content>
			<wp:comment_approved><![CDATA[1]]></wp:comment_approved>
			<wp:comment_type><![CDATA[comment]]></wp:comment_type>
			<wp:comment_parent>0</wp:comment_parent>
			<wp:comment_user_id>0</wp:comment_user_id>
		</wp:comment>
		<wp:comment>
			<wp:comment_id>101</wp:comment_id>
			<wp:comment_author><![CDATA[Eli]]></wp:comment_author>
			<wp:comment_author_email><![CDATA[eli@example.net]]></wp:comment_author_email>
			<wp:comment_date_gmt><![CDATA[2025-01-02 12:00:00]]></wp:comment_date_gmt>
			<wp:comment_content><![CDATA[Seconded.]]></wp:comment_content>
			<wp:comment_approved><![CDATA[1]]></wp:comment_approved>
			<wp:comment_type><![CDATA[comment]]></wp:comment_type>
			<wp:comment_parent>0</wp:comment_parent>
			<wp:comment_user_id>0</wp:comment_user_id>
		</wp:comment>
		<wp:comment>
			<wp:comment_id>104</wp:comment_id>
			<wp:comment_author><![CDATA[Ada Example]]></wp:comment_author>
			<wp:comment_author_email><![CDATA[ada@example.org]]></wp:comment_author_email>
			<wp:comment_date_gmt><![CDATA[2025-01-02 13:00:00]]></wp:comment_date_gmt>
			<wp:comment_content><![CDATA[Thank you both.]]></wp:comment_content>
			<wp:comment_approved><![CDATA[1]]></wp:comment_approved>
			<wp:comment_type><![CDATA[comment]]></wp:comment_type>
			<wp:comment_parent>100</wp:comment_parent>
			<wp:comment_user_id>1</wp:comment_user_id>
		</wp:comment>
	</item>
</channel>
</rss>
"#;

/// The comment findings of a run, as (level, code), in order.
fn comment_findings(o: &crate::import::Outcome) -> Vec<(Level, &'static str)> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code.starts_with("comment_"))
        .map(|f| (f.level, f.code))
        .collect()
}

#[tokio::test]
async fn reused_comment_ids_on_another_post_are_comments_of_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let before = snapshot(&store, COMMENT_TYPE).await;
    let other = wxr::parse(OTHER).expect("the other export parses");

    let dry = apply(
        &state,
        &who,
        &other,
        &Options {
            dry_run: true,
            ..Options::default()
        },
    )
    .await;
    let real = apply(&state, &who, &other, &Options::default()).await;

    // The dry run promised what the import did: all three are new, the reply on its
    // own parent, and nothing is said of the first export's comments of those ids.
    let expected = crate::import::Tally {
        created: 3,
        ..Default::default()
    };
    assert_eq!(tally(&dry, "comment"), expected, "{}", dry.render_tally());
    assert_eq!(tally(&real, "comment"), expected, "{}", real.render_tally());
    assert_eq!(comment_findings(&dry), Vec::new());
    assert_eq!(comment_findings(&real), Vec::new());

    // The first export's comments are as they were; the three are more.
    let after = snapshot(&store, COMMENT_TYPE).await;
    assert_eq!(after.len(), before.len() + 3);
    for comment in &before {
        assert!(after.contains(comment), "changed: {comment}");
    }

    // Each export, run again, finds its own comments.
    let again = apply(&state, &who, &other, &Options::default()).await;
    assert_eq!(
        tally(&again, "comment").unchanged,
        3,
        "{}",
        again.render_tally()
    );
    let first = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(
        tally(&first, "comment").unchanged,
        3,
        "{}",
        first.render_tally()
    );
    assert_eq!(snapshot(&store, COMMENT_TYPE).await, after);
}

/// The sample with comment 102 moved from "Night train north" (10) to "Packing list
/// (classic)" (12), as WordPress moves a comment: its id kept.
fn moved_comment() -> String {
    let start = SAMPLE
        .find("<wp:comment_id>102</wp:comment_id>")
        .expect("comment 102");
    let start = SAMPLE[..start].rfind("<wp:comment>").unwrap();
    let end = start + SAMPLE[start..].find("</wp:comment>").unwrap() + "</wp:comment>".len();
    let comment = &SAMPLE[start..end];
    let without = format!("{}{}", &SAMPLE[..start], &SAMPLE[end..]);
    let packing = without.find("<wp:post_id>12</wp:post_id>").unwrap();
    let close = packing + without[packing..].find("</item>").unwrap();
    format!("{}{comment}\n\t{}", &without[..close], &without[close..])
}

#[tokio::test]
async fn a_comment_moved_in_wordpress_is_imported_on_its_new_post_and_said_to_have_moved() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    apply(&state, &who, &sample(), &Options::default()).await;
    let before = snapshot(&store, COMMENT_TYPE).await;
    let moved = wxr::parse(&moved_comment()).expect("the moved export parses");

    for dry_run in [true, false] {
        let o = apply(
            &state,
            &who,
            &moved,
            &Options {
                dry_run,
                ..Options::default()
            },
        )
        .await;
        let expected = crate::import::Tally {
            created: 1,
            unchanged: 2,
            skipped: 1,
            ..Default::default()
        };
        assert_eq!(tally(&o, "comment"), expected, "{}", o.render_tally());
        let said: Vec<&str> = o
            .report
            .findings
            .iter()
            .filter(|f| f.code == "comment_moved")
            .map(|f| f.message.as_str())
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        for part in ["comment 102", "Night train north", "Packing list (classic)"] {
            assert!(said[0].contains(part), "{part:?} not in {:?}", said[0]);
        }
    }

    // The copy imported before stays; the moved one is one more comment.
    let after = snapshot(&store, COMMENT_TYPE).await;
    assert_eq!(after.len(), before.len() + 1);
    for comment in &before {
        assert!(after.contains(comment), "changed: {comment}");
    }
    // Once imported, it is found on its new post, and nothing more is said.
    let again = apply(&state, &who, &moved, &Options::default()).await;
    assert_eq!(
        tally(&again, "comment").unchanged,
        3,
        "{}",
        again.render_tally()
    );
    assert!(
        again
            .report
            .findings
            .iter()
            .all(|f| f.code != "comment_moved"),
        "{:?}",
        again.report.findings
    );
}

#[tokio::test]
async fn a_comment_recorded_under_its_id_alone_is_found_as_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let first = apply(&state, &who, &sample(), &Options::default()).await;
    let before = snapshot(&store, COMMENT_TYPE).await;

    // Record the comments as an earlier version did: under `<source>:comment:<id>`.
    let records = TypeName::from(IMPORT_RECORD_TYPE);
    let rows = store
        .filter(FilterSpec {
            type_name: records.clone(),
            field: "kind".to_owned(),
            op: Compare::Eq,
            value: Value::String("comment".to_owned()),
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        let Some(Value::String(key)) = row.get("key") else {
            panic!("a record without a key: {row:?}");
        };
        let (comment_on, comment) = key.rsplit_once('/').expect("a post/comment key");
        assert!(comment_on.starts_with(&format!("{}:comment:", first.source)));
        let mut patch = FieldMap::new();
        patch.insert(
            "key".to_owned(),
            Value::String(format!("{}:comment:{comment}", first.source)),
        );
        store.update(&records, row.id, patch).await.unwrap();
    }

    // Each is found as itself, and kept: nothing is made twice.
    for dry_run in [true, false] {
        let o = apply(
            &state,
            &who,
            &sample(),
            &Options {
                dry_run,
                ..Options::default()
            },
        )
        .await;
        assert_eq!(tally(&o, "comment").unchanged, 3, "{}", o.render_tally());
        assert_eq!(tally(&o, "comment").created, 0, "{}", o.render_tally());
        // Only the notes every run of the sample has (a body kept as its text).
        assert_eq!(
            comment_findings(&o),
            [(Level::Note, "comment_as_text")],
            "{}",
            o.render_tally()
        );
    }
    assert_eq!(snapshot(&store, COMMENT_TYPE).await, before);
    // The import recorded each under its post as well, as it is: later runs find it
    // there.
    let prefix = format!("{}:comment:", first.source);
    let records: Vec<String> =
        ferropress_core::import_records::load_source(store.as_ref(), &first.source)
            .await
            .unwrap()
            .into_keys()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
            .collect();
    for id in ["10/100", "10/101", "10/102", "100", "101", "102"] {
        assert!(records.iter().any(|r| r == id), "{id} not in {records:?}");
    }
}
