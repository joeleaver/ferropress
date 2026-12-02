//! Taxonomy terms: CRUD + hierarchy, write gates, listing (counts, `q`, limit), stale-rev guard.

use super::*;

#[tokio::test]
async fn term_crud_hierarchy_per_sibling_uniqueness_and_promote_on_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let cookie = login_cookie(&state, "ed").await;

    // Create a root, a child, and a grandchild.
    let (st, fiction) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({"taxonomy": "category", "name": "Fiction"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create root: {fiction}");
    let fiction_id = fiction["id"].as_u64().unwrap();
    let (st, child) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({
            "taxonomy": "category", "name": "Space Opera", "parent": fiction_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "create child: {child}");
    let child_id = child["id"].as_u64().unwrap();

    // Per-SIBLING uniqueness (the WP model): the same slug under the SAME parent
    // is a 409, but under a DIFFERENT parent it is legal.
    let (st, dup) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({
            "taxonomy": "category", "name": "Space Opera", "parent": fiction_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "duplicate sibling slug: {dup}");
    let (st, cousin) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &cookie,
        Some(serde_json::json!({"taxonomy": "category", "name": "Space Opera"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "same slug under a different parent (root) is legal: {cousin}"
    );

    // The flat-with-depth list: name-asc DFS — Fiction(0) → Space Opera(1), then
    // the root-level Space Opera(0).
    let (st, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=category",
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let rows = list["terms"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["name"], "Fiction");
    assert_eq!(rows[0]["depth"], 0);
    assert_eq!(rows[1]["id"].as_u64().unwrap(), child_id);
    assert_eq!(rows[1]["depth"], 1, "child indents under its parent");
    assert_eq!(rows[2]["depth"], 0);

    // A cycle is rejected: re-parenting the root under its own child.
    let (st, cyc) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{fiction_id}"),
        &cookie,
        Some(serde_json::json!({"name": "Fiction", "parent": child_id})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "cycle: {cyc}");

    // Deleting the parent would re-home its child `space-opera` NEXT TO the root
    // `space-opera` — a per-sibling collision the delete must refuse (it must not
    // be the one mutation that can break the invariant every other mutation
    // enforces), naming the offending child.
    let cousin_id = cousin["id"].as_u64().unwrap();
    let (st, refused) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{fiction_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "delete would promote a colliding child: {refused}"
    );
    assert!(
        refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("space-opera"),
        "the 409 names the offending child: {refused}"
    );

    // Clear the collision (drop the root cousin), then the delete goes through and
    // the child is promoted to a root.
    let (st, _) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{cousin_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT, "leaf delete is unguarded");
    let (st, _) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{fiction_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=category",
        &cookie,
        None,
    )
    .await;
    let rows = list["terms"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "child survives its parent's deletion");
    assert!(
        rows.iter()
            .all(|r| r["depth"] == 0 && r["parent"].is_null()),
        "a deleted ROOT's child is promoted to a root: {list}"
    );
}

#[tokio::test]
async fn term_delete_reparents_children_to_the_grandparent() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    let cookie = login_cookie(&state, "ed").await;

    // Alpha → Beta → Gamma.
    let mut ids = Vec::new();
    let mut parent: Option<u64> = None;
    for name in ["Alpha", "Beta", "Gamma"] {
        let mut body = serde_json::json!({"taxonomy": "category", "name": name});
        if let Some(p) = parent {
            body["parent"] = serde_json::json!(p);
        }
        let (st, t) = do_json(&state, "POST", "/admin/api/terms", &cookie, Some(body)).await;
        assert_eq!(st, StatusCode::OK, "create {name}: {t}");
        let id = t["id"].as_u64().unwrap();
        ids.push(id);
        parent = Some(id);
    }
    let (alpha, beta, gamma) = (ids[0], ids[1], ids[2]);

    // Deleting the MIDDLE term re-homes its child to the deleted term's own parent
    // (WP's wp_delete_term), not to the root.
    let (st, _) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/terms/{beta}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=category",
        &cookie,
        None,
    )
    .await;
    let rows = list["terms"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{list}");
    let gamma_row = rows
        .iter()
        .find(|r| r["id"].as_u64() == Some(gamma))
        .expect("gamma survives");
    assert_eq!(
        gamma_row["parent"].as_u64(),
        Some(alpha),
        "the orphaned grandchild is re-homed under its GRANDPARENT: {list}"
    );
    assert_eq!(gamma_row["depth"], 1, "{list}");
}

#[tokio::test]
async fn term_write_gates_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "category", true, true).await;
    seed_taxonomy(&store, "tag", false, true).await;

    // An Author (no ManageTerms) may READ the vocabulary but not WRITE terms.
    let ann = login_cookie(&state, "ann").await;
    let (st, _) = do_json(&state, "GET", "/admin/api/taxonomies", &ann, None).await;
    assert_eq!(st, StatusCode::OK, "vocabulary readable by content editors");
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ann,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Nope"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "term create is ManageTerms-only");

    let ed = login_cookie(&state, "ed").await;
    // Reserved slugs (the pagination/feed URL grammar).
    for reserved in ["page", "feed"] {
        let (st, body) = do_json(
            &state,
            "POST",
            "/admin/api/terms",
            &ed,
            Some(serde_json::json!({"taxonomy": "tag", "name": reserved})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "reserved {reserved:?}: {body}");
    }
    // A parent in a FLAT taxonomy is rejected.
    let (st, tag_a) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Giveaway"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({
            "taxonomy": "tag", "name": "Child", "parent": tag_a["id"].as_u64().unwrap()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "flat-taxonomy parent: {body}");
    // A parent from ANOTHER taxonomy is rejected (it isn't a member of this one).
    let (st, body) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({
            "taxonomy": "category", "name": "Crossed", "parent": tag_a["id"].as_u64().unwrap()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "cross-taxonomy parent: {body}");
    // An unknown taxonomy key is a 404.
    let (st, _) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "genre", "name": "X"})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn term_list_counts_are_published_only_and_direct() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;
    let (_, t) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Counted"})),
    )
    .await;
    let t = t["id"].as_u64().unwrap();

    // One PUBLISHED post + one DRAFT post, both holding the term.
    let pub_post = seed_post(&store, "pub", Status::Published).await;
    let draft_post = seed_post(&store, "dra", Status::Draft).await;
    for p in [pub_post, draft_post] {
        set_author(&store, p, ann).await;
    }
    let ann_cookie = login_cookie(&state, "ann").await;
    for (slug, id) in [("pub", pub_post), ("dra", draft_post)] {
        let mut body = post_save_body(slug, serde_json::json!({"terms": [t]}));
        if slug == "pub" {
            body["status"] = serde_json::json!("published");
        }
        let (st, b) = do_json(
            &state,
            "PUT",
            &format!("/admin/api/posts/{}", id.0),
            &ann_cookie,
            Some(body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "assign {slug}: {b}");
    }

    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(
        list["terms"].as_array().unwrap()[0]["count"],
        1,
        "count is published-only (the draft doesn't leak): {list}"
    );
}

/// B2(c): `?counts=0` skips the count derivation entirely — a real term that DOES
/// have a published post keeps its response shape but the count field itself reads
/// 0, proving the cheap path took over rather than merely happening to compute 0.
/// (No store-scan-counting instrumentation exists on the real `EmbeddedStore` test
/// backend — see the `?counts=0` doc comment's own note — so this is the externally
/// observable half of the contract the task's own fallback sanctions: the response
/// shape changes with the mode, not just its cost.)
#[tokio::test]
async fn term_list_counts_zero_mode_skips_the_derivation() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "author").await;
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;
    let (_, t) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Counted"})),
    )
    .await;
    let t = t["id"].as_u64().unwrap();

    let post = seed_post(&store, "pub", Status::Published).await;
    set_author(&store, post, ann).await;
    let ann_cookie = login_cookie(&state, "ann").await;
    let mut body = post_save_body("pub", serde_json::json!({"terms": [t]}));
    body["status"] = serde_json::json!("published");
    let (st, b) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{}", post.0),
        &ann_cookie,
        Some(body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b}");

    // The default (no `counts` param) path: a real, non-zero count.
    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(list["terms"].as_array().unwrap()[0]["count"], 1, "{list}");

    // `?counts=0`: the SAME real assignment, but the response reads 0 — the cheap
    // path never ran the get_links_many/get_many derivation at all.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&counts=0",
        &ed,
        None,
    )
    .await;
    assert_eq!(
        list["terms"].as_array().unwrap()[0]["count"],
        0,
        "counts=0 must skip the derivation entirely: {list}"
    );

    // A non-zero `counts` value is NOT "false" — only the literal `0` opts out
    // (`Option<u8>`, not `bool`: see `ListTermsQuery::counts`'s own doc comment).
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&counts=1",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap()[0]["count"], 1, "{list}");
}

