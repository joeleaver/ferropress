use super::*;
use ferropress_core::block::{BlockKind, BlockTree};

const NOW: i64 = 1_765_130_000_000;
const HOUR: i64 = 3_600_000;

fn posts() -> Vec<PostSummary> {
    serde_json::from_value(serde_json::json!([
        {"id": 1, "title": "Newest draft", "slug": "a", "status": "draft", "updated_at": NOW - HOUR},
        {"id": 2, "title": "Live", "slug": "b", "status": "published", "updated_at": NOW - 2 * HOUR,
         "publish_date": "2026-12-01T10:00:00"},
        {"id": 3, "title": "Later", "slug": "c", "status": "scheduled", "updated_at": NOW,
         "publish_date": "2026-12-14T08:00:00"},
        {"id": 4, "title": " ", "slug": "d", "status": "draft", "updated_at": NOW - 30 * HOUR},
        {"id": 5, "title": "Sooner", "slug": "e", "status": "scheduled", "updated_at": NOW,
         "publish_date": "2026-12-10T09:00:00"},
    ]))
    .expect("the list endpoint's shape")
}

#[test]
fn drafts_keep_the_most_recent_edit_first() {
    let drafts = drafts(&posts(), NOW);
    let ids: Vec<u64> = drafts.iter().map(|d| d.id).collect();
    assert_eq!(ids, [1, 4]);
    assert_eq!(drafts[0].sub, "Edited 1h ago");
    assert_eq!(drafts[1].sub, "Edited yesterday");
    assert_eq!(drafts[1].title, "(no title)");
    assert_eq!(drafts[0].pill_class, "pill pill--draft");
}

#[test]
fn drafts_stop_at_the_list_length() {
    let many: Vec<PostSummary> = (0..LIST_LEN as u64 + 3)
        .map(|id| {
            serde_json::from_value(serde_json::json!({"id": id, "status": "draft"}))
                .expect("a draft")
        })
        .collect();
    assert_eq!(drafts(&many, NOW).len(), LIST_LEN);
}

#[test]
fn upcoming_lists_the_soonest_first_with_its_time() {
    let upcoming = upcoming(&posts());
    let ids: Vec<u64> = upcoming.iter().map(|d| d.id).collect();
    assert_eq!(ids, [5, 3]);
    assert_eq!(upcoming[0].sub, "10 Dec 2026, 09:00");
    assert_eq!(upcoming[0].status_label, "Scheduled");
}

#[test]
fn the_site_lines_count_each_state() {
    let lines = site_lines(&posts(), Some(1));
    assert_eq!(
        lines,
        [
            ("Published", "1 post, 1 page".to_owned()),
            ("Drafts", "2 posts".to_owned()),
            ("Scheduled", "2 posts".to_owned()),
        ]
    );
    // Before the pages load, only the posts are counted.
    assert_eq!(site_lines(&[], None)[0].1, "0 posts");
}

#[test]
fn an_excerpt_cuts_at_a_word_and_flattens_lines() {
    assert_eq!(excerpt("Short\nand sweet", 40), "Short and sweet");
    assert_eq!(
        excerpt("Does the regeneration stay fast, once a site grows?", 34),
        "Does the regeneration stay fast\u{2026}"
    );
    // A single long word is cut where it must be.
    assert_eq!(excerpt("abcdefghij", 4), "abcd\u{2026}");
    // Cut on a character boundary, not a byte one.
    assert_eq!(excerpt("ééééé", 3), "ééé\u{2026}");
}

#[test]
fn a_quick_draft_needs_a_title() {
    assert!(quick_draft_problem("  ").is_some());
    assert_eq!(quick_draft_problem("Notes"), None);
}

#[test]
fn a_quick_draft_is_a_titled_draft_with_its_body_as_paragraphs() {
    let req = quick_draft_request("  Notes ", "One\n\nTwo").expect("serializable");
    assert_eq!(req.title, "Notes");
    assert_eq!(req.slug, "", "the server makes the address from the title");
    assert_eq!(req.status, "draft");
    assert!(req.terms.is_none() && req.new_terms.is_none() && req.publish_date.is_none());
    let tree = BlockTree::from_json_value(req.block_tree).expect("a valid block tree");
    assert_eq!(tree.blocks.len(), 2);
    assert!(
        matches!(&tree.blocks[1].kind, BlockKind::Paragraph { runs, .. } if runs[0].text == "Two")
    );
}
