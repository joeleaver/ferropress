//! The keyword index kept off the change feed, and how it matches and ranks.

use super::*;
use ferropress_core::query::ChangeKind;
use ferropress_core::value::ObjectId;
use serde_json::{Value, json};

fn change(kind: ChangeKind, type_name: &str, id: u64, fields: Option<Value>) -> Change {
    Change {
        version: 1,
        kind,
        type_name: TypeName::from(type_name),
        object_id: ObjectId(id),
        fields,
        origin: None,
    }
}

/// A published post's snapshot.
fn post(slug: &str, title: &str, text: &str, published_at: &str) -> Value {
    json!({
        "status": "published", "slug": slug, "title": title, "plaintext": text,
        "block_tree": {"schema_version": 1, "blocks": [paragraph(text)]},
        "excerpt": "", "published_at": published_at,
    })
}

fn paragraph(text: &str) -> Value {
    json!({"uid": "p", "kind": {"type": "paragraph", "runs": [{"text": text}]}})
}

/// `fields` with the body `blocks`, its plain text derived as a save derives it.
fn with_body(mut fields: Value, blocks: Value) -> Value {
    let body = json!({"schema_version": 1, "blocks": blocks});
    let tree = ferropress_core::BlockTree::from_json_value(body.clone()).expect("a body");
    fields["plaintext"] = json!(tree.plaintext());
    fields["block_tree"] = body;
    fields
}

fn put(handle: &SearchIndexHandle, id: u64, fields: Value) {
    handle.apply_change(&change(ChangeKind::Update, POST_TYPE, id, Some(fields)));
}

fn ids(handle: &SearchIndexHandle, query: &str) -> Vec<u64> {
    handle
        .rank_now(&Query::parse(query))
        .hits
        .iter()
        .map(|hit| hit.key.id)
        .collect()
}

#[test]
fn only_published_entries_with_a_permalink_are_found() {
    let handle = SearchIndexHandle::default();
    put(
        &handle,
        1,
        post("a", "Garden notes", "", "2024-01-01T00:00:00Z"),
    );
    for (id, status) in [
        (2, "draft"),
        (3, "private"),
        (4, "scheduled"),
        (5, "pending"),
    ] {
        let mut fields = post("x", "Garden secret", "", "2024-01-01T00:00:00Z");
        fields["status"] = json!(status);
        put(&handle, id, fields);
    }
    // Published, but with no slug: no address to link to.
    let mut no_slug = post("", "Garden orphan", "", "2024-01-01T00:00:00Z");
    no_slug["slug"] = json!("");
    put(&handle, 6, no_slug);
    assert_eq!(ids(&handle, "garden"), [1]);
    assert_eq!(handle.len(), 1);
}

#[test]
fn an_entry_leaves_when_it_is_unpublished_trashed_or_deleted() {
    let handle = SearchIndexHandle::default();
    for id in 1..=3 {
        put(
            &handle,
            id,
            post(&format!("p{id}"), "Tomato", "", "2024-01-01T00:00:00Z"),
        );
    }
    let mut draft = post("p1", "Tomato", "", "2024-01-01T00:00:00Z");
    draft["status"] = json!("draft");
    put(&handle, 1, draft);
    let mut trashed = post("p2", "Tomato", "", "2024-01-01T00:00:00Z");
    trashed["status"] = json!("trashed");
    put(&handle, 2, trashed);
    assert_eq!(ids(&handle, "tomato"), [3]);
    handle.apply_change(&change(
        ChangeKind::Delete,
        POST_TYPE,
        3,
        Some(post("p3", "Tomato", "", "2024-01-01T00:00:00Z")),
    ));
    assert!(ids(&handle, "tomato").is_empty());
    assert!(handle.is_empty());
    // Every word left with its last entry: nothing is left behind.
    assert!(handle.index.read().words.is_empty());
    assert_eq!(handle.index.read().total_text_words, 0);
}

#[test]
fn an_edit_replaces_the_old_words() {
    let handle = SearchIndexHandle::default();
    put(
        &handle,
        1,
        post("a", "Old title", "apples", "2024-01-01T00:00:00Z"),
    );
    put(
        &handle,
        1,
        post("a", "New title", "pears", "2024-01-01T00:00:00Z"),
    );
    assert!(ids(&handle, "apples").is_empty());
    assert!(ids(&handle, "old").is_empty());
    assert_eq!(ids(&handle, "pears"), [1]);
    assert_eq!(ids(&handle, "new"), [1]);
    let shown = handle.rank_now(&Query::parse("pears")).hits[0]
        .shown
        .clone();
    assert_eq!(shown.title, "New title");
    assert_eq!(shown.path, "/a");
}

