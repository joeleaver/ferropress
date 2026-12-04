//! Guarded multi-row write transactions (`RhypeStore::transaction`): all or
//! nothing, guards decided at commit, a guard on a missing row, racing
//! writers of which exactly one wins, and revision numbers that stay dense
//! under concurrent writers (`docs/design/theme-editing-history.md`, 11.3).
//!
//! The cases use `Setting` (a `@unique` `key`, a String `value`) as the rows
//! being guarded and as unique "revision" keys, and `Media.byte_size` (a u64)
//! as a `rev` counter.

use std::collections::BTreeSet;

use futures_util::future::join_all;

use ferropress_core::error::CoreError;
use ferropress_core::query::{ChangeKind, Compare, FeedEvent, FilterSpec, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Guard, GuardValue, Transaction};
use ferropress_core::value::{ObjectId, TypeName, Value};

use crate::{fields, next_event, s};

const SETTING: &str = "Setting";
const MEDIA: &str = "Media";

fn setting() -> TypeName {
    TypeName::from(SETTING)
}

async fn new_setting(store: &dyn RhypeStore, key: &str, value: &str) -> ObjectId {
    store
        .create(&setting(), fields([("key", s(key)), ("value", s(value))]))
        .await
        .expect("create setting")
}

/// The `value` of setting `id`.
async fn value_of(store: &dyn RhypeStore, id: ObjectId) -> Value {
    store
        .get(&setting(), id)
        .await
        .expect("get setting")
        .fields
        .get("value")
        .cloned()
        .unwrap_or(Value::Null)
}

/// The settings whose key is `key` (zero or one: `key` is unique).
async fn settings_keyed(store: &dyn RhypeStore, key: &str) -> usize {
    store
        .filter(FilterSpec {
            type_name: setting(),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: s(key),
            limit: None,
        })
        .await
        .expect("filter settings")
        .len()
}

fn value_is(v: &str) -> Guard {
    Guard::field_eq("value", GuardValue::String(v.to_owned()))
}

/// A transaction's creates, updates and deletes all apply, the created ids
/// come back in operation order, and an empty transaction writes nothing.
pub async fn all_of_it_applies(store: &dyn RhypeStore) {
    let kept = new_setting(store, "txn.kept", "old").await;
    let gone = new_setting(store, "txn.gone", "x").await;

    let mut tx = Transaction::new();
    tx.create(SETTING, fields([("key", s("txn.a")), ("value", s("1"))]))
        .update(SETTING, kept, fields([("value", s("new"))]))
        .create(SETTING, fields([("key", s("txn.b")), ("value", s("2"))]))
        .delete_if(SETTING, gone, value_is("x"));
    let done = store.transaction(tx).await.expect("commit");

    assert_eq!(done.created.len(), 2, "one id per create");
    let a = store.get(&setting(), done.created[0]).await.expect("a");
    let b = store.get(&setting(), done.created[1]).await.expect("b");
    assert_eq!(a.fields.get("key"), Some(&s("txn.a")));
    assert_eq!(b.fields.get("key"), Some(&s("txn.b")));
    assert_eq!(value_of(store, kept).await, s("new"));
    assert!(matches!(
        store.get(&setting(), gone).await,
        Err(CoreError::NotFound { .. })
    ));

    let empty = store.transaction(Transaction::new()).await.expect("empty");
    assert!(empty.created.is_empty());
}

/// An operation that fails part-way (here the last one, a `@unique` value
/// already taken) leaves nothing of the transaction written, and is reported
/// as `Conflict::Unique`.
pub async fn a_failing_operation_writes_nothing(store: &dyn RhypeStore) {
    new_setting(store, "txn.taken", "x").await;
    let kept = new_setting(store, "txn.kept2", "old").await;

    let mut tx = Transaction::new();
    tx.create(
        SETTING,
        fields([("key", s("txn.fresh")), ("value", s("1"))]),
    )
    .update(SETTING, kept, fields([("value", s("new"))]))
    .create(
        SETTING,
        fields([("key", s("txn.taken")), ("value", s("2"))]),
    );
    match store.transaction(tx).await {
        Err(CoreError::Conflict(Conflict::Unique { type_name, field })) => {
            assert_eq!((type_name.as_str(), field.as_str()), (SETTING, "key"));
        }
        other => panic!("expected Conflict::Unique, got {other:?}"),
    }
    assert_eq!(
        settings_keyed(store, "txn.fresh").await,
        0,
        "the create rolled back"
    );
    assert_eq!(
        value_of(store, kept).await,
        s("old"),
        "the update rolled back"
    );
    assert_eq!(settings_keyed(store, "txn.taken").await, 1);
}

