//! # ferropress-theme
//!
//! The MiniJinja host that renders a page's *chrome* (head, nav, layout, footer)
//! around content that has **already** been turned into HTML by
//! [`ferropress_render`]. This is the second half of the one-shared-renderer
//! invariant: blocks become HTML in exactly one place (`ferropress-render`), and
//! templates here only position the resulting string — they never see blocks.
//!
//! ## Sandbox
//!
//! Themes are authored by untrusted third parties (and, with live theme editing, typed into the
//! admin by whoever holds theme access), so the template host is sandboxed. Every render runs
//! under four limits ([`SandboxLimits`]):
//!
//! * **an allow-list** of functions, filters and tests ([`sandbox`]); anything else is an
//!   unknown function or filter, refused when the template is rendered;
//! * **fuel**, MiniJinja's deterministic instruction budget, so a runaway loop fails the same
//!   way every time ([`ThemeError::OutOfFuel`]);
//! * **a CPU-time budget**, the CPU time of the render pool thread running the render, counted
//!   from when the render starts there ([`ThemeError::Timeout`]);
//! * **an output cap**, enforced as the page is written ([`ThemeError::OutputTooLarge`]; see the
//!   gap below for output captured inside the template);
//!
//! plus MiniJinja's recursion limit and unconditional HTML autoescape.
//!
//! The sandbox does not bound memory. A single operator can build a value of any size (`"x" * n`,
//! or `s ~ s` doubled in a loop), and MiniJinja buffers captured output in its own string
//! (`{% set x %}…{% endset %}`, `{% filter %}`, macro and `caller()` bodies), where neither the
//! output cap nor a timed-out render's stop applies. Fuel bounds how many steps run, not how
//! much they allocate, and MiniJinja has no hook to cap either. This is accepted because only
//! Administrators, already trusted with site-wide script, can edit a theme; see
//! `docs/design/theme-editing.md` section 5.1, which also says what must change first if that
//! ever widens.
//!
//! ## Render pool
//!
//! Every render runs on a fixed pool of dedicated threads (one per core, fed by a bounded
//! queue), never on the caller's thread. A server awaits [`ThemeEngine::render_async`], so a
//! slow or refused render never holds an async runtime worker, and other requests keep being
//! answered while renders run. The CPU-time budget counts from when a render starts running, so
//! neither queueing nor a stalled host fails a template. A separate, much longer wall-clock limit
//! ([`SandboxLimits::render_wall_time`]) counts from submission, so no caller waits forever:
//! when it passes first the render fails with [`ThemeError::Stalled`], the host's failure, and a
//! render still queued then is dropped unrun. A full queue refuses at once
//! ([`ThemeError::Overloaded`]). [`ThemeEngine::render`] blocks on the same pool, for callers
//! off the async request path (theme loading, the contract checker, tests).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use minijinja::Environment;
use serde::Serialize;
use thiserror::Error;

mod budget;
mod cpu_clock;
mod pool;
pub mod sandbox;

pub use sandbox::{DEFAULT_FUEL, DEFAULT_MAX_OUTPUT_BYTES, SandboxLimits};

