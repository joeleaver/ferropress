//! `list_themes`' `this_server`: what the answering instance serves for each theme with a
//! stored lineage (section 4.4): the live revision it loaded, the revision it serves, the
//! fallback, and what it waits for when the live revision can't load yet.

use serde_json::{Value as Json, json};

use super::themes_api::{Site, THEME};
use super::themes_api_redeploy::summary_of;
use super::*;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::{StoredThemes, blob_key};

/// Serve the theme's live revision on this instance, as the regen loop does on the change
/// feed's `ThemeState` change.
pub(crate) async fn serve_live(site: &Site) {
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    LiveThemes::new(stored, site.state.theme.clone())
        .refresh(THEME)
        .await
        .expect("serve the live revision");
}

/// Publish a draft that adds `path` holding `content`; answers the new live revision.
pub(crate) async fn publish_file(site: &Site, path: &str, content: &str) -> u64 {
    let (status, written) = site
        .call(
            "PUT",
            &format!("/admin/api/themes/{THEME}/draft"),
            Some(json!({"draft_version": 0, "files": [{"path": path, "content": content}]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    let version = written["draft_version"].as_u64().unwrap();
    let (status, published) = site.publish(version, "add a file").await;
    assert_eq!(status, StatusCode::OK, "{published}");
    published["number"].as_u64().unwrap()
}

/// Publish a revision adding a stylesheet, then lose its stored bytes, as an instance sees a
/// commit whose writer has not stored them yet (history section 11.8).
pub(crate) async fn publish_without_bytes(site: &Site) -> u64 {
    let path = "assets/css/late.css";
    let number = publish_file(site, path, "body { color: plum; }\n").await;
    let (status, file) = site
        .call(
            "GET",
            &format!("/admin/api/themes/{THEME}/files/{path}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    let sha = file["sha256"].as_str().unwrap();
    site.state
        .blobs
        .delete(&blob_key(sha))
        .await
        .expect("drop the stored bytes");
    number
}

/// What `this_server` says when everything serves: `live`, with `fallback`.
pub(crate) fn serving(live: u64, fallback: Option<u64>) -> Json {
    json!({
        "live": live,
        "served": live,
        "fallback": fallback,
        "fallback_error": null,
        "load_error": null,
        "waiting": null,
    })
}

#[tokio::test]
async fn the_list_says_what_this_server_serves() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (_, themes) = site.call("GET", "/admin/api/themes", None).await;
    assert_eq!(
        themes["themes"][0]["this_server"],
        Json::Null,
        "the built-in has no stored lineage"
    );
    assert_eq!(
        summary_of(&site).await["this_server"],
        Json::Null,
        "nothing of the lineage is loaded on this instance yet"
    );

    serve_live(&site).await;
    assert_eq!(summary_of(&site).await["this_server"], serving(1, None));

    let r2 = publish_file(&site, "assets/css/more.css", "a { color: red; }\n").await;
    serve_live(&site).await;
    assert_eq!(summary_of(&site).await["this_server"], serving(r2, Some(1)));

    // A revision whose bytes are not here: r2 keeps serving, and the list says what is
    // waited for.
    let r3 = publish_without_bytes(&site).await;
    serve_live(&site).await;
    let summary = summary_of(&site).await;
    assert_eq!(summary["live_revision"], r3);
    let this_server = &summary["this_server"];
    assert_eq!(
        (
            &this_server["live"],
            &this_server["served"],
            &this_server["fallback"]
        ),
        (&json!(r2), &json!(r2), &json!(1)),
        "{summary}"
    );
    assert_eq!(
        this_server["waiting"],
        format!("r{r3}: its stored bytes are not here yet; trying again"),
        "{summary}"
    );
}
