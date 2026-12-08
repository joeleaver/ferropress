use super::*;

const NOW: i64 = 1_765_130_000_000;
const DAY: i64 = 86_400_000;

/// Posts as the API sends them (the wire shape, so the DTO's fields are read too).
fn posts() -> Vec<PostSummary> {
    serde_json::from_value(serde_json::json!([
        {"id": 1, "title": "Shipping v0.4.0", "slug": "shipping", "status": "published",
         "updated_at": NOW - DAY, "author": "Joe", "published_at": 1,
         "publish_date": "2026-11-25T10:00:00", "timezone": "Europe/London",
         "featured_media": {"id": 9, "url": "/media/abc"}},
        {"id": 2, "title": "Media notes", "slug": "media-notes", "status": "draft",
         "updated_at": NOW - 3 * DAY, "author": "ann", "publish_date": null},
        {"id": 3, "title": "", "slug": "untitled", "status": "scheduled",
         "updated_at": NOW, "publish_date": "2026-12-10T09:00:00"},
    ]))
    .expect("the list endpoint's shape")
}

#[test]
fn the_tabs_count_each_status_and_hide_empty_rare_ones() {
    let posts = posts();
    let s = statuses(&posts, &[], |p: &PostSummary| p.status.as_str());
    assert_eq!(
        tabs(s.iter().map(String::as_str), StatusTab::All),
        [
            (StatusTab::All, 3),
            (StatusTab::Published, 1),
            (StatusTab::Drafts, 1),
            (StatusTab::Scheduled, 1),
            (StatusTab::Trash, 0),
        ]
    );
}

/// Posts in the trash, as `GET /admin/api/posts/trash` sends them.
fn trashed() -> Vec<PostSummary> {
    serde_json::from_value(serde_json::json!([
        {"id": 7, "title": "Old news", "slug": "old-news", "status": "trashed",
         "updated_at": NOW - 9 * DAY, "trashed_at": NOW - 2 * 3_600_000},
    ]))
    .expect("the trash endpoint's shape")
}

#[test]
fn the_trash_is_its_own_tab_and_not_in_all() {
    let (live, trash) = (posts(), trashed());
    let s = statuses(&live, &trash, |p: &PostSummary| p.status.as_str());
    let counts = tabs(s.iter().map(String::as_str), StatusTab::All);
    assert_eq!(counts.first(), Some(&(StatusTab::All, 3)));
    assert_eq!(counts.last(), Some(&(StatusTab::Trash, 1)));
    let ids = |tab| -> Vec<u64> {
        post_rows(&live, &trash, tab, "", NOW)
            .iter()
            .map(|r| r.id)
            .collect()
    };
    assert_eq!(ids(StatusTab::All), [1, 2, 3]);
    assert_eq!(ids(StatusTab::Trash), [7]);
    assert!(StatusTab::Trash.is_trash());
    assert!(!StatusTab::All.is_trash());
}

#[test]
fn a_trashed_row_says_when_it_went_and_offers_no_view() {
    let rows = post_rows(&posts(), &trashed(), StatusTab::Trash, "", NOW);
    let old = &rows[0];
    assert!(old.trashed);
    assert_eq!(old.pill_class, "pill pill--trashed");
    assert_eq!(old.status_label, "Trashed");
    assert_eq!(old.date.main, "Trashed 2h ago");
    assert_eq!(old.view_url, None);
    // A live row isn't.
    assert!(!post_rows(&posts(), &[], StatusTab::All, "", NOW)[0].trashed);
    assert_eq!(trashed_cell(None, NOW).main, "Trashed");
}

#[test]
fn trashed_pages_are_listed_flat_under_trash() {
    let trash: Vec<PageSummary> = serde_json::from_value(serde_json::json!([
        {"id": 5, "title": "Team", "slug": "team", "path": "about/team", "status": "trashed",
         "depth": 1, "trashed_at": NOW},
    ]))
    .expect("the page trash's shape");
    let rows = page_rows(&[], &trash, StatusTab::Trash, "", NOW);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].depth, 0);
    assert_eq!(rows[0].date.main, "Trashed just now");
    assert!(page_rows(&[], &trash, StatusTab::All, "", NOW).is_empty());
}

#[test]
fn a_rare_tab_shows_while_it_holds_something_or_is_selected() {
    let s = ["pending", "draft"];
    let shown: Vec<StatusTab> = tabs(s.iter().copied(), StatusTab::All)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    assert!(shown.contains(&StatusTab::Pending));
    assert!(!shown.contains(&StatusTab::Private));
    let kept = tabs(["draft"].iter().copied(), StatusTab::Private);
    assert!(kept.contains(&(StatusTab::Private, 0)));
}

#[test]
fn the_tab_and_the_search_filter_the_rows() {
    let posts = posts();
    let ids = |tab, q| -> Vec<u64> {
        post_rows(&posts, &[], tab, q, NOW)
            .iter()
            .map(|r| r.id)
            .collect()
    };
    assert_eq!(ids(StatusTab::All, ""), [1, 2, 3]);
    assert_eq!(ids(StatusTab::Drafts, ""), [2]);
    assert_eq!(ids(StatusTab::All, "  MEDIA "), [2]);
    // The address is searched too.
    assert_eq!(ids(StatusTab::All, "untitled"), [3]);
    assert_eq!(ids(StatusTab::Published, "media"), Vec::<u64>::new());
}

