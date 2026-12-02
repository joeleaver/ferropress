//! The regen loop's cache evictions: the listing pages a change can reshape, and the
//! pages that bake a plugin's output.
//!
//! Every eviction is versioned at the change's commit (see [`PrerenderCache`]): a single
//! key gets a tombstone, a subtree gets a floor. Either way a request render that predates
//! the change cannot write its older bytes back afterwards. Evictions stay best-effort: a
//! blob fault is logged, never propagated, since the cache only ever degrades to a live
//! render.

use super::*;

impl ServeEngine {
    /// Evict the home page (`/`) prerender cache entry — AND every paginated home page beyond
    /// it — when a POST/PAGE change can reshape what the listing shows. A post joining/leaving
    /// the galley re-slices EVERY page boundary, not just page 1's, so both evictions fire
    /// together. I/O-free (reads only the in-memory settings snapshot, when present).
    ///
    /// Home *eviction* is deliberately NOT gated on the engine holding a [`SettingsHandle`]:
    /// the read path caches `/` unconditionally (it carries its own settings), so eviction
    /// must stay live too, or a `/` cached by a read could never be invalidated. Only the
    /// PAGE precision below consults the snapshot; without one we evict conservatively.
    ///
    /// - A **post** change always evicts `/`: a post can appear in the galley, INCLUDING the
    ///   fallback galley shown when a configured static front page is missing/unpublished.
    ///   Distinguishing a live static front from that fallback would need a store read, so we
    ///   always evict on a post change — correct in every configuration, and cheap under
    ///   eviction (an idempotent delete + one lazy rebuild, never an eager scan). The only
    ///   "waste" is a cheap static-page rebuild on a static-front site's post edits.
    /// - A **page** change evicts `/` only when the page IS the configured static front page
    ///   (pages never appear in the galley). With a settings snapshot we gate precisely on
    ///   `front_page_id`; without one we cannot tell, so we evict conservatively. Keyed on the
    ///   change's object id, so it also covers unpublishing/deleting the front page (→ the
    ///   next request falls back to the galley).
    pub(super) async fn invalidate_front_for_content(&self, change: &Change) {
        let affects_front = match change.type_name.as_str() {
            POST_TYPE => true,
            PAGE_TYPE => match &self.settings {
                Some(handle) => handle.current().front_page_id == Some(change.object_id.0),
                // No snapshot to check the configured front page against → evict conservatively.
                None => true,
            },
            _ => false,
        };
        if affects_front {
            self.evict_front(change.version).await;
            self.evict_home_pagination(change.version).await;
        }
    }

    /// Evict the permalink a published object lived at before `change` moved it (a slug
    /// rename, a page re-parent), at the change's commit. The admin evicts the old path when
    /// it records the move, but a request that rendered the old path before the move could
    /// write it back after that; this tombstone refuses it. Nothing to do when the object was
    /// not published (it had no cached permalink) or did not move. Best-effort.
    pub(super) async fn evict_moved_permalink(
        &self,
        previous_href: Option<String>,
        change: &Change,
    ) {
        let Some(previous) = previous_href else {
            return;
        };
        let current = cache_path_key_from_change(change).map(|key| format!("/{key}"));
        if current.as_deref() == Some(previous.as_str()) {
            return;
        }
        if let Err(e) = self
            .cache
            .evict(&cache_key(&previous), change.version)
            .await
        {
            tracing::warn!(path = %previous, error = %e, "evicting a moved page's old permalink failed");
        }
    }

    /// Evict the home page's prerender cache entry (`/`) for commit `commit`: a tombstone
    /// that no render older than the commit can replace. **Best-effort**: a blob failure is
    /// logged and swallowed — the read path rebuilds `/` on the next request regardless, and
    /// the cache is best-effort throughout, so a cache fault must never fail the change
    /// apply. Idempotent (a tombstone where `/` was never cached is harmless).
    pub(super) async fn evict_front(&self, commit: u64) {
        if let Err(e) = self.cache.evict(&cache_key("/"), commit).await {
            tracing::warn!(error = %e, "evicting the home prerender cache failed");
        }
    }