/// A guard that does not hold fails the transaction with `Conflict::Guard`
/// naming the operation, and nothing before or after it is written.
pub async fn a_failing_guard_writes_nothing(store: &dyn RhypeStore) {
    let row = new_setting(store, "txn.cas", "current").await;
    let other = new_setting(store, "txn.other", "old").await;

    let mut tx = Transaction::new();
    tx.create(
        SETTING,
        fields([("key", s("txn.before")), ("value", s("1"))]),
    )
    .update_if(
        SETTING,
        row,
        fields([("value", s("next"))]),
        value_is("stale"),
    )
    .update(SETTING, other, fields([("value", s("new"))]));
    assert!(
        matches!(
            store.transaction(tx).await,
            Err(CoreError::Conflict(Conflict::Guard { op: 1 }))
        ),
        "the guard of operation 1 does not hold"
    );
    assert_eq!(settings_keyed(store, "txn.before").await, 0);
    assert_eq!(value_of(store, row).await, s("current"));
    assert_eq!(value_of(store, other).await, s("old"));

    // Every listed field must hold: one wrong field is enough to fail.
    let mut tx = Transaction::new();
    tx.delete_if(
        SETTING,
        row,
        value_is("current").and_eq("key", GuardValue::String("txn.wrong".into())),
    );
    assert!(matches!(
        store.transaction(tx).await,
        Err(CoreError::Conflict(Conflict::Guard { op: 0 }))
    ));
    assert_eq!(value_of(store, row).await, s("current"));

    // And when it holds, it applies.
    let mut tx = Transaction::new();
    tx.update_if(
        SETTING,
        row,
        fields([("value", s("next"))]),
        value_is("current"),
    );
    store.transaction(tx).await.expect("the guard holds");
    assert_eq!(value_of(store, row).await, s("next"));
}

/// A guard on a row that does not exist (deleted, or never was) is a
/// conflict, not `NotFound`; an UNguarded update or delete of one is
/// `NotFound`. Either way nothing is written.
pub async fn a_guard_on_a_missing_row_is_a_conflict(store: &dyn RhypeStore) {
    let row = new_setting(store, "txn.doomed", "v").await;
    store.delete(&setting(), row).await.expect("delete");

    let mut tx = Transaction::new();
    tx.create(SETTING, fields([("key", s("txn.m1")), ("value", s("1"))]))
        .update_if(SETTING, row, fields([("value", s("w"))]), value_is("v"));
    assert!(matches!(
        store.transaction(tx).await,
        Err(CoreError::Conflict(Conflict::Guard { op: 1 }))
    ));

    let mut tx = Transaction::new();
    tx.create(SETTING, fields([("key", s("txn.m1")), ("value", s("1"))]))
        .delete_if(SETTING, row, value_is("v"));
    assert!(matches!(
        store.transaction(tx).await,
        Err(CoreError::Conflict(Conflict::Guard { op: 1 }))
    ));

    let mut tx = Transaction::new();
    tx.create(SETTING, fields([("key", s("txn.m1")), ("value", s("1"))]))
        .update(SETTING, row, fields([("value", s("w"))]));
    assert!(matches!(
        store.transaction(tx).await,
        Err(CoreError::NotFound { type_name, id }) if type_name == SETTING && id == row.0
    ));
    assert_eq!(settings_keyed(store, "txn.m1").await, 0);
}

