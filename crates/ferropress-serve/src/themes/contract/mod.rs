//! The **theme contract checks**, as a runtime module: the structural rules every theme must
//! honor to work with core's render path, whatever its own markup, copy or styling. A theme
//! is rendered against probe contexts (distinctive injected values, see [`probes`]) and its
//! templates are scanned statically; nothing here asserts anything about any particular
//! theme's wording, class names or scripts (CLAUDE.md §4: core ships no consumer-specific
//! anything).
//!
//! The checks ([`Check`]):
//! - every literal `asset_url('…')` in every template names a file the theme ships;
//! - every widget area the theme declares renders its widgets' title and unescaped body;
//! - the pager carries the `data-fp-rows` / `data-fp-pager` / `data-fp-next` hooks (and the
//!   last page no `data-fp-next`);
//! - a term archive and a date archive each surface `archive.name`, as a distinct branch,
//!   keeping the pager hooks;
//! - term chips surface their `name` and `href` on a single page and on a listing row, or,
//!   for a theme declaring `[listing] terms = false`, listing rows render the same whatever
//!   their terms;
//! - every canonical page shape renders without error (including `404.html` when shipped, and
//!   every page template the theme declares, with a body of several `<h2>` sections);
//! - with `features.search` false, no page mounts the search island;
//! - a listing row's `body`, when shown as markup, is written unescaped;
//! - a layout and a spacer in a post's body reach the page as rendered, and the theme's
//!   stylesheets use the layout hooks (`.fp-layout`, `.fp-cell`, the size properties and
//!   `data-stack`), so an author's columns show as columns;
//! - every block style the theme declares (`[block_styles]`) has a rule naming its class
//!   (`.fp-style-<name>`) in the theme's CSS, so a style the editor offers draws something;
//! - every font size the theme declares (`[[font_sizes]]`) has one naming `.fp-size-<name>`;
//! - every text colour the theme declares (`[[colors]]`) has one naming `.fp-color-<name>`;
//! - a theme's `form.html`, when shipped, shows every form result's message, and on an
//!   invalid result the form again, unescaped;
//! - every search box sends `s` to the results page (`/`, by GET), and a shipped `search.html`
//!   shows the words searched for and each result's title and link.
//! - a page template that opts in to `recent_posts` shows at least one of them, and renders
//!   with none.
//!
//! Three callers share them: the external-theme tests (`cargo test -p ferropress-serve --lib
//! external_theme`, which `xtask theme-contract-check` runs against a theme author's own
//! themes dir), and — from P1 — the theme-editing validation gate, which runs them on the live
//! tree and on the draft and compares the two with [`ContractReport::results`]: a check the
//! draft breaks is a failure, one the live tree already failed only a warning
//! (`docs/design/theme-editing.md`, section 4.2 and Q9).
//!
//! Whether a theme folder LOADS at all (manifest, templates, compile, the declared-options
//! rule and the boot smoke renders) is not a contract check: that is [`super::ThemeRegistry`]'s
//! load path, which a theme must pass before it can be checked here.

use std::collections::BTreeSet;
use std::fmt;

use ferropress_theme::{ThemeEngine, ThemeError};
use serde::Serialize;

use super::{ThemeRegistry, ThemeSources, register_engine};
use crate::block_styles::BlockStyleOption;
use crate::colors::ColorOption;
use crate::font_sizes::FontSizeOption;

mod asset_refs;
mod block_styles;
mod checks;
mod colors;
#[cfg(test)]
mod colors_tests;
mod font_sizes;
mod form_result;
mod layout;
pub(crate) mod probes;
mod recent_posts;
mod search;
mod term_chips;
mod term_chips_scan;
#[cfg(test)]
mod term_chips_tests;
#[cfg(test)]
pub(crate) mod tests;
mod widget_areas;

