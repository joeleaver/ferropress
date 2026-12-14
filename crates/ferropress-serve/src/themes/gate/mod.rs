//! The theme-editing **validation gate** (`docs/design/theme-editing.md` section 4.2): every
//! publish, revert and automatic rebase of an edited theme runs it, and `validate_theme` runs
//! it on demand. It is a pure check: a live tree, a draft tree and read access to the site go
//! in, a [`GateReport`] comes out, and nothing shared changes. The draft is loaded in memory,
//! rendered with an engine of its own and never registered; the site's pages are rendered
//! uncached, so no cache entry or row is written.
//!
//! The eight steps ([`Step`]):
//! 1. limits and paths (section 4.5, and Q6: no `.html` or `.xml` assets);
//! 2. the manifest parses with the loader's rules, and the theme id is unchanged;
//! 3. every template compiles, and none reads an undeclared option;
//! 4. smoke renders of the sample page shapes and the 404 shape, `asset_url` live;
//! 5. the contract checks ([`crate::themes::contract`]);
//! 6. literal `asset_url('…')` references in every template branch;
//! 7. renders of a sample of the site's own pages;
//! 8. warnings: stylesheet `url(…)` references to missing theme files, and renders close to
//!    the output cap.
//!
//! Steps 2 to 4 are the theme loader's own checks, so a draft that passes them loads exactly
//! as it will once published. Steps 5 and 6 compare the draft with the live tree (Q9): a
//! finding the live tree has too only warns, so a theme with an existing gap stays editable,
//! while anything the draft newly breaks blocks. A new theme (a zip import, [`validate_new`])
//! has no live tree, so every finding of its steps 5 and 6 blocks, and its id is whatever its
//! own `theme.toml` declares. When the draft does not load, steps 3 to 7
//! cannot run and are reported as skipped. Every render runs under the render budget, so a
//! runaway template fails its step instead of holding a thread.

use std::sync::Arc;

use ferropress_core::store::RhypeStore;
use ferropress_render::CustomBlockRenderer;
use ferropress_theme::{DEFAULT_MAX_OUTPUT_BYTES, ThemeEngine};
use serde_json::{Map, Value as JsonValue};

use super::assets::ASSETS_DIR;
use super::contract::{self, Check, CheckResult, Status, ThemeUnderCheck};
use super::files::{MANIFEST, ThemeFiles};
use super::load::{LoadError, LoadStage, Loaded, line_at, load_theme_detailed};
use super::register_engine;
use crate::content::ChromeSnapshot;

pub(crate) mod css;
mod limits;
pub(crate) mod pages;
mod quick;
mod report;
#[cfg(test)]
mod tests;

pub use self::limits::{
    BINARY_ASSET_TYPES, MAX_TEXT_FILE_BYTES, STORED_ASSET_TYPES, TEXT_ASSET_TYPES, asset_extension,
    check_asset_totals, check_file, is_binary_asset,
};
pub use self::quick::quick_check;
pub use self::report::{GateReport, Issue, SampledPage, Severity, Step, StepReport, StepStatus};

/// What the gate validates: the draft, and the tree it would replace.
#[derive(Debug, Clone)]
pub struct GateInput {
    /// The id of the theme being edited. The draft's `theme.toml` must keep it: a theme's
    /// identity is its id, and a rename is a fork.
    pub theme_id: String,
    /// The live revision's tree: what the draft would replace, and what the contract checks
    /// compare against (Q9).
    pub live: ThemeFiles,
    /// The tree to validate.
    pub draft: ThemeFiles,
}

/// Read access to the site, for step 7's renders of its own pages.
#[derive(Clone)]
pub struct GateSite {
    /// The content store, read and never written.
    pub store: Arc<dyn RhypeStore>,
    /// Renders plugin blocks in page bodies, as on the public site.
    pub custom: Arc<dyn CustomBlockRenderer>,
    /// The live chrome snapshots (settings, menus, authors, taxonomies, widgets, features).
    pub chrome: ChromeSnapshot,
    /// Every stored theme option (`theme.*` `Setting` rows, full key → value), so the draft
    /// renders with the options the site has set ([`crate::load_theme_values`]).
    pub theme_values: Map<String, JsonValue>,
}

