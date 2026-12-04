//! Menu tools end to end: menus, their item trees, theme locations, the link picker and
//! the auto-add setting, through `/mcp`, and the public header that shows the result.

use super::*;
use crate::tests::live_site::{boot_live, unescape_html};

/// The items of `menu` (a get_menu / save answer) as `(label, parent label)` pairs, as the
/// menu reads: each item followed by its children, siblings in their list order.
fn shape(menu: &Value) -> Vec<(String, Option<String>)> {
    fn walk(items: &[Value], parent: Option<&Value>, out: &mut Vec<(String, Option<String>)>) {
        let label = |i: &Value| i["label"].as_str().unwrap_or_default().to_owned();
        for item in items.iter().filter(|i| {
            i["parent_client_id"].as_str() == parent.and_then(|p| p["client_id"].as_str())
        }) {
            out.push((label(item), parent.map(label)));
            walk(items, Some(item), out);
        }
    }
    let mut out = Vec::new();
    walk(menu["items"].as_array().expect("items"), None, &mut out);
    out
}

fn item_id(menu: &Value, label: &str) -> u64 {
    menu["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["label"] == label)
        .and_then(|i| i["id"].as_u64())
        .unwrap_or_else(|| panic!("no item {label:?} in {menu}"))
}

fn top(label: &str) -> (String, Option<String>) {
    (label.to_owned(), None)
}

fn under(label: &str, parent: &str) -> (String, Option<String>) {
    (label.to_owned(), Some(parent.to_owned()))
}

/// The day-one task: publish a page, add it to the header menu by location, and see the
/// link in the public site's header.
#[tokio::test]
async fn a_published_page_added_at_a_location_shows_in_the_public_header() {
    let dir = tempfile::tempdir().unwrap();
    let site = boot_live(dir.path()).await;
    let token = token_for(&site.store, "eve", "editor").await;
    let state = &site.state;

    // No menu at "primary" yet: the tool says what to do.
    let page = ok(
        state,
        &token,
        "create_page",
        json!({ "title": "About", "status": "published", "markdown": "About us." }),
    )
    .await;
    let page_id = page["id"].as_u64().unwrap();
    let (is_error, answer) = call(
        state,
        &token,
        "add_menu_item",
        json!({ "location": "primary", "target": { "kind": "page", "id": page_id } }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["field"], "location");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("assign_menu_location"),
        "{answer}"
    );

    let locations = ok(state, &token, "list_menu_locations", json!({})).await;
    let primary = &locations["locations"][0];
    assert_eq!(primary["location"], "primary");
    assert!(primary["menu"].is_null());

    let menu = ok(state, &token, "create_menu", json!({ "name": "Header" })).await;
    let menu_id = menu["id"].as_u64().unwrap();
    let bound = ok(
        state,
        &token,
        "assign_menu_location",
        json!({ "location": "primary", "menu_id": menu_id }),
    )
    .await;
    assert_eq!(bound["menu"]["id"], menu_id);

    let added = ok(
        state,
        &token,
        "add_menu_item",
        json!({ "location": "primary", "target": { "kind": "page", "id": page_id } }),
    )
    .await;
    assert_eq!(added["menu"]["id"], menu_id);
    assert_eq!(
        shape(&added["menu"]),
        vec![top("About")],
        "label from the title"
    );
    assert_eq!(added["item_id"], item_id(&added["menu"], "About"));
    assert_eq!(added["menu"]["items"][0]["resolved"]["href"], "/about");

    let body = site
        .visit_until("/", "the header to link the About page", |status, body| {
            status == StatusCode::OK && unescape_html(body).contains(r#"href="/about""#)
        })
        .await;
    assert!(unescape_html(&body).contains(">About<"), "{body}");
}

#[tokio::test]
async fn add_menu_item_nests_and_places_items_next_to_others() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let menu_id = ok(&state, &token, "create_menu", json!({ "name": "Main" })).await["id"]
        .as_u64()
        .unwrap();
    let add = |args: Value| {
        let state = state.clone();
        let token = token.clone();
        async move {
            let mut args = args;
            args["menu_id"] = json!(menu_id);
            ok(&state, &token, "add_menu_item", args).await
        }
    };
    let custom = |url: &str| json!({ "kind": "custom", "url": url });

    add(json!({ "target": custom("/a"), "label": "A" })).await;
    let menu = add(json!({ "target": custom("/c"), "label": "C" })).await["menu"].clone();
    let (a, c) = (item_id(&menu, "A"), item_id(&menu, "C"));
    add(json!({ "target": custom("/b"), "label": "B", "after_item_id": a })).await;
    add(json!({ "target": custom("/a2"), "label": "A2", "parent_item_id": a })).await;
    let menu =
        add(json!({ "target": custom("/a1"), "label": "A1", "parent_item_id": a })).await["menu"]
            .clone();
    let a2 = item_id(&menu, "A2");
    add(json!({ "target": custom("/a15"), "label": "A1.5", "before_item_id": a2 })).await;
    let menu = add(json!({
        "target": custom("https://example.com"),
        "label": "Out",
        "new_tab": true,
        "before_item_id": c,
    }))
    .await["menu"]
        .clone();

    let read = ok(&state, &token, "get_menu", json!({ "id": menu_id })).await;
    assert_eq!(
        read["items"], menu["items"],
        "the answer is the menu as stored"
    );
    // Siblings in order; a child sorts within its parent's group.
    let tops: Vec<_> = shape(&read)
        .into_iter()
        .filter(|(_, p)| p.is_none())
        .collect();
    assert_eq!(tops, vec![top("A"), top("B"), top("Out"), top("C")]);
    let kids: Vec<_> = shape(&read)
        .into_iter()
        .filter(|(_, p)| p.is_some())
        .collect();
    assert_eq!(
        kids,
        vec![under("A1.5", "A"), under("A2", "A"), under("A1", "A")]
    );
    let out = &read["items"].as_array().unwrap()[read["items"]
        .as_array()
        .unwrap()
        .iter()
        .position(|i| i["label"] == "Out")
        .unwrap()];
    assert_eq!(out["new_tab"], true);
    assert_eq!(out["target"], custom("https://example.com"));
}

#[tokio::test]
async fn replace_menu_items_reorders_nests_removes_and_refuses_a_stale_rev() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let menu_id = ok(&state, &token, "create_menu", json!({ "name": "Main" })).await["id"]
        .as_u64()
        .unwrap();
    for label in ["Home", "Blog", "Old"] {
        ok(
            &state,
            &token,
            "add_menu_item",
            json!({ "menu_id": menu_id, "label": label,
                    "target": { "kind": "custom", "url": format!("/{}", label.to_lowercase()) } }),
        )
        .await;
    }
    let read = ok(&state, &token, "get_menu", json!({ "id": menu_id })).await;
    let rev = read["rev"].as_i64().unwrap();
    let items = read["items"].as_array().unwrap();
    let (home, blog) = (items[0].clone(), items[1].clone());

    // Blog first, Home relabelled under it, a new child, Old dropped.
    let mut home_edit = home.clone();
    home_edit["label"] = json!("Start");
    home_edit["parent_client_id"] = blog["client_id"].clone();
    let saved = ok(
        &state,
        &token,
        "replace_menu_items",
        json!({ "id": menu_id, "rev": rev, "items": [
            blog,
            home_edit,
            { "client_id": "new-1", "parent_client_id": blog["client_id"], "label": "Archive",
              "target": { "kind": "custom", "url": "/archive" } },
        ] }),
    )
    .await;
    assert_eq!(
        shape(&saved),
        vec![
            top("Blog"),
            under("Start", "Blog"),
            under("Archive", "Blog")
        ]
    );
    assert_eq!(item_id(&saved, "Start"), home["id"].as_u64().unwrap());
    assert!(saved["rev"].as_i64().unwrap() > rev);

    // The old rev is stale now: refused, and nothing changes.
    let (is_error, answer) = call(
        &state,
        &token,
        "replace_menu_items",
        json!({ "id": menu_id, "rev": rev, "items": [] }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["error"], "conflict");
    assert_eq!(answer["field"], "rev");
    let after = ok(&state, &token, "get_menu", json!({ "id": menu_id })).await;
    assert_eq!(after["items"], saved["items"]);

    // An auto-added page moves the rev too, so a whole-tree save can't drop it unseen.
    ok(
        &state,
        &token,
        "update_menu",
        json!({ "id": menu_id, "auto_add_pages": true }),
    )
    .await;
    let current = after["rev"].as_i64().unwrap();
    ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Contact", "status": "published" }),
    )
    .await;
    assert_eq!(
        refused(
            &state,
            &token,
            "replace_menu_items",
            json!({ "id": menu_id, "rev": current, "items": [] }),
        )
        .await,
        "conflict"
    );
}