/// One contract check. Its [`key`](Self::key) is the stable name results carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Check {
    /// Every literal `asset_url("…")` in every template (any branch, comments excluded) names
    /// a file under the theme's `assets/`.
    AssetUrlsResolve,
    /// Every declared widget area renders a widget's title and unescaped body on some page
    /// that can show it: a post, page or declared page template, the front page or an
    /// archive, the not-found page or a form's result page.
    WidgetAreasRender,
    /// The listing pager carries the endless-scroll hook attributes.
    PagerHooks,
    /// A term archive surfaces `archive.name` (only on the archive branch) and keeps the
    /// pager hooks; the empty archive renders.
    ArchiveIdentity,
    /// Term chips surface their `name` and `href` on a single page and a listing row (at least
    /// one of a category-like and a tag-like chip). A theme declaring `[listing] terms = false`
    /// is held instead to listing rows that render the same with terms as without.
    TermChips,
    /// Every canonical page shape renders without error.
    CanonicalShapesRender,
    /// With `features.search` false, no page mounts the search island.
    SearchOmittedWithoutBackend,
    /// A listing row's `body`, if shown as markup, is not escaped.
    ListingBodyUnescaped,
    /// A layout and a spacer in a single page's body render as core wrote them, and the
    /// theme's stylesheets use every layout hook.
    LayoutBlocks,
    /// Every declared block style has a rule naming `.fp-style-<name>` in the theme's CSS.
    /// A theme that declares none passes.
    BlockStyles,
    /// Every declared font size has a rule naming `.fp-size-<name>` in the theme's CSS. A
    /// theme that declares none passes.
    FontSizes,
    /// Every declared text colour has a rule naming `.fp-color-<name>` in the theme's CSS.
    /// A theme that declares none passes.
    Colors,
    /// A shipped `form.html` renders every form result's status, shows its message, and on
    /// `invalid` writes the form again unescaped.
    FormResult,
    /// Every form with a field named `s`, on every page shape with `features.search` true,
    /// sends it to `/` by GET; a shipped `search.html` renders with results, with none and
    /// with no words, and shows the words and each result's title and link.
    Search,
    /// Every page template that opts in to `recent_posts` shows at least one listed post's
    /// title and url, and renders with none. A theme whose templates opt in nowhere passes.
    RecentPosts,
}

impl Check {
    /// Every check, in the order [`check`] runs them.
    pub const ALL: [Check; 15] = [
        Check::AssetUrlsResolve,
        Check::WidgetAreasRender,
        Check::PagerHooks,
        Check::ArchiveIdentity,
        Check::TermChips,
        Check::CanonicalShapesRender,
        Check::SearchOmittedWithoutBackend,
        Check::ListingBodyUnescaped,
        Check::LayoutBlocks,
        Check::BlockStyles,
        Check::FontSizes,
        Check::Colors,
        Check::FormResult,
        Check::Search,
        Check::RecentPosts,
    ];

    /// The check's stable name, as it is serialized (`"pager-hooks"`, …).
    pub fn key(self) -> &'static str {
        match self {
            Check::AssetUrlsResolve => "asset-urls-resolve",
            Check::WidgetAreasRender => "widget-areas-render",
            Check::PagerHooks => "pager-hooks",
            Check::ArchiveIdentity => "archive-identity",
            Check::TermChips => "term-chips",
            Check::CanonicalShapesRender => "canonical-shapes-render",
            Check::SearchOmittedWithoutBackend => "search-omitted-without-backend",
            Check::ListingBodyUnescaped => "listing-body-unescaped",
            Check::LayoutBlocks => "layout-blocks",
            Check::BlockStyles => "block-styles",
            Check::FontSizes => "font-sizes",
            Check::Colors => "colors",
            Check::FormResult => "form-result",
            Check::Search => "search",
            Check::RecentPosts => "recent-posts",
        }
    }
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// One way a theme breaks a check, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// The check broken.
    pub check: Check,
    /// The file the finding is about: a template (`"home.html"`, …), or `theme.toml` for a
    /// declared widget area no page shows.
    pub template: String,
    /// What, within the check, failed: a page shape (`"page 1"`, `"archive"`), a widget area
    /// (`"area sidebar"`) or an asset reference (`"asset css/site.css"`). Stable across runs
    /// and independent of the theme's output, so a base and a draft can be compared by
    /// `(check, template, subject)`.
    pub subject: String,
    /// What is wrong, for a person.
    pub message: String,
    /// The rendered output that shows the problem, when a render showed it (not for a render
    /// error or a static scan). Kept apart from `message` so a caller can show, trim or drop
    /// a whole page as it sees fit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rendered: Option<String>,
}

