//! `fork_theme`, `get_theme_lineage` and a cross-theme `diff_theme` over MCP: the same
//! service as the admin routes (`admin::tests::themes_api_fork`), reached with a token.

use super::themes_refusals::refusal;
use super::*;
use crate::admin::tests::themes_api::{Site, THEME};
use ferropress_render_form::DEFAULT_THEME;

#[tokio::test]
async fn an_agent_forks_the_built_in_and_a_file_theme_and_reads_the_lineage_and_diff() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let state = &site.state;
    let admin = token_for(&site.store, "ada", "administrator").await;

    // The built-in: no revision to name, and the fork's first revision is a fork.
    let built_in = ok(
        state,
        &admin,
        "fork_theme",
        json!({"theme": DEFAULT_THEME, "new_id": "press", "name": "Press"}),
    )
    .await;
    assert_eq!(built_in["id"], "press", "{built_in}");
    assert_eq!(built_in["revision"]["number"], 1, "{built_in}");
    assert_eq!(built_in["revision"]["source"], "fork", "{built_in}");

    // The file theme at its live revision, then a fork of that fork.
    ok(
        state,
        &admin,
        "fork_theme",
        json!({"theme": THEME, "revision": 1, "new_id": "minimal-copy", "name": "Copy"}),
    )
    .await;
    ok(
        state,
        &admin,
        "fork_theme",
        json!({"theme": "minimal-copy", "new_id": "minimal-copy-2", "name": "Copy two"}),
    )
    .await;

    // A taken id is refused on `new_id`, and writes nothing.
    let detail = refusal(
        state,
        &admin,
        "fork_theme",
        json!({"theme": THEME, "new_id": "press", "name": "Again"}),
    )
    .await;
    assert_eq!(detail["error"], "invalid_input", "{detail}");
    assert_eq!(detail["field"], "new_id", "{detail}");

    // Lineage, up from the deepest fork and down from the file theme.
    let up = ok(
        state,
        &admin,
        "get_theme_lineage",
        json!({"theme": "minimal-copy-2"}),
    )
    .await;
    let ancestors: Vec<_> = up["ancestors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["theme"].as_str().unwrap(), a["revision"].as_u64()))
        .collect();
    assert_eq!(
        ancestors,
        [(THEME, Some(1)), ("minimal-copy", Some(1))],
        "{up}"
    );
    let down = ok(state, &admin, "get_theme_lineage", json!({"theme": THEME})).await;
    let descendants: Vec<_> = down["descendants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| (d["theme"].as_str().unwrap(), d["depth"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        descendants,
        [("minimal-copy", 1), ("minimal-copy-2", 2)],
        "{down}"
    );
    let root = ok(
        state,
        &admin,
        "get_theme_lineage",
        json!({"theme": "press"}),
    )
    .await;
    assert_eq!(root["ancestors"][0]["built_in"], true, "{root}");

    // Across themes: the fork's live against its source's r1 differs only in the manifest.
    let diff = ok(
        state,
        &admin,
        "diff_theme",
        json!({"theme": "minimal-copy", "from": format!("{THEME}@1"), "to": "live"}),
    )
    .await;
    let paths: Vec<_> = diff["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["theme.toml"], "{diff}");
}