/// A guard naming a field the type lacks, or comparing with a value of the
/// wrong type, is the caller's mistake: refused before anything runs, never
/// reported as a lost race.
pub async fn a_malformed_guard_is_refused(store: &dyn RhypeStore) {
    let row = new_setting(store, "txn.malformed", "v").await;
    let mut tx = Transaction::new();
    tx.create(SETTING, fields([("key", s("txn.m2")), ("value", s("1"))]))
        .update_if(
            SETTING,
            row,
            fields([("value", s("w"))]),
            Guard::field_eq("nope", GuardValue::U64(1)),
        );
    assert!(matches!(
        store.transaction(tx).await,
        Err(CoreError::Store(m)) if m == "field not found: 'nope' on type 'Setting'"
    ));

    let mut tx = Transaction::new();
    tx.delete_if(SETTING, row, Guard::field_eq("value", GuardValue::U64(1)));
    assert!(matches!(
        store.transaction(tx).await,
        Err(CoreError::TypeMismatch { field, detail, .. })
            if field == "value" && detail == "guard expects String, got u64"
    ));

    // A guarded operation on a type the schema lacks is `NotFound`, as an
    // unguarded one is, whichever check an adapter makes first.
    for guarded in [true, false] {
        let mut tx = Transaction::new();
        tx.create(SETTING, fields([("key", s("txn.m2")), ("value", s("1"))]));
        if guarded {
            tx.delete_if(
                "NoSuchType",
                row,
                Guard::field_eq("rev", GuardValue::U64(1)),
            );
        } else {
            tx.delete("NoSuchType", row);
        }
        assert!(
            matches!(
                store.transaction(tx).await,
                Err(CoreError::NotFound { ref type_name, .. }) if type_name == "NoSuchType"
            ),
            "guarded: {guarded}"
        );
    }
    assert_eq!(settings_keyed(store, "txn.m2").await, 0);
    assert_eq!(value_of(store, row).await, s("v"));
}

/// Writers racing on one guarded row: in every round exactly one commits and
/// every other gets `Conflict::Guard`, and only the winner's other writes
/// exist.
pub async fn racing_transactions_exactly_one_wins(store: &dyn RhypeStore) {
    const ROUNDS: usize = 10;
    const WRITERS: usize = 4;
    let row = new_setting(store, "txn.race", "r0").await;
    for round in 0..ROUNDS {
        let seen = format!("r{round}");
        let attempts = (0..WRITERS).map(|w| {
            let mut tx = Transaction::new();
            tx.update_if(
                SETTING,
                row,
                fields([("value", s(&format!("r{}", round + 1)))]),
                value_is(&seen),
            )
            .create(
                SETTING,
                fields([
                    ("key", s(&format!("txn.race.{round}.{w}"))),
                    ("value", s("w")),
                ]),
            );
            store.transaction(tx)
        });
        let results = join_all(attempts).await;
        let mut winners = Vec::new();
        for (w, r) in results.into_iter().enumerate() {
            match r {
                Ok(_) => winners.push(w),
                Err(CoreError::Conflict(Conflict::Guard { op: 0 })) => {}
                Err(e) => panic!("round {round}, writer {w}: {e:?}"),
            }
        }
        assert_eq!(winners.len(), 1, "round {round}: exactly one writer wins");
        for w in 0..WRITERS {
            let expected = usize::from(winners[0] == w);
            assert_eq!(
                settings_keyed(store, &format!("txn.race.{round}.{w}")).await,
                expected,
                "round {round}: only the winner's create exists"
            );
        }
        assert_eq!(value_of(store, row).await, s(&format!("r{}", round + 1)));
    }
}

/// Writers racing to claim one `@unique` value ("no row has key K yet"):
/// exactly one commits, the rest get `Conflict::Unique`.
pub async fn racing_creates_of_one_unique_value_exactly_one_wins(store: &dyn RhypeStore) {
    const WRITERS: usize = 6;
    let attempts = (0..WRITERS).map(|w| {
        let mut tx = Transaction::new();
        tx.create(
            SETTING,
            fields([("key", s(&format!("txn.claim.{w}"))), ("value", s("w"))]),
        )
        .create(
            SETTING,
            fields([("key", s("txn.claimed")), ("value", s(&w.to_string()))]),
        );
        store.transaction(tx)
    });
    let results = join_all(attempts).await;
    let winners: Vec<usize> = results
        .iter()
        .enumerate()
        .filter_map(|(w, r)| match r {
            Ok(_) => Some(w),
            Err(CoreError::Conflict(Conflict::Unique { .. })) => None,
            Err(e) => panic!("writer {w}: {e:?}"),
        })
        .collect();
    assert_eq!(winners.len(), 1, "exactly one writer claims the key");
    for w in 0..WRITERS {
        assert_eq!(
            settings_keyed(store, &format!("txn.claim.{w}")).await,
            usize::from(winners[0] == w)
        );
    }
}

