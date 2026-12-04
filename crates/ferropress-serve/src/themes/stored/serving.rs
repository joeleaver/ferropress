//! The stored-theme reads and writes that serving the live revision needs
//! (`docs/design/theme-editing.md`, sections 2.5 and 4.4): every theme's lineage head, a
//! revision's files with a missing blob told apart from every other failure, and the
//! runtime-failure report an instance writes when a live revision falls back.

use std::collections::BTreeMap;

use ferropress_core::error::CoreError;
use ferropress_core::txn::{Conflict, Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, Value};
use serde_json::{Value as Json, json};

use super::StoredThemes;
use super::blobs::fetch_entry;
use super::error::{Result, StoredThemeError};
use super::records::{Revision, STATE_TYPE, ThemeState, type_name};
use crate::themes::files::ThemeFiles;

/// How many times a runtime-failure report re-reads and retries after another instance's
/// report won the race. Only reports compete for `failures_rev`, and each instance writes at
/// most one a minute per theme, so this is never reached in practice; reaching it is an error.
const REPORT_ATTEMPTS: usize = 16;

/// Why a revision's files could not be read.
#[derive(Debug)]
pub enum TreeReadError {
    /// The blob store does not hold the bytes of `path` (yet). A writer stores the bytes
    /// only after the commit that names them (section 11.8), so an instance that reads a
    /// revision the moment it goes live can see this for a short while.
    MissingBytes { path: String, sha256: String },
    /// Anything else: the revision does not exist, a store fault, bytes that do not match
    /// their hash.
    Other(StoredThemeError),
}

impl std::fmt::Display for TreeReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBytes { path, sha256 } => {
                write!(f, "the stored bytes of {path} (blob {sha256}) are missing")
            }
            Self::Other(e) => e.fmt(f),
        }
    }
}

impl From<StoredThemeError> for TreeReadError {
    fn from(e: StoredThemeError) -> Self {
        Self::Other(e)
    }
}

/// A live revision's runtime failures (section 4.4): requests its templates failed to
/// render, each of which was served by `fallback` instead. Stored in
/// `ThemeState.runtime_failures` as
/// `{"revision", "fallback", "count", "last": {"path", "error", "at"}}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeFailures {
    /// The live revision that failed.
    pub revision: u64,
    /// The revision that served the failing requests.
    pub fallback: u64,
    /// How many requests failed.
    pub count: u64,
    /// The most recent failure's request path.
    pub last_path: String,
    /// The most recent failure's error.
    pub last_error: String,
    /// When it happened, as epoch milliseconds.
    pub last_at: i64,
}

impl RuntimeFailures {
    /// The stored JSON form.
    pub fn to_json(&self) -> Json {
        json!({
            "revision": self.revision,
            "fallback": self.fallback,
            "count": self.count,
            "last": { "path": self.last_path, "error": self.last_error, "at": self.last_at },
        })
    }

    /// Read the stored JSON form; `None` for anything else.
    pub fn from_json(value: &Json) -> Option<Self> {
        let last = value.get("last")?;
        Some(Self {
            revision: value.get("revision")?.as_u64()?,
            fallback: value.get("fallback")?.as_u64()?,
            count: value.get("count")?.as_u64()?,
            last_path: last.get("path")?.as_str()?.to_owned(),
            last_error: last.get("error")?.as_str()?.to_owned(),
            last_at: last.get("at")?.as_i64()?,
        })
    }

    /// The report after adding `more` to it: counts add up and the newer last failure wins,
    /// when both are about the same revision; otherwise `more` replaces it.
    fn merged(self, more: &RuntimeFailures) -> RuntimeFailures {
        if self.revision != more.revision {
            return more.clone();
        }
        let newer = if more.last_at >= self.last_at {
            more
        } else {
            &self
        };
        RuntimeFailures {
            revision: self.revision,
            fallback: more.fallback,
            count: self.count.saturating_add(more.count),
            last_path: newer.last_path.clone(),
            last_error: newer.last_error.clone(),
            last_at: newer.last_at,
        }
    }
}

/// Every `ThemeState` row, as [`StoredThemes::states`] reads them.
#[derive(Debug, Default)]
pub struct StateScan {
    /// The rows this binary can read.
    pub states: Vec<ThemeState>,
    /// The theme ids of the rows it cannot read (`""` when even the id is unreadable).
    pub unreadable: Vec<String>,
}

