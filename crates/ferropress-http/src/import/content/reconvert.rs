//! A kept entry (its source unchanged since the import) and what this run does about it:
//! nothing; write it again because its links now resolve otherwise; or convert it again,
//! because a newer converter carries it over better or because `reconvert` asked for
//! every one (`docs/import.md`, *Re-running after an upgrade*). An entry edited in
//! Ferropress since the import is never converted again on the converter's own account,
//! and only with `overwrite` when `reconvert` asks.

use std::collections::BTreeSet;

use ferropress_core::import_records::ImportRecord;
use ferropress_import::content::CONVERTER_VERSION;
use ferropress_import::content::version::{Summary, earlier_codes, renamed_codes, superseded};
use ferropress_import::report::Level;

use super::source::Entry;
use super::{Done, links_as_recorded, record, restamp_if_written, write};
use crate::admin::AdminError;
use crate::import::ledger::Did;
use crate::import::{Run, describe, is_fatal};

/// How a kept entry ended.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Settled {
    Done,
    /// A cancel came before the entry was to be converted again: it was left alone, and
    /// the step stops here.
    Halted,
}

/// Why an entry is converted again.
struct Why {
    /// `reconvert` asked for it.
    asked: bool,
    /// The codes its last conversion reported that this one does not, and the version
    /// of the converter that made it: a newer converter carries it over better.
    better: Option<(u64, BTreeSet<String>)>,
}

impl Why {
    fn any(&self) -> bool {
        self.asked || self.better.is_some()
    }

    fn describe(&self) -> String {
        let better = self.better.as_ref().map(|(version, gone)| {
            let codes = gone.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
            let made_by = if *version == 0 {
                "a converter from before versions were recorded".to_owned()
            } else {
                format!("converter {version}")
            };
            format!("its last conversion, by {made_by}, reported {codes}, which converter {CONVERTER_VERSION} no longer does")
        });
        match (self.asked, better) {
            (true, Some(b)) => format!("reconvert was asked for, and {b}"),
            (true, None) => "reconvert was asked for".to_owned(),
            (false, Some(b)) => b,
            (false, None) => String::new(),
        }
    }
}

/// The codes `record`'s conversion reported that this one (`now`) does not, as far as can
/// be told without reading the stored body: version 0 recorded none, so the most it can
/// have lost is assumed; a later version's recorded codes count, with the losses it never
/// reported ([`earlier_codes`]). A code this converter reports under another name for the
/// same loss ([`renamed_codes`]) is not gone; one it reported for something this converter
/// carries over better under a code of its own ([`superseded`]) is.
fn gone_at_most(record: &ImportRecord, now: &Summary) -> BTreeSet<String> {
    if record.converter == 0 {
        return gone(0, earlier_codes(0, now, None), now);
    }
    let renamed = renamed_codes(record.converter, now);
    let unreported = earlier_codes(record.converter, now, None);
    let gone = record
        .lossy_codes
        .iter()
        .map(String::as_str)
        .chain(unreported.iter().copied())
        .filter(|c| !now.codes.contains(c) && !renamed.contains(c))
        .map(str::to_owned)
        .collect();
    with_superseded(gone, record.converter, now)
}

/// `gone` with what converter `version` reported that this one ([`superseded`]) reports
/// better: each in its own words (`external_image (for a tracking pixel)`), in place of
/// the bare code when that is gone too, so one image is not named twice.
fn with_superseded(mut gone: BTreeSet<String>, version: u64, now: &Summary) -> BTreeSet<String> {
    for what in superseded(version, now) {
        let code = what.split_once(' ').map_or(what, |(code, _)| code);
        gone.remove(code);
        gone.insert(what.to_owned());
    }
    gone
}

/// The codes of `earlier`, reported by converter `version`, that `now` does not report
/// (renamed ones aside), and those it [`superseded`].
fn gone(version: u64, earlier: BTreeSet<&'static str>, now: &Summary) -> BTreeSet<String> {
    let renamed = renamed_codes(version, now);
    let gone = earlier
        .difference(&now.codes)
        .filter(|c| !renamed.contains(*c))
        .map(|c| (*c).to_owned())
        .collect();
    with_superseded(gone, version, now)
}

/// Whether a newer converter carries `entry` over better than the one that made it: the
/// codes it no longer reports, judged against the body as stored (unedited since).
async fn better(
    run: &Run<'_>,
    entry: &Entry<'_>,
    d: &Done,
    record: &ImportRecord,
) -> Result<Option<(u64, BTreeSet<String>)>, AdminError> {
    let mut gone = gone_at_most(record, &d.summary);
    if gone.is_empty() {
        return Ok(None);
    }
    if record.converter == 0 {
        // What version 0 reported is told by what it wrote (still as written).
        let stored = write::stored_tree(run, entry.kind, d.target).await?;
        gone = self::gone(0, earlier_codes(0, &d.summary, stored.as_ref()), &d.summary);
    }
    Ok((!gone.is_empty()).then_some((record.converter, gone)))
}