    /// Blunt-evict every cached home LISTING page BEYOND page 1
    /// ([`HOME_PAGINATION_CACHE_PREFIX`]) for commit `commit` — one floor over the subtree,
    /// which also refuses renders of pages not yet cached that predate the commit. Page 1 is
    /// [`evict_front`](Self::evict_front)'s job (a separate key, outside this prefix); the two
    /// together cover the whole paginated home listing. **Best-effort**, idempotent — mirrors
    /// [`evict_term_archives`](Self::evict_term_archives).
    pub(super) async fn evict_home_pagination(&self, commit: u64) {
        let prefix = BlobKey(HOME_PAGINATION_CACHE_PREFIX.to_owned());
        if let Err(e) = self.cache.evict_prefix(&prefix, commit).await {
            tracing::warn!(error = %e, "evicting the home-pagination prerender cache subtree failed");
        }
    }

    /// Evict the syndication-feed prerender cache entry (`prerender/listing/feed.json`).
    /// A tombstone at commit `commit`, so no older feed build can be written back.
    /// **Best-effort**: an idempotent eviction whose failure is logged and swallowed — the read
    /// path rebuilds the feed on the next request regardless, and the cache is best-effort
    /// throughout, so a cache fault must never fail the change apply. Mirrors
    /// [`evict_front`](Self::evict_front); a no-op if the feed was never cached.
    pub(super) async fn evict_feed(&self, commit: u64) {
        if let Err(e) = self.cache.evict(&feed::feed_cache_key(), commit).await {
            tracing::warn!(error = %e, "evicting the syndication feed prerender cache failed");
        }
    }

    /// Blunt-evict the ENTIRE term-archive cache subtree ([`TERM_ARCHIVE_CACHE_PREFIX`]) —
    /// one floor at commit `commit` over the subtree, the taxonomy slice's pinned invalidation strategy
    /// (membership/hierarchy edits are eventless links no precise scheme can track; see the
    /// call sites). **Best-effort** like [`evict_front`](Self::evict_front): archives are
    /// lazily rebuilt on the next request, so a cache fault is logged, never propagated.
    /// Idempotent (an empty subtree just gets the floor).
    pub(super) async fn evict_term_archives(&self, commit: u64) {
        let prefix = BlobKey(TERM_ARCHIVE_CACHE_PREFIX.to_owned());
        if let Err(e) = self.cache.evict_prefix(&prefix, commit).await {
            tracing::warn!(error = %e, "evicting the term-archive prerender cache subtree failed");
        }
    }