#[test]
fn every_word_must_match_in_the_title_or_the_text() {
    let handle = SearchIndexHandle::default();
    put(
        &handle,
        1,
        post("a", "Roses", "red and fragrant", "2024-01-01T00:00:00Z"),
    );
    put(
        &handle,
        2,
        post("b", "Tulips", "red and tall", "2024-01-01T00:00:00Z"),
    );
    assert_eq!(ids(&handle, "red roses"), [1]);
    assert!(ids(&handle, "red daisies").is_empty());
    let mut both = ids(&handle, "red");
    both.sort_unstable();
    assert_eq!(both, [1, 2]);
}

#[test]
fn title_matches_come_first() {
    let handle = SearchIndexHandle::default();
    // Many uses in the text, none in the title...
    put(
        &handle,
        1,
        post("a", "Notes", &"compost ".repeat(50), "2025-01-01T00:00:00Z"),
    );
    // ... ranks below one use in the title, even though older.
    put(
        &handle,
        2,
        post("b", "Compost", "a short note", "2020-01-01T00:00:00Z"),
    );
    assert_eq!(ids(&handle, "compost"), [2, 1]);
}

#[test]
fn more_title_words_rank_above_fewer() {
    let handle = SearchIndexHandle::default();
    put(
        &handle,
        1,
        post("a", "Winter", "garden", "2024-01-01T00:00:00Z"),
    );
    put(
        &handle,
        2,
        post("b", "Winter garden", "", "2020-01-01T00:00:00Z"),
    );
    assert_eq!(ids(&handle, "winter garden"), [2, 1]);
}

#[test]
fn case_and_diacritics_fold_both_ways() {
    let handle = SearchIndexHandle::default();
    put(
        &handle,
        1,
        post("a", "Café society", "", "2024-01-01T00:00:00Z"),
    );
    assert_eq!(ids(&handle, "CAFE"), [1]);
    assert_eq!(ids(&handle, "café"), [1]);
}

#[test]
fn a_long_enough_word_matches_the_words_it_begins_below_the_exact_word() {
    let handle = SearchIndexHandle::default();
    put(
        &handle,
        1,
        post("a", "Gardening", "", "2025-01-01T00:00:00Z"),
    );
    put(&handle, 2, post("b", "Garden", "", "2020-01-01T00:00:00Z"));
    // The exact word first, though older.
    assert_eq!(ids(&handle, "garden"), [2, 1]);
    // No match the other way.
    assert_eq!(ids(&handle, "gardening"), [1]);
    // Two letters match only themselves.
    put(&handle, 3, post("c", "Go", "", "2020-01-01T00:00:00Z"));
    put(&handle, 4, post("d", "Gold", "", "2020-01-01T00:00:00Z"));
    assert_eq!(ids(&handle, "go"), [3]);
}

#[test]
fn ties_order_newest_first_then_by_id() {
    let handle = SearchIndexHandle::default();
    put(&handle, 1, post("a", "Kale", "", "2020-01-01T00:00:00Z"));
    put(&handle, 2, post("b", "Kale", "", "2024-01-01T00:00:00Z"));
    put(&handle, 3, post("c", "Kale", "", "2024-01-01T00:00:00Z"));
    assert_eq!(ids(&handle, "kale"), [2, 3, 1]);
}

#[test]
fn pages_are_found_by_their_path_and_never_collide_with_a_post() {
    let handle = SearchIndexHandle::default();
    put(
        &handle,
        7,
        post("a-post", "Contact", "", "2024-01-01T00:00:00Z"),
    );
    handle.apply_change(&change(
        ChangeKind::Create,
        PAGE_TYPE,
        7,
        Some(json!({"status": "published", "path": "about/contact", "title": "Contact us"})),
    ));
    let hits = handle.rank_now(&Query::parse("contact")).hits;
    let found: Vec<(EntryKind, &str)> = hits
        .iter()
        .map(|h| (h.key.kind, h.shown.path.as_str()))
        .collect();
    assert_eq!(found.len(), 2);
    assert!(found.contains(&(EntryKind::Post, "/a-post")));
    assert!(found.contains(&(EntryKind::Page, "/about/contact")));
}