#[tokio::test]
async fn menus_are_created_renamed_auto_add_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;

    let menu = ok(
        &state,
        &token,
        "create_menu",
        json!({ "name": "Main menu" }),
    )
    .await;
    assert_eq!(menu["slug"], "main-menu");
    let id = menu["id"].as_u64().unwrap();
    assert_eq!(
        refused(
            &state,
            &token,
            "create_menu",
            json!({ "name": "Main menu" })
        )
        .await,
        "conflict",
        "the slug is taken"
    );

    // Only auto_add_pages: the name and slug stay.
    let same = ok(
        &state,
        &token,
        "update_menu",
        json!({ "id": id, "auto_add_pages": true }),
    )
    .await;
    assert_eq!(
        (same["name"].as_str(), same["slug"].as_str()),
        (Some("Main menu"), Some("main-menu"))
    );
    let renamed = ok(
        &state,
        &token,
        "update_menu",
        json!({ "id": id, "name": "Header", "slug": "header" }),
    )
    .await;
    assert_eq!(renamed["slug"], "header");
    let read = ok(&state, &token, "get_menu", json!({ "id": id })).await;
    assert_eq!(read["name"], "Header");
    assert_eq!(read["auto_add_pages"], true, "a rename keeps the setting");

    // The setting at work: a new top-level page joins the menu.
    let page = ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Pricing", "status": "published" }),
    )
    .await;
    let read = ok(&state, &token, "get_menu", json!({ "id": id })).await;
    assert_eq!(
        read["items"][0]["target"],
        json!({ "kind": "page", "id": page["id"] })
    );

    let listed = ok(&state, &token, "list_menus", json!({})).await;
    assert_eq!(listed["menus"][0]["item_count"], 1);

    ok(
        &state,
        &token,
        "assign_menu_location",
        json!({ "location": "primary", "menu_id": id }),
    )
    .await;
    let cleared = ok(
        &state,
        &token,
        "assign_menu_location",
        json!({ "location": "primary", "clear": true }),
    )
    .await;
    assert!(cleared["menu"].is_null());

    assert_eq!(
        ok(&state, &token, "delete_menu", json!({ "id": id })).await["deleted"],
        id
    );
    assert_eq!(
        refused(&state, &token, "get_menu", json!({ "id": id })).await,
        "not_found"
    );
    assert_eq!(
        refused(&state, &token, "delete_menu", json!({ "id": id })).await,
        "not_found"
    );
}

