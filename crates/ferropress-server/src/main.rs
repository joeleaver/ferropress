//! Ferropress server entrypoint — THE composition root.
//!
//! This is the ONLY place concrete adapters are selected and injected into the
//! ports (invariant #6). It boots, in one owned process:
//!   * the rhypedb store (`EmbeddedStore`, or `RemoteStore` only when
//!     explicitly configured -> `RhypeStore`; see [`store_select`]),
//!   * the local-FS blob store (`LocalFsBlobStore` -> `BlobStore`),
//!   * the env/dotenv secret store (`EnvSecretStore` -> `SecretStore`),
//!   * the tokio-cron scheduler (`TokioCronScheduler` -> `Scheduler`),
//!   * the cert source (`AcmeCertSource` -> `CertSource`),
//!   * the static-serve regen loop (`ServeEngine`),
//!   * the plugin host (`PluginHost`),
//!   * the owned HTTP server (`ferropress_http::serve`).
//!
//! HTTP / serve / render / plugin host / DB engine are OWNED in process — not
//! behind a port. Only the five data/edge ports above are injected.

mod accounts;
mod bootstrap;
mod commands;
mod config;
mod forms;
mod import_cli;
mod store_select;
mod theme_bases;
mod theme_cli;
mod tokens;

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;

use ferropress_auth::SigningKey;
use ferropress_core::ports::{BlobStore, CertSource, Scheduler, SecretRef, SecretStore};
use ferropress_core::store::RhypeStore;

use crate::bootstrap::{bootstrap_admin_config, provision_bootstrap_admin};
use crate::commands::{create_post_cmd, create_user_cmd, set_password_cmd};
use crate::config::{Cli, Command, ServerConfig, TlsMode};
use crate::store_select::{seed_on_start, select_store, with_plugin_capabilities};
use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_cert_acme::{AcmeCertSource, AcmeConfig};
use ferropress_http::{AdminConfig, AppState, FormIntake};
use ferropress_plugin_host::PluginHost;
use ferropress_sched_tokiocron::TokioCronScheduler;
use ferropress_secrets_env::EnvSecretStore;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;
use ferropress_serve::{
    AuthorsHandle, Clock, CommentCountsHandle, ContentIndexHandle, HookBridge, ImportedLinksHandle,
    MediaAliasHandle, MenuHandle, RedirectHandle, ScheduledPublisher, SearchIndexHandle,
    ServeEngine, SettingsHandle, SiteFileHandle, TaxonomyHandle, ThemeHandle, ThemeRegistry,
    WidgetHandle, backfill_page_paths, load_author_directory, load_content_index, load_menus,
    load_site_settings, load_taxonomies, load_widget_board,
};

/// The `SecretStore` key holding the admin session signing secret. When unset, the
/// admin API is disabled (a public-only deployment).
const ADMIN_SECRET_KEY: &str = "FERROPRESS_ADMIN_SECRET";

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    match Cli::parse().command {
        Command::Serve(cfg) => run_server(cfg).await,
        Command::Post(args) => create_post_cmd(args).await,
        Command::CreateUser(args) => create_user_cmd(args).await,
        Command::SetPassword(args) => set_password_cmd(args).await,
        Command::CreateToken(args) => tokens::create_token_cmd(args).await,
        Command::ListTokens(args) => tokens::list_tokens_cmd(args).await,
        Command::RevokeToken(args) => tokens::revoke_token_cmd(args).await,
        Command::Theme(args) => theme_cli::run(args).await,
        Command::Import(args) => import_cli::run(args).await,
    }
}