/// Errors raised while rendering page chrome.
#[derive(Debug, Error)]
pub enum ThemeError {
    /// The underlying MiniJinja template failed to parse or render. A call to a function,
    /// filter or test outside the [`sandbox`] allow-list lands here, as MiniJinja's
    /// unknown-function, unknown-filter or unknown-test error.
    #[error("template error: {0}")]
    Template(#[from] minijinja::Error),
    /// The rendered page exceeded the sandbox output cap.
    #[error("rendering {template:?} exceeded its {limit}-byte output cap")]
    OutputTooLarge { template: String, limit: usize },
    /// The render spent its whole [`SandboxLimits::fuel`] instruction budget.
    #[error("rendering {template:?} ran out of its {limit}-instruction fuel budget")]
    OutOfFuel { template: String, limit: u64 },
    /// The render used its whole [`SandboxLimits::render_cpu_time`]: the template's own work
    /// took too long. The caller stopped waiting; the pool thread running it was told to stop.
    #[error("rendering {template:?} used up its {} ms CPU time budget", limit.as_millis())]
    Timeout { template: String, limit: Duration },
    /// The render did not finish within [`SandboxLimits::render_wall_time`] of being queued,
    /// although it had not used its CPU-time budget: it waited in the render queue, or the host
    /// stalled the thread running it. The host's failure, not the template's. `cpu_used` is
    /// how much of the CPU-time budget it had used, `None` if it had not started. The caller
    /// stopped waiting; the render, if it started, was told to stop.
    #[error("{}", stalled_message(template, *limit, *cpu_used))]
    Stalled {
        template: String,
        limit: Duration,
        cpu_used: Option<Duration>,
    },
    /// The render pool's threads could not be started.
    #[error("could not start the theme render pool: {0}")]
    Worker(#[source] std::io::Error),
    /// The render panicked (the pool thread survives it).
    #[error("rendering {template:?} panicked")]
    WorkerPanicked { template: String },
    /// The render pool's queue was full, so the render was refused without being queued.
    #[error("rendering {template:?} was refused: the render queue is full ({capacity} waiting)")]
    Overloaded { template: String, capacity: usize },
}

impl ThemeError {
    /// Whether the render was refused for exceeding a sandbox budget (fuel, CPU time, output
    /// size, the wall-clock limit, or room in the render queue) rather than failing on its own
    /// terms.
    pub fn is_budget(&self) -> bool {
        matches!(
            self,
            Self::OutOfFuel { .. }
                | Self::Timeout { .. }
                | Self::Stalled { .. }
                | Self::OutputTooLarge { .. }
                | Self::Overloaded { .. }
        )
    }

    /// Whether the templates being rendered caused the failure: a template error, or a
    /// sandbox budget the render itself spent (fuel, CPU time, output size), or a panic inside
    /// it. `false` for a refusal the host made on its own account (a full render queue, a
    /// render pool that could not start, a render the host stalled past its wall-clock
    /// limit), which another set of templates would meet too.
    /// Theme editing's fallback engine re-renders a request with the previous revision only
    /// for a template fault.
    pub fn is_template_fault(&self) -> bool {
        match self {
            Self::Template(_)
            | Self::OutputTooLarge { .. }
            | Self::OutOfFuel { .. }
            | Self::Timeout { .. }
            | Self::WorkerPanicked { .. } => true,
            Self::Worker(_) | Self::Overloaded { .. } | Self::Stalled { .. } => false,
        }
    }
}

/// The text of [`ThemeError::Stalled`], which says where the time went.
fn stalled_message(template: &str, limit: Duration, cpu_used: Option<Duration>) -> String {
    let wait = match cpu_used {
        None => "it was still waiting in the render queue".to_owned(),
        Some(used) => format!(
            "it had used only {} ms of CPU time, so the server stalled it",
            used.as_millis()
        ),
    };
    format!(
        "rendering {template:?} did not finish within its {} ms wall-clock limit: {wait} \
         (the server was stalled or overloaded; not a fault of the template)",
        limit.as_millis()
    )
}

/// Convenience result alias for this crate.
pub type Result<T> = std::result::Result<T, ThemeError>;

/// A sandboxed MiniJinja host that owns a set of theme templates and renders
/// page chrome around pre-rendered content.
pub struct ThemeEngine {
    /// Shared with render workers. Setters go through [`Arc::make_mut`], so a worker still
    /// running an earlier render keeps the environment it started with.
    env: Arc<Environment<'static>>,
    limits: SandboxLimits,
    /// Renders of this engine whose callers are still waiting for them (see
    /// [`renders_awaited`](Self::renders_awaited)).
    awaited: Arc<AtomicUsize>,
    /// The listing excerpt length the theme declared (see
    /// [`set_listing_excerpt_chars`](Self::set_listing_excerpt_chars)); `None` until set.
    listing_excerpt_chars: Option<usize>,
    /// The templates that opt in to a list of recent posts, by template name, with how many
    /// posts each lists (see [`set_recent_posts`](Self::set_recent_posts)).
    recent_posts: BTreeMap<String, usize>,
}

impl ThemeEngine {
    /// Build a theme host with the given sandbox limits: an environment holding only the
    /// [`sandbox`] allow-list, with the in-engine guards applied.
    pub fn new(limits: SandboxLimits) -> Self {
        let env = Arc::new(sandbox::sandboxed_environment(&limits));
        Self {
            env,
            limits,
            awaited: Arc::new(AtomicUsize::new(0)),
            listing_excerpt_chars: None,
            recent_posts: BTreeMap::new(),
        }
    }

    /// Record the length, in characters, the theme wants a listing row's derived excerpt cut
    /// to. This crate only carries the number with the theme's templates, so every engine
    /// built from one theme answers the same; the caller (the serve layer) validates it and
    /// does the cutting when it shapes a listing's context.
    pub fn set_listing_excerpt_chars(&mut self, chars: usize) {
        self.listing_excerpt_chars = Some(chars);
    }

    /// The listing excerpt length set with
    /// [`set_listing_excerpt_chars`](Self::set_listing_excerpt_chars), or `None` when none
    /// was (the caller's default applies).
    pub fn listing_excerpt_chars(&self) -> Option<usize> {
        self.listing_excerpt_chars
    }

    /// Record that template `template` lists the site's `count` most recent posts. Like the
    /// excerpt length, this crate only carries the number with the theme's templates; the
    /// serve layer validates it and supplies the posts when it renders that template.
    pub fn set_recent_posts(&mut self, template: impl Into<String>, count: usize) {
        self.recent_posts.insert(template.into(), count);
    }

    /// How many recent posts template `template` lists, as set with
    /// [`set_recent_posts`](Self::set_recent_posts); `None` for a template that lists none.
    pub fn recent_posts_for(&self, template: &str) -> Option<usize> {
        self.recent_posts.get(template).copied()
    }

    /// How many renders of this engine are submitted and still awaited by their callers:
    /// queued or running on the render pool, counted from the call to [`render`](Self::render)
    /// or [`render_async`](Self::render_async) until it returns, or until the future resolves
    /// or is dropped. A render a caller gave up on (a timeout, a dropped future) no longer
    /// counts, even while its pool thread winds down.
    ///
    /// Because a render is awaited without holding the caller's thread, this can exceed the
    /// number of threads serving requests; a reading taken by a task while it is more than
    /// that proves no render holds a runtime worker.
    pub fn renders_awaited(&self) -> usize {
        self.awaited.load(Ordering::Relaxed)
    }

    /// The limits this engine renders under.
    pub fn limits(&self) -> &SandboxLimits {
        &self.limits
    }

    /// Register a (theme-author-supplied, untrusted) template by name.
    pub fn add_template(&mut self, name: String, source: String) -> Result<()> {
        Arc::make_mut(&mut self.env).add_template_owned(name, source)?;
        Ok(())
    }

    /// Install the `asset_url(path)` template function: it maps a theme-relative asset path
    /// (`"css/site.css"`) to the public URL `urls` holds for it, and fails the render with a
    /// clear message for a path the theme does not ship. The caller (the serve layer) owns the
    /// URL scheme; this crate only exposes the lookup to templates. Installing it again
    /// replaces the previous map.
    ///
    /// The URLs are emitted as SAFE strings (not autoescaped), so a stylesheet link reads
    /// `/_fp/theme/...` rather than `&#x2f;_fp&#x2f;...`. The caller must therefore hand over
    /// only URLs free of HTML-special characters (`&`, `<`, `>`, `"`, `'`); the serve layer's
    /// are, since it percent-encodes every path segment.
    pub fn set_asset_urls(&mut self, urls: BTreeMap<String, String>) {
        let urls = Arc::new(urls);
        Arc::make_mut(&mut self.env).add_function(
            "asset_url",
            move |path: &str| -> std::result::Result<minijinja::Value, minijinja::Error> {
                urls.get(path)
                    .cloned()
                    .map(minijinja::Value::from_safe_string)
                    .ok_or_else(|| {
                        minijinja::Error::new(
                            minijinja::ErrorKind::InvalidOperation,
                            format!(
                                "asset_url: the theme has no asset {path:?} (paths are relative to \
                             the theme's assets/ folder, e.g. \"css/site.css\")"
                            ),
                        )
                    })
            },
        );
    }

    /// A copy of this engine whose `asset_url` maps to `urls` (see
    /// [`set_asset_urls`](Self::set_asset_urls)), this engine left as it is. Cheap: the copy
    /// shares the compiled templates, and only the function table is copied. For rendering
    /// one tree under a URL prefix that differs per response (the theme preview), so each
    /// page holds the real URLs, however a template transforms them.
    pub fn with_asset_urls(&self, urls: BTreeMap<String, String>) -> Self {
        let mut copy = Self {
            env: Arc::clone(&self.env),
            limits: self.limits.clone(),
            awaited: Arc::clone(&self.awaited),
            listing_excerpt_chars: self.listing_excerpt_chars,
            recent_posts: self.recent_posts.clone(),
        };
        copy.set_asset_urls(urls);
        copy
    }

    /// Install a template global `name` holding `value` (serialized once, here). Installing
    /// the same name again replaces it. Values are autoescaped like any context value.
    pub fn set_global<T: Serialize>(&mut self, name: &'static str, value: &T) {
        Arc::make_mut(&mut self.env).add_global(name, minijinja::Value::from_serialize(value));
    }

    /// The variables template `name` reads without defining them itself, as dotted paths
    /// (`theme_settings.layout` for `{{ theme_settings.layout }}`); `None` when no template
    /// is registered under `name`. Static: only attribute access written out in the source
    /// is seen, not a subscript with a computed key.
    pub fn referenced_variables(&self, name: &str) -> Option<HashSet<String>> {
        let template = self.env.get_template(name).ok()?;
        Some(template.undeclared_variables(true))
    }

    /// Whether a template is registered under `name` — lets a caller pick an OPTIONAL
    /// template (one a theme may omit) and fall back when it is absent, without matching
    /// on a render error.
    pub fn has_template(&self, name: &str) -> bool {
        self.env.get_template(name).is_ok()
    }

    /// Render the named template with a serializable context, within the sandbox budget, and
    /// block the calling thread until it is done. For callers off the async request path (the
    /// load-time smoke renders, the contract checks); request handlers use
    /// [`render_async`](Self::render_async).
    ///
    /// The caller shapes the context (site settings, page fields, and the
    /// already-rendered block body from `ferropress-render`); the template frames
    /// it. Any pre-rendered HTML in the context is emitted through the `| safe`
    /// filter — everything else auto-escapes UNCONDITIONALLY (every template
    /// name, not just ones ending in `.html`; see [`sandbox`]).
    ///
    /// The render runs on the render pool with the fuel, time and output limits of
    /// [`SandboxLimits`]; this blocks for at most [`SandboxLimits::render_wall_time`] (plus the
    /// context's serialization, which is the host's own data).
    pub fn render<C: Serialize>(&self, template: &str, ctx: &C) -> Result<String> {
        // An unknown template fails here, on the caller, without using the pool.
        self.env.get_template(template)?;
        let ctx = minijinja::Value::from_serialize(ctx);
        let _awaiting = Awaiting::start(&self.awaited);
        budget::render_blocking(pool::global()?, &self.env, template, ctx, &self.limits)
    }

    /// [`render`](Self::render) for async callers: the context is serialized now, the render
    /// runs on the render pool, and the returned future awaits it within its budgets without
    /// ever blocking a runtime thread. The future owns everything it needs (it borrows neither
    /// the engine nor the context), and dropping it abandons the render.
    ///
    /// Must be awaited inside a Tokio runtime with its timer enabled.
    pub fn render_async<C: Serialize>(
        &self,
        template: &str,
        ctx: &C,
    ) -> impl std::future::Future<Output = Result<String>> + Send + 'static {
        let checked = self
            .env
            .get_template(template)
            .map(|_| ())
            .map_err(ThemeError::from);
        let ctx = minijinja::Value::from_serialize(ctx);
        let rendering = checked
            .and_then(|()| pool::global())
            .map(|pool| budget::render_async(pool, &self.env, template, ctx, &self.limits));
        // Counted from now, not from the first poll, as the render is queued now.
        let awaiting = Awaiting::start(&self.awaited);
        async move {
            let _awaiting = awaiting;
            rendering?.await
        }
    }
}

/// One caller waiting on a render, counted in [`ThemeEngine::renders_awaited`] from
/// [`start`](Self::start) until dropped.
struct Awaiting(Arc<AtomicUsize>);

impl Awaiting {
    fn start(awaited: &Arc<AtomicUsize>) -> Self {
        awaited.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(awaited))
    }
}

impl Drop for Awaiting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod pool_tests;
#[cfg(test)]
mod stall_tests;
#[cfg(test)]
mod tests;