impl Finding {
    /// Whether `other` is the same failure (same check, template and subject), whatever its
    /// message says.
    fn same_place(&self, other: &Finding) -> bool {
        self.check == other.check
            && self.template == other.template
            && self.subject == other.subject
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {} ({}): {}",
            self.check, self.template, self.subject, self.message
        )?;
        if let Some(rendered) = &self.rendered {
            write!(f, "; was:\n{rendered}")?;
        }
        Ok(())
    }
}

/// How a check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// No findings.
    Pass,
    /// Findings, but each was already a finding of the base it is compared against.
    Warn,
    /// At least one finding that is new (or there is no base).
    Fail,
}

/// A finding with the status it gets in [`ContractReport::results`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JudgedFinding {
    /// [`Status::Warn`] when the base has the same finding, else [`Status::Fail`].
    pub status: Status,
    #[serde(flatten)]
    pub finding: Finding,
}

/// One check's outcome: the worst status of its findings, [`Status::Pass`] when it has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckResult {
    pub check: Check,
    pub status: Status,
    pub findings: Vec<JudgedFinding>,
}

/// The outcome of running contract checks on one theme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContractReport {
    /// The theme checked.
    pub theme: String,
    /// The checks that ran, in run order.
    pub checks: Vec<Check>,
    /// Every finding, in run order.
    pub findings: Vec<Finding>,
}

impl ContractReport {
    /// Whether every check that ran passed.
    pub fn passed(&self) -> bool {
        self.findings.is_empty()
    }

    /// The findings of `check`.
    pub fn findings_of(&self, check: Check) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(move |f| f.check == check)
    }

    /// One result per check that ran. With no `base`, every finding fails its check. With a
    /// `base` (the same checks run on the theme as it was before an edit), a finding the base
    /// also has — same check, template and subject — only warns, so an existing gap does not
    /// block an edit, while anything the edit broke fails.
    pub fn results(&self, base: Option<&ContractReport>) -> Vec<CheckResult> {
        self.checks
            .iter()
            .map(|&check| {
                let findings: Vec<JudgedFinding> = self
                    .findings_of(check)
                    .map(|f| {
                        let inherited =
                            base.is_some_and(|b| b.findings.iter().any(|bf| bf.same_place(f)));
                        JudgedFinding {
                            status: if inherited {
                                Status::Warn
                            } else {
                                Status::Fail
                            },
                            finding: f.clone(),
                        }
                    })
                    .collect();
                let status = if findings.iter().any(|f| f.status == Status::Fail) {
                    Status::Fail
                } else if findings.is_empty() {
                    Status::Pass
                } else {
                    Status::Warn
                };
                CheckResult {
                    check,
                    status,
                    findings,
                }
            })
            .collect()
    }
}

impl fmt::Display for ContractReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.passed() {
            return write!(f, "{}: every contract check passed", self.theme);
        }
        write!(
            f,
            "{}: {} contract finding(s)",
            self.theme,
            self.findings.len()
        )?;
        for finding in &self.findings {
            write!(f, "\n  {finding}")?;
        }
        Ok(())
    }
}

/// Everything the checks read about one theme. Built from a registry with
/// [`from_registry`](Self::from_registry), or by any other theme source that can produce an
/// engine with the theme's templates registered under the canonical names.
pub struct ThemeUnderCheck {
    /// The theme id, for the report.
    pub id: String,
    /// The theme's engine, built with its declared option defaults.
    pub engine: ThemeEngine,
    /// The widget areas the theme declares, `(key, label)`.
    pub widget_areas: Vec<(String, String)>,
    /// The page templates the theme declares, `(name, label)` (its file is
    /// `page-<name>.html`; the built-in Full width is not listed).
    pub page_templates: Vec<(String, String)>,
    /// The declared page templates that opt in to `recent_posts`, `(name, count)`.
    pub recent_posts: Vec<(String, usize)>,
    /// Whether the theme's listing rows show their post's terms (`[listing] terms`, default
    /// `true`).
    pub listing_terms: bool,
    /// The block styles the theme declares (`[block_styles]`).
    pub block_styles: Vec<BlockStyleOption>,
    /// The font sizes the theme declares (`[[font_sizes]]`).
    pub font_sizes: Vec<FontSizeOption>,
    /// The text colours the theme declares (`[[colors]]`).
    pub colors: Vec<ColorOption>,
    /// The theme's template sources, `(template name, source)`, for the static scans.
    pub templates: Vec<(String, String)>,
    /// Every asset path the theme ships (relative to its `assets/`).
    pub asset_paths: BTreeSet<String>,
    /// The theme's stylesheets, `(asset path, text)`: every `.css` asset, for the static
    /// scan of which block hooks it styles.
    pub stylesheets: Vec<(String, String)>,
}

