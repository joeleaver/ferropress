//! What earlier runs of this import made, and what this run does about each object:
//! the `ImportRecord`s of the source, the fingerprint and stamp hashes, the re-run
//! rules (`docs/import.md`, *Idempotency*), and the tally of what happened.

use std::sync::Arc;

use super::progress::Progress;
use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use sha2::{Digest, Sha256};

use ferropress_core::import_records::{self, ImportRecord, record_key};
use ferropress_import::report::{Level, Report, Subject};

use crate::AppState;
use crate::admin::AdminError;

/// A SHA-256 over fields fed one by one, each with a type tag and its length first, so
/// no two different sequences of fields hash alike and the value is stable across
/// versions (it depends only on the fields fed, in order).
pub(super) struct Hasher(Sha256);

impl Hasher {
    pub(super) fn new(what: &str) -> Self {
        let mut h = Hasher(Sha256::new());
        h.str(what);
        h
    }

    pub(super) fn str(&mut self, s: &str) -> &mut Self {
        self.0.update(b"s");
        self.0.update((s.len() as u64).to_be_bytes());
        self.0.update(s.as_bytes());
        self
    }

    pub(super) fn i64(&mut self, n: i64) -> &mut Self {
        self.0.update(b"i");
        self.0.update(n.to_be_bytes());
        self
    }

    pub(super) fn u64(&mut self, n: u64) -> &mut Self {
        self.0.update(b"u");
        self.0.update(n.to_be_bytes());
        self
    }

    pub(super) fn opt_i64(&mut self, n: Option<i64>) -> &mut Self {
        match n {
            Some(n) => self.i64(n),
            None => {
                self.0.update(b"n");
                self
            }
        }
    }

    pub(super) fn bool(&mut self, b: bool) -> &mut Self {
        self.0.update(if b { b"t" } else { b"f" });
        self
    }

    /// A list, its length first, then each element.
    pub(super) fn strs<S: AsRef<str>>(&mut self, items: &[S]) -> &mut Self {
        self.u64(items.len() as u64);
        for s in items {
            self.str(s.as_ref());
        }
        self
    }

    pub(super) fn finish(&mut self) -> String {
        let digest = std::mem::take(&mut self.0).finalize();
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// What happened to one object, as the tally counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Did {
    Created,
    Updated,
    Unchanged,
    /// An existing object matched and linked to, never changed.
    Adopted,
    /// Left alone: edited or deleted in Ferropress since the import.
    Conflict,
    /// Could not be imported (the report says why).
    Failed,
    /// Not imported by design (a type Ferropress has no place for).
    Skipped,
}

/// The counts for one kind of object.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Tally {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub adopted: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl Tally {
    fn add(&mut self, did: Did) {
        match did {
            Did::Created => self.created += 1,
            Did::Updated => self.updated += 1,
            Did::Unchanged => self.unchanged += 1,
            Did::Adopted => self.adopted += 1,
            Did::Conflict => self.conflicts += 1,
            Did::Failed => self.failed += 1,
            Did::Skipped => self.skipped += 1,
        }
    }

    /// Whether this kind wrote anything (created or updated).
    pub fn wrote(&self) -> bool {
        self.created + self.updated > 0
    }
}

/// Which converter made an object's body, and the codes its conversion reported (sorted,
/// each once); the default, version 0 with no codes, for what is not converted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ConverterMark {
    pub version: u64,
    pub codes: Vec<String>,
}

/// What to do with one source object, given its record and the target as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Plan {
    /// Not imported before (or `--overwrite` brings back one deleted since): create it.
    Create,
    /// Imported before and nothing to do: the target's id.
    Keep { target: u64, adopted: bool },
    /// Imported before and the source changed: rewrite the target.
    Update { target: u64 },
    /// Left alone, reported: the target was edited or deleted since the import.
    Conflict,
}

/// The records of one source and the tally of this run.
pub(super) struct Ledger {
    source: String,
    records: HashMap<String, ImportRecord>,
    dry_run: bool,
    overwrite: bool,
    now: i64,
    pub(super) tally: BTreeMap<&'static str, Tally>,
    /// Told of every object counted, for whoever watches the run.
    pub(super) progress: Option<Arc<Progress>>,
}

impl Ledger {
    pub(super) async fn load(
        state: &AppState,
        source: &str,
        dry_run: bool,
        overwrite: bool,
    ) -> Result<Self, AdminError> {
        Ok(Ledger {
            source: source.to_owned(),
            records: import_records::load_source(state.store.as_ref(), source).await?,
            dry_run,
            overwrite,
            now: state.clock.now_millis(),
            tally: BTreeMap::new(),
            progress: None,
        })
    }

    pub(super) fn dry_run(&self) -> bool {
        self.dry_run
    }

    /// The record of `kind` `id` from an earlier run, if any.
    pub(super) fn record(&self, kind: &str, id: &str) -> Option<&ImportRecord> {
        self.records.get(&record_key(&self.source, kind, id))
    }