/// Run the owned HTTP server (the `serve` subcommand): SELECT the concrete
/// adapters, wire them into the ports, spawn the static-first regen loop, serve.
async fn run_server(cfg: ServerConfig) -> Result<()> {
    // ----------------------------------------------------------------------
    // 1. SELECT adapters and inject them into the ports. This is the ONLY place
    //    concrete adapter types are named; everything downstream sees only the
    //    `Arc<dyn Port>` trait objects. The block below is the load-bearing seam
    //    — it must typecheck. (Several adapter bodies are still `todo!()`, so the
    //    *boot* is deferred at the bottom rather than panicking mid-wiring.)
    // ----------------------------------------------------------------------
    let secrets = select_secret_store(&cfg)?;
    // The bootstrap admin's secrets are checked before anything is opened, so a
    // half-set or invalid pair fails startup at once.
    let bootstrap_admin = bootstrap_admin_config(secrets.as_ref()).await?;
    let blobs = select_blob_store(&cfg);
    let scheduler = select_scheduler();
    let certs = select_cert_source(&cfg);
    // The store (embedded by default; remote only when explicitly configured)
    // backs FOUR ports: the async data port the rest of the wiring uses, and the
    // plugin host's synchronous `content:read`, `content:write` and
    // `plugin_settings` capabilities (wired into the host below).
    let selected = select_store(&cfg.store).await?;
    let store: Arc<dyn RhypeStore> = Arc::clone(&selected.store);

    // Provision the default taxonomies on either backend (a fresh store is
    // seeded once; later starts write nothing, so a deleted default stays gone)
    // and date any Published post/page that predates the publish-date stamp.
    seed_on_start(store.as_ref()).await?;

    // Create the first administrator from the bootstrap secrets, if they are set
    // and the store has no users (a hosted install with no shell for
    // `create-user`). Never touches an existing user; see `bootstrap`.
    if let Some(account) = bootstrap_admin {
        provision_bootstrap_admin(store.as_ref(), account).await?;
    }

    // Backfill every page's materialized `path` scalar from its parent chain BEFORE the
    // read path + regen loop go live — the nested-permalink resolver keys pages on `path`,
    // so a page that predates the field (or one a partially-applied re-parent cascade left
    // drifted) would 404 until repaired. Idempotent: a steady-state boot writes nothing.
    // A collision (legacy duplicate slugs → duplicate paths) or a cycle is logged, not
    // fatal — the site still boots and serves the reachable pages.
    match backfill_page_paths(&store)
        .await
        .context("backfilling page paths")?
    {
        report if report.updated > 0 || !report.collisions.is_empty() || report.cyclic > 0 => {
            tracing::info!(
                scanned = report.scanned,
                updated = report.updated,
                cyclic = report.cyclic,
                collisions = ?report.collisions,
                "page-path backfill applied",
            );
        }
        report => {
            tracing::debug!(scanned = report.scanned, "page paths already consistent");
        }
    }

    // Seed the live site-settings snapshot from the store ONCE at boot. The SAME
    // handle is shared with the HTTP read path (`AppState`) and the regen loop
    // (`ServeEngine`), which refreshes it on a `Setting` change — so a settings
    // edit is reflected on the public site with NO page regeneration (global
    // chrome + date formatting are composed live at request time).
    let mut site_settings = load_site_settings(&store)
        .await
        .context("loading site settings")?;
    // Without the server secret a form post can't be checked, so forms are shown closed.
    // The handle keeps this across every settings change.
    let admin = select_admin_config(&cfg, secrets.as_ref()).await?;
    site_settings.forms_unavailable = admin.is_none();
    let settings = SettingsHandle::new(site_settings);

    // Seed the live author directory from the store ONCE at boot. The SAME handle is
    // shared with the HTTP read path (`AppState`) and the regen loop (`ServeEngine`),
    // which refreshes it on a `User` change — so an author rename is reflected in
    // every one of their post bylines with NO page regeneration (the byline name is
    // resolved live at request time; only the author id is cached in the envelope).
    let authors = AuthorsHandle::new(
        load_author_directory(&store)
            .await
            .context("loading author directory")?,
    );

    // The live redirect table, empty until `start_regen` (below) loads it, after opening its
    // `Redirect` feed and before the HTTP server serves anything: nothing reads it before then,
    // so a load here would only be repeated. The SAME handle is shared with the HTTP read path
    // (`AppState`, which 301s a moved URL) and the `ServeEngine`, which reloads it on a
    // `Redirect` change, on its own feed beside the regen loop — so a page rename's 301 is
    // honored on the public site with NO page regeneration, and without waiting for the loop's
    // queued cache work.
    let redirects = RedirectHandle::default();
    // The live media-alias table (a media item's old upload paths), shared the same way and
    // likewise empty until `start_regen` loads it. The `ServeEngine` applies each `MediaAlias`
    // change to it in place, on its own feed beside the regen loop, so an import's thousands of
    // aliases are answered as they are written, not once the loop has caught up.
    let media_aliases = MediaAliasHandle::default();
    // The live site-file table, shared the same way and loaded by `start_regen`, which then
    // reloads it on each `SiteFile` change on its own feed beside the regen loop.
    let site_files = SiteFileHandle::default();
    // What the site's imports made of each WordPress ID (`/?p=42`), shared the same way and
    // loaded by `start_regen`; the regen loop applies each `ImportRecord` change to it.
    let imported_links = ImportedLinksHandle::default();
    // Every entry's approved-comment count, shared the same way and loaded by `start_regen`;
    // the regen loop applies each `Comment` change to it, and templates read it live.
    let comment_counts = CommentCountsHandle::default();

    // Seed the live nav-menu set + content index from the store ONCE at boot. Both handles are
    // shared with the HTTP read path (`AppState`) and the regen loop (`ServeEngine`): the loop
    // full-reloads the menus on a `Menu`/`MenuItem`/`MenuLocation` change (evicting no page — menus
    // are live chrome) and keeps the content index current on a `Post`/`Page` change (so a page
    // rename/publish is reflected in every menu that targets it, with no menu edit).
    let menus = MenuHandle::new(load_menus(&store).await.context("loading nav menus")?);
    let content_index = ContentIndexHandle::new(
        load_content_index(&store)
            .await
            .context("loading content index")?,
    );
    // The keyword search index, shared the same way: the read path answers `/?s=`,
    // `/api/search` and MCP's `search_content` from it. Empty until `start_regen` (below)
    // loads it after subscribing (the whole site's words: read once, not twice); the regen
    // loop then keeps it current on a `Post`/`Page` change.
    let search_index = SearchIndexHandle::default();

    // Seed the live taxonomy set from the store ONCE at boot. The SAME handle is shared with
    // the HTTP read path (`AppState`, which resolves term archives/chips/nav targets) and the
    // regen loop (`ServeEngine`), which full-reloads it on a `Taxonomy`/`Term` change — so a
    // re-parent, rename, or new term is reflected on the public site with NO page regeneration
    // (the term's own archive page is evicted separately; this handle only backs live
    // resolution).
    let taxonomies = TaxonomyHandle::new(
        load_taxonomies(&store)
            .await
            .context("loading taxonomies")?,
    );

    // Build the live widget board from the store ONCE at boot: every rendering area's widget
    // bodies, pre-rendered. The SAME handle is shared with the HTTP read path (`AppState`, which
    // frames every page's widget areas from it) and the regen loop (`ServeEngine`), which
    // rebuilds it on a `Widget` change or a change to any data a placed widget reads — so a
    // widget edit, or a new post in a Recent Posts widget, re-frames every page with NO page
    // regeneration (widgets are live chrome, like menus).
    let widgets = WidgetHandle::new(
        load_widget_board(&store)
            .await
            .context("loading widget board")?,
    );

    // 2. Build the owned subsystems over the ports.
    // Discover the installed public themes from the themes dir (on top of the always-present
    // built-in default) and build the page-chrome theme named by the live `appearance.theme`
    // setting, held in a live `ThemeHandle`. The SAME handle is shared with the HTTP read path
    // (`AppState`, which clones the engine per render + reads the picker choices) and the regen
    // loop (`ServeEngine`, which rebuilds + swaps it on an `appearance.theme` change) — so
    // switching theme takes effect with no restart. `load_dir` is infallible (a themes-dir
    // problem degrades to the built-in) and `ThemeHandle::new` falls back to the default on a
    // build error, so a themes-dir problem can never fail boot. The regen loop does NOT frame
    // pages itself: it caches per-object envelopes, and the chrome is composed live per request.
    let registry = ThemeRegistry::load_dir(&cfg.themes_dir);
    let boot_theme = settings.current().theme.clone();
    // Each theme's own options (`theme.<id>.<key>`) seed the engine's `theme_settings`.
    let theme_values = ferropress_serve::load_theme_values(&store)
        .await
        .context("reading the stored theme options")?;
    let theme = ThemeHandle::with_values(registry, &boot_theme, theme_values)
        .context("building the page-chrome theme")?;
    // Theme development mode (`--theme-dev`): reload theme edits live. The watcher lives as
    // long as `main`, i.e. the whole process. After each reload it signals `themes_reloaded`,
    // and the theme base check (below) runs again on the folders.
    let themes_reloaded = Arc::new(tokio::sync::Notify::new());
    let _theme_watcher = if cfg.theme_dev {
        let reloaded = Arc::clone(&themes_reloaded);
        let watcher = ferropress_serve::themes::watch::ThemeWatcher::start(
            theme.clone(),
            &cfg.themes_dir,
            move || reloaded.notify_one(),
        )
        .with_context(|| {
            format!(
                "--theme-dev: watching the themes dir {}",
                cfg.themes_dir.display()
            )
        })?;
        Some(watcher)
    } else {
        None
    };

    // The embedded plugin host: load installed plugins from the plugins dir, then
    // share it as the custom-block renderer for BOTH the read path (`AppState`) and
    // the regen loop (`ServeEngine`) — so a plugin-rendered block is byte-for-byte
    // identical whichever path produced the page. (`Arc<PluginHost>` coerces to
    // `Arc<dyn CustomBlockRenderer>` at each call site.)
    // The selected store backs the synchronous `content:read` capability a
    // plugin granted `read_store` reaches via `fp_lookup_slug`, `plugin_settings`
    // (`fp_get_setting`), AND the `content:write` capability a plugin granted
    // `write_store` reaches via `fp_create_page_stub` / `fp_set_meta`. On either
    // store content:write is safe to wire because every plugin write is stamped
    // with PLUGIN_ORIGIN (in-process on the embedded store, as a wire write origin
    // on the remote one) and the action-hook bridge (spawned below) subscribes
    // with `exclude_origin = PLUGIN_ORIGIN`, so a plugin's own writes never
    // re-trigger an action (the feed-loop guard); the regen loop stays unfiltered
    // and still prerenders them.
    // Deny-by-default is structural: an ungranted plugin never gets the host
    // functions.
    let mut plugins = with_plugin_capabilities(PluginHost::new(), &selected);
    plugins
        .load_dir(&cfg.plugins_dir)
        .context("loading plugins")?;
    let plugins = Arc::new(plugins);

    // `plugins.clone()` yields `Arc<PluginHost>`, which coerces to
    // `Arc<dyn CustomBlockRenderer>` at each call site (the `PluginHost` is the
    // renderer for both the regen loop and the read path).
    // Stored theme revisions (theme editing): every theme with a stored lineage is served
    // from its live revision, loaded from the blob store, rather than from its folder.
    // `start_regen` (below) loads them all after subscribing, so a publish or revert by any
    // instance, before or after this one boots, is served; the regen loop then follows
    // every `ThemeState` change. A request its live templates fail to render falls back to
    // the previous revision, and the failures are reported to the store for the admin.
    let stored_themes = StoredThemes::new(Arc::clone(&store), Arc::clone(&blobs));
    let live_themes = LiveThemes::new(stored_themes, theme.clone());
    let serve = ServeEngine::new(Arc::clone(&store), Arc::clone(&blobs), plugins.clone())
        .with_live_themes(live_themes.clone())
        .with_settings(settings.clone())
        .with_authors(authors.clone())
        .with_redirects(redirects.clone())
        .with_media_aliases(media_aliases.clone())
        .with_site_files(site_files.clone())
        .with_imported_links(imported_links.clone())
        .with_theme(theme.clone())
        .with_menus(menus.clone())
        .with_content_index(content_index.clone())
        .with_search_index(search_index.clone())
        .with_comment_counts(comment_counts.clone())
        .with_taxonomies(taxonomies.clone())
        .with_widgets(widgets.clone());
    // Serve the built wasm island bundle at `/_fp/islands` (the page chrome emits
    // the matching mount points + boot script). Built by `cargo xtask build-islands`.
    // The same plugin host is the custom-block renderer AND the hook dispatcher
    // (the `comment.create` moderation filter runs through it); `plugins.clone()`
    // coerces `Arc<PluginHost>` to each trait object at the call site.
    let mut app_state = AppState::new(Arc::clone(&store), Arc::clone(&blobs), theme)
        .with_prerender_cache(serve.prerender_cache().clone())
        .with_settings(settings.clone())
        .with_authors(authors.clone())
        .with_redirects(redirects.clone())
        .with_media_aliases(media_aliases.clone())
        .with_site_files(site_files.clone())
        .with_imported_links(imported_links.clone())
        .with_menus(menus.clone())
        .with_content_index(content_index.clone())
        .with_search_index(search_index.clone())
        .with_comment_counts(comment_counts.clone())
        .with_taxonomies(taxonomies.clone())
        .with_widgets(widgets.clone())
        .with_islands_dir(cfg.islands_dir.clone())
        .with_import_spool_dir(cfg.blob_dir.clone())
        .with_custom_renderer(plugins.clone())
        .with_hook_dispatcher(plugins.clone())
        .with_plugin_catalog(plugins.clone());

    // Admin API + SPA: enabled ONLY when a signing secret is configured (from the
    // SecretStore). No secret -> the admin surface is not mounted (public-only),
    // which is the safe default (never a weak/guessable key). The SPA bundle is
    // served only if its build dir exists, so the API is usable before the wasm is
    // built.
    // Form webhook secrets are sealed under a key derived from the same server secret.
    let form_key = admin.as_ref().map(|a| Arc::clone(&a.signing_key));
    if let Some(admin) = admin {
        app_state = app_state.with_admin(admin);
    } else {
        tracing::warn!(
            "{ADMIN_SECRET_KEY} is not set — the admin API is DISABLED (public-only). \
             Set it (e.g. in the env file) to enable /admin."
        );
    }

    // The media usage index (`ferropress_core::media_usage`): fill it in for content
    // written before it existed, rewrite a set whose holder's references changed meaning
    // (a plugin's settings form, read as the plugins loaded above, now picks media in a
    // field), and settle a new holder's set a crash left pending. Before anything serves,
    // so the library refuses to delete media in use from the first request. A run over an
    // index already in line only reads.
    let usage = ferropress_http::reconcile_media_usage(&app_state)
        .await
        .context("reconciling the media usage index")?;
    if usage != Default::default() {
        tracing::info!(
            rewritten = usage.rewritten,
            pending_settled = usage.pending_settled,
            "media usage index reconciled",
        );
    }
    // The same for the form usage index (`ferropress_core::form_usage`): which forms each
    // post, page and widget embeds, so a form still embedded can't be deleted.
    let form_usage = ferropress_core::form_usage::reconcile_all(app_state.store.as_ref())
        .await
        .context("reconciling the form usage index")?;
    if form_usage > 0 {
        tracing::info!(sets = form_usage, "form usage index reconciled");
    }
    // Forms: deliver submissions to their actions, and delete them when their
    // retention runs out (now, then hourly).
    let waker = forms::start_delivery(&cfg, Arc::clone(&store), form_key.as_deref());
    app_state = app_state.with_form_intake(FormIntake::new(cfg.trusted_proxy.clone(), waker));
    forms::start_retention(scheduler.as_ref(), Arc::clone(&store)).await?;

    // Scheduled publishing: the admin save arms a one-shot per Scheduled post/page on
    // the `Scheduler` port; firing it publishes the entry (an ordinary status write,
    // which the regen loop below turns into the usual page/home/archive/feed rebuild).
    let publisher = ScheduledPublisher::new(Arc::clone(&store), scheduler, Clock::system());
    app_state = app_state.with_scheduled_publisher(Arc::clone(&publisher));

    // Wired but not yet driven in v1: the cert source comes online in a later
    // increment. Named so the composition seam is real and it stays constructed.
    let _ = &certs;

    // Check each theme folder's files against the stored themes (section 3.4 of
    // `docs/design/theme-editing.md`): record new files as a base, and rebase the live
    // revision onto this server's files when they are the newest. Runs after the plugins and
    // chrome are up (the validation gate renders with them) and before anything serves. It
    // never fails boot over a theme: each theme's result is logged. In theme development
    // mode it runs again after every reload (section 3.8), so the live revision of a theme
    // follows its files as they are edited.
    let base_check = theme_bases::BaseCheck {
        store: Arc::clone(&store),
        blobs: Arc::clone(&blobs),
        plugins: plugins.clone(),
        themes_dir: cfg.themes_dir.clone(),
        built_at: cfg.themes_built_at,
        local: app_state.local_themes.clone(),
    };
    // A theme whose check failed was logged and keeps its live revision: boot goes on. A
    // folder the server failed to check (its renders stalled: the host's failure) is retried
    // until the host recovers, so it is served and checked then.
    let checked = base_check.run(app_state.chrome()).await?;
    let folders_unchecked = checked.host_failed || app_state.theme.has_host_failed_folders();
    if cfg.theme_dev {
        let failed = !checked.passed() || folders_unchecked;
        let theme = app_state.theme.clone();
        theme_bases::watch_reloads(
            base_check,
            theme,
            app_state.clone(),
            themes_reloaded,
            failed,
        );
    } else if folders_unchecked {
        let theme = app_state.theme.clone();
        theme_bases::retry_host_failures(base_check, theme, app_state.clone());
    }

    // 3. Start the static-first regeneration loop BEFORE the HTTP server boots.
    //    `start_regen` subscribes to the change feed FIRST, then reloads every
    //    live handle seeded above and drops the prerender cache a previous run
    //    left behind, and is awaited here. So no write is lost between the boot
    //    loads above and the subscription, and none made while this instance
    //    was down (another server on a shared remote store, an offline command)
    //    is served stale from the old cache. The loop then write-throughs /
    //    evicts the prerender cache as content changes; the HTTP read path
    //    (`serve_path`) serves from that cache and renders-on-miss.
    let serve = Arc::new(serve);
    let feed = serve
        .start_regen()
        .await
        .context("subscribing the regen loop and reloading live state")?;
    let regen = Arc::clone(&serve);
    tokio::spawn(async move {
        if let Err(e) = regen.run_regen(feed).await {
            tracing::error!(error = %e, "regen loop exited");
        }
    });
    // Write the runtime failures of live theme revisions to the store, at most once a
    // minute, for as long as the process runs.
    tokio::spawn(async move { live_themes.report_failures().await });

    // 3a. Timers live only in memory: publish every Scheduled post/page whose time
    //     passed while the server was down, and re-arm the rest. After the regen loop
    //     is subscribed (so these publishes regenerate like any other), before the
    //     site takes requests.
    let recovery = publisher
        .recover()
        .await
        .context("recovering scheduled publishes")?;
    tracing::info!(
        published = recovery.published,
        armed = recovery.armed,
        undated = recovery.undated,
        "scheduled publishes recovered",
    );

    // 3b. Spawn the change-feed -> ACTION hook bridge: an INDEPENDENT subscription
    //     (the engine hub fans out to every subscriber) that dispatches a
    //     `<type>.<created|updated|deleted>` action per committed change, so plugins
    //     react to writes after the fact — decoupled from regen above. Shares the
    //     same `Arc<PluginHost>` dispatcher as the comment-create filter.
    //     Subscribed before the server starts, so no write it takes is missed.
    let bridge = Arc::new(HookBridge::new(Arc::clone(&store), plugins.clone()));
    let hook_feed = bridge
        .start()
        .await
        .context("subscribing the hook bridge to the change feed")?;
    tokio::spawn(async move {
        if let Err(e) = bridge.run_feed(hook_feed).await {
            tracing::error!(error = %e, "hook bridge exited");
        }
    });

    // 3c. Give every existing media item the responsive variants it lacks, in the
    //     background and one item at a time (`ferropress_http::media::sweep`): media
    //     uploaded before variants existed gets them without a re-upload. Variants a
    //     request needs first are made by the media route meanwhile.
    app_state.media_variants.sweep_in_background();

    // 4. Boot the owned HTTP server. The static-first prerender cache is now live
    //    (cache-first read path + change-driven regen loop above).
    ferropress_http::serve(app_state, cfg.bind)
        .await
        .context("running the HTTP server")?;
    Ok(())
}

