//! The publisher's contract: a Scheduled entry goes live at its date and not before,
//! an edit that unschedules or re-dates it is honoured, and a restart publishes what
//! fell due while the server was down and re-arms the rest. Time is a
//! [`ManualTime`]; nothing sleeps.

use std::path::Path;
use std::sync::Arc;

use ferropress_core::publish::PUBLISHED_AT;
use ferropress_core::status::Status;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_store_embedded::EmbeddedStore;

use super::{Fired, ManualScheduler, Recovery, ScheduledPublisher};
use crate::{Clock, ManualTime};

const T0: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;

struct Rig {
    store: Arc<dyn RhypeStore>,
    time: ManualTime,
    scheduler: ManualScheduler,
    publisher: Arc<ScheduledPublisher>,
}

fn rig(dir: &Path) -> Rig {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open(dir.join("db")).expect("open embedded store"));
    restarted(store)
}

/// A fresh publisher + scheduler over `store`, as a server restart builds them.
fn restarted(store: Arc<dyn RhypeStore>) -> Rig {
    let time = ManualTime::at(T0);
    let scheduler = ManualScheduler::new();
    let publisher = ScheduledPublisher::new(
        Arc::clone(&store),
        Arc::new(scheduler.clone()),
        Clock::manual(&time),
    );
    Rig {
        store,
        time,
        scheduler,
        publisher,
    }
}

async fn seed(store: &Arc<dyn RhypeStore>, ty: &str, status: Status, at: Option<i64>) -> ObjectId {
    let mut fields = FieldMap::new();
    let slug = format!("entry-{}", rand_suffix());
    if ty == PAGE_TYPE {
        fields.insert("path".to_owned(), Value::String(slug.clone()));
    }
    fields.insert("slug".to_owned(), Value::String(slug));
    fields.insert("title".to_owned(), Value::String("T".to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    if let Some(at) = at {
        fields.insert(PUBLISHED_AT.to_owned(), Value::DateTime(at));
    }
    store
        .create(&TypeName::from(ty), fields)
        .await
        .expect("seed entry")
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::SeqCst)
}

async fn status_of(store: &Arc<dyn RhypeStore>, ty: &str, id: ObjectId) -> String {
    match store
        .get(&TypeName::from(ty), id)
        .await
        .expect("get")
        .get("status")
    {
        Some(Value::String(s)) => s.clone(),
        other => panic!("no status: {other:?}"),
    }
}

async fn set_fields(store: &Arc<dyn RhypeStore>, id: ObjectId, status: Status, at: i64) {
    let mut patch = FieldMap::new();
    patch.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    patch.insert(PUBLISHED_AT.to_owned(), Value::DateTime(at));
    store
        .update(&TypeName::from(POST_TYPE), id, patch)
        .await
        .expect("update");
}

#[tokio::test]
async fn a_scheduled_post_publishes_at_its_date_and_not_before() {
    let tmp = tempfile::tempdir().unwrap();
    let r = rig(tmp.path());
    let id = seed(&r.store, POST_TYPE, Status::Scheduled, Some(T0 + HOUR)).await;
    r.publisher
        .sync(POST_TYPE, id, Status::Scheduled, Some(T0 + HOUR))
        .await
        .unwrap();
    assert_eq!(r.scheduler.pending(), vec![T0 + HOUR], "armed for its date");

    r.time.set(T0 + HOUR - 1);
    assert_eq!(r.scheduler.run_due(T0 + HOUR - 1).await, 0);
    assert_eq!(status_of(&r.store, POST_TYPE, id).await, "scheduled");

    r.time.set(T0 + HOUR);
    assert_eq!(r.scheduler.run_due(T0 + HOUR).await, 1);
    assert_eq!(status_of(&r.store, POST_TYPE, id).await, "published");
    assert!(r.scheduler.pending().is_empty());
}

#[tokio::test]
async fn re_dating_replaces_the_timer_and_unscheduling_cancels_it() {
    let tmp = tempfile::tempdir().unwrap();
    let r = rig(tmp.path());
    let id = seed(&r.store, POST_TYPE, Status::Scheduled, Some(T0 + HOUR)).await;
    r.publisher
        .sync(POST_TYPE, id, Status::Scheduled, Some(T0 + HOUR))
        .await
        .unwrap();

    // Moved a day later: one timer, at the new date.
    set_fields(&r.store, id, Status::Scheduled, T0 + 24 * HOUR).await;
    r.publisher
        .sync(POST_TYPE, id, Status::Scheduled, Some(T0 + 24 * HOUR))
        .await
        .unwrap();
    assert_eq!(r.scheduler.pending(), vec![T0 + 24 * HOUR]);

    // Back to draft: no timer left, and the old date passing publishes nothing.
    set_fields(&r.store, id, Status::Draft, T0 + 24 * HOUR).await;
    r.publisher
        .sync(POST_TYPE, id, Status::Draft, Some(T0 + 24 * HOUR))
        .await
        .unwrap();
    assert!(r.scheduler.pending().is_empty());
    assert_eq!(status_of(&r.store, POST_TYPE, id).await, "draft");
}

#[tokio::test]
async fn an_early_or_stale_firing_re_arms_or_does_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let r = rig(tmp.path());
    let id = seed(&r.store, POST_TYPE, Status::Scheduled, Some(T0 + HOUR)).await;
    // A timer that woke before the stored date (or a date moved later behind it).
    assert_eq!(
        r.publisher.fire(POST_TYPE, id).await.unwrap(),
        Fired::Rearmed(T0 + HOUR)
    );
    assert_eq!(status_of(&r.store, POST_TYPE, id).await, "scheduled");
    assert_eq!(r.scheduler.pending(), vec![T0 + HOUR]);

    // Published by hand meanwhile: the firing leaves it be.
    set_fields(&r.store, id, Status::Published, T0 + HOUR).await;
    r.time.set(T0 + HOUR);
    assert_eq!(
        r.publisher.fire(POST_TYPE, id).await.unwrap(),
        Fired::NotScheduled
    );
    r.store
        .delete(&TypeName::from(POST_TYPE), id)
        .await
        .unwrap();
    assert_eq!(r.publisher.fire(POST_TYPE, id).await.unwrap(), Fired::Gone);
}

