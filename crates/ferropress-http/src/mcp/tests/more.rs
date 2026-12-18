//! The read-more break through MCP: an agent sets it in Markdown (a `fp:more` fence) or
//! block-tree JSON, reads it back, and the public page shows its anchor; a second break,
//! or one inside another block, is refused saying why.

use super::*;

#[tokio::test]
async fn an_agent_sets_the_break_and_the_page_shows_its_anchor() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let markdown = "The lead.\n\n```fp:more\nRead the whole story\n```\n\nThe rest.\n";
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Story", "markdown": markdown, "status": "published" }),
    )
    .await["id"]
        .clone();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["content"]["markdown_complete"], true, "{post}");
    assert_eq!(post["content"]["markdown"], markdown.trim_end());
    assert_eq!(
        post["content"]["block_tree"]["blocks"][1]["kind"],
        json!({ "type": "more", "text": "Read the whole story" })
    );

    let (status, html) = public_get(&state, "/story").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        html.contains(
            "<p>The lead.</p><span id=\"more\" class=\"fp-more\"></span><p>The rest.</p>"
        ),
        "{html}"
    );

    // Taking the fence out removes the break.
    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "markdown": "The lead.\n\nThe rest.\n" }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(
        post["content"]["block_tree"]["blocks"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{post}"
    );
}

#[tokio::test]
async fn a_break_a_body_cannot_hold_is_refused_saying_why() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let cases = [
        (
            json!({ "markdown": "A\n\n```fp:more\n```\n\nB\n\n```fp:more\n```\n" }),
            "a body has one read-more break",
        ),
        (
            json!({ "markdown": "- one\n- ```fp:more\n  ```\n" }),
            "at the top level",
        ),
        (
            json!({ "block_tree": { "schema_version": 1, "blocks": [
                { "uid": "01J0000000000000000000MORE",
                  "kind": { "type": "more", "text": "two\nlines" } }
            ] } }),
            "plain text on one line",
        ),
    ];
    for (body, want) in cases {
        let mut args = body.clone();
        args["title"] = json!("Bad");
        let (is_error, answer) = call(&state, &token, "create_post", args).await;
        assert!(is_error, "{body} should have been refused: {answer}");
        let answer = answer["message"].as_str().unwrap_or_default().to_owned();
        assert!(answer.contains(want), "{want} not in {answer}");
    }
}