/// Build the admin config from the server config + secret store, or `None` when no
/// signing secret is set (admin disabled). Fetching the secret is the ONLY reason
/// this is async.
async fn select_admin_config(
    cfg: &ServerConfig,
    secrets: &dyn SecretStore,
) -> Result<Option<AdminConfig>> {
    let secret = secrets
        .try_get(&SecretRef(ADMIN_SECRET_KEY.to_owned()))
        .await
        .with_context(|| format!("reading {ADMIN_SECRET_KEY}"))?;
    let Some(secret) = secret.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    Ok(Some(AdminConfig {
        signing_key: Arc::new(SigningKey::derive_from_secret(&secret)),
        // Serve the SPA bundle only if it has been built; the API works regardless.
        bundle_dir: cfg.admin_dir.exists().then(|| cfg.admin_dir.clone()),
        cookie_secure: cfg.admin_cookie_secure,
        session_ttl_ms: i64::from(cfg.admin_session_hours) * 60 * 60 * 1000,
    }))
}

/// Select the `SecretStore` adapter: dotenv-seeded env when an env file is
/// configured, otherwise plain process env.
fn select_secret_store(cfg: &ServerConfig) -> Result<Arc<dyn SecretStore>> {
    let store = match &cfg.env_file {
        Some(path) => EnvSecretStore::load_from(path)
            .with_context(|| format!("loading env file {}", path.display()))?,
        None => EnvSecretStore::from_env(),
    };
    Ok(Arc::new(store))
}

/// Select the `BlobStore` adapter (local filesystem, the portable default).
fn select_blob_store(cfg: &ServerConfig) -> Arc<dyn BlobStore> {
    Arc::new(LocalFsBlobStore::new(cfg.blob_dir.clone()))
}

/// Select the `Scheduler` adapter (in-process tokio cron).
fn select_scheduler() -> Arc<dyn Scheduler> {
    Arc::new(TokioCronScheduler::new())
}

/// Select the `CertSource` adapter from the configured TLS mode.
fn select_cert_source(cfg: &ServerConfig) -> Arc<dyn CertSource> {
    let source = match cfg.tls {
        TlsMode::Proxy => AcmeCertSource::proxy(),
        TlsMode::Acme => AcmeCertSource::acme(AcmeConfig {
            domains: cfg.acme_domain.clone(),
            contact: cfg.acme_contact.clone(),
            cache_dir: cfg.acme_cache.clone(),
            directory_url: None,
        }),
    };
    Arc::new(source)
}