/// Why a theme could not be prepared for checking.
#[derive(Debug)]
pub enum ContractError {
    /// The id is not a theme the registry holds (the registry's fallback to the default theme
    /// would otherwise check the wrong theme).
    NotRegistered(String),
    /// The theme's engine did not build.
    Build { id: String, source: ThemeError },
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContractError::NotRegistered(id) => write!(f, "no theme {id:?} is registered"),
            ContractError::Build { id, source } => write!(f, "building theme {id:?}: {source}"),
        }
    }
}

impl std::error::Error for ContractError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ContractError::NotRegistered(_) => None,
            ContractError::Build { source, .. } => Some(source),
        }
    }
}

impl ThemeUnderCheck {
    /// Theme `id` of `registry`, its engine built with the declared option defaults (no stored
    /// option values), as the tests and a freshly loaded theme see it.
    pub fn from_registry(registry: &ThemeRegistry, id: &str) -> Result<Self, ContractError> {
        let sources = registry
            .themes
            .get(id)
            .ok_or_else(|| ContractError::NotRegistered(id.to_owned()))?;
        Self::from_sources(id, sources)
    }

    /// The theme with id `id` and `sources`, registered or not (the validation gate checks a
    /// draft that is in no registry), its engine built with the declared option defaults.
    pub(super) fn from_sources(id: &str, sources: &ThemeSources) -> Result<Self, ContractError> {
        let engine =
            register_engine(id, sources, &sources.settings.defaults()).map_err(|source| {
                ContractError::Build {
                    id: id.to_owned(),
                    source,
                }
            })?;
        Ok(Self {
            id: id.to_owned(),
            engine,
            widget_areas: sources.widget_areas.clone(),
            page_templates: sources.declared_page_templates(),
            recent_posts: sources.recent_posts_templates(),
            listing_terms: sources.listing.terms,
            block_styles: sources.block_styles.clone(),
            font_sizes: sources.font_sizes.clone(),
            colors: sources.colors.clone(),
            templates: sources.template_sources(),
            asset_paths: sources.assets.paths().map(str::to_owned).collect(),
            stylesheets: sources
                .assets
                .paths()
                .filter(|path| path.ends_with(".css"))
                .filter_map(|path| {
                    let asset = sources.assets.get(path)?;
                    Some((
                        path.to_owned(),
                        String::from_utf8_lossy(&asset.bytes).into_owned(),
                    ))
                })
                .collect(),
        })
    }
}

/// Run every contract check on `theme`.
pub fn check(theme: &ThemeUnderCheck) -> ContractReport {
    check_only(theme, &Check::ALL)
}

/// Run only `checks` on `theme`, in the order given.
pub fn check_only(theme: &ThemeUnderCheck, checks: &[Check]) -> ContractReport {
    let mut findings = Vec::new();
    for &check in checks {
        findings.extend(run(theme, check));
    }
    ContractReport {
        theme: theme.id.clone(),
        checks: checks.to_vec(),
        findings,
    }
}

/// The findings of one check.
fn run(theme: &ThemeUnderCheck, check: Check) -> Vec<Finding> {
    match check {
        Check::AssetUrlsResolve => asset_refs::asset_urls_resolve(theme),
        Check::WidgetAreasRender => widget_areas::widget_areas_render(theme),
        Check::PagerHooks => checks::pager_hooks(theme),
        Check::ArchiveIdentity => checks::archive_identity(theme),
        Check::TermChips => term_chips::term_chips(theme),
        Check::CanonicalShapesRender => checks::canonical_shapes_render(theme),
        Check::SearchOmittedWithoutBackend => checks::search_omitted_without_backend(theme),
        Check::ListingBodyUnescaped => checks::listing_body_unescaped(theme),
        Check::LayoutBlocks => layout::layout_blocks(theme),
        Check::BlockStyles => block_styles::block_styles(theme),
        Check::FontSizes => font_sizes::font_sizes(theme),
        Check::Colors => colors::colors(theme),
        Check::FormResult => form_result::form_result(theme),
        Check::Search => search::search(theme),
        Check::RecentPosts => recent_posts::recent_posts(theme),
    }
}