/// A term is checked against the store, not the taxonomy snapshot the regen loop reloads
/// later: this state has no regen loop, so its snapshot never sees the seeded term. A
/// trashed page is refused, since it could never show.
#[tokio::test]
async fn add_menu_item_links_a_fresh_term_and_refuses_a_trashed_page() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let taxonomy = seed_taxonomy(&store, "category", true, true).await;
    let term = crate::admin::tests::seed_term(&store, taxonomy, "news", "News", None).await;
    assert!(state.taxonomies.current().term(term.0).is_none());
    let menu_id = ok(&state, &token, "create_menu", json!({ "name": "Main" })).await["id"]
        .as_u64()
        .unwrap();

    let added = ok(
        &state,
        &token,
        "add_menu_item",
        json!({ "menu_id": menu_id, "target": { "kind": "term", "id": term.0 } }),
    )
    .await;
    assert_eq!(
        shape(&added["menu"]),
        vec![top("News")],
        "label from the term's name"
    );

    let page = ok(&state, &token, "create_page", json!({ "title": "Gone" })).await;
    ok(&state, &token, "delete_page", json!({ "id": page["id"] })).await;
    let (is_error, answer) = call(
        &state,
        &token,
        "add_menu_item",
        json!({ "menu_id": menu_id, "target": { "kind": "page", "id": page["id"] } }),
    )
    .await;
    assert!(is_error);
    assert_eq!(answer["field"], "target");
    assert!(
        answer["message"].as_str().unwrap().contains("trash"),
        "{answer}"
    );
}

