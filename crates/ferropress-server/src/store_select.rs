//! Store selection: the one place the embedded or remote rhypedb adapter is
//! chosen, by explicit configuration only ([`StoreSelection`]), and handed out
//! as the four ports it backs.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};

use ferropress_core::publish::backfill_published_at;
use ferropress_core::redirects::backfill_escaped_paths;
use ferropress_core::seed::{Provisioned, SeedOutcome, provision_defaults};
use ferropress_core::store::RhypeStore;
use ferropress_core::typography::{Defaulted, curl_for_wordpress_import};
use ferropress_core::{ContentReader, ContentWriter, PluginSettingsReader};
use ferropress_plugin_host::PluginHost;
use ferropress_store_embedded::EmbeddedStore;
use ferropress_store_remote::{RemoteOptions, RemoteStore};

use crate::config::{StoreArgs, StoreSelection};

/// The selected store, as the ports it backs.
pub struct SelectedStore {
    /// The async data port everything downstream uses.
    pub store: Arc<dyn RhypeStore>,
    /// The plugin host's synchronous `content:read` capability.
    pub content_reader: Arc<dyn ContentReader>,
    /// The plugin host's synchronous `content:write` capability. Both stores
    /// tag its writes with `PLUGIN_ORIGIN`, so the action-hook bridge's
    /// `exclude_origin` guard holds whichever is selected.
    pub content_writer: Arc<dyn ContentWriter>,
    /// The plugin host's synchronous `plugin_settings` capability.
    pub plugin_settings: Arc<dyn PluginSettingsReader>,
}

impl SelectedStore {
    fn from_concrete<S>(store: Arc<S>) -> Self
    where
        S: RhypeStore + ContentReader + ContentWriter + PluginSettingsReader + 'static,
    {
        // `store.clone()` coerces on the result; `Arc::clone(&store)` would force
        // `T = dyn …` and not unsize.
        Self {
            content_reader: store.clone(),
            content_writer: store.clone(),
            plugin_settings: store.clone(),
            store,
        }
    }
}

/// Open the configured store. The embedded store runs its additive schema
/// reconcile on open. The remote store connects (retrying a still-starting
/// server for a bounded time) and verifies the server serves Ferropress's
/// schema; an unreachable or mismatched server is an error here, never a
/// reason to fall back to the embedded store.
pub async fn select_store(args: &StoreArgs) -> Result<SelectedStore> {
    let selection = args.selection().map_err(anyhow::Error::msg)?;
    match selection {
        StoreSelection::Embedded { data_dir } => {
            let unused = args.unused_remote_addresses();
            if !unused.is_empty() {
                tracing::info!(
                    unused = %unused.join(", "),
                    "remote rhypedb addresses are set but the store is embedded; \
                     pass --store remote (FERROPRESS_STORE=remote) to use them"
                );
            }
            let store = EmbeddedStore::open(&data_dir)
                .with_context(|| format!("opening embedded store at {}", data_dir.display()))?;
            tracing::warn!(
                "semantic search is off on the embedded store (it embeds nothing; \
                 /api/search answers 503); use --store remote for semantic search"
            );
            Ok(SelectedStore::from_concrete(Arc::new(store)))
        }
        StoreSelection::Remote {
            addr,
            http,
            canary_interval,
            canary_timeout,
        } => {
            let opts = remote_options(canary_interval, canary_timeout);
            let store = RemoteStore::connect(&addr, &http, opts)
                .await
                .with_context(|| {
                    format!("connecting to the remote rhypedb store at {addr} ({http})")
                })?;
            tracing::info!(%addr, %http, "using the remote rhypedb store");
            Ok(SelectedStore::from_concrete(Arc::new(store)))
        }
    }
}

