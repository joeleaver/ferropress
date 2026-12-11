//! What an instance does while the server fails to check a revision it should serve (every
//! smoke render stalls: a zero wall-clock limit): it says what it waits for, keeps trying
//! for as long as the host fails, and serves the revision once the host recovers. This holds
//! for the live revision's fallback as much as for the live revision.

use std::sync::atomic::Ordering;

use super::*;
use crate::themes::live::retry::RetrySchedule;
use crate::themes::stored::tests::CSS;

/// Limits under which every smoke render stalls.
fn stalling() -> ferropress_theme::SandboxLimits {
    ferropress_theme::SandboxLimits {
        render_wall_time: Duration::ZERO,
        ..ferropress_theme::SandboxLimits::default()
    }
}

/// While the server fails to check the live revision, the status shows the revision kept
/// serving and says what it waits for, charging no load error to the new revision. The
/// instance keeps trying after the first attempts are spent, and serves the revision once
/// the host recovers, without another change to the state.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revision_the_host_stalls_past_the_first_retries_is_served_once_it_recovers() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let r1_home = a.html(&h, "/").await;
    let first = vec![Duration::from_millis(10)];
    a.live.set_retry_schedule(RetrySchedule {
        steps: first.clone(),
        then: Duration::from_millis(10),
    });

    a.live.set_load_limits(stalling());
    commit_tree(&h, &files_with(&[(CSS, b"body { color: teal; }\n")]), &[]).await;
    a.live.refresh(THEME).await.expect("refresh");
    let status = a.status().expect("a lineage");
    assert_eq!(
        (
            status.live,
            status.served,
            status.fallback,
            &status.load_error
        ),
        (1, Some(1), None, &None),
        "r1 stays served, with no load error charged to r2"
    );
    let waiting = status.waiting.expect("the status says r2 is waited for");
    assert!(
        waiting.starts_with("r2: ") && waiting.contains("the server failed to check it"),
        "{waiting}"
    );
    assert_eq!(a.html(&h, "/").await, r1_home);

    // Past the first attempts, the instance still tries again.
    wait_until("retries run past the first attempts", || async {
        (a.live.retries_run.load(Ordering::SeqCst) > first.len() + 1).then_some(())
    })
    .await;
    assert_eq!(a.status().map(|s| (s.live, s.served)), Some((1, Some(1))));

    a.live
        .set_load_limits(ferropress_theme::SandboxLimits::default());
    let status = a.wait_serving(2, Some(2)).await;
    assert_eq!(
        (status.fallback, status.load_error, status.waiting),
        (Some(1), None, None)
    );
    assert_ne!(a.html(&h, "/").await, r1_home);
}

/// A live revision whose parent the server fails to check serves without a fallback, and the
/// status says the fallback is waited for. Once the host recovers, the fallback is loaded,
/// without another change to the state.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fallback_the_host_stalls_is_loaded_once_it_recovers() {
    let h = started().await;
    let image = Image::new();
    let a = Instance::start(&h, &image.path()).await;
    let r1_home = a.html(&h, "/").await;
    publish(&h, &[(CSS, "body { color: red; }\n")], "Red").await;
    a.wait_serving(2, Some(2)).await;

    a.live.set_load_limits(stalling());
    // r3 is exactly the folder, so it serves from the folder's sources with no smoke render;
    // its parent r2 must be smoke-rendered, which stalls.
    commit_tree(&h, &files_with(&[]), &[]).await;
    let status = a.wait_serving(3, Some(3)).await;
    assert_eq!((status.fallback, &status.load_error), (None, &None));
    let waiting = status
        .waiting
        .expect("the status says the fallback is waited for");
    assert!(
        waiting.starts_with("r2 (the fallback): ")
            && waiting.contains("the server failed to check it"),
        "{waiting}"
    );
    assert_eq!(a.html(&h, "/").await, r1_home, "r3 serves meanwhile");

    a.live
        .set_load_limits(ferropress_theme::SandboxLimits::default());
    let status = wait_until("the fallback is loaded", || async {
        a.status().filter(|s| s.fallback.is_some())
    })
    .await;
    assert_eq!(
        status,
        LiveStatus {
            live: 3,
            served: Some(3),
            fallback: Some(2),
            fallback_error: None,
            load_error: None,
            waiting: None,
        }
    );
    assert_eq!(a.html(&h, "/").await, r1_home);
}