#[test]
fn a_row_carries_its_cells() {
    let rows = post_rows(&posts(), &[], StatusTab::All, "", NOW);
    let shipped = &rows[0];
    assert_eq!(shipped.address, "/shipping");
    assert_eq!(shipped.pill_class, "pill pill--published");
    assert_eq!(shipped.status_label, "Published");
    assert_eq!(shipped.author, "Joe");
    assert_eq!(shipped.thumb, "/media/abc");
    assert_eq!(shipped.view_url.as_deref(), Some("/shipping"));
    assert_eq!(
        shipped.date,
        DateCell {
            main: "25 Nov 2026".to_owned(),
            sub: "10:00".to_owned()
        }
    );
    // Only a published entry has a public page to view.
    assert_eq!(rows[1].view_url, None);
    assert_eq!(rows[1].date.main, "Edited 3d ago");
    assert_eq!(rows[2].shown_title(), "(no title)");
    assert_eq!(rows[2].author, "");
}

#[test]
fn a_draft_shows_its_last_edit_even_with_a_date() {
    let cell = date_cell(
        "draft",
        Some("2026-12-01T08:00:00"),
        Some(NOW - 60_000),
        NOW,
    );
    assert_eq!(cell.main, "Edited 1m ago");
    assert_eq!(cell.sub, "");
}

#[test]
fn a_malformed_date_falls_back_to_the_last_edit() {
    for bad in [
        "2026-13-01T08:00:00",
        "2026-12-01",
        "nonsense",
        "2026-12-01T8",
    ] {
        let cell = date_cell("published", Some(bad), None, NOW);
        assert_eq!(
            cell,
            DateCell {
                main: String::new(),
                sub: String::new()
            },
            "{bad}"
        );
    }
}

#[test]
fn pages_keep_tree_order_and_depth() {
    let pages: Vec<PageSummary> = serde_json::from_value(serde_json::json!([
        {"id": 1, "title": "About", "slug": "about", "path": "about", "status": "published", "depth": 0},
        {"id": 2, "title": "Team", "slug": "team", "path": "about/team", "status": "draft", "depth": 1},
    ]))
    .expect("the pages endpoint's shape");
    let rows = page_rows(&pages, &[], StatusTab::All, "", NOW);
    assert_eq!(rows[1].address, "/about/team");
    assert_eq!(rows[1].depth, 1);
    assert_eq!(rows[0].view_url.as_deref(), Some("/about"));
    // A search on the parent's address finds its children too.
    assert_eq!(
        page_rows(&pages, &[], StatusTab::All, "about", NOW).len(),
        2
    );
}

#[test]
fn a_page_row_warns_before_trashing_the_homepage_or_a_live_parent() {
    let pages: Vec<PageSummary> = serde_json::from_value(serde_json::json!([
        {"id": 1, "title": "Home", "slug": "home", "path": "home", "status": "published",
         "depth": 0, "is_front_page": true},
        {"id": 2, "title": "About", "slug": "about", "path": "about", "status": "published",
         "depth": 0, "live_children": 2},
        {"id": 3, "title": "Team", "slug": "team", "path": "about/team", "status": "published",
         "depth": 1},
    ]))
    .expect("the pages endpoint's shape");
    let rows = page_rows(&pages, &[], StatusTab::All, "", NOW);
    assert!(
        rows[0]
            .trash_warning
            .as_deref()
            .unwrap()
            .contains("homepage")
    );
    assert!(
        rows[1]
            .trash_warning
            .as_deref()
            .unwrap()
            .contains("Its 2 child pages")
    );
    assert_eq!(rows[2].trash_warning, None);
    assert!(
        post_rows(&posts(), &[], StatusTab::All, "", NOW)
            .iter()
            .all(|r| r.trash_warning.is_none())
    );
}

#[test]
fn a_filtered_page_list_is_flat() {
    let pages: Vec<PageSummary> = serde_json::from_value(serde_json::json!([
        {"id": 1, "title": "About", "slug": "about", "path": "about", "status": "published", "depth": 0},
        {"id": 2, "title": "Team", "slug": "team", "path": "about/team", "status": "draft", "depth": 1},
    ]))
    .expect("the pages endpoint's shape");
    let drafts = page_rows(&pages, &[], StatusTab::Drafts, "", NOW);
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].depth, 0, "the parent isn't shown, so no indent");
    let searched = page_rows(&pages, &[], StatusTab::All, "team", NOW);
    assert_eq!(searched[0].depth, 0);
}

#[test]
fn every_status_has_a_pill() {
    for (status, class) in [
        ("published", "pill--published"),
        ("draft", "pill--draft"),
        ("scheduled", "pill--scheduled"),
        ("pending", "pill--pending"),
        ("private", "pill--private"),
        ("trashed", "pill--trashed"),
    ] {
        assert!(pill_class(status).ends_with(class), "{status}");
    }
}
