//! Widget tools end to end, on a live site: what an agent adds, reorders, edits, parks
//! and deletes shows up on (or leaves) the public pages a visitor reads.

use super::*;
use crate::tests::live_site::{LiveSite, boot_live};

/// Where `marker` first appears in `body`, to compare the order things render in.
fn at(body: &str, marker: &str) -> Option<usize> {
    body.find(marker)
}

/// Wait until the front page satisfies `accept`, and return it.
async fn front_until(site: &LiveSite, what: &str, accept: impl Fn(&str) -> bool) -> String {
    site.visit_until("/", what, |status, body| {
        status == StatusCode::OK && accept(body)
    })
    .await
}

/// Create a text widget in `area`; answer its stored row.
async fn text_widget(site: &LiveSite, token: &str, area: &str, title: &str, text: &str) -> Value {
    ok(
        &site.state,
        token,
        "create_widget",
        json!({ "area": area, "kind": "text", "title": title, "config": { "content": text } }),
    )
    .await
}

#[tokio::test]
async fn an_agent_manages_the_sidebar_and_the_site_shows_it() {
    let dir = tempfile::tempdir().unwrap();
    let site = boot_live(dir.path()).await;
    let token = token_for(&site.store, "eve", "editor").await;

    let board = ok(&site.state, &token, "list_widgets", json!({})).await;
    let sidebar = board["areas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "sidebar")
        .unwrap_or_else(|| panic!("the built-in theme declares a sidebar: {board}"));
    assert_eq!(sidebar["declared"], true);
    assert!(
        board["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k["id"] == "text" && k["schema"].is_object()),
        "kinds carry their config schema: {board}"
    );

    let first = text_widget(&site, &token, "sidebar", "First note", "alpha-body").await;
    let second = text_widget(&site, &token, "sidebar", "Second note", "beta-body").await;
    assert_eq!(
        (&first["widget_order"], &second["widget_order"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(first["rev"], 0);
    let (a, b) = (
        first["id"].as_u64().unwrap(),
        second["id"].as_u64().unwrap(),
    );

    front_until(&site, "both widgets, first then second", |body| {
        matches!((at(body, "alpha-body"), at(body, "beta-body")), (Some(x), Some(y)) if x < y)
    })
    .await;

    // Reorder: the second now comes first.
    let reordered = ok(
        &site.state,
        &token,
        "reorder_widgets",
        json!({ "areas": { "sidebar": [b, a] } }),
    )
    .await;
    let order: Vec<u64> = reordered["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["area"] == "sidebar")
        .map(|w| w["id"].as_u64().unwrap())
        .collect();
    assert_eq!(order, vec![b, a]);
    front_until(&site, "the second widget above the first", |body| {
        matches!((at(body, "alpha-body"), at(body, "beta-body")), (Some(x), Some(y)) if y < x)
    })
    .await;

    // A partial update: a new title, the content kept.
    let updated = ok(
        &site.state,
        &token,
        "update_widget",
        json!({ "id": a, "expected_rev": 0, "title": "Renamed note" }),
    )
    .await;
    assert_eq!(updated["rev"], 1);
    assert_eq!(updated["config"]["content"], "alpha-body");
    front_until(&site, "the new title", |body| body.contains("Renamed note")).await;

    // The same stale rev is now a conflict, and changes nothing.
    assert_eq!(
        refused(
            &site.state,
            &token,
            "update_widget",
            json!({ "id": a, "expected_rev": 0, "config": { "content": "clobbered" } }),
        )
        .await,
        "conflict"
    );
    let board = ok(&site.state, &token, "list_widgets", json!({})).await;
    let kept = board["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == a)
        .unwrap();
    assert_eq!(
        (&kept["config"]["content"], &kept["rev"]),
        (&json!("alpha-body"), &json!(1)),
        "a refused update writes nothing"
    );

    // An id listed twice is refused.
    assert_eq!(
        refused(
            &site.state,
            &token,
            "reorder_widgets",
            json!({ "areas": { "sidebar": [a], "_inactive": [a, b] } }),
        )
        .await,
        "invalid_input"
    );

    // Park one in `_inactive`, listing both areas: kept, but off the site.
    ok(
        &site.state,
        &token,
        "reorder_widgets",
        json!({ "areas": { "sidebar": [a], "_inactive": [b] } }),
    )
    .await;
    front_until(&site, "the parked widget gone", |body| {
        !body.contains("beta-body") && body.contains("alpha-body")
    })
    .await;

    // Delete the other: gone from the board and the site.
    let deleted = ok(&site.state, &token, "delete_widget", json!({ "id": a })).await;
    assert_eq!(deleted["deleted"], a);
    front_until(&site, "the deleted widget gone", |body| {
        !body.contains("alpha-body")
    })
    .await;
    let board = ok(&site.state, &token, "list_widgets", json!({})).await;
    let left: Vec<(u64, String)> = board["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            (
                w["id"].as_u64().unwrap(),
                w["area"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(left, vec![(b, "_inactive".to_owned())]);
}

#[tokio::test]
async fn widget_tools_need_an_editor() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let author = token_for(&store, "ann", "author").await;
    for (tool, args) in [
        ("list_widgets", json!({})),
        (
            "create_widget",
            json!({ "area": "sidebar", "kind": "search" }),
        ),
        ("reorder_widgets", json!({ "areas": { "sidebar": [] } })),
        ("delete_widget", json!({ "id": 1 })),
        (
            "update_widget",
            json!({ "id": 1, "expected_rev": 0, "title": "x" }),
        ),
    ] {
        assert_eq!(
            refused(&state, &author, tool, args).await,
            "forbidden",
            "{tool}"
        );
    }
}

#[tokio::test]
async fn widget_tools_refuse_bad_input_and_missing_widgets() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;

    for args in [
        json!({ "area": "sidebar", "kind": "no_such_kind" }),
        json!({ "area": "_system", "kind": "search" }),
        json!({ "area": "has space", "kind": "search" }),
    ] {
        assert_eq!(
            refused(&state, &token, "create_widget", args.clone()).await,
            "invalid_input",
            "{args}"
        );
    }

    for (tool, args) in [
        ("update_widget", json!({ "id": 999, "expected_rev": 0 })),
        ("delete_widget", json!({ "id": 999 })),
    ] {
        assert_eq!(
            refused(&state, &token, tool, args).await,
            "not_found",
            "{tool}"
        );
    }

    // A listed area must list every widget now in it: a reorder that would silently
    // drop a widget someone else just added is refused.
    let w = ok(
        &state,
        &token,
        "create_widget",
        json!({ "area": "sidebar", "kind": "search" }),
    )
    .await;
    let id = w["id"].as_u64().unwrap();
    assert_eq!(
        refused(
            &state,
            &token,
            "reorder_widgets",
            json!({ "areas": { "sidebar": [] } }),
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &token,
            "reorder_widgets",
            json!({ "areas": { "sidebar": [id, 999] } }),
        )
        .await,
        "invalid_input"
    );

    // A config value of the wrong type is refused, not stored.
    let recent = ok(
        &state,
        &token,
        "create_widget",
        json!({ "area": "footer", "kind": "recent_posts" }),
    )
    .await;
    let (is_error, answer) = call(
        &state,
        &token,
        "update_widget",
        json!({ "id": recent["id"], "expected_rev": 0, "config": { "count": "lots" } }),
    )
    .await;
    assert!(is_error, "{answer}");
    assert_eq!(answer["error"], "invalid_input", "{answer}");
}

/// An agent turns on the Categories widget's "Top level only": the sidebar then lists the
/// root category, counted by its subcategory's post, and leaves the subcategory out.
#[tokio::test]
async fn an_agent_sets_the_categories_widget_to_top_level_only() {
    let dir = tempfile::tempdir().unwrap();
    let site = boot_live(dir.path()).await;
    let token = token_for(&site.store, "eve", "editor").await;
    seed_taxonomy(&site.store, "category", true, true).await;

    let board = ok(&site.state, &token, "list_widgets", json!({})).await;
    let kind = board["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == "categories")
        .unwrap_or_else(|| panic!("the categories kind is listed: {board}"));
    assert!(
        kind["schema"].to_string().contains("top_level_only"),
        "the option is in the kind's schema: {kind}"
    );

    let term = |args: Value| {
        let state = site.state.clone();
        let token = token.clone();
        async move { ok(&state, &token, "create_term", args).await["id"].clone() }
    };
    let regions = term(json!({ "taxonomy": "category", "name": "Regions" })).await;
    let north =
        term(json!({ "taxonomy": "category", "name": "Northshire", "parent": regions })).await;
    ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Up north", "markdown": "Cold.", "status": "published", "terms": [north] }),
    )
    .await;

    let created = ok(
        &site.state,
        &token,
        "create_widget",
        json!({ "area": "sidebar", "kind": "categories", "title": "Sections",
                "config": { "show_counts": true, "top_level_only": true } }),
    )
    .await;
    assert_eq!(
        created["config"],
        json!({ "show_counts": true, "top_level_only": true })
    );

    let body = front_until(&site, "the root category in the sidebar", |body| {
        categories_list(body).contains(">Regions</a> <span class=\"fp-widget-count\">(1)</span>")
    })
    .await;
    let list = categories_list(&body);
    assert!(
        !list.contains(">Northshire</a>"),
        "subcategories are left out: {list}"
    );

    // Off again: the subcategory lists, the empty-in-itself root does not.
    let id = created["id"].clone();
    ok(
        &site.state,
        &token,
        "update_widget",
        json!({ "id": id, "expected_rev": 0, "config": { "show_counts": true, "top_level_only": false } }),
    )
    .await;
    let body = front_until(&site, "the subcategory in the sidebar", |body| {
        categories_list(body).contains(">Northshire</a>")
    })
    .await;
    let list = categories_list(&body);
    assert!(!list.contains(">Regions</a>"), "{list}");
}

/// The Categories widget's list in `body` (empty when it is not rendered), apart from the
/// post chips that also link categories.
fn categories_list(body: &str) -> &str {
    let Some(start) = body.find(r#"data-fp-widget="categories""#) else {
        return "";
    };
    let rest = &body[start..];
    &rest[..rest.find("</ul>").unwrap_or(rest.len())]
}

/// An agent adds the Archives widget with counts: the sidebar lists the month of the post it
/// published, linking to that month's archive, which lists the post.
#[tokio::test]
async fn an_agent_adds_the_archives_widget() {
    let dir = tempfile::tempdir().unwrap();
    let site = boot_live(dir.path()).await;
    let token = token_for(&site.store, "eve", "editor").await;

    let board = ok(&site.state, &token, "list_widgets", json!({})).await;
    let kind = board["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == "archives")
        .unwrap_or_else(|| panic!("the archives kind is listed: {board}"));
    assert!(kind["schema"].to_string().contains("show_counts"), "{kind}");

    ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Monthly", "markdown": "Dated.", "status": "published" }),
    )
    .await;
    ok(
        &site.state,
        &token,
        "create_widget",
        json!({ "area": "sidebar", "kind": "archives", "title": "Archives",
                "config": { "show_counts": true } }),
    )
    .await;

    let body = front_until(&site, "the month in the sidebar", |body| {
        archives_list(body).contains(r#"<span class="fp-widget-count">(1)</span>"#)
    })
    .await;
    let list = archives_list(&body);
    let start = list.find(r#"<a href=""#).expect("a month link") + r#"<a href=""#.len();
    let href = &list[start..start + list[start..].find('"').expect("closing quote")];
    // The post is dated now, so the month is the clock's: check the shape, `/YYYY/MM`.
    let parts: Vec<&str> = href.split('/').collect();
    assert!(
        matches!(parts.as_slice(), ["", year, month]
            if year.len() == 4 && month.len() == 2
                && year.chars().chain(month.chars()).all(|c| c.is_ascii_digit())
                && ("01"..="12").contains(month)),
        "a month's archive path: {list}"
    );
    site.visit_until(
        href,
        "the month's archive lists the post",
        |status, body| status == StatusCode::OK && body.contains("Monthly"),
    )
    .await;
}

/// The Archives widget's list in `body` (empty when it is not rendered).
fn archives_list(body: &str) -> &str {
    let Some(start) = body.find(r#"data-fp-widget="archives""#) else {
        return "";
    };
    let rest = &body[start..];
    &rest[..rest.find("</ul>").unwrap_or(rest.len())]
}

/// MCP sets the Search widget's placeholder as the admin does: a new widget gets the
/// default, and update_widget changes or clears it.
#[tokio::test]
async fn mcp_sets_the_search_widget_placeholder() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;

    let w = ok(
        &state,
        &token,
        "create_widget",
        json!({ "area": "sidebar", "kind": "search" }),
    )
    .await;
    assert_eq!(w["config"], json!({ "placeholder": "Search" }));
    let id = w["id"].as_u64().unwrap();

    let w = ok(
        &state,
        &token,
        "update_widget",
        json!({ "id": id, "expected_rev": w["rev"], "config": { "placeholder": "Find" } }),
    )
    .await;
    assert_eq!(w["config"], json!({ "placeholder": "Find" }));

    let w = ok(
        &state,
        &token,
        "update_widget",
        json!({ "id": id, "expected_rev": w["rev"], "config": { "placeholder": "" } }),
    )
    .await;
    assert_eq!(w["config"], json!({ "placeholder": "" }));
}