impl StoredThemes {
    /// Every theme's lineage head, deleted store-owned themes included. A row this binary
    /// cannot read (one a newer binary wrote mid-deploy, say) is logged and listed apart by
    /// its theme id, so one theme can never stop the others being served, and a caller can
    /// keep serving what it serves for that theme.
    pub async fn states(&self) -> Result<StateScan> {
        let mut scan = StateScan::default();
        for row in self.store.scan(&type_name(STATE_TYPE)).await? {
            match ThemeState::from_row(&row) {
                Ok(state) => scan.states.push(state),
                Err(e) => {
                    let theme_id = match row.get("theme_id") {
                        Some(Value::String(id)) if !id.is_empty() => id.clone(),
                        _ => String::new(),
                    };
                    tracing::error!(id = row.id.0, theme = %theme_id, error = %e, "cannot read a theme state; keeping what is served for it");
                    scan.unreadable.push(theme_id);
                }
            }
        }
        Ok(scan)
    }

    /// Revision `number` of the theme and every file of its tree, as the loader's file map.
    pub async fn revision_files(
        &self,
        theme_id: &str,
        number: u64,
    ) -> std::result::Result<(Revision, ThemeFiles), TreeReadError> {
        let revision = self.revision(theme_id, number).await?;
        let mut files = BTreeMap::new();
        for (path, entry) in revision.tree.iter() {
            match fetch_entry(self.blobs.as_ref(), path, entry).await? {
                Some(bytes) => {
                    files.insert(path.to_owned(), bytes);
                }
                None => {
                    return Err(TreeReadError::MissingBytes {
                        path: path.to_owned(),
                        sha256: entry.sha256.clone(),
                    });
                }
            }
        }
        let files = ThemeFiles::new(files).map_err(StoredThemeError::corrupt)?;
        Ok((revision, files))
    }

    /// Add `failures` to the theme's runtime-failure report, if `failures.revision` is still
    /// its live revision (a report about a revision a person has already replaced is
    /// dropped, also when the replacement commits while this report is being written: the
    /// write is guarded on `live` too). Guarded on `failures_rev`, never on `rev`, so it
    /// cannot make a concurrent publish, revert or deploy lose its guard; two instances
    /// reporting at once both land, the loser re-reading and adding to the winner's report.
    ///
    /// A state row written before `failures_rev` existed has no value for it, which no guard
    /// matches; the first report to such a row stores `failures_rev = 0` first, guarded on
    /// `rev` without bumping it (so that write cannot cost a publish its guard either, and
    /// two instances doing it at once write the same value).
    pub async fn record_runtime_failures(
        &self,
        theme_id: &str,
        failures: &RuntimeFailures,
    ) -> Result<()> {
        let mut initialized = false;
        for _ in 0..REPORT_ATTEMPTS {
            let Some(state) = self.state(theme_id).await? else {
                return Ok(());
            };
            if state.deleted_at.is_some() || state.live != failures.revision {
                return Ok(());
            }
            let report = match state
                .runtime_failures
                .as_ref()
                .and_then(RuntimeFailures::from_json)
            {
                Some(stored) => stored.merged(failures),
                None => failures.clone(),
            };
            if state.failures_rev == 0 && !initialized {
                let mut init = Transaction::new();
                init.update_if(
                    STATE_TYPE,
                    state.id,
                    FieldMap::from([("failures_rev".to_owned(), Value::U64(0))]),
                    Guard::field_eq("rev", GuardValue::U64(state.rev)),
                );
                match self.store.transaction(init).await {
                    Ok(_) => initialized = true,
                    Err(CoreError::Conflict(Conflict::Guard { .. })) => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            let mut txn = Transaction::new();
            txn.update_if(
                STATE_TYPE,
                state.id,
                FieldMap::from([
                    ("runtime_failures".to_owned(), Value::Json(report.to_json())),
                    (
                        "failures_rev".to_owned(),
                        Value::U64(state.failures_rev + 1),
                    ),
                ]),
                Guard::field_eq("failures_rev", GuardValue::U64(state.failures_rev))
                    .and_eq("live", GuardValue::U64(failures.revision)),
            );
            match self.store.transaction(txn).await {
                Ok(_) => return Ok(()),
                Err(CoreError::Conflict(Conflict::Guard { .. })) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(StoredThemeError::Conflict(format!(
            "recording theme {theme_id}'s runtime failures lost {REPORT_ATTEMPTS} races in a row"
        )))
    }
}