/// A kept entry: unchanged when its links resolve as they did when it was written and
/// nothing asks for it to be converted again; otherwise written again, unless it was
/// edited (or trashed) in Ferropress since.
pub(super) async fn settle_kept(
    run: &mut Run<'_>,
    entry: &Entry<'_>,
    d: &mut Done,
    adopted: bool,
) -> Result<Settled, AdminError> {
    let kind = entry.kind.ledger_kind();
    let unchanged = |run: &mut Run<'_>, d: &mut Done, did| {
        run.ledger.count(kind, did);
        d.issues.clear();
        Ok(Settled::Done)
    };
    if adopted {
        return unchanged(run, d, Did::Adopted);
    }
    let Some(last) = run.ledger.record(kind, &entry.item.id.to_string()).cloned() else {
        return unchanged(run, d, Did::Unchanged);
    };
    let links_changed = !links_as_recorded(run, entry, &d.asked);
    let asked = run.opts.reconvert;
    if !links_changed && !asked && gone_at_most(&last, &d.summary).is_empty() {
        return unchanged(run, d, Did::Unchanged);
    }
    let current = write::current(run, entry.kind, d.target)
        .await?
        .ok_or(AdminError::NotFound)?;
    let edited = current.stamp != last.stamp;
    let trashed = current.status == "trashed";
    // The converter's own account counts only for a body still as it wrote it.
    let why = Why {
        asked,
        better: if edited || trashed {
            None
        } else {
            better(run, entry, d, &last).await?
        },
    };
    if !links_changed && !why.any() {
        return unchanged(run, d, Did::Unchanged);
    }
    let cause = if links_changed {
        "its links changed"
    } else {
        "reconvert was asked for"
    };
    if trashed {
        run.push(
            Level::Warning,
            "trashed_not_updated",
            &entry.subject,
            format!("{cause}, but it is in the Ferropress trash; restore it to take the changes"),
        );
        return unchanged(run, d, Did::Conflict);
    }
    if edited && !run.ledger.overwrite() {
        run.push(
            Level::Warning,
            "edited_locally",
            &entry.subject,
            format!("{cause}, but it was edited in Ferropress since it was imported; left as it is (--overwrite to replace it)"),
        );
        return unchanged(run, d, Did::Conflict);
    }
    // A write the links did not call for: the loop looked for a cancel only before those.
    if !links_changed && run.stopped() {
        d.issues.clear();
        return Ok(Settled::Halted);
    }
    let reconverted = |run: &mut Run<'_>, would: bool| {
        if why.any() {
            let verb = if would {
                "would be converted again"
            } else {
                "converted again"
            };
            run.push(
                Level::Note,
                "reconverted",
                &entry.subject,
                format!("{verb}: {}", why.describe()),
            );
        }
    };
    if run.ledger.dry_run() {
        reconverted(run, true);
        run.ledger.count(kind, Did::Updated);
        return Ok(Settled::Done);
    }
    match write::update(run, entry.kind, d.target, d.request.clone()).await {
        Ok(_) => {
            record(run, entry, d.target, &d.fingerprint(), d.mark()).await?;
            reconverted(run, false);
            run.ledger.count(kind, Did::Updated);
        }
        Err(e) if is_fatal(&e) => return Err(e),
        Err(e) => {
            restamp_if_written(run, entry, d.target, &current.stamp).await?;
            run.push(
                Level::Error,
                "item_failed",
                &entry.subject,
                if links_changed {
                    format!("its links were not updated: {}", describe(&e))
                } else {
                    format!("not converted again: {}", describe(&e))
                },
            );
            run.ledger.count(kind, Did::Failed);
            d.issues.clear();
        }
    }
    Ok(Settled::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(codes: &[&'static str]) -> Summary {
        Summary {
            codes: codes.iter().copied().collect(),
            holds_layout: false,
            holds_button: false,
            holds_text_align: false,
            holds_style: false,
            holds_divi: false,
            holds_window_link: false,
        }
    }

    #[test]
    fn a_superseded_code_is_named_once() {
        let now = summary(&["tracking_pixel_dropped"]);
        // The pixel was the body's only external image: its bare code is gone too.
        let gone = with_superseded(["external_image".to_owned()].into(), 3, &now);
        assert_eq!(
            gone.into_iter().collect::<Vec<_>>(),
            vec!["external_image (for a tracking pixel)".to_owned()]
        );
        // Another code gone stays named beside it.
        let gone = with_superseded(["block_unsupported".to_owned()].into(), 3, &now);
        assert_eq!(gone.len(), 2);
        // Converter 4 made it: nothing superseded.
        assert!(with_superseded(BTreeSet::new(), 4, &now).is_empty());
    }
}
