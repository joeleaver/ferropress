//! Controlling imports over MCP: a start on a busy site answers the running job, which
//! cancel_import_job stops.

use std::time::Duration;

use super::*;
use crate::admin::tests::import_apply::{SAMPLE, count, site};
use crate::import::Importer;
use crate::import::jobs::{FindingsQuery, ImportJobs, StartImport};
use ferropress_core::POST_TYPE;

#[tokio::test]
async fn a_busy_site_answers_the_running_job_which_an_agent_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let (store, mut state, who) = site(dir.path()).await;
    state.imports = ImportJobs::with_stalled_media();
    let agent = token_for(&store, "agent", "administrator").await;

    // An import started in the admin, stalled downloading its first image.
    let importer = Importer::authorize(&who).unwrap();
    let up = state
        .imports
        .upload(&importer, "blog.xml", SAMPLE.as_bytes().to_vec())
        .await
        .unwrap();
    let job = state
        .imports
        .start(
            &state,
            &importer,
            StartImport {
                upload_id: up.id,
                dry_run: false,
                overwrite: false,
                reconvert: false,
                fetch_external_images: false,
                author_role: None,
                posts_page: None,
                uploads_archive_id: None,
            },
        )
        .unwrap();
    let id = job.id.clone();
    loop {
        let now = state
            .imports
            .get(&importer, &id, &FindingsQuery::default(), Duration::ZERO)
            .await
            .unwrap();
        if now.progress.step == "media" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // The agent's import is refused with the running one, and its own upload kept.
    let (is_error, answer) = call(
        &state,
        &agent,
        "import_wordpress",
        json!({ "content": SAMPLE, "dry_run": true }),
    )
    .await;
    assert!(is_error, "{answer}");
    assert_eq!(answer["error"], "conflict", "{answer}");
    assert_eq!(answer["running_job"]["id"], id.as_str(), "{answer}");
    assert_eq!(answer["running_job"]["started_by"], "admin");
    assert_eq!(answer["running_job"]["upload"]["name"], "blog.xml");
    assert!(answer["upload_id"].is_string(), "{answer}");
    let message = answer["message"].as_str().unwrap();
    assert!(
        message.contains("admin's import of blog.xml") && message.contains("cancel"),
        "{message}"
    );

    // It cancels it, and the answer is the stopped job.
    let stopped = ok(&state, &agent, "cancel_import_job", json!({ "job_id": id })).await;
    let stopped = &stopped["job"];
    assert_eq!(stopped["status"], "cancelled", "{stopped}");
    assert_eq!(stopped["cancelled_by"], "agent");
    assert!(
        stopped["result"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "import_cancelled"),
        "{stopped}"
    );
    assert_eq!(count(&store, POST_TYPE).await, 0);

    // Ended: a second cancel is a conflict; an unknown job is not found.
    assert_eq!(
        refused(&state, &agent, "cancel_import_job", json!({ "job_id": id })).await,
        "conflict"
    );
    assert_eq!(
        refused(
            &state,
            &agent,
            "cancel_import_job",
            json!({ "job_id": "nope" })
        )
        .await,
        "not_found"
    );
    // Only Administrators may cancel.
    let editor = token_for(&store, "ed", "editor").await;
    assert_eq!(
        refused(
            &state,
            &editor,
            "cancel_import_job",
            json!({ "job_id": id })
        )
        .await,
        "forbidden"
    );
}