    /// The source ids of every record of `kind`.
    pub(super) fn ids<'a>(&'a self, kind: &str) -> impl Iterator<Item = &'a str> + 'a {
        let prefix = record_key(&self.source, kind, "");
        self.records
            .keys()
            .filter_map(move |key| key.strip_prefix(prefix.as_str()))
    }

    /// Whether a conflict is to be overwritten (`--overwrite`).
    pub(super) fn overwrite(&self) -> bool {
        self.overwrite
    }

    /// The stamp the record of `kind` `id` holds: what a kept object is recorded with
    /// again, so keeping it never takes in an edit made in Ferropress since.
    pub(super) fn recorded_stamp(&self, kind: &str, id: &str) -> String {
        self.record(kind, id)
            .map(|r| r.stamp.clone())
            .unwrap_or_default()
    }

    /// Count `did` for `kind`.
    pub(super) fn count(&mut self, kind: &'static str, did: Did) {
        self.tally.entry(kind).or_default().add(did);
        if let Some(p) = &self.progress {
            p.tick();
        }
    }

    /// Apply the re-run rules to `kind` `id`, whose source now hashes to `fingerprint`.
    /// `current` is the stamp of the target as it stands, `None` when it is gone.
    /// Conflicts are reported and counted here.
    pub(super) fn plan(
        &mut self,
        report: &mut Report,
        subject: &Subject,
        kind: &'static str,
        id: &str,
        fingerprint: &str,
        current: Option<&str>,
    ) -> Plan {
        let Some(record) = self.record(kind, id) else {
            return Plan::Create;
        };
        let target = record.target_id;
        let Some(stamp) = current else {
            if self.overwrite {
                return Plan::Create;
            }
            report.push(
                Level::Warning,
                "deleted_locally",
                subject.clone(),
                "deleted in Ferropress since it was imported; not brought back (--overwrite to import it again)",
            );
            self.count(kind, Did::Conflict);
            return Plan::Conflict;
        };
        if record.adopted || record.fingerprint == fingerprint {
            return Plan::Keep {
                target,
                adopted: record.adopted,
            };
        }
        if record.stamp != stamp && !self.overwrite {
            report.push(
                Level::Warning,
                "edited_locally",
                subject.clone(),
                "changed in the export, but edited in Ferropress since it was imported; left as it is (--overwrite to replace it)",
            );
            self.count(kind, Did::Conflict);
            return Plan::Conflict;
        }
        Plan::Update { target }
    }

    /// Remember what this run made of `kind` `id` (nothing is written in a dry run).
    /// Which converter made the object is kept as the record has it.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn save(
        &mut self,
        state: &AppState,
        kind: &'static str,
        id: &str,
        target_type: &str,
        target_id: u64,
        fingerprint: &str,
        stamp: &str,
        adopted: bool,
    ) -> Result<(), AdminError> {
        let mark = self
            .record(kind, id)
            .map(|r| ConverterMark {
                version: r.converter,
                codes: r.lossy_codes.clone(),
            })
            .unwrap_or_default();
        self.save_converted(
            state,
            kind,
            id,
            target_type,
            target_id,
            fingerprint,
            stamp,
            adopted,
            mark,
        )
        .await
    }

    /// [`Self::save`], for an object whose body this run converted: `mark` is the
    /// converter and the codes its conversion reported.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn save_converted(
        &mut self,
        state: &AppState,
        kind: &'static str,
        id: &str,
        target_type: &str,
        target_id: u64,
        fingerprint: &str,
        stamp: &str,
        adopted: bool,
        mark: ConverterMark,
    ) -> Result<(), AdminError> {
        if self.dry_run {
            return Ok(());
        }
        let key = record_key(&self.source, kind, id);
        let existing = self.records.get(&key);
        let unchanged = existing.is_some_and(|r| {
            r.target_type == target_type
                && r.target_id == target_id
                && r.fingerprint == fingerprint
                && r.stamp == stamp
                && r.adopted == adopted
                && r.converter == mark.version
                && r.lossy_codes == mark.codes
        });
        if unchanged {
            return Ok(());
        }
        let record = ImportRecord {
            id: existing.and_then(|r| r.id),
            key: key.clone(),
            source: self.source.clone(),
            kind: kind.to_owned(),
            target_type: target_type.to_owned(),
            target_id,
            fingerprint: fingerprint.to_owned(),
            stamp: stamp.to_owned(),
            adopted,
            imported_at: self.now,
            converter: mark.version,
            lossy_codes: mark.codes,
        };
        let saved = import_records::save(state.store.as_ref(), record).await?;
        self.records.insert(key, saved);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_length_prefixed() {
        let a = Hasher::new("x").str("ab").str("c").finish();
        let b = Hasher::new("x").str("a").str("bc").finish();
        assert_ne!(a, b);
        assert_eq!(a, Hasher::new("x").str("ab").str("c").finish());
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn types_are_tagged() {
        let a = Hasher::new("x").opt_i64(None).finish();
        let b = Hasher::new("x").bool(false).finish();
        assert_ne!(a, b);
    }
}
