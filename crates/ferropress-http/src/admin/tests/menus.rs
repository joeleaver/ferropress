//! Nav menus: CRUD + whole-tree reconcile, guards, link candidates, resolved sidecar.

use super::*;

#[tokio::test]
async fn menu_crud_and_whole_tree_reconcile_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    seed_user(&_store, "boss", "pw-boss-1234", "administrator").await;
    let (_s, set_cookie, _b) = do_login(&state, "boss", "pw-boss-1234").await;
    let cookie = session_pair(&set_cookie.unwrap());

    // Create a menu.
    let (s, body) = send(
        &state,
        "POST",
        "/admin/api/menus",
        &cookie,
        Some(serde_json::json!({ "name": "Primary Navigation" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "create menu: {body}");
    let menu_id = body["id"].as_u64().unwrap();
    assert_eq!(body["slug"], "primary-navigation");

    // PUT a nested tree, deliberately child-before-parent in the payload.
    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "rev": 0, "items": [
            { "client_id": "c-sub", "parent_client_id": "c-reads", "label": "Sub",
              "target": { "kind": "custom", "url": "/reads/sub" }, "new_tab": true },
            { "client_id": "c-home", "label": "Home", "target": { "kind": "custom", "url": "/" } },
            { "client_id": "c-reads", "label": "Reads", "target": { "kind": "custom", "url": "/reads" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "put items: {body}");
    // The PUT returns the reconciled MenuDetail (authoritative save result), not a bare
    // count — every just-created item carries its real id in this same response.
    assert_eq!(body["items"].as_array().unwrap().len(), 3);
    assert!(
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["id"].is_u64()),
        "the save response assigns a real id to every item"
    );

    // GET it back: 3 items, Sub nested under Reads, new_tab preserved.
    let (s, body) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let reads = items.iter().find(|i| i["label"] == "Reads").unwrap();
    let sub = items.iter().find(|i| i["label"] == "Sub").unwrap();
    assert_eq!(
        sub["parent_client_id"], reads["client_id"],
        "Sub nests under Reads"
    );
    assert_eq!(sub["new_tab"], true);
    let reads_id = reads["id"].as_u64().unwrap();
    let rev = body["rev"].as_i64().unwrap();
    assert_eq!(rev, 1, "the first save moved the menu to rev 1");

    // Re-PUT dropping Sub, keeping the two top-level ids stable (update-in-place).
    let home_id = items.iter().find(|i| i["label"] == "Home").unwrap()["id"]
        .as_u64()
        .unwrap();
    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "rev": rev, "items": [
            { "id": home_id, "client_id": "h", "label": "Home", "target": { "kind": "custom", "url": "/" } },
            { "id": reads_id, "client_id": "r", "label": "Reads", "target": { "kind": "custom", "url": "/reads" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "re-put: {body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 2);
    let (_s, body) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    let ids: Vec<u64> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_u64().unwrap())
        .collect();
    assert!(
        ids.contains(&home_id) && ids.contains(&reads_id),
        "existing ids stayed stable"
    );
    assert_eq!(ids.len(), 2, "Sub was removed");

    // Delete the menu → 204, then it 404s.
    let (s, _b) = send(
        &state,
        "DELETE",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _b) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn menu_endpoints_guard_capability_and_reject_bad_input() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state) = boot(dir.path());
    seed_user(&_store, "boss", "pw-boss-1234", "administrator").await;
    seed_user(&_store, "contrib", "pw-contrib-12", "contributor").await;
    let (_s, admin_cookie, _b) = do_login(&state, "boss", "pw-boss-1234").await;
    let admin_cookie = session_pair(&admin_cookie.unwrap());
    let (_s, contrib_cookie, _b) = do_login(&state, "contrib", "pw-contrib-12").await;
    let contrib_cookie = session_pair(&contrib_cookie.unwrap());

    // Capability gate: a Contributor lacks ManageMenus → 403.
    let (s, _b) = send(&state, "GET", "/admin/api/menus", &contrib_cookie, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // No session → 401.
    let (s, _b) = send(&state, "GET", "/admin/api/menus", "", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Admin creates a menu to target with bad PUTs.
    let (_s, body) = send(
        &state,
        "POST",
        "/admin/api/menus",
        &admin_cookie,
        Some(serde_json::json!({ "name": "Main" })),
    )
    .await;
    let menu_id = body["id"].as_u64().unwrap();

    // A javascript: custom URL is rejected (400) and nothing is written.
    let (s, _b) = send(&state, "PUT", &format!("/admin/api/menus/{menu_id}/items"), &admin_cookie,
        Some(serde_json::json!({ "rev": 0, "items": [
            { "client_id": "x", "label": "X", "target": { "kind": "custom", "url": "javascript:alert(1)" } }
        ]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // An item id not belonging to this menu is rejected.
    let (s, _b) = send(&state, "PUT", &format!("/admin/api/menus/{menu_id}/items"), &admin_cookie,
        Some(serde_json::json!({ "rev": 0, "items": [
            { "id": 999999, "client_id": "z", "label": "Z", "target": { "kind": "custom", "url": "/z" } }
        ]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // The failed PUTs left the menu empty.
    let (_s, body) = send(
        &state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        &admin_cookie,
        None,
    )
    .await;
    assert_eq!(body["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn menu_link_candidates_are_published_only_searched_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;

    // Two published posts, one draft post, one published page.
    seed_post(&store, "iron-oxide", Status::Published).await;
    seed_post(&store, "bronze-age", Status::Published).await;
    seed_post(&store, "secret-draft", Status::Draft).await;
    create_page(&state, &cookie, "about", None, "published").await;

    // B2(b): two taxonomies, a root + child category (depth-ordered) and a root tag.
    let cat_id = seed_taxonomy(&store, "category", true, true).await;
    let tag_id = seed_taxonomy(&store, "tag", false, true).await;
    let fiction_id = seed_term(&store, cat_id, "fiction", "Fiction", None).await;
    let space_opera_id = seed_term(
        &store,
        cat_id,
        "space-opera",
        "Space Opera",
        Some(fiction_id),
    )
    .await;
    let bronze_tag_id = seed_term(&store, tag_id, "bronze", "Bronze", None).await;
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    // All candidates: the two published posts (never the draft), the page with its
    // path href, and every live term across BOTH taxonomies.
    let (s, body) = send(
        &state,
        "GET",
        "/admin/api/menus/link-candidates",
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "link-candidates: {body}");
    let posts = body["posts"].as_array().unwrap();
    let pages = body["pages"].as_array().unwrap();
    let terms = body["terms"].as_array().unwrap();
    let post_slugs: Vec<&str> = posts.iter().map(|p| p["href"].as_str().unwrap()).collect();
    assert!(post_slugs.contains(&"/iron-oxide") && post_slugs.contains(&"/bronze-age"));
    assert!(
        !post_slugs.contains(&"/secret-draft"),
        "a draft post must NOT be offered as a menu target: {post_slugs:?}"
    );
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0]["href"], "/about");
    assert_eq!(pages[0]["kind"], "page");
    assert_eq!(posts[0]["kind"], "post");
    assert_eq!(body["posts_truncated"], false);

    // B2(b): all three terms present, each carrying kind="term", the OWNING
    // taxonomy's key (so the client can split into Categories/Tags tabs), a
    // server-derived href (the client never re-derives it), and depth.
    assert_eq!(terms.len(), 3, "{terms:?}");
    let fiction_row = terms.iter().find(|t| t["id"] == fiction_id.0).unwrap();
    assert_eq!(fiction_row["kind"], "term");
    assert_eq!(fiction_row["taxonomy"], "category");
    assert_eq!(fiction_row["href"], "/category/fiction");
    assert_eq!(fiction_row["depth"], 0);
    let space_opera_row = terms.iter().find(|t| t["id"] == space_opera_id.0).unwrap();
    assert_eq!(space_opera_row["taxonomy"], "category");
    assert_eq!(space_opera_row["href"], "/category/fiction/space-opera");
    assert_eq!(
        space_opera_row["depth"], 1,
        "a child term indents under its parent: {space_opera_row}"
    );
    let bronze_tag_row = terms.iter().find(|t| t["id"] == bronze_tag_id.0).unwrap();
    assert_eq!(
        bronze_tag_row["taxonomy"], "tag",
        "a DIFFERENT taxonomy key: {bronze_tag_row}"
    );
    assert_eq!(bronze_tag_row["href"], "/tag/bronze");

    // Category rows precede the Fiction/Space Opera pair's own DFS order (parent
    // before child) — the hierarchy is never scrambled by an alphabetical sort.
    let fiction_pos = terms.iter().position(|t| t["id"] == fiction_id.0).unwrap();
    let space_opera_pos = terms
        .iter()
        .position(|t| t["id"] == space_opera_id.0)
        .unwrap();
    assert!(
        fiction_pos < space_opera_pos,
        "a parent must be listed before its child: {terms:?}"
    );

    // `q` filters by title/href (case-insensitive) across posts AND terms: only the
    // bronze post AND the bronze tag match "BRONZE" — Fiction/Space Opera don't.
    let (s, body) = send(
        &state,
        "GET",
        "/admin/api/menus/link-candidates?q=BRONZE",
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let posts = body["posts"].as_array().unwrap();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["href"], "/bronze-age");
    let terms = body["terms"].as_array().unwrap();
    assert_eq!(
        terms.len(),
        1,
        "only the bronze TAG must match, not Fiction: {terms:?}"
    );
    assert_eq!(terms[0]["id"], bronze_tag_id.0);

    // `limit` bounds the Post slice and surfaces truncation.
    let (s, body) = send(
        &state,
        "GET",
        "/admin/api/menus/link-candidates?limit=1",
        &cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["posts"].as_array().unwrap().len(), 1);
    assert_eq!(body["posts_truncated"], true);

    // Capability gate: a Contributor (no ManageMenus) → 403.
    seed_user(&store, "contrib", "pw-contrib-12", "contributor").await;
    let (_s, cc, _b) = do_login(&state, "contrib", "pw-contrib-12").await;
    let cc = session_pair(&cc.unwrap());
    let (s, _b) = send(&state, "GET", "/admin/api/menus/link-candidates", &cc, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn menu_item_resolved_sidecar_names_and_links_targets() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;

    // A published post, a draft page (title known, but no public href), and a live
    // term — plus an id no term will ever resolve to (the deleted-term case, B2(a)).
    let post_id = seed_post(&store, "iron-oxide", Status::Published).await;
    let page_id = create_page(&state, &cookie, "hidden", None, "draft").await;
    let tax_id = seed_taxonomy(&store, "category", true, true).await;
    let term_id = seed_term(&store, tax_id, "fiction", "Fiction", None).await;
    let deleted_term_id = term_id.0 + 9999; // never seeded — unresolvable by construction

    // B2(a) reads AppState::taxonomies live, not the store — the handle must be
    // wired for the term item's sidecar to resolve at all (the default/empty
    // handle a bare `boot()` gives would make EVERY term "deleted").
    let taxonomies = ferropress_serve::TaxonomyHandle::new(
        ferropress_serve::load_taxonomies(&store)
            .await
            .expect("load taxonomies"),
    );
    let state = state.with_taxonomies(taxonomies);

    let (_s, body) = send(
        &state,
        "POST",
        "/admin/api/menus",
        &cookie,
        Some(serde_json::json!({ "name": "Main" })),
    )
    .await;
    let menu_id = body["id"].as_u64().unwrap();

    let (s, detail) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "rev": 0, "items": [
            { "client_id": "p", "label": "", "target": { "kind": "post", "id": post_id.0 } },
            { "client_id": "g", "label": "", "target": { "kind": "page", "id": page_id } },
            { "client_id": "c", "label": "Elsewhere", "target": { "kind": "custom", "url": "/x" } },
            { "client_id": "t", "label": "", "target": { "kind": "term", "id": term_id.0 } },
            { "client_id": "d", "label": "", "target": { "kind": "term", "id": deleted_term_id } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "put items: {detail}");
    let items = detail["items"].as_array().unwrap();
    // The server reassigns `client_id` to the persisted item's own store id on
    // write-back (not an echo of what was submitted), so items sharing a `target.
    // kind` (both term rows here) must be told apart by `target.id` instead.
    let by_target_id = |k: &str, tid: u64| {
        items
            .iter()
            .find(|i| i["target"]["kind"] == k && i["target"]["id"] == tid)
            .unwrap()
    };

    // Published post: resolved title from the post, href present (matches compose).
    let post_item = by_target_id("post", post_id.0);
    assert_eq!(post_item["resolved"]["title"], "Title iron-oxide");
    assert_eq!(post_item["resolved"]["href"], "/iron-oxide");

    // Draft page: title still resolves (so the editor names it), but NO href — the
    // editor's signal that it won't render in the live nav.
    let page_item = by_target_id("page", page_id);
    assert_eq!(page_item["resolved"]["title"], "Page hidden");
    assert!(
        page_item["resolved"]["href"].is_null(),
        "a draft target must resolve NO href: {page_item}"
    );

    // Custom item: no sidecar (its URL is already the target).
    let custom_item = items
        .iter()
        .find(|i| i["target"]["kind"] == "custom")
        .unwrap();
    assert!(custom_item["resolved"].is_null());

    // B2(a): a live term resolves its REAL name + its archive href — never the old
    // "Term #{id}" placeholder, never a store round-trip's worth of guessing.
    let term_item = by_target_id("term", term_id.0);
    assert_eq!(term_item["resolved"]["title"], "Fiction");
    assert_eq!(term_item["resolved"]["href"], "/category/fiction");
    // S4 fix-forward: the OWNING TAXONOMY's own label rides along too, so the
    // admin's row "kind" stamp can show it instead of the literal word "Term"
    // (SF14e) — `seed_taxonomy` sets `label` == `key` ("category") here.
    assert_eq!(
        term_item["resolved"]["taxonomy_label"], "category",
        "{term_item}"
    );

    // B2(a): an unresolvable term id mirrors the Post/Page "(deleted)" fallback
    // exactly — never an error, never the placeholder title, never a stray href.
    let deleted_item = by_target_id("term", deleted_term_id);
    assert_eq!(
        deleted_item["resolved"]["title"],
        format!("Term #{deleted_term_id} (deleted)")
    );
    assert!(
        deleted_item["resolved"]["href"].is_null(),
        "an unresolvable term must resolve NO href: {deleted_item}"
    );
    assert!(
        deleted_item["resolved"]["taxonomy_label"].is_null(),
        "an unresolvable term has no taxonomy to name either: {deleted_item}"
    );

    // Post/Page keep NO taxonomy_label — the field only ever appears for Term.
    assert!(post_item["resolved"]["taxonomy_label"].is_null());
    assert!(page_item["resolved"]["taxonomy_label"].is_null());
}
