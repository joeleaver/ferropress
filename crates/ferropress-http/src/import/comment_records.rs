//! Which import record is a comment's. A comment is recorded under its WordPress
//! post or page and its own id together (`<post id>/<comment id>`): a WordPress site
//! numbers its comments from one sequence, but a site rebuilt at the same address
//! (whose exports share a source, the address) numbers them again from the same
//! ids, so the comment id alone would name two comments. A comment stays on the
//! post it was made on in Ferropress, so the post is part of its identity here too.
//!
//! Imports before this kept a comment's record under its id alone; such a record
//! is still the comment's when the comment it names is on this post (or is gone),
//! and the comment is recorded under the new key once it is imported again.
//!
//! A comment WordPress moved to another post has a record under its old post. It
//! is imported on the new post as a new comment (Ferropress can't move one), and
//! the copy imported before is left where it is, said in a `comment_moved` warning.

use std::collections::HashMap;

use ferropress_import::report::{Level, Subject};
use ferropress_import::wxr::{Comment, Item};

use super::Run;
use super::comments::{Current, KIND, current};
use super::content::{Kind, Placed};
use crate::admin::AdminError;

/// The ledger id of comment `comment` on WordPress post or page `item`.
pub(super) fn key(item: u64, comment: u64) -> String {
    format!("{item}/{comment}")
}

/// The WordPress post or page and comment ids a ledger id names, if it is one
/// [`key`] made.
fn parse(id: &str) -> Option<(u64, u64)> {
    let (item, comment) = id.split_once('/')?;
    Some((item.parse().ok()?, comment.parse().ok()?))
}

/// The record a comment is imported against.
pub(super) enum Found {
    /// A record of this comment: the ledger id it is under, and the comment it
    /// names as it stands (`None` when it was deleted since).
    Recorded {
        id: String,
        current: Option<Current>,
    },
    /// None: the comment is new here.
    New,
}

/// Every WordPress post or page an earlier run recorded a comment under, by the
/// comment's id. Read before the step writes anything.
pub(super) struct Earlier(HashMap<u64, Vec<u64>>);

impl Earlier {
    pub(super) fn of(run: &Run<'_>) -> Self {
        let mut by_comment: HashMap<u64, Vec<u64>> = HashMap::new();
        for (item, comment) in run.ledger.ids(KIND).filter_map(parse) {
            by_comment.entry(comment).or_default().push(item);
        }
        Earlier(by_comment)
    }
}

/// The record of comment `c` on `item` (imported as `placed`), if it has one. A
/// comment with none that an earlier run recorded on another post, which no longer
/// has it in this export, was moved there in WordPress: that is reported.
pub(super) async fn find(
    run: &mut Run<'_>,
    earlier: &Earlier,
    item: &Item,
    placed: &Placed,
    c: &Comment,
    subject: &Subject,
) -> Result<Found, AdminError> {
    let id = key(item.id, c.id);
    if let Some(r) = run.ledger.record(KIND, &id) {
        let target = r.target_id;
        return Ok(Found::Recorded {
            id,
            current: current(run, target).await?,
        });
    }
    // A record from before the post was part of the key: this comment's when the
    // comment it names is on this post, or was deleted (as it was taken then).
    let legacy = c.id.to_string();
    // The WordPress posts a copy imported before is still on.
    let mut moved_from: Vec<u64> = Vec::new();
    if let Some(r) = run.ledger.record(KIND, &legacy) {
        let target = r.target_id;
        match current(run, target).await? {
            None => {
                return Ok(Found::Recorded {
                    id: legacy,
                    current: None,
                });
            }
            Some(cur) if cur.on == Some((placed.kind, placed.id)) => {
                return Ok(Found::Recorded {
                    id: legacy,
                    current: Some(cur),
                });
            }
            Some(cur) => moved_from.extend(cur.on.and_then(|on| wordpress_id(run, on))),
        }
    }
    for &old in earlier.0.get(&c.id).into_iter().flatten() {
        if old == item.id {
            continue;
        }
        let Some(r) = run.ledger.record(KIND, &key(old, c.id)) else {
            continue;
        };
        let target = r.target_id;
        if current(run, target).await?.is_some() {
            moved_from.push(old);
        }
    }
    moved_from.sort_unstable();
    moved_from.dedup();
    for from in moved_from {
        report_move(run, item, c, from, subject);
    }
    Ok(Found::New)
}

/// The WordPress post or page this run imported as Ferropress's `on`.
fn wordpress_id(run: &Run<'_>, on: (Kind, u64)) -> Option<u64> {
    run.items
        .iter()
        .find(|(_, p)| (p.kind, p.id) == on)
        .map(|(wp, _)| *wp)
}

/// Keep the record under `legacy` under `key` as well (as it is; nothing is written
/// in a dry run), so later runs find it there.
pub(super) async fn rekey(run: &mut Run<'_>, legacy: &str, key: &str) -> Result<(), AdminError> {
    let Some(r) = run.ledger.record(KIND, legacy).cloned() else {
        return Ok(());
    };
    run.ledger
        .save(
            run.state,
            KIND,
            key,
            &r.target_type,
            r.target_id,
            &r.fingerprint,
            &r.stamp,
            r.adopted,
        )
        .await
}

/// Say that `c` was imported before on another post, `from` (its WordPress id),
/// when that post is in this export and no longer has it: WordPress moved it, or
/// the site was rebuilt and numbered its posts and comments again (the export can't
/// tell the two apart, so the warning names both).
fn report_move(run: &mut Run<'_>, item: &Item, c: &Comment, from: u64, subject: &Subject) {
    let Some(old) = run.export.items.iter().find(|i| i.id == from) else {
        // That post isn't in this export: nothing says the comment left it.
        return;
    };
    if old.comments.iter().any(|o| o.id == c.id) {
        return;
    }
    let message = format!(
        "comment {} was imported before on \"{}\", which no longer has it, and is now \
         on \"{}\": WordPress moved it there, or the site was rebuilt and this is \
         another comment with that id. It is imported here, and the comment imported \
         before is left on \"{}\" (delete it there if it was moved)",
        c.id,
        old.title.trim(),
        item.title.trim(),
        old.title.trim()
    );
    run.push(Level::Warning, "comment_moved", subject, message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_names_its_post_and_comment() {
        assert_eq!(key(10, 100), "10/100");
        assert_eq!(parse(&key(10, 100)), Some((10, 100)));
        // The key of an earlier import, the comment id alone, names no post.
        assert_eq!(parse("100"), None);
        assert_eq!(parse("10/x"), None);
    }
}