/// The remote store's options: the defaults, with the configured canary
/// interval and timeout. This instance's feeds count their heartbeat rows as
/// stale after ten missed rounds (and never sooner than the default), so a slow
/// canary never has its live rows swept. The window is written into each row,
/// so every instance sweeping it applies this one, whatever its own settings.
fn remote_options(canary_interval: Duration, canary_timeout: Duration) -> RemoteOptions {
    let defaults = RemoteOptions::default();
    let round = canary_interval.saturating_add(canary_timeout);
    RemoteOptions {
        canary_interval,
        canary_timeout,
        canary_stale_after: defaults.canary_stale_after.max(round.saturating_mul(10)),
        ..defaults
    }
}

/// Wire the store's synchronous capability ports into a plugin host, the same
/// way for either store.
pub fn with_plugin_capabilities(host: PluginHost, selected: &SelectedStore) -> PluginHost {
    host.with_content_reader(Arc::clone(&selected.content_reader))
        .with_plugin_settings(Arc::clone(&selected.plugin_settings))
        .with_content_writer(Arc::clone(&selected.content_writer))
}

/// The boot-time provisioning (both backends, every start): the default
/// taxonomies, seeded on a fresh store once and never again, so a default the
/// owner deleted stays deleted (see `ferropress_core::seed`); then the
/// publish-date backfill, which dates any Published post or page that has no
/// `published_at` (see `ferropress_core::publish`) and writes nothing once
/// every such row is dated; then the redirect-path backfill, which rewrites a
/// redirect stored before the escaped path form in that form (see
/// `ferropress_core::redirects`) and writes nothing once every row is; then the
/// author slugs, which give every account without one its author archive address (see
/// `ferropress_core::author_slug`) and write nothing once every account has one; then the
/// typography default, which turns curled quotes on for a site with a WordPress import
/// and no stored choice (see `ferropress_core::typography`).
pub async fn seed_on_start(store: &dyn RhypeStore) -> Result<()> {
    provision_taxonomies(store).await?;
    let report = backfill_published_at(store)
        .await
        .context("backfilling publish dates")?;
    if report.updated > 0 {
        tracing::info!(
            updated = report.updated,
            "dated published posts/pages from their creation time"
        );
    }
    if report.undatable > 0 {
        tracing::warn!(
            count = report.undatable,
            "published posts/pages with neither a publish nor a creation date stay undated"
        );
    }
    let paths = backfill_escaped_paths(store)
        .await
        .context("rewriting redirect paths in the escaped form")?;
    if paths.updated > 0 {
        tracing::info!(
            updated = paths.updated,
            "rewrote redirects stored before the escaped path form"
        );
    }
    if paths.clashed > 0 {
        tracing::warn!(
            count = paths.clashed,
            "redirects left in the decoded path form: another redirect already has their \
             source (they are still served; delete the duplicate under Redirects)"
        );
    }
    let slugs = ferropress_core::author_slug::backfill_author_slugs(store)
        .await
        .context("giving accounts their author slugs")?;
    if slugs.assigned > 0 {
        tracing::info!(
            assigned = slugs.assigned,
            "gave accounts made before author archives their author address"
        );
    }
    // A site imported from WordPress before the typography setting existed shows its
    // quotes curled, as the importer now turns on for a new import.
    let curled = curl_for_wordpress_import(store)
        .await
        .context("defaulting typography for a WordPress-imported site")?;
    if curled == Defaulted::TurnedOn {
        tracing::info!("curling quotes and dashes, as WordPress showed them, on an imported site");
    }
    Ok(())
}

/// Seed the default taxonomies unless this site was seeded before.
async fn provision_taxonomies(store: &dyn RhypeStore) -> Result<()> {
    match provision_defaults(store)
        .await
        .context("provisioning the default taxonomies")?
    {
        Provisioned::AlreadySeeded => {
            tracing::debug!("default taxonomies seeded on an earlier start")
        }
        Provisioned::Seeded(report) => {
            for (key, outcome) in report {
                match outcome {
                    SeedOutcome::Created => {
                        tracing::info!(taxonomy = key, "seeded default taxonomy")
                    }
                    SeedOutcome::AlreadyPresent => {
                        tracing::info!(taxonomy = key, "default taxonomy already present");
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