#[test]
fn the_excerpt_is_the_authors_else_the_start_of_the_text_cut_to_the_length_asked() {
    let handle = SearchIndexHandle::default();
    let mut with_excerpt = post("a", "Beans", "the text", "2024-01-01T00:00:00Z");
    with_excerpt["excerpt"] = json!("  Written by hand.  ");
    put(&handle, 1, with_excerpt);
    let text = "word ".repeat(300);
    put(
        &handle,
        2,
        post("b", "Beans", &text, "2023-01-01T00:00:00Z"),
    );
    let hits = handle.rank_now(&Query::parse("beans")).hits;
    // The author's own excerpt is shown whole at every length, as a listing row's is.
    for chars in [20, 155, 1000] {
        assert_eq!(hits[0].shown.excerpt(chars), "Written by hand.");
    }
    // The derived one is cut exactly as a listing row's would be at that length.
    for chars in [20, 155, 270, 1000] {
        assert_eq!(
            hits[1].shown.excerpt(chars),
            crate::content::derive_summary(&text, chars),
            "at {chars}"
        );
    }
    assert_eq!(
        hits[1].shown.default_excerpt(),
        crate::content::derive_summary(&text, crate::content::EXCERPT_CHARS_DEFAULT)
    );
}

#[test]
fn an_entry_takes_comments_unless_its_snapshot_says_false() {
    let handle = SearchIndexHandle::default();
    for (id, open) in [(1, None), (2, Some(true)), (3, Some(false))] {
        let mut fields = post(&format!("p{id}"), "Beans", "", "2024-01-01T00:00:00Z");
        if let Some(open) = open {
            fields["comments_open"] = json!(open);
        }
        put(&handle, id, fields);
    }
    let open = |id| {
        handle
            .rank_now(&Query::parse("beans"))
            .hits
            .into_iter()
            .find(|hit| hit.key.id == id)
            .map(|hit| hit.shown.comments_open)
    };
    assert_eq!(open(1), Some(true));
    assert_eq!(open(2), Some(true));
    assert_eq!(open(3), Some(false));
    // Reopening is an ordinary change.
    put(
        &handle,
        3,
        json!({"status": "published", "slug": "p3", "title": "Beans", "comments_open": true}),
    );
    assert_eq!(open(3), Some(true));
}

#[test]
fn a_pictures_words_find_an_entry_and_stay_out_of_its_excerpt() {
    let handle = SearchIndexHandle::default();
    let image = json!({"uid": "i", "kind": {"type": "image", "media": "m",
        "alt": "a wheelbarrow", "caption": [{"text": "By the greenhouse"}]}});
    let dated = |slug| post(slug, "Notes", "", "2024-01-01T00:00:00Z");
    let blocks = json!([paragraph("We dug."), image, paragraph("Then it rained.")]);
    put(&handle, 1, with_body(dated("dug"), blocks));
    // Nothing but a picture: its caption is what there is to show.
    put(&handle, 2, with_body(dated("photo"), json!([image])));
    // A body that can't be read is still found, and shows nothing.
    let mut broken = dated("broken");
    broken["plaintext"] = json!("a wheelbarrow in the greenhouse");
    broken["block_tree"] = json!({"blocks": 3});
    put(&handle, 3, broken);

    for query in ["wheelbarrow", "greenhouse"] {
        let mut hits = handle.rank_now(&Query::parse(query)).hits;
        hits.sort_by_key(|h| h.key.id);
        let shown: Vec<_> = hits.iter().map(|h| h.shown.default_excerpt()).collect();
        assert_eq!(
            shown,
            ["We dug. Then it rained.", "By the greenhouse", ""],
            "{query}"
        );
    }
}