    /// Evict every cached page whose block tree bakes a [`Custom`](ferropress_core::BlockKind::Custom)
    /// block owned by `plugin_id` — the fan-OUT invalidation for a plugin-config change.
    ///
    /// EVICT, not eager regenerate: a widely-used plugin's config change touches N pages,
    /// and rebuilding them here would fan one admin edit out into N synchronous WASM
    /// `render_block` calls, head-of-line-blocking the single sequential regen loop. So this
    /// tombstones each affected page's cache entry at commit `commit` and lets the read path lazily rebuild it (with
    /// the new config) on next request — the fan-OUT analogue of the fan-IN `/` strategy in
    /// [`invalidate_front_for_content`], the same serving-model guardrail-2 reasoning. Because
    /// the action is a pure eviction, any imprecision is benign: an over-eviction only triggers a
    /// rebuild of byte-identical content, never wrong output. (So a `Post` slug and a `Page`
    /// path that share a permalink key, or a draft that was never cached, cost at most one
    /// idempotent tombstone — this is a positive argument for EVICT over REGEN, not a bug.)
    ///
    /// Discovery is a full `Post` + `Page` scan: block trees are opaque `Json` with no
    /// store-side "uses plugin X" query, and the content tables are small (already full-scanned
    /// for the galley). This runs ONLY on a rare plugin-config change, never on the hot save
    /// path — the opposite tradeoff to a maintained reverse index (which would tax every save).
    /// One plugin-config form save emits one `Setting` change per changed key, so it can drive
    /// a few scans in a burst; bounded and rare, so no coalescing is warranted.
    ///
    /// BEST-EFFORT throughout (mirrors [`evict_front`]): a scan fault on one type, an
    /// unparseable/legacy block tree on one object, or a blob fault on one page is
    /// logged and skipped — NEVER propagated — so one bad row can't leave the rest of the
    /// plugin's pages stale (a silent partial miss would be worse than the pre-fix status quo).
    pub(super) async fn evict_pages_using_plugin(&self, plugin_id: &str, commit: u64) {
        // The configured static front page bakes its body into the `/` LISTING blob (a
        // different key than its own permalink), so if it uses the plugin we must ALSO evict
        // `/`. `Some(inner)` = we hold a settings handle and `inner` is the configured static
        // front (or `None` for a galley front, which bakes no plugin output); the outer `None`
        // = no handle, so we cannot identify the front and evict `/` conservatively — parity
        // with `invalidate_front_for_content` (the read path caches `/` regardless of handle).
        let front_page_id = self.settings.as_ref().map(|h| h.current().front_page_id);
        let mut front_uses_plugin = false;
        // The feed bakes PUBLISHED post BODIES, which may contain this plugin's custom block —
        // stale after a config change, exactly like a permalink. Track whether any published post
        // uses the plugin so we evict the (single) feed cache entry once, after the scan.
        let mut feed_uses_plugin = false;
        let mut evicted = 0usize;

        for type_name in [POST_TYPE, PAGE_TYPE] {
            // Scan each type independently: one type's scan error must not suppress the other's
            // evictions.
            let objects = match self.store.scan(&TypeName::from(type_name)).await {
                Ok(objects) => objects,
                Err(e) => {
                    tracing::warn!(
                        error = %e, type_name, plugin = plugin_id,
                        "scanning content for a plugin-setting eviction failed; skipping this type",
                    );
                    continue;
                }
            };
            for obj in objects {
                // A missing / non-Json / legacy-unparseable block tree on ONE row is logged and
                // skipped, never aborting the scan (that would silently leave later plugin pages
                // stale). `_ => continue` covers a row with no block tree at all.
                let tree = match obj.get("block_tree") {
                    Some(Value::Json(json)) => match BlockTree::from_json_value(json.clone()) {
                        Ok(tree) => tree,
                        Err(e) => {
                            tracing::warn!(
                                error = %e, type_name, object_id = obj.id.0,
                                "skipping a row whose block tree failed to parse",
                            );
                            continue;
                        }
                    },
                    _ => continue,
                };
                if !tree.referenced_plugin_ids().contains(plugin_id) {
                    continue;
                }
                if front_page_id == Some(Some(obj.id.0)) {
                    front_uses_plugin = true;
                }
                // Only a PUBLISHED post is in the feed window (over-eviction on a draft-only
                // match would be benign, but this matches the feed's published-only membership).
                if type_name == POST_TYPE && content::is_published(&obj) {
                    feed_uses_plugin = true;
                }
                let Some(path) = object_output_path(type_name, &obj) else {
                    // The page bakes the plugin but carries no slug/path -> no permalink key to
                    // evict (a not-yet-materialized row); the static-front check above still ran.
                    continue;
                };
                let key = cache_key(&format!("/{path}"));
                if let Err(e) = self.cache.evict(&key, commit).await {
                    tracing::warn!(error = %e, key = %key.0, "evicting a plugin page's cache failed");
                } else {
                    evicted += 1;
                }
            }
        }

        // Evict `/` precisely when the configured static front page bakes the plugin, or
        // conservatively when we have no settings handle to identify it (idempotent delete).
        if front_uses_plugin || front_page_id.is_none() {
            self.evict_front(commit).await;
        }
        // Evict the feed once if any published post bakes the plugin (the feed is a single cache
        // entry over all posts, so one delete covers every affected item).
        if feed_uses_plugin {
            self.evict_feed(commit).await;
        }

        tracing::debug!(
            plugin = plugin_id,
            evicted,
            "evicted prerender pages for a plugin-setting change",
        );
    }
}
