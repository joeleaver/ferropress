//! The fallback engine (section 4.4): a request the live templates fail to render is
//! rendered with the previous revision, counted, and reported to the store, and the report
//! never costs a concurrent publish its guard.

use super::*;
use crate::themes::stored::RuntimeFailures;
use crate::themes::stored::tests::{CSS, START_CSS};

/// The fixture's `path` with `line` inserted after its `{% block main %}`.
fn with_line(path: &str, line: &str) -> String {
    let original = String::from_utf8(
        theme_files(THEME)
            .get(path)
            .expect("the theme has the template")
            .to_vec(),
    )
    .expect("a UTF-8 template");
    let marker = "{% block main %}\n";
    assert!(original.contains(marker), "{path} has a main block");
    original.replacen(marker, &format!("{marker}{line}\n"), 1)
}

/// A post template that fails at runtime only for a post titled "Boom" (calling a string),
/// so the validation gate, which renders sample content, passes it.
fn failing_single() -> String {
    with_line(
        "single.html",
        r#"{% if title == "Boom" %}{{ title() }}{% endif %}"#,
    )
}

/// A not-found template that fails at runtime only at `/missing-boom`.
fn failing_not_found() -> String {
    with_line(
        "404.html",
        r#"{% if path == "/missing-boom" %}{{ path() }}{% endif %}"#,
    )
}

/// What waits in `instance`'s failure log for [`THEME`].
fn pending(instance: &Instance) -> RuntimeFailures {
    instance
        .handle
        .failure_log()
        .pending(THEME)
        .expect("a failure is waiting to be reported")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_live_template_that_fails_at_runtime_falls_back_to_the_previous_revision() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let r1_version = css_version(&a.html(&h, "/").await);

    publish(
        &h,
        &[
            ("single.html", &failing_single()),
            ("404.html", &failing_not_found()),
            (CSS, "body { color: red; }\n"),
        ],
        "Boom",
    )
    .await;
    assert_eq!(a.wait_serving(2, Some(2)).await.fallback, Some(1));
    let rev = h.state(THEME).await.rev;
    seed_post(&h.store, "calm", "Calm").await;
    seed_post(&h.store, "boom", "Boom").await;

    // A page r2 renders is r2's, linking r2's assets, and counts nothing.
    let calm = a.html(&h, "/calm").await;
    let r2_version = css_version(&calm);
    assert_ne!(r2_version, r1_version);
    assert!(a.handle.failure_log().pending(THEME).is_none());

    // The page r2 fails is rendered by r1, linking r1's assets, which stay current.
    let boom = a.html(&h, "/boom").await;
    assert!(
        boom.contains("<h1>Boom</h1>"),
        "the fallback renders the post"
    );
    assert_eq!(css_version(&boom), r1_version);
    assert_eq!(css_at(&a, &r1_version), (START_CSS.to_vec(), true));
    assert_eq!(
        css_at(&a, &r2_version),
        (b"body { color: red; }\n".to_vec(), true)
    );
    let failed = pending(&a);
    assert_eq!(
        (
            failed.revision,
            failed.fallback,
            failed.count,
            failed.last_path.as_str()
        ),
        (2, 1, 1, "/boom")
    );
    assert!(
        failed.last_error.contains("callable"),
        "the template's own error is kept: {}",
        failed.last_error
    );

    // The not-found page falls back the same way.
    let missing = a.not_found(&h, "/missing-boom").await;
    assert!(
        missing.contains("Nothing is published at <code>") && missing.contains("missing-boom"),
        "the fallback renders the theme's not-found page: {missing}"
    );
    let failed = pending(&a);
    assert_eq!(
        (failed.count, failed.last_path.as_str()),
        (2, "/missing-boom")
    );

    // The reporter writes the counts to the theme's state for the admin, leaving `rev` (the
    // publish guard) alone.
    let reporter = tokio::spawn({
        let live = a.live.clone();
        async move { live.report_failures().await }
    });
    let state = wait_until("the failures are reported", || async {
        let state = h.state(THEME).await;
        state.runtime_failures.is_some().then_some(state)
    })
    .await;
    reporter.abort();
    let reported = RuntimeFailures::from_json(state.runtime_failures.as_ref().expect("reported"))
        .expect("a report");
    assert_eq!(
        (reported.revision, reported.fallback, reported.count),
        (2, 1, 2)
    );
    assert_eq!(reported.last_path, "/missing-boom");
    assert_eq!((state.rev, state.failures_rev), (rev, 1));
    assert!(a.handle.failure_log().pending(THEME).is_none());
}

/// A report for `revision` with `count` failures.
fn report(revision: u64, count: u64) -> RuntimeFailures {
    RuntimeFailures {
        revision,
        fallback: revision - 1,
        count,
        last_path: format!("/r{revision}"),
        last_error: "boom".to_owned(),
        last_at: 1,
    }
}