/// B2(c): `q` (name-or-slug substring) + an explicit `limit` bound the response and
/// report `truncated`; an ABSENT `limit` stays unbounded (a regression guard —
/// unlike the link-candidates picker, this endpoint must never silently hide real
/// terms past a default cap: the Terms management screen and the category
/// checklist both rely on seeing everything when they don't ask for a page).
#[tokio::test]
async fn term_list_q_limit_and_truncated() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let tax_id = seed_taxonomy(&store, "tag", false, true).await;
    seed_term(&store, tax_id, "rust", "Rust", None).await;
    seed_term(&store, tax_id, "ruby", "Ruby", None).await;
    seed_term(&store, tax_id, "python", "Python", None).await;
    let ed = login_cookie(&state, "ed").await;

    // No `q`, no `limit`: everything, unbounded, `truncated: false`.
    let (st, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["terms"].as_array().unwrap().len(), 3, "{list}");
    assert_eq!(list["truncated"], false);

    // `q` substring-matches name OR slug, case-insensitively: "ru" matches Rust AND
    // Ruby, not Python.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=RU",
        &ed,
        None,
    )
    .await;
    let names: Vec<String> = list["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"Rust".to_owned()) && names.contains(&"Ruby".to_owned()));

    // An explicit `limit` bounds the (name-asc) result and sets `truncated`.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&limit=1",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list["truncated"], true, "{list}");

    // A `limit` at or above the true count never reports truncation.
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&limit=3",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap().len(), 3);
    assert_eq!(list["truncated"], false);
}

