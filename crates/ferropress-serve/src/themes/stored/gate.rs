//! The seam to the validation gate (`docs/design/theme-editing.md`, section 4.2).
//!
//! Publishing (and later a revert and an automatic rebase) runs the gate on the candidate
//! tree before anything is committed. The gate itself (limits, manifest, compile, smoke
//! renders, contract checks against the live tree, asset references, real-page renders and
//! warnings) is built separately; this service only needs its inputs and outputs, so it
//! takes any [`ValidationGate`]. The candidate passes when the report holds no problem of
//! [`Severity::Error`]; warnings are returned to the caller with the new revision.

use std::fmt;

use async_trait::async_trait;
use serde::Serialize;

use super::error::Result;
use super::records::Origin;
use crate::themes::files::ThemeFiles;

/// Whether a problem blocks (section 4.2: "Errors block. Warnings are shown but do not
/// block").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

/// One finding, in the surface's `problems` shape (`{check, path, line, message,
/// severity}`, `docs/design/theme-editing-surface.md`, section 7.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// Which check found it (`limits`, `manifest`, `compile`, a contract check's key, ...).
    pub check: String,
    /// The file it is about, if any.
    pub path: Option<String>,
    /// The line in that file, where the parser or MiniJinja gives one.
    pub line: Option<u32>,
    pub message: String,
    pub severity: Severity,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}]", self.check)?;
        if let Some(path) = &self.path {
            write!(f, " {path}")?;
            if let Some(line) = self.line {
                write!(f, ":{line}")?;
            }
        }
        write!(f, ": {}", self.message)
    }
}

/// What the gate is run for. The checks are the same; the occasion is for its report and
/// logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateOccasion {
    Publish,
    Revert,
    Rebase,
    OnDemand,
}

/// The gate's inputs: the theme, the live tree it compares against (a contract check that
/// passes on live and fails on the candidate is an error; one that already failed on live
/// is a warning, Q9), and the candidate tree. The site whose real pages step 7 renders is
/// the gate implementation's own (it holds the store), not an input per call.
#[derive(Debug, Clone, Copy)]
pub struct GateInput<'a> {
    pub theme_id: &'a str,
    /// A file theme's `id` must not change in the candidate (step 2); a store-owned one's
    /// may not either, but only a file theme has a folder to disagree with.
    pub origin: Origin,
    pub live: &'a ThemeFiles,
    pub candidate: &'a ThemeFiles,
    pub occasion: GateOccasion,
}

/// The gate's report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateReport {
    pub problems: Vec<Problem>,
    /// The real pages step 7 rendered, by path.
    pub pages_rendered: Vec<String>,
}

impl GateReport {
    /// Whether any problem blocks.
    pub fn has_errors(&self) -> bool {
        self.problems.iter().any(|p| p.severity == Severity::Error)
    }

    /// The problems that do not block.
    pub fn warnings(&self) -> Vec<Problem> {
        self.problems
            .iter()
            .filter(|p| p.severity == Severity::Warning)
            .cloned()
            .collect()
    }
}

/// The validation gate, as this service calls it. `Err` means the gate could not run (a
/// store failure while loading sample content, say), not that the candidate failed: a
/// failing candidate is an `Ok` report with errors.
#[async_trait]
pub trait ValidationGate: Send + Sync + 'static {
    async fn validate(&self, input: GateInput<'_>) -> Result<GateReport>;
}