#[test]
fn the_query_is_bounded() {
    let long = "word ".repeat(200);
    let query = Query::parse(&long);
    assert!(query.text.chars().count() <= MAX_QUERY_CHARS);
    assert_eq!(query.words, ["word"]);
    let many = (0..20)
        .map(|i| format!("w{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(Query::parse(&many).words.len(), MAX_QUERY_WORDS);
    assert!(Query::parse("  ?!  ").words.is_empty());
}

#[test]
fn at_most_max_results_are_kept_but_all_are_counted() {
    let handle = SearchIndexHandle::default();
    for id in 0..150u64 {
        put(
            &handle,
            id,
            post(&format!("p{id}"), "Leek", "", "2024-01-01T00:00:00Z"),
        );
    }
    let ranked = handle.rank_now(&Query::parse("leek"));
    assert_eq!(ranked.total, 150);
    assert_eq!(ranked.hits.len(), MAX_RESULTS);
    // The kept ones are the first in order: same date, so the lowest ids.
    let kept: Vec<u64> = ranked.hits.iter().map(|h| h.key.id).collect();
    assert_eq!(kept, (0..100).collect::<Vec<_>>());
}

#[test]
fn a_prefix_expands_to_a_bounded_number_of_words() {
    let handle = SearchIndexHandle::default();
    // 100 distinct words beginning `zzz`, one entry each.
    for id in 0..100u64 {
        put(
            &handle,
            id,
            post(
                &format!("p{id}"),
                &format!("zzz{id:03}"),
                "",
                "2024-01-01T00:00:00Z",
            ),
        );
    }
    let ranked = handle.rank_now(&Query::parse("zzz"));
    assert_eq!(ranked.total, rank_test_expansions());
}

/// How many entries a bare prefix reaches: one per expansion, as each word is one entry's.
fn rank_test_expansions() -> usize {
    super::rank::MAX_EXPANSIONS
}

#[tokio::test]
async fn a_search_waits_its_turn_and_is_refused_when_none_comes() {
    let handle = SearchIndexHandle::default();
    put(&handle, 1, post("a", "Squash", "", "2024-01-01T00:00:00Z"));
    let query = Query::parse("squash");
    assert_eq!(handle.search(&query).await.expect("answers").total, 1);
    // Every turn taken: the next search waits QUEUE_WAIT, then is refused.
    let held: Vec<_> = (0..MAX_CONCURRENT)
        .map(|_| handle.permits.clone().try_acquire_owned().expect("a turn"))
        .collect();
    tokio::time::pause();
    assert_eq!(handle.search(&query).await, Err(SearchError::Busy));
    drop(held);
    assert_eq!(handle.search(&query).await.expect("answers").total, 1);
    // A query with no words needs no turn.
    assert_eq!(
        handle.search(&Query::parse("")).await,
        Ok(Ranked::default())
    );
}

#[tokio::test]
async fn reading_a_results_page_takes_turns_apart_from_the_rankings() {
    let handle = SearchIndexHandle::default();
    put(&handle, 1, post("a", "Squash", "", "2024-01-01T00:00:00Z"));
    let mut held = Vec::new();
    for _ in 0..MAX_CONCURRENT {
        held.push(handle.read_turn().await.expect("a turn"));
    }
    // Pages waiting on a slow store hold up no ranking.
    let query = Query::parse("squash");
    assert_eq!(handle.search(&query).await.expect("answers").total, 1);
    tokio::time::pause();
    assert_eq!(handle.read_turn().await.err(), Some(SearchError::Busy));
    held.pop();
    assert!(handle.read_turn().await.is_ok());
}

#[tokio::test]
async fn the_index_loads_only_published_entries_from_the_store() {
    use ferropress_core::value::{FieldMap, Value as StoreValue};
    use std::sync::Arc;
    let store: Arc<dyn ferropress_core::store::RhypeStore> = Arc::new(
        ferropress_store_embedded::EmbeddedStore::open_in_memory().expect("open in-memory store"),
    );
    for (slug, title, status) in [
        ("hello", "Turnips hello", "published"),
        ("secret", "Turnips secret", "draft"),
    ] {
        let fields: FieldMap = [("slug", slug), ("title", title), ("status", status)]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), StoreValue::String(v.to_owned())))
            .collect();
        store
            .create(&TypeName::from(POST_TYPE), fields)
            .await
            .expect("create");
    }
    let handle = SearchIndexHandle::new(load_search_index(&store).await.expect("loads"));
    let ranked = handle.rank_now(&Query::parse("turnips"));
    assert_eq!(ranked.total, 1);
    assert_eq!(ranked.hits[0].shown.path, "/hello");
}

#[test]
fn the_front_page_is_linked_at_the_root_and_nothing_else_is() {
    let hit = |kind, id| Hit {
        key: EntryKey { kind, id },
        shown: EntryShown {
            title: "Home".to_owned(),
            path: "/home".to_owned(),
            own_excerpt: String::new(),
            summary_head: String::new(),
            published_at: None,
            comments_open: true,
        },
    };
    assert_eq!(hit(EntryKind::Page, 7).public_path(Some(7)), "/");
    assert_eq!(hit(EntryKind::Page, 7).public_path(Some(8)), "/home");
    assert_eq!(hit(EntryKind::Page, 7).public_path(None), "/home");
    // A post with the front page's id is another entry.
    assert_eq!(hit(EntryKind::Post, 7).public_path(Some(7)), "/home");
}