/// A render larger than this draws a step 8 warning: three quarters of the output cap every
/// render runs under.
pub(crate) const OUTPUT_WARN_BYTES: usize = DEFAULT_MAX_OUTPUT_BYTES / 4 * 3;

/// What [`validate_new`] found: the gate's report, and the id and display name the new
/// theme's `theme.toml` declares when the tree loads (`None` when it does not).
#[derive(Debug, Clone)]
pub struct NewThemeReport {
    pub report: GateReport,
    pub identity: Option<NewThemeIdentity>,
}

/// A new theme's id and display name, as its own manifest declares them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewThemeIdentity {
    pub id: String,
    pub name: String,
}

/// Run the gate on `draft`, a theme that does not exist yet (a zip import): the same eight
/// steps as [`validate`], except that there is no live tree to excuse a contract finding as
/// inherited, so every finding blocks (Q9 is about not blocking edits of an imperfect base,
/// and a new theme has none), and no id is imposed: the report is under the id the tree's
/// own `theme.toml` declares, rendered with the options stored under that id. Never fails.
pub async fn validate_new(draft: ThemeFiles, site: &GateSite) -> NewThemeReport {
    let (report, identity) = run(Subject::New, draft, site).await;
    NewThemeReport { report, identity }
}

/// What the draft is checked as: the next state of an existing theme, against its live
/// tree, or a theme that does not exist yet.
enum Subject {
    Existing { theme_id: String, live: ThemeFiles },
    New,
}

/// Run the gate on `input`'s draft. Never fails: whatever goes wrong is an issue in the
/// report, and [`GateReport::passed`] says whether the draft may be published.
///
/// The loads, smoke renders and contract checks block on the render pool, so they run on
/// Tokio's blocking threads; the site renders are awaited. Must be called inside a Tokio
/// runtime.
pub async fn validate(input: GateInput, site: &GateSite) -> GateReport {
    let GateInput {
        theme_id,
        live,
        draft,
    } = input;
    run(Subject::Existing { theme_id, live }, draft, site)
        .await
        .0
}

/// The gate on `draft` as `subject`, with the identity the draft declares when it loads.
async fn run(
    subject: Subject,
    draft: ThemeFiles,
    site: &GateSite,
) -> (GateReport, Option<NewThemeIdentity>) {
    let theme_values = site.theme_values.clone();
    let offline = tokio::task::spawn_blocking(move || check_offline(subject, draft, &theme_values))
        .await
        .unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()));
    let OfflineResult {
        theme,
        identity,
        mut steps,
        draft_engine,
        mut size_warnings,
        css_warnings,
    } = offline;

    let (sampled_pages, real_pages) = match draft_engine {
        Some(engine) => {
            let (sampled, issues) = pages::render_sample(site, &engine, &mut size_warnings).await;
            (sampled, StepReport::ran(Step::RealPages, issues))
        }
        None => (
            Vec::new(),
            StepReport::skipped(Step::RealPages, DID_NOT_LOAD),
        ),
    };
    steps.push(real_pages);
    let mut warnings = css_warnings;
    warnings.extend(size_warnings);
    steps.push(StepReport::ran(Step::Warnings, warnings));
    let report = GateReport {
        theme,
        steps,
        sampled_pages,
    };
    (report, identity)
}

/// Why a step that needs the loaded draft did not run.
const DID_NOT_LOAD: &str = "the draft does not load; fix the errors of the steps before it";

/// Steps 1 to 6 and the stylesheet half of step 8, which need no site access.
struct OfflineResult {
    /// The theme id the report is under: the existing theme's, or the id a new theme's
    /// manifest declares (empty when it does not load).
    theme: String,
    /// The id and name the draft's manifest declares, when it loads.
    identity: Option<NewThemeIdentity>,
    /// Steps 1 to 6, in order.
    steps: Vec<StepReport>,
    /// The draft's engine with the site's option values, for step 7; `None` when the draft
    /// does not load.
    draft_engine: Option<ThemeEngine>,
    size_warnings: Vec<Issue>,
    css_warnings: Vec<Issue>,
}

