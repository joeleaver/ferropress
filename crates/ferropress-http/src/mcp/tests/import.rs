//! WordPress import over MCP: a dry run on inline content, the import on the upload it
//! answered, a re-run that changes nothing, the job read back and listed, refusals.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::*;
use crate::admin::tests::import_apply::{SAMPLE, count, site};
use crate::admin::tests::media::tiny_png;
use crate::import::jobs::ImportJobs;
use ferropress_core::POST_TYPE;

async fn import_site(dir: &std::path::Path) -> (Arc<dyn RhypeStore>, AppState) {
    let (store, mut state, _) = site(dir).await;
    state.imports = ImportJobs::with_media(tiny_png());
    (store, state)
}

/// The job an answer carries, once done (it waits for jobs as long as they take).
async fn done(state: &AppState, token: &str, answer: Value) -> Value {
    let mut job = answer["job"].clone();
    while job["status"] == "running" {
        let id = job["id"].as_str().unwrap().to_owned();
        job = ok(state, token, "get_import_job", json!({ "job_id": id })).await["job"].clone();
    }
    assert_eq!(job["status"], "done", "{job}");
    job
}

#[tokio::test]
async fn an_agent_dry_runs_imports_and_reruns_an_export() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = import_site(dir.path()).await;
    let admin = token_for(&store, "root", "administrator").await;

    let answer = ok(
        &state,
        &admin,
        "import_wordpress",
        json!({ "content": SAMPLE, "dry_run": true, "file_name": "blog.xml" }),
    )
    .await;
    let dry = done(&state, &admin, answer).await;
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["upload"]["name"], "blog.xml");
    assert_eq!(dry["result"]["tally"]["post"]["created"], 5, "{dry}");
    assert_eq!(dry["result"]["wrote"], false);
    assert!(dry["result"]["findings"].as_array().unwrap().len() <= 50);
    assert_eq!(count(&store, POST_TYPE).await, 0);
    let upload_id = dry["upload"]["id"].as_str().unwrap().to_owned();

    let answer = ok(
        &state,
        &admin,
        "import_wordpress",
        json!({ "upload_id": upload_id, "findings_limit": 3 }),
    )
    .await;
    let job = done(&state, &admin, answer).await;
    assert_eq!(job["result"]["wrote"], true);
    assert_eq!(job["result"]["tally"]["media"]["created"], 2, "{job}");
    assert!(job["result"]["findings"].as_array().unwrap().len() <= 3);
    assert_eq!(count(&store, POST_TYPE).await, 5);

    // The same file again, as base64: nothing changes.
    let answer = ok(
        &state,
        &admin,
        "import_wordpress",
        json!({ "content_base64": STANDARD.encode(SAMPLE) }),
    )
    .await;
    let again = done(&state, &admin, answer).await;
    assert_eq!(again["result"]["wrote"], false, "{again}");

    // Read back: notes only, paged.
    let id = job["id"].as_str().unwrap();
    let notes = ok(
        &state,
        &admin,
        "get_import_job",
        json!({ "job_id": id, "level": "note", "findings_offset": 1, "findings_limit": 2 }),
    )
    .await;
    let result = &notes["job"]["result"];
    assert_eq!(result["findings_offset"], 1);
    assert_eq!(result["findings_total"], result["notes"]);
    assert!(
        result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["level"] == "note")
    );
    let listed = ok(&state, &admin, "list_import_jobs", json!({})).await;
    assert_eq!(listed["jobs"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn an_import_is_refused_what_it_may_not_do() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = import_site(dir.path()).await;
    let helper = token_for(&store, "helper", "contributor").await;
    let writer = token_for(&store, "writer", "author").await;

    let refusal = refused(
        &state,
        &helper,
        "import_wordpress",
        json!({ "content": SAMPLE }),
    )
    .await;
    assert_eq!(refusal, "forbidden");
    assert_eq!(
        refused(&state, &helper, "list_import_jobs", json!({})).await,
        "forbidden"
    );
    // Exactly one source.
    assert_eq!(
        refused(&state, &writer, "import_wordpress", json!({})).await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &writer,
            "import_wordpress",
            json!({ "content": SAMPLE, "upload_id": "x" })
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &writer,
            "import_wordpress",
            json!({ "content": "<rss><channel></channel></rss>" })
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &writer,
            "import_wordpress",
            json!({ "upload_id": "nope" })
        )
        .await,
        "not_found"
    );

    // An author's import stops before writing, and says why; skipping imports the rest.
    let answer = ok(
        &state,
        &writer,
        "import_wordpress",
        json!({ "content": SAMPLE }),
    )
    .await;
    let stopped = done(&state, &writer, answer).await;
    assert_eq!(stopped["result"]["stopped"], true, "{stopped}");
    assert!(
        stopped["result"]["not_permitted"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["capability"] == "manage_users")
    );
    assert_eq!(count(&store, POST_TYPE).await, 0);
    let upload_id = stopped["upload"]["id"].as_str().unwrap();
    let answer = ok(
        &state,
        &writer,
        "import_wordpress",
        json!({ "upload_id": upload_id, "skip_not_permitted": true }),
    )
    .await;
    let rest = done(&state, &writer, answer).await;
    assert_eq!(rest["result"]["stopped"], false);
    assert_eq!(count(&store, POST_TYPE).await, 5);
}
