//! Store selection: the one place the embedded or remote rhypedb adapter is
//! chosen, by explicit configuration only ([`StoreSelection`]), and handed out
//! as the four ports it backs.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};

use ferropress_core::seed::{SeedOutcome, seed_default_taxonomies};
use ferropress_core::store::RhypeStore;
use ferropress_core::{ContentReader, ContentWriter, PluginSettingsReader};
use ferropress_plugin_host::PluginHost;
use ferropress_store_embedded::EmbeddedStore;
use ferropress_store_remote::{RemoteOptions, RemoteStore};

use crate::config::{StoreArgs, StoreSelection};

/// Why a remote store refuses plugins granted `content:write`.
pub const REMOTE_PLUGIN_WRITE_REFUSAL: &str = "with `--store remote` a plugin's writes cannot be tagged \
     with PLUGIN_ORIGIN (rhypedb's wire protocol carries no write origin until rhypedb#62), so the \
     action-hook bridge would re-dispatch them and loop; run this plugin on the embedded store";

/// The selected store, as the ports it backs.
pub struct SelectedStore {
    /// The async data port everything downstream uses.
    pub store: Arc<dyn RhypeStore>,
    /// The plugin host's synchronous `content:read` capability.
    pub content_reader: Arc<dyn ContentReader>,
    /// The plugin host's synchronous `content:write` capability.
    pub content_writer: Arc<dyn ContentWriter>,
    /// The plugin host's synchronous `plugin_settings` capability.
    pub plugin_settings: Arc<dyn PluginSettingsReader>,
    /// `Some(reason)` when plugins granted `content:write` must be refused on
    /// this store (see [`with_plugin_capabilities`]).
    pub plugin_write_refusal: Option<&'static str>,
}

impl SelectedStore {
    fn from_concrete<S>(store: Arc<S>, plugin_write_refusal: Option<&'static str>) -> Self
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
            plugin_write_refusal,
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
            Ok(SelectedStore::from_concrete(Arc::new(store), None))
        }
        StoreSelection::Remote {
            addr,
            http,
            canary_interval,
        } => {
            let store = RemoteStore::connect(&addr, &http, remote_options(canary_interval))
                .await
                .with_context(|| {
                    format!("connecting to the remote rhypedb store at {addr} ({http})")
                })?;
            tracing::info!(%addr, %http, "using the remote rhypedb store");
            Ok(SelectedStore::from_concrete(
                Arc::new(store),
                Some(REMOTE_PLUGIN_WRITE_REFUSAL),
            ))
        }
    }
}

/// The remote store's options: the defaults, with the configured canary
/// interval. Heartbeat rows count as stale after ten missed rounds (and never
/// sooner than the default), so a slow interval never has live feeds' rows
/// swept.
fn remote_options(canary_interval: Duration) -> RemoteOptions {
    let defaults = RemoteOptions::default();
    RemoteOptions {
        canary_interval,
        canary_stale_after: defaults
            .canary_stale_after
            .max(canary_interval.saturating_mul(10)),
        ..defaults
    }
}

/// Wire the store's synchronous capability ports into a plugin host. On a
/// store that refuses plugin writes, `content:write` is refused outright, so a
/// plugin granted it fails to load with an error naming it.
pub fn with_plugin_capabilities(host: PluginHost, selected: &SelectedStore) -> PluginHost {
    let host = host
        .with_content_reader(Arc::clone(&selected.content_reader))
        .with_plugin_settings(Arc::clone(&selected.plugin_settings));
    match selected.plugin_write_refusal {
        None => host.with_content_writer(Arc::clone(&selected.content_writer)),
        Some(reason) => host.refuse_content_writes(reason),
    }
}

/// The boot-time default-taxonomy seed (both backends, every start). Idempotent:
/// a default that already exists is left untouched.
pub async fn seed_on_start(store: &dyn RhypeStore) -> Result<()> {
    for (key, outcome) in seed_default_taxonomies(store)
        .await
        .context("seeding the default taxonomies")?
    {
        match outcome {
            SeedOutcome::Created => tracing::info!(taxonomy = key, "seeded default taxonomy"),
            SeedOutcome::AlreadyPresent => {
                tracing::debug!(taxonomy = key, "default taxonomy already present");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