#[tokio::test]
async fn a_restart_publishes_what_fell_due_and_re_arms_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let before = rig(tmp.path());
    let due_post = seed(&before.store, POST_TYPE, Status::Scheduled, Some(T0 - HOUR)).await;
    let due_page = seed(&before.store, PAGE_TYPE, Status::Scheduled, Some(T0)).await;
    let later = seed(&before.store, POST_TYPE, Status::Scheduled, Some(T0 + HOUR)).await;
    let undated = seed(&before.store, POST_TYPE, Status::Scheduled, None).await;
    let draft = seed(&before.store, POST_TYPE, Status::Draft, Some(T0 - HOUR)).await;

    // The server comes back up: the old timers are gone with the old process.
    let after = restarted(Arc::clone(&before.store));
    drop(before);
    let report = after.publisher.recover().await.unwrap();
    assert_eq!(
        report,
        Recovery {
            published: 2,
            armed: 1,
            undated: 1
        }
    );
    assert_eq!(
        status_of(&after.store, POST_TYPE, due_post).await,
        "published"
    );
    assert_eq!(
        status_of(&after.store, PAGE_TYPE, due_page).await,
        "published"
    );
    assert_eq!(status_of(&after.store, POST_TYPE, later).await, "scheduled");
    assert_eq!(
        status_of(&after.store, POST_TYPE, undated).await,
        "scheduled"
    );
    assert_eq!(status_of(&after.store, POST_TYPE, draft).await, "draft");

    // The re-armed one still goes live on time.
    assert_eq!(after.scheduler.pending(), vec![T0 + HOUR]);
    after.time.set(T0 + HOUR);
    assert_eq!(after.scheduler.run_due(T0 + HOUR).await, 1);
    assert_eq!(status_of(&after.store, POST_TYPE, later).await, "published");
}