#[tokio::test]
async fn link_candidates_offer_published_targets_only() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Live page", "status": "published" }),
    )
    .await;
    ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Draft page" }),
    )
    .await;
    ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Hello world", "status": "published" }),
    )
    .await;

    let all = ok(&state, &token, "list_menu_link_candidates", json!({})).await;
    let titles = |key: &str| -> Vec<String> {
        all[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["title"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(titles("pages"), vec!["Live page"]);
    assert_eq!(titles("posts"), vec!["Hello world"]);
    assert_eq!(all["pages"][0]["kind"], "page");

    let searched = ok(
        &state,
        &token,
        "list_menu_link_candidates",
        json!({ "q": "nothing-matches" }),
    )
    .await;
    assert!(searched["pages"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn menu_tools_refuse_low_roles_and_bad_input() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let author = token_for(&store, "ann", "author").await;
    let menu_id = ok(&state, &token, "create_menu", json!({ "name": "Main" })).await["id"]
        .as_u64()
        .unwrap();
    let page = json!({ "kind": "page", "id": 999_999 });

    // Menus are an Editor's job.
    for (tool, args) in [
        ("list_menus", json!({})),
        ("get_menu", json!({ "id": menu_id })),
        ("create_menu", json!({ "name": "Mine" })),
        ("update_menu", json!({ "id": menu_id, "name": "Mine" })),
        ("delete_menu", json!({ "id": menu_id })),
        (
            "add_menu_item",
            json!({ "menu_id": menu_id, "label": "X",
                                  "target": { "kind": "custom", "url": "/x" } }),
        ),
        (
            "add_menu_item",
            json!({ "location": "primary", "label": "X",
                                  "target": { "kind": "custom", "url": "/x" } }),
        ),
        (
            "replace_menu_items",
            json!({ "id": menu_id, "rev": 0, "items": [] }),
        ),
        ("list_menu_link_candidates", json!({})),
        ("list_menu_locations", json!({})),
        (
            "assign_menu_location",
            json!({ "location": "primary", "menu_id": menu_id }),
        ),
    ] {
        assert_eq!(
            refused(&state, &author, tool, args).await,
            "forbidden",
            "{tool}"
        );
    }
    assert!(
        ok(&state, &token, "get_menu", json!({ "id": menu_id })).await["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Bad input names its field.
    let field = |args: Value| {
        let state = state.clone();
        let token = token.clone();
        async move {
            let (is_error, answer) = call(&state, &token, "add_menu_item", args).await;
            assert!(is_error, "{answer}");
            assert_eq!(answer["error"], "invalid_input", "{answer}");
            answer["field"].as_str().unwrap_or_default().to_owned()
        }
    };
    let x = json!({ "kind": "custom", "url": "/x" });
    assert_eq!(
        field(json!({ "menu_id": menu_id, "target": page })).await,
        "target"
    );
    assert_eq!(
        field(json!({ "menu_id": menu_id, "target": x })).await,
        "label"
    );
    assert_eq!(
        field(json!({ "location": "nowhere", "label": "X", "target": x })).await,
        "location"
    );
    assert_eq!(
        field(json!({ "menu_id": menu_id, "location": "primary", "label": "X", "target": x }))
            .await,
        "menu_id"
    );
    assert_eq!(field(json!({ "label": "X", "target": x })).await, "menu_id");
    assert_eq!(
        field(
            json!({ "menu_id": menu_id, "label": "X", "target": x, "after_item_id": 1,
                      "before_item_id": 2 })
        )
        .await,
        "after_item_id"
    );
    assert_eq!(
        field(json!({ "menu_id": menu_id, "label": "X", "target": x, "after_item_id": 424_242 }))
            .await,
        "after_item_id"
    );
    assert_eq!(
        field(json!({ "menu_id": menu_id, "label": "X", "target": x, "parent_item_id": 424_242 }))
            .await,
        "parent_item_id"
    );
    let first = ok(
        &state,
        &token,
        "add_menu_item",
        json!({ "menu_id": menu_id, "label": "A", "target": x }),
    )
    .await["item_id"]
        .as_u64()
        .unwrap();
    let child = ok(
        &state,
        &token,
        "add_menu_item",
        json!({ "menu_id": menu_id, "label": "A1", "target": x, "parent_item_id": first }),
    )
    .await["item_id"]
        .as_u64()
        .unwrap();
    assert_eq!(
        field(
            json!({ "menu_id": menu_id, "label": "X", "target": x, "parent_item_id": child,
                      "after_item_id": first })
        )
        .await,
        "after_item_id",
        "the sibling isn't under that parent"
    );
    assert_eq!(
        refused(
            &state,
            &token,
            "add_menu_item",
            json!({ "menu_id": menu_id, "label": "X",
                    "target": { "kind": "custom", "url": "javascript:alert(1)" } }),
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &token,
            "add_menu_item",
            json!({ "menu_id": 424_242, "label": "X", "target": x }),
        )
        .await,
        "not_found"
    );

    // A whole-tree save is validated before anything is written.
    let rev = ok(&state, &token, "get_menu", json!({ "id": menu_id })).await["rev"].clone();
    assert_eq!(
        refused(
            &state,
            &token,
            "replace_menu_items",
            json!({ "id": menu_id, "rev": rev, "items": [
                { "client_id": "a", "parent_client_id": "ghost", "label": "A", "target": x },
            ] }),
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &token,
            "replace_menu_items",
            json!({ "id": 424_242, "rev": 0, "items": [] }),
        )
        .await,
        "not_found"
    );
    assert_eq!(
        refused(
            &state,
            &token,
            "assign_menu_location",
            json!({ "location": "primary" }),
        )
        .await,
        "invalid_input",
        "neither a menu nor clear"
    );
    assert_eq!(
        refused(
            &state,
            &token,
            "assign_menu_location",
            json!({ "location": "primary", "menu_id": menu_id, "clear": true }),
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        ok(&state, &token, "get_menu", json!({ "id": menu_id })).await["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
