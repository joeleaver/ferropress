//! Two different exports from the same address, numbering their comments from the
//! same ids: the second's comments whose ids the first's took are refused, the same
//! way in its dry run and its import, and the first's comments are left alone.

use super::import_apply::{apply, sample, site, snapshot, tally};
use crate::import::Options;
use ferropress_core::COMMENT_TYPE;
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
async fn reused_comment_ids_are_refused_alike_in_the_dry_run_and_the_import() {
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

    // The dry run promised what the import did: 100 and 101 refused, and the reply
    // to 100 (which this export's 100 never became) made a top-level comment.
    let expected = crate::import::Tally {
        created: 1,
        failed: 2,
        ..Default::default()
    };
    assert_eq!(tally(&dry, "comment"), expected, "{}", dry.render_tally());
    assert_eq!(tally(&real, "comment"), expected, "{}", real.render_tally());
    assert_eq!(comment_findings(&dry), comment_findings(&real));
    assert_eq!(
        comment_findings(&real)
            .iter()
            .filter(|(level, code)| *level == Level::Error && *code == "comment_id_reused")
            .count(),
        2,
        "{:?}",
        comment_findings(&real)
    );
    assert!(
        comment_findings(&real).contains(&(Level::Warning, "comment_parent_missing")),
        "{:?}",
        comment_findings(&real)
    );

    // The first export's comments are as they were; the new reply is the one more.
    let after = snapshot(&store, COMMENT_TYPE).await;
    assert_eq!(after.len(), before.len() + 1);
    for comment in &before {
        assert!(after.contains(comment), "changed: {comment}");
    }
}
