//! The redirect-path backfill (`ferropress_core::redirects::backfill_escaped_paths`): a
//! `Redirect` row stored before the escaped path form (decoded paths, no `escaped_paths`) is
//! rewritten in that form with the field set, once; a row already in it is never touched; and
//! a row whose escaped source another row already has (a `from_path` `@unique` clash) is left
//! as it was and counted, not an error, while one that only waits on another old row moving
//! is moved after it.

use ferropress_core::REDIRECT_TYPE;
use ferropress_core::redirects::{ESCAPED_PATHS_FIELD, StoredPaths, backfill_escaped_paths};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};

use crate::{fields, s};

async fn redirect(store: &dyn RhypeStore, from: &str, to: &str, escaped: bool) -> ObjectId {
    let mut f = fields([("from_path", s(from)), ("to_path", s(to))]);
    f.insert("status_code".to_owned(), Value::U32(301));
    if escaped {
        f.insert(ESCAPED_PATHS_FIELD.to_owned(), Value::Bool(true));
    }
    store
        .create(&TypeName::from(REDIRECT_TYPE), f)
        .await
        .expect("create redirect")
}

/// A row's stored `(from_path, to_path, escaped_paths)`.
async fn stored(store: &dyn RhypeStore, id: ObjectId) -> (String, String, Option<bool>) {
    let row = store
        .get(&TypeName::from(REDIRECT_TYPE), id)
        .await
        .expect("get redirect");
    let text = |k: &str| match row.get(k) {
        Some(Value::String(v)) => v.clone(),
        _ => String::new(),
    };
    let escaped = match row.get(ESCAPED_PATHS_FIELD) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    (text("from_path"), text("to_path"), escaped)
}

pub async fn backfill_rewrites_decoded_redirect_rows_once(store: &dyn RhypeStore) {
    let literal = redirect(store, "/a%41", "/my page?q=1", false).await;
    let plain = redirect(store, "/old", "/new", false).await;
    let current = redirect(store, "/b%2541", "/x%3Fy", true).await;
    // `/c d` escapes to `/c%20d`, which a current row already starts from.
    let clashing = redirect(store, "/c d", "/e", false).await;
    let taken = redirect(store, "/c%20d", "/f", true).await;

    let report = backfill_escaped_paths(store).await.expect("backfill");
    assert_eq!((report.scanned, report.updated, report.clashed), (3, 2, 1));
    let text = |f: &str, t: &str, e: Option<bool>| (f.to_owned(), t.to_owned(), e);
    assert_eq!(
        stored(store, literal).await,
        text("/a%2541", "/my%20page?q=1", Some(true))
    );
    assert_eq!(stored(store, plain).await, text("/old", "/new", Some(true)));
    assert_eq!(
        stored(store, current).await,
        text("/b%2541", "/x%3Fy", Some(true)),
        "a row in the escaped form is never touched"
    );
    assert_eq!(
        stored(store, clashing).await,
        text("/c d", "/e", None),
        "left as it was"
    );
    assert_eq!(stored(store, taken).await, text("/c%20d", "/f", Some(true)));
    // The row left behind still reads as the path it holds.
    let row = store
        .get(&TypeName::from(REDIRECT_TYPE), clashing)
        .await
        .expect("get");
    assert_eq!(StoredPaths::of_row(&row).expect("paths").from, "/c%20d");

    // A second run rewrites nothing, so no `%` is ever escaped twice.
    let again = backfill_escaped_paths(store).await.expect("backfill");
    assert_eq!((again.scanned, again.updated, again.clashed), (1, 0, 1));
    assert_eq!(stored(store, literal).await.0, "/a%2541");
}

/// A row whose escaped source is, as text, another old row's decoded source waits for that
/// row to move instead of being reported as a clash. Scan order is not part of the store
/// contract, so there are two such pairs, created in opposite orders: whichever way the
/// store scans, one waiting row is reached before the row it waits on.
pub async fn backfill_moves_a_row_waiting_on_another_old_row(store: &dyn RhypeStore) {
    // Typed `/d%2541`, stored decoded as `/d%41`; it escapes to `/d%2541`.
    let waiting_first = redirect(store, "/d%41", "/new", false).await;
    // Typed `/d%252541`, stored decoded as `/d%2541`: the text the row above needs.
    let held_second = redirect(store, "/d%2541", "/newer", false).await;
    // The same pair under `/e`, the held row created first.
    let held_first = redirect(store, "/e%2541", "/newer", false).await;
    let waiting_second = redirect(store, "/e%41", "/new", false).await;

    let report = backfill_escaped_paths(store).await.expect("backfill");
    assert_eq!((report.scanned, report.updated, report.clashed), (4, 4, 0));
    let row = |f: &str, t: &str| (f.to_owned(), t.to_owned(), Some(true));
    assert_eq!(stored(store, waiting_first).await, row("/d%2541", "/new"));
    assert_eq!(stored(store, held_second).await, row("/d%252541", "/newer"));
    assert_eq!(stored(store, held_first).await, row("/e%252541", "/newer"));
    assert_eq!(stored(store, waiting_second).await, row("/e%2541", "/new"));
}