/// Whether step 1's `known` issue already explains the loader's file-stage refusal `loaded`:
/// an error on the same file, or — when the loader refused the asset set as a whole (it names
/// `assets`) — any step 1 error on the assets, since step 1 checks each rule the asset set
/// enforces (paths, per-file size, count, total size).
fn covers(known: &Issue, loaded: &Issue) -> bool {
    if known.severity != Severity::Error {
        return false;
    }
    if loaded.path.as_deref() == Some(ASSETS_DIR) {
        known.check.starts_with("asset-")
            || known
                .path
                .as_deref()
                .and_then(|p| p.strip_prefix(ASSETS_DIR))
                .is_some_and(|rest| rest.starts_with('/'))
    } else {
        known.path.is_some() && known.path == loaded.path
    }
}

fn check_offline(
    subject: Subject,
    draft: ThemeFiles,
    theme_values: &Map<String, JsonValue>,
) -> OfflineResult {
    let (imposed_id, live) = match subject {
        Subject::Existing { theme_id, live } => (Some(theme_id), Some(live)),
        Subject::New => (None, None),
    };
    let mut limits = limits::check_tree(&draft);
    let css_warnings = css::css_url_warnings(&draft);
    let manifest_text = draft
        .get(MANIFEST)
        .map(|b| String::from_utf8_lossy(b).into_owned());

    let loaded = match load_theme_detailed(draft) {
        Ok(loaded) => loaded,
        Err(error) => {
            let failed = step_of(error.stage);
            let issue = load_issue(&error);
            let failed_issue = if failed == Step::Limits {
                // Step 1 scans for most of what the loader's file stage refuses; when it has
                // already said why, don't say it twice. Otherwise keep the loader's issue, so
                // the author sees every reason in one run.
                if !limits.iter().any(|known| covers(known, &issue)) {
                    limits.push(issue);
                }
                None
            } else {
                Some(issue)
            };
            let theme = imposed_id.unwrap_or_default();
            return not_loaded(theme, limits, failed, failed_issue, css_warnings);
        }
    };
    let identity = NewThemeIdentity {
        id: loaded.id.clone(),
        name: loaded.sources.label.clone(),
    };
    let theme_id = imposed_id.clone().unwrap_or_else(|| loaded.id.clone());

    // Step 7 renders with the options this site has set, as the published theme will. The
    // draft compiled in step 3, so building it again cannot fail; if it ever does, the draft
    // must not publish.
    let values = loaded.sources.settings.resolve(&theme_id, theme_values);
    let mut compile = Vec::new();
    let draft_engine = register_engine(&theme_id, &loaded.sources, &values)
        .map_err(|e| {
            compile.push(Issue::error(
                "compile",
                format!("building the draft engine with the site's options: {e}"),
            ));
        })
        .ok();

    // An existing theme keeps its id; a new one is whatever its manifest declares.
    let manifest: Vec<Issue> = imposed_id
        .and_then(|id| theme_id_issue(&id, &loaded.id, manifest_text.as_deref()))
        .into_iter()
        .collect();
    let size_warnings = loaded
        .smoke_outputs
        .iter()
        .filter(|(_, _, bytes)| *bytes > OUTPUT_WARN_BYTES)
        .map(|(label, template, bytes)| {
            output_size_warning(*bytes, &format!("the {label} sample shape"))
                .in_file(template.as_str(), None)
        })
        .collect();
    let (contract_step, references_step) = contract_steps(&theme_id, &loaded, live);
    OfflineResult {
        theme: theme_id,
        identity: Some(identity),
        steps: vec![
            StepReport::ran(Step::Limits, limits),
            StepReport::ran(Step::Manifest, manifest),
            StepReport::ran(Step::Compile, compile),
            StepReport::ran(Step::SmokeRenders, Vec::new()),
            contract_step,
            references_step,
        ],
        draft_engine,
        size_warnings,
        css_warnings,
    }
}