/// SF2 "slug-truth": `q` also matches a QUERY's OWN slugified form against the
/// stored slug, not just a plain lowercased substring — so a case/space variant
/// of an existing term's name still resolves it. Caught live: the admin tag
/// combobox's suggestion fetch for "Sea Glass" (a space) returned nothing for
/// the stored "sea-glass" (a hyphen) before this fix, even though "Sea-Glass"
/// (a hyphen) already matched via the plain substring check alone.
#[tokio::test]
async fn term_list_q_matches_a_slugified_space_or_case_variant() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let tax_id = seed_taxonomy(&store, "tag", false, true).await;
    seed_term(&store, tax_id, "sea-glass", "sea-glass", None).await;
    let ed = login_cookie(&state, "ed").await;

    // A SPACE where the stored slug has a hyphen: no plain substring match
    // exists (a space never appears in a stored slug), only the slugified
    // comparison finds it.
    let (st, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=Sea%20Glass",
        &ed,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let names: Vec<String> = list["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, vec!["sea-glass".to_owned()], "{list}");

    // A pure case variant already worked via the plain lowercased substring
    // check — stays true with the slug check ALSO present (not exclusive-or).
    let (_, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=SEA-GLASS",
        &ed,
        None,
    )
    .await;
    assert_eq!(list["terms"].as_array().unwrap().len(), 1, "{list}");

    // A query that slugifies to nothing (all symbols) must not panic — it
    // just means the slug half of the check never fires, and the plain
    // substring check (also empty here) legitimately finds nothing.
    let (st, list) = do_json(
        &state,
        "GET",
        "/admin/api/terms?taxonomy=tag&q=%21%21%21",
        &ed,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["terms"].as_array().unwrap().len(), 0, "{list}");
}

/// SF12: a TermEditor form's `expected_rev` must match the term's CURRENT rev or
/// the whole write is refused (409) — the lost-update guard that stops a stale
/// form from silently reverting a rename/re-parent that happened elsewhere.
#[tokio::test]
async fn term_update_refuses_a_stale_expected_rev() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    seed_taxonomy(&store, "tag", false, true).await;
    let ed = login_cookie(&state, "ed").await;

    let (st, created) = do_json(
        &state,
        "POST",
        "/admin/api/terms",
        &ed,
        Some(serde_json::json!({"taxonomy": "tag", "name": "Fiction"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    let id = created["id"].as_u64().unwrap();
    // A freshly created term's first real rev — touch_term bumps 0 -> 1.
    assert_eq!(created["rev"], 1, "{created}");

    // The list's own `rev` field agrees with what create echoed (the client's
    // OTHER seed path for a TermEditor form, opened from a list row).
    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    assert_eq!(list["terms"].as_array().unwrap()[0]["rev"], 1, "{list}");

    // A form loaded at rev 1, saved while still at rev 1: succeeds, rev advances.
    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{id}"),
        &ed,
        Some(serde_json::json!({"name": "Fiction (renamed)", "expected_rev": 1})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["rev"], 2, "{updated}");

    // The SAME stale rev (1) again — as if two forms were opened concurrently and
    // the first one's save already landed: refused, 409, the term UNCHANGED.
    let (st, conflict) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{id}"),
        &ed,
        Some(serde_json::json!({"name": "Fiction (stale write)", "expected_rev": 1})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict}");
    let (_, list) = do_json(&state, "GET", "/admin/api/terms?taxonomy=tag", &ed, None).await;
    let row = &list["terms"].as_array().unwrap()[0];
    assert_eq!(
        row["name"], "Fiction (renamed)",
        "a stale-rev save must NOT have applied: {list}"
    );
    assert_eq!(
        row["rev"], 2,
        "a refused write must not advance the rev: {list}"
    );

    // No `expected_rev` at all: today's last-write-wins behavior, unaffected —
    // an older/other client that doesn't send it must keep working.
    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/terms/{id}"),
        &ed,
        Some(serde_json::json!({"name": "Fiction (no precondition)"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["rev"], 3, "{updated}");
}