/// The reported runtime failures of [`THEME`] in the store.
async fn reported(h: &Harness) -> Option<RuntimeFailures> {
    let state = h.state(THEME).await;
    RuntimeFailures::from_json(state.runtime_failures.as_ref()?)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failure_report_never_costs_a_publish_its_guard() {
    let h = started().await;
    publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    // A publish read the state here, and is still running its gate.
    let read = h.state(THEME).await;

    h.themes
        .record_runtime_failures(THEME, &report(2, 3))
        .await
        .expect("report");
    // Instances reporting at once: each lands, by its own guard.
    let (one, other) = (report(2, 1), report(2, 1));
    let (x, y) = tokio::join!(
        h.themes.record_runtime_failures(THEME, &one),
        h.themes.record_runtime_failures(THEME, &other),
    );
    x.expect("report");
    y.expect("report");
    let state = h.state(THEME).await;
    assert_eq!(
        reported(&h).await.map(|r| r.count),
        Some(5),
        "counts add up"
    );
    assert_eq!(
        (state.rev, state.failures_rev),
        (read.rev, read.failures_rev + 3)
    );

    // The publish that read the state before the reports still commits.
    let files = files_with(&[(CSS, b"body { color: blue; }\n")]);
    let tree = Tree::of_files(&files);
    let bytes = tree
        .iter()
        .map(|(path, e)| (e.sha256.clone(), files.get(path).expect("file").to_vec()))
        .collect();
    let r3 = h
        .themes
        .commit_revision(
            &read,
            tree,
            RevisionMeta::system(Source::Deploy, &read.newest_base, "after the reports"),
            StateChange::default(),
            None,
            &bytes,
        )
        .await
        .expect("a failure report does not move the publish guard");
    assert_eq!(r3.number, 3);

    // A late report about r2, now that r3 is live, is dropped: it would mislabel r3.
    let before = h.state(THEME).await;
    h.themes
        .record_runtime_failures(THEME, &report(2, 7))
        .await
        .expect("report");
    let after = h.state(THEME).await;
    assert_eq!(after.failures_rev, before.failures_rev);
    assert_eq!(
        reported(&h).await.map(|r| (r.revision, r.count)),
        Some((2, 5))
    );

    // A report about r3 replaces the one about r2.
    h.themes
        .record_runtime_failures(THEME, &report(3, 1))
        .await
        .expect("report");
    assert_eq!(
        reported(&h).await.map(|r| (r.revision, r.count)),
        Some((3, 1))
    );
}

/// A publish that commits while a report about the revision it replaces is being written
/// makes that report drop: the report's write is guarded on `live` too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_report_raced_by_a_publish_is_dropped() {
    let h = started().await;
    publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    h.themes
        .record_runtime_failures(THEME, &report(2, 1))
        .await
        .expect("report");

    let mut held = h.interposer.hold_next_transaction();
    let late = tokio::spawn({
        let themes = h.themes.clone();
        async move { themes.record_runtime_failures(THEME, &report(2, 9)).await }
    });
    held.reached().await;
    // r3 commits between the report's read (live = r2) and its write.
    let read = h.state(THEME).await;
    let files = files_with(&[(CSS, b"body { color: blue; }\n")]);
    let tree = Tree::of_files(&files);
    let bytes = tree
        .iter()
        .map(|(path, e)| (e.sha256.clone(), files.get(path).expect("file").to_vec()))
        .collect();
    h.direct()
        .commit_revision(
            &read,
            tree,
            RevisionMeta::system(Source::Deploy, &read.newest_base, "r3"),
            StateChange::default(),
            None,
            &bytes,
        )
        .await
        .expect("commit r3");
    held.resume();
    late.await.expect("the report task").expect("report");
    assert_eq!(
        reported(&h).await.map(|r| (r.revision, r.count)),
        Some((2, 1)),
        "the late r2 report did not land on r3's state"
    );
}

/// A state row with no `failures_rev` (written before the field existed) still takes a
/// report, and the report still leaves `rev` alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_state_without_failures_rev_takes_a_report() {
    let h = started().await;
    let state = h.state(THEME).await;
    h.store
        .update(
            &"ThemeState".into(),
            state.id,
            ferropress_core::value::FieldMap::from([(
                "failures_rev".to_owned(),
                ferropress_core::value::Value::Null,
            )]),
        )
        .await
        .expect("unset failures_rev");
    h.themes
        .record_runtime_failures(THEME, &report(1, 2))
        .await
        .expect("the report lands");
    let after = h.state(THEME).await;
    assert_eq!((after.rev, after.failures_rev), (state.rev, 1));
    assert_eq!(reported(&h).await.map(|r| r.count), Some(2));
}