/// The report of a draft whose load failed at step `failed`: steps before it passed, `failed`
/// holds `issue`, and the steps after it up to step 6 were skipped.
fn not_loaded(
    theme: String,
    limits: Vec<Issue>,
    failed: Step,
    issue: Option<Issue>,
    css_warnings: Vec<Issue>,
) -> OfflineResult {
    let mut steps = vec![StepReport::ran(Step::Limits, limits)];
    for step in [
        Step::Manifest,
        Step::Compile,
        Step::SmokeRenders,
        Step::Contract,
        Step::AssetReferences,
    ] {
        steps.push(if step < failed {
            StepReport::ran(step, Vec::new())
        } else if step == failed {
            StepReport::ran(step, issue.clone().into_iter().collect())
        } else {
            StepReport::skipped(step, DID_NOT_LOAD)
        });
    }
    OfflineResult {
        theme,
        identity: None,
        steps,
        draft_engine: None,
        size_warnings: Vec::new(),
        css_warnings,
    }
}

/// The gate step a load stage belongs to.
fn step_of(stage: LoadStage) -> Step {
    match stage {
        LoadStage::Files => Step::Limits,
        LoadStage::Manifest => Step::Manifest,
        LoadStage::Templates | LoadStage::Compile | LoadStage::UndeclaredSettings => Step::Compile,
        LoadStage::SmokeRender => Step::SmokeRenders,
    }
}

/// The check key of an issue the host caused, not the draft: a render the server kept
/// stalling or refusing for a full render queue, through every retry
/// ([`super::host_retry`]). Still an error, since what it was to check went unchecked, but it
/// names no file of the draft, and checking again later may pass.
pub(crate) const SERVER_BUSY: &str = "server-busy";

/// A load error as a gate issue.
pub(crate) fn load_issue(error: &LoadError) -> Issue {
    let check = match error.stage {
        LoadStage::Files => "files",
        LoadStage::Manifest => "manifest",
        LoadStage::Templates => "missing-template",
        LoadStage::Compile => "compile",
        LoadStage::UndeclaredSettings => "undeclared-option",
        LoadStage::SmokeRender if error.host => SERVER_BUSY,
        LoadStage::SmokeRender if error.budget => "render-budget",
        LoadStage::SmokeRender => "render",
    };
    let issue = Issue::error(check, error.message.clone());
    match &error.path {
        Some(path) => issue.in_file(path.clone(), error.line),
        None => issue,
    }
}

/// The step 2 error for a draft whose `theme.toml` names another id than `theme_id`, if it
/// does: a theme's identity is its id, and a rename is a fork.
fn theme_id_issue(theme_id: &str, loaded_id: &str, manifest_text: Option<&str>) -> Option<Issue> {
    (loaded_id != theme_id).then(|| {
        Issue::error(
            "theme-id",
            format!(
                "theme.toml's id is {loaded_id:?}, but this is theme {theme_id:?}: a theme keeps \
                 its id (to make a new theme from this one, fork it)"
            ),
        )
        .in_file(MANIFEST, manifest_text.and_then(id_line))
    })
}

/// The line of `theme.toml` that sets the top-level `id`.
fn id_line(manifest: &str) -> Option<usize> {
    let mut offset = 0;
    for line in manifest.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            return None; // past the top-level keys
        }
        if let Some(rest) = trimmed.strip_prefix("id")
            && rest.trim_start().starts_with('=')
        {
            return Some(line_at(manifest, offset));
        }
        offset += line.len();
    }
    None
}

/// The step 8 warning for a render of `bytes` bytes of `what`.
pub(crate) fn output_size_warning(bytes: usize, what: &str) -> Issue {
    Issue::warning(
        "output-size",
        format!(
            "{what} rendered {bytes} bytes, close to the {}-byte cap a page may not exceed",
            DEFAULT_MAX_OUTPUT_BYTES
        ),
    )
}

