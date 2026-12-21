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
async fn only_an_administrator_may_import() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = import_site(dir.path()).await;
    let admin = token_for(&store, "root", "administrator").await;
    // An Administrator's job, which the others try to read.
    let answer = ok(
        &state,
        &admin,
        "import_wordpress",
        json!({ "content": SAMPLE, "dry_run": true }),
    )
    .await;
    let job = done(&state, &admin, answer).await;
    let job_id = job["id"].as_str().unwrap().to_owned();
    let upload_id = job["upload"]["id"].as_str().unwrap().to_owned();

    for role in ["editor", "author", "contributor"] {
        let token = token_for(&store, role, role).await;
        for (tool, args) in [
            ("import_wordpress", json!({ "content": SAMPLE })),
            ("import_wordpress", json!({ "upload_id": upload_id })),
            ("get_import_job", json!({ "job_id": job_id })),
            ("list_import_jobs", json!({})),
        ] {
            let (is_error, answer) = call(&state, &token, tool, args).await;
            assert!(is_error, "{role} {tool}: {answer}");
            assert_eq!(answer["error"], "forbidden", "{role} {tool}: {answer}");
            assert_eq!(
                answer["message"],
                crate::import::ONLY_ADMINISTRATORS,
                "{role} {tool}: {answer}"
            );
        }
    }
    assert_eq!(count(&store, POST_TYPE).await, 0, "nothing was imported");
}

#[tokio::test]
async fn an_import_is_refused_what_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = import_site(dir.path()).await;
    let admin = token_for(&store, "root", "administrator").await;

    // Exactly one source.
    assert_eq!(
        refused(&state, &admin, "import_wordpress", json!({})).await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &admin,
            "import_wordpress",
            json!({ "content": SAMPLE, "upload_id": "x" })
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &admin,
            "import_wordpress",
            json!({ "content": "<rss><channel></channel></rss>" })
        )
        .await,
        "invalid_input"
    );
    assert_eq!(
        refused(
            &state,
            &admin,
            "import_wordpress",
            json!({ "upload_id": "nope" })
        )
        .await,
        "not_found"
    );
}

#[tokio::test]
async fn an_agent_names_the_posts_page() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = import_site(dir.path()).await;
    let admin = token_for(&store, "root", "administrator").await;

    assert_eq!(
        refused(
            &state,
            &admin,
            "import_wordpress",
            json!({ "content": SAMPLE, "posts_page": "/" })
        )
        .await,
        "invalid_input"
    );

    let answer = ok(
        &state,
        &admin,
        "import_wordpress",
        json!({ "content": SAMPLE, "posts_page": "/about/" }),
    )
    .await;
    let job = done(&state, &admin, answer).await;
    assert_eq!(job["posts_page"], "about", "{job}");
    let codes = job["result"]["codes"].as_array().unwrap();
    assert!(codes.iter().any(|c| c["code"] == "posts_page_set"), "{job}");
    // The export's one page, About, is the posts page.
    let pages = store
        .scan(&ferropress_core::value::TypeName::from(
            ferropress_core::PAGE_TYPE,
        ))
        .await
        .unwrap();
    assert_eq!(pages.len(), 1);
    let values = ferropress_serve::load_values(&store).await.unwrap();
    assert_eq!(values["reading.page_for_posts"], json!(pages[0].id.0));
}

#[tokio::test]
async fn an_agent_asks_for_every_unchanged_entry_to_be_converted_again() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = import_site(dir.path()).await;
    let admin = token_for(&store, "root", "administrator").await;
    let answer = ok(
        &state,
        &admin,
        "import_wordpress",
        json!({ "content": SAMPLE }),
    )
    .await;
    let first = done(&state, &admin, answer).await;
    let upload_id = first["upload"]["id"].as_str().unwrap().to_owned();

    // A dry run predicts it, then the run does it.
    for dry_run in [true, false] {
        let answer = ok(
            &state,
            &admin,
            "import_wordpress",
            json!({ "upload_id": upload_id, "reconvert": true, "dry_run": dry_run }),
        )
        .await;
        let job = done(&state, &admin, answer).await;
        assert_eq!(job["reconvert"], true, "{job}");
        assert_eq!(job["result"]["wrote"], !dry_run, "{job}");
        let codes = job["result"]["codes"].as_array().unwrap();
        assert!(codes.iter().any(|c| c["code"] == "reconverted"), "{job}");
    }
}

/// The old site is gone: the agent sends its uploads folder, in parts and whole.
#[tokio::test]
async fn an_agent_sends_the_uploads_of_a_dead_site() {
    use crate::admin::tests::import_archives::{BOTH, uploads_zip};

    let dir = tempfile::tempdir().unwrap();
    let (store, mut state, _) = site(dir.path()).await;
    state.imports = ImportJobs::with_dead_site(dir.path().join("spool"));
    let admin = token_for(&store, "root", "administrator").await;
    let editor = token_for(&store, "ed", "editor").await;
    let zip = uploads_zip(&BOTH);
    let add = "add_import_archive";

    // In one call.
    let whole = json!({ "data_base64": STANDARD.encode(&zip), "file_name": "uploads.zip" });
    let answer = ok(&state, &admin, add, whole.clone()).await;
    assert_eq!(answer["archive"]["ready"], true, "{answer}");
    assert_eq!(answer["archive"]["files"], 2);
    let first = answer["archive"]["id"].clone();

    // In parts; it replaces the first.
    let answer = ok(&state, &admin, add, json!({ "size": zip.len() })).await;
    let id = answer["archive"]["id"].clone();
    for (from, to) in [(0, 100), (100, zip.len())] {
        let args = json!({
            "archive_id": id, "offset": from, "data_base64": STANDARD.encode(&zip[from..to])
        });
        let answer = ok(&state, &admin, add, args).await;
        assert_eq!(answer["archive"]["received"], to, "{answer}");
        assert_eq!(answer["archive"]["ready"], to == zip.len());
    }
    for (args, code) in [
        (json!({}), "invalid_input"),
        (json!({ "archive_id": id, "offset": 0 }), "invalid_input"),
        (
            json!({ "archive_id": id, "data_base64": "AA==" }),
            "invalid_input",
        ),
        (
            json!({ "offset": 5, "data_base64": "AA==" }),
            "invalid_input",
        ),
        (json!({ "size": 5_000_000_000_u64 }), "invalid_input"),
        (
            json!({ "archive_id": first, "offset": 0, "data_base64": "AA==" }),
            "not_found",
        ),
    ] {
        assert_eq!(
            refused(&state, &admin, add, args.clone()).await,
            code,
            "{args}"
        );
    }
    for (tool, args) in [
        (add, whole.clone()),
        ("delete_import_archive", json!({ "archive_id": id })),
    ] {
        assert_eq!(refused(&state, &editor, tool, args).await, "forbidden");
    }

    let answer = ok(
        &state,
        &admin,
        "import_wordpress",
        json!({ "content": SAMPLE, "uploads_archive_id": id }),
    )
    .await;
    let job = done(&state, &admin, answer).await;
    assert_eq!(job["result"]["tally"]["media"]["created"], 2, "{job}");
    assert_eq!(state.imports.archives_held(), 0);

    let answer = ok(&state, &admin, add, whole).await;
    let id = answer["archive"]["id"].clone();
    let gone = json!({ "archive_id": id });
    ok(&state, &admin, "delete_import_archive", gone.clone()).await;
    assert_eq!(
        refused(&state, &admin, "delete_import_archive", gone).await,
        "not_found"
    );
}