/// The publishing protocol of `theme-editing-history.md` 11.3: each writer
/// reads the counter row's `rev`, then commits "counter rev == n → n + 1" plus
/// a revision row keyed `n + 1`, re-reading on `Conflict`. However the
/// writers interleave, the revisions are exactly 1..=N: no gap, no duplicate.
pub async fn concurrent_writers_keep_numbers_dense(store: &dyn RhypeStore) {
    const WRITERS: usize = 4;
    const EACH: usize = 5;
    let media = TypeName::from(MEDIA);
    let counter = store
        .create(
            &media,
            fields([("uuid", s("txn-counter")), ("byte_size", Value::U64(0))]),
        )
        .await
        .expect("counter");

    let writer = |w: usize| {
        let media = media.clone();
        async move {
            let mut published = 0;
            while published < EACH {
                let rev = match store
                    .get(&media, counter)
                    .await
                    .expect("read")
                    .fields
                    .get("byte_size")
                {
                    Some(Value::U64(n)) => *n,
                    other => panic!("counter rev: {other:?}"),
                };
                let mut tx = Transaction::new();
                tx.update_if(
                    MEDIA,
                    counter,
                    fields([("byte_size", Value::U64(rev + 1))]),
                    Guard::field_eq("byte_size", GuardValue::U64(rev)),
                )
                .create(
                    SETTING,
                    fields([
                        ("key", s(&format!("txn.rev/{}", rev + 1))),
                        ("value", s(&w.to_string())),
                    ]),
                );
                match store.transaction(tx).await {
                    Ok(_) => published += 1,
                    Err(CoreError::Conflict(_)) => {}
                    Err(e) => panic!("writer {w}: {e:?}"),
                }
            }
        }
    };
    join_all((0..WRITERS).map(writer)).await;

    let total = (WRITERS * EACH) as u64;
    let rows = store.scan(&setting()).await.expect("scan");
    let numbers: BTreeSet<u64> = rows
        .iter()
        .filter_map(|o| match o.fields.get("key") {
            Some(Value::String(k)) => k.strip_prefix("txn.rev/").map(|n| n.parse().expect("n")),
            _ => None,
        })
        .collect();
    let count = rows
        .iter()
        .filter(
            |o| matches!(o.fields.get("key"), Some(Value::String(k)) if k.starts_with("txn.rev/")),
        )
        .count();
    assert_eq!(count as u64, total, "one revision per publish");
    assert_eq!(
        numbers,
        (1..=total).collect::<BTreeSet<_>>(),
        "dense, no duplicates"
    );
    let rev = store.get(&media, counter).await.expect("counter").fields["byte_size"].clone();
    assert_eq!(rev, Value::U64(total));
}

/// A committed transaction reaches the feed as one event per changed row, all
/// at one version; a failed one reaches it not at all.
pub async fn one_commit_reaches_the_feed_at_one_version(store: &dyn RhypeStore) {
    let row = new_setting(store, "txn.feed", "v").await;
    let mut feed = store
        .subscribe(SubscribeFilter {
            type_name: Some(setting()),
            object_id: None,
            kinds: Vec::new(),
            exclude_origin: None,
        })
        .await
        .expect("subscribe");

    let mut failed = Transaction::new();
    failed
        .create(
            SETTING,
            fields([("key", s("txn.feed.lost")), ("value", s("1"))]),
        )
        .update_if(SETTING, row, fields([("value", s("w"))]), value_is("stale"));
    assert!(store.transaction(failed).await.is_err());

    let mut tx = Transaction::new();
    tx.create(
        SETTING,
        fields([("key", s("txn.feed.new")), ("value", s("1"))]),
    )
    .update_if(SETTING, row, fields([("value", s("w"))]), value_is("v"));
    let done = store.transaction(tx).await.expect("commit");

    let mut seen = Vec::new();
    for _ in 0..2 {
        match next_event(&mut feed).await {
            FeedEvent::Change(c) => seen.push((c.kind, c.object_id, c.version)),
            other => panic!("expected a change, got {other:?}"),
        }
    }
    seen.sort_by_key(|(_, id, _)| *id);
    let mut expected = vec![
        (ChangeKind::Create, done.created[0]),
        (ChangeKind::Update, row),
    ];
    expected.sort_by_key(|(_, id)| *id);
    assert_eq!(
        seen.iter().map(|(k, id, _)| (*k, *id)).collect::<Vec<_>>(),
        expected,
        "the failed transaction's create never reached the feed"
    );
    assert_eq!(seen[0].2, seen[1].2, "one commit, one version");
}