/// Steps 5 and 6: the contract checks on the draft, judged against the same checks on the
/// live tree; with no live tree (a new theme), every finding blocks.
fn contract_steps(
    theme_id: &str,
    draft: &Loaded,
    live: Option<ThemeFiles>,
) -> (StepReport, StepReport) {
    let draft_theme = match ThemeUnderCheck::from_sources(theme_id, &draft.sources) {
        Ok(theme) => theme,
        Err(e) => {
            let issue = Issue::error("contract", format!("preparing the draft for checking: {e}"));
            return (
                StepReport::ran(Step::Contract, vec![issue.clone()]),
                StepReport::ran(Step::AssetReferences, vec![issue]),
            );
        }
    };
    let draft_report = contract::check(&draft_theme);

    // The live tree loaded when it was published, but a Ferropress upgrade may since have
    // tightened a rule. Without its report nothing can be excused as inherited, so every
    // finding of the draft blocks, and the report says why.
    let mut notes = Vec::new();
    let live_report = match live.map(load_theme_detailed) {
        None => None,
        Some(Ok(loaded)) => match ThemeUnderCheck::from_sources(theme_id, &loaded.sources) {
            Ok(theme) => Some(contract::check(&theme)),
            Err(e) => {
                notes.push(live_unchecked(&e.to_string()));
                None
            }
        },
        Some(Err(e)) => {
            notes.push(live_unchecked(&e.message));
            None
        }
    };
    let results = draft_report.results(live_report.as_ref());
    let mut contract_issues = notes.clone();
    let mut reference_issues = notes;
    for result in results {
        let issues = finding_issues(&result, &draft_theme);
        if result.check == Check::AssetUrlsResolve {
            reference_issues.extend(issues);
        } else {
            contract_issues.extend(issues);
        }
    }
    (
        StepReport::ran(Step::Contract, contract_issues),
        StepReport::ran(Step::AssetReferences, reference_issues),
    )
}

fn live_unchecked(reason: &str) -> Issue {
    Issue::warning(
        "live-unchecked",
        format!(
            "the live tree does not load ({reason}), so no finding of the draft can be excused \
             as one the live tree already had"
        ),
    )
}

/// One gate issue per finding of `result`: an error for a finding the draft introduced, a
/// warning for one the live tree has too.
fn finding_issues(result: &CheckResult, theme: &ThemeUnderCheck) -> Vec<Issue> {
    result
        .findings
        .iter()
        .map(|judged| {
            let f = &judged.finding;
            let message = match judged.status {
                Status::Warn => format!(
                    "{} ({}): {} (the live theme has this too, so it does not block)",
                    f.check, f.subject, f.message
                ),
                _ => format!("{} ({}): {}", f.check, f.subject, f.message),
            };
            let issue = match judged.status {
                Status::Warn => Issue::warning(f.check.key(), message),
                _ => Issue::error(f.check.key(), message),
            };
            let line = (f.check == Check::AssetUrlsResolve)
                .then(|| {
                    let asset = f.subject.strip_prefix("asset ")?;
                    let source = theme.templates.iter().find(|(n, _)| *n == f.template)?;
                    asset_ref_line(&source.1, asset)
                })
                .flatten();
            issue.in_file(f.template.clone(), line)
        })
        .collect()
}

/// The line of the first `asset_url(…)` call in `source` naming `asset`.
fn asset_ref_line(source: &str, asset: &str) -> Option<usize> {
    let quoted = [format!("\"{asset}\""), format!("'{asset}'")];
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        if line.contains("asset_url") && quoted.iter().any(|q| line.contains(q.as_str())) {
            return Some(line_at(source, offset));
        }
        offset += line.len();
    }
    None
}

/// The 1-based line of byte `offset` in `bytes`, which may not be UTF-8.
fn line_at_bytes(bytes: &[u8], offset: usize) -> usize {
    bytes[..offset.min(bytes.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}
