//! What the validation gate returns: one [`StepReport`] per step of
//! `docs/design/theme-editing.md` section 4.2, each with its [`Issue`]s. Errors block a
//! publish; warnings are shown and do not block.

use serde::Serialize;

/// One of the gate's eight steps, in run order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// 1. Paths, text encoding, sizes, counts and asset types (section 4.5, Q6).
    Limits,
    /// 2. `theme.toml` parses with the loader's rules, and the theme id is unchanged.
    Manifest,
    /// 3. Every required template is present and compiles, and no template reads an
    ///    undeclared option.
    Compile,
    /// 4. The sample page shapes and the 404 shape render, with `asset_url` live.
    SmokeRenders,
    /// 5. The contract checks, judged against the live tree (Q9).
    Contract,
    /// 6. Every literal `asset_url('…')` in every template branch names a shipped asset,
    ///    judged against the live tree like step 5.
    AssetReferences,
    /// 7. A sample of the site's own pages renders with the draft.
    RealPages,
    /// 8. Stylesheet `url(…)` references that name no shipped file, and renders close to the
    ///    output cap. Warnings only.
    Warnings,
}

impl Step {
    /// Every step, in run order.
    pub const ALL: [Step; 8] = [
        Step::Limits,
        Step::Manifest,
        Step::Compile,
        Step::SmokeRenders,
        Step::Contract,
        Step::AssetReferences,
        Step::RealPages,
        Step::Warnings,
    ];

    /// The step's number in the design, 1 to 8.
    pub fn number(self) -> u8 {
        match self {
            Step::Limits => 1,
            Step::Manifest => 2,
            Step::Compile => 3,
            Step::SmokeRenders => 4,
            Step::Contract => 5,
            Step::AssetReferences => 6,
            Step::RealPages => 7,
            Step::Warnings => 8,
        }
    }
}

/// Whether an issue blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Blocks a publish.
    Error,
    /// Shown, does not block.
    Warning,
}

/// One problem the gate found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    /// Whether it blocks.
    pub severity: Severity,
    /// A stable key naming the rule (`"asset-type"`, `"compile"`, `"render-budget"`, a
    /// contract check key such as `"pager-hooks"`, …), for a client to group or explain by.
    pub check: String,
    /// The theme file the issue is in (`"single.html"`, `"theme.toml"`,
    /// `"assets/css/site.css"`), when there is one, so the admin can open it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The 1-based line in `path`, where the template engine, the TOML parser or a scan
    /// gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// The site page the issue was found on (step 7), as a root-relative URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// What is wrong, for a person.
    pub message: String,
}

impl Issue {
    pub(crate) fn error(check: &str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            check: check.to_owned(),
            path: None,
            line: None,
            page: None,
            message: message.into(),
        }
    }

    pub(super) fn warning(check: &str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(check, message)
        }
    }

    pub(crate) fn in_file(mut self, path: impl Into<String>, line: Option<usize>) -> Self {
        self.path = Some(path.into());
        self.line = line;
        self
    }

    pub(super) fn on_page(mut self, page: impl Into<String>) -> Self {
        self.page = Some(page.into());
        self
    }
}

impl std::fmt::Display for Issue {
    /// `[check] path:line: message`, with whichever of the path and line it has.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}]", self.check)?;
        if let Some(path) = &self.path {
            write!(f, " {path}")?;
            if let Some(line) = self.line {
                write!(f, ":{line}")?;
            }
        }
        if let Some(page) = &self.page {
            write!(f, " (on {page})")?;
        }
        write!(f, ": {}", self.message)
    }
}

/// How a step came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    /// Ran, no issues.
    Pass,
    /// Ran, warnings only.
    Warn,
    /// Ran, at least one error.
    Fail,
    /// Did not run, because the draft did not load (an earlier step failed).
    Skipped,
}

/// One step's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepReport {
    pub step: Step,
    pub status: StepStatus,
    pub issues: Vec<Issue>,
    /// Why the step did not run, when it was skipped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_because: Option<String>,
}

impl StepReport {
    pub(super) fn ran(step: Step, issues: Vec<Issue>) -> Self {
        let status = if issues.iter().any(|i| i.severity == Severity::Error) {
            StepStatus::Fail
        } else if issues.is_empty() {
            StepStatus::Pass
        } else {
            StepStatus::Warn
        };
        Self {
            step,
            status,
            issues,
            skipped_because: None,
        }
    }

    pub(super) fn skipped(step: Step, because: impl Into<String>) -> Self {
        Self {
            step,
            status: StepStatus::Skipped,
            issues: Vec::new(),
            skipped_because: Some(because.into()),
        }
    }
}

/// One page of the site the gate rendered with the draft (step 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SampledPage {
    /// Why it was picked (`"front page"`, `"newest post"`, `"largest category archive"`, …).
    pub label: String,
    /// Its root-relative URL.
    pub url: String,
}

/// The gate's verdict on one draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GateReport {
    /// The theme validated.
    pub theme: String,
    /// All eight steps, in order.
    pub steps: Vec<StepReport>,
    /// The site pages step 7 rendered, in render order.
    pub sampled_pages: Vec<SampledPage>,
}

impl GateReport {
    /// Whether the draft may be published: no step failed. (A step is only skipped after an
    /// earlier one failed, so a skipped step never passes a draft by itself.)
    pub fn passed(&self) -> bool {
        self.steps.iter().all(|s| s.status != StepStatus::Fail)
    }

    /// The report of `step`.
    pub fn step(&self, step: Step) -> &StepReport {
        self.steps
            .iter()
            .find(|s| s.step == step)
            .expect("a gate report holds every step")
    }

    /// Every issue of every step, with its step.
    pub fn issues(&self) -> impl Iterator<Item = (Step, &Issue)> {
        self.steps
            .iter()
            .flat_map(|s| s.issues.iter().map(move |i| (s.step, i)))
    }

    /// Every blocking issue, with its step.
    pub fn errors(&self) -> impl Iterator<Item = (Step, &Issue)> {
        self.issues().filter(|(_, i)| i.severity == Severity::Error)
    }

    /// Every warning, with its step.
    pub fn warnings(&self) -> impl Iterator<Item = (Step, &Issue)> {
        self.issues()
            .filter(|(_, i)| i.severity == Severity::Warning)
    }
}
