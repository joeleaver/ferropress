//! The regen loop's cache evictions: the listing pages a change can reshape, and the
//! pages that bake a plugin's output.
//!
//! Every eviction is versioned at the change's commit (see [`PrerenderCache`]): a single
//! key gets a tombstone, a subtree gets a floor. Either way a request render that predates
//! the change cannot write its older bytes back afterwards.
//!
//! A failed eviction is returned, never swallowed: the cell it should have superseded may
//! still hold bytes from before the change, and no later event is owed to evict it. The
//! regen loop answers the error by rebuilding all derived state, which invalidates the
//! whole cache (see [`ServeEngine::apply_change`]).

use ferropress_core::error::Result as CoreResult;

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
    pub(super) async fn invalidate_front_for_content(&self, change: &Change) -> CoreResult<()> {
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
            self.evict_front(change.version).await?;
            self.evict_home_pagination(change.version).await?;
        }
        Ok(())
    }

    /// Evict the permalink a published object lived at before `change` moved it (a slug
    /// rename, a page re-parent), at the change's commit. The admin evicts the old path when
    /// it records the move, but a request that rendered the old path before the move could
    /// write it back after that; this tombstone refuses it. Nothing to do when the object was
    /// not published (it had no cached permalink) or did not move.
    pub(super) async fn evict_moved_permalink(
        &self,
        previous_href: Option<String>,
        change: &Change,
    ) -> CoreResult<()> {
        let Some(previous) = previous_href else {
            return Ok(());
        };
        let current = cache_path_key_from_change(change).map(|key| format!("/{key}"));
        if current.as_deref() == Some(previous.as_str()) {
            return Ok(());
        }
        self.cache
            .evict(&cache_key(&previous), change.version)
            .await
    }

    /// Evict the home page's prerender cache entry (`/`) for commit `commit`: a tombstone
    /// that no render older than the commit can replace. Idempotent (a tombstone where `/`
    /// was never cached is harmless).
    pub(super) async fn evict_front(&self, commit: u64) -> CoreResult<()> {
        self.cache.evict(&cache_key("/"), commit).await
    }

    /// Blunt-evict every cached home LISTING page BEYOND page 1
    /// ([`HOME_PAGINATION_CACHE_PREFIX`]) for commit `commit` — one floor over the subtree,
    /// which also refuses renders of pages not yet cached that predate the commit. Page 1 is
    /// [`evict_front`](Self::evict_front)'s job (a separate key, outside this prefix); the two
    /// together cover the whole paginated home listing. Idempotent — mirrors
    /// [`evict_term_archives`](Self::evict_term_archives).
    pub(super) async fn evict_home_pagination(&self, commit: u64) -> CoreResult<()> {
        let prefix = BlobKey(HOME_PAGINATION_CACHE_PREFIX.to_owned());
        self.cache.evict_prefix(&prefix, commit).await
    }

    /// Evict the syndication-feed prerender cache entry (`prerender/listing/feed.json`).
    /// A tombstone at commit `commit`, so no older feed build can be written back. Mirrors
    /// [`evict_front`](Self::evict_front); harmless if the feed was never cached.
    pub(super) async fn evict_feed(&self, commit: u64) -> CoreResult<()> {
        self.cache.evict(&feed::feed_cache_key(), commit).await
    }

    /// Evict the comments-feed prerender cache entry (`prerender/listing/comments-feed.json`)
    /// at commit `commit`; harmless if it was never cached.
    pub(super) async fn evict_comments_feed(&self, commit: u64) -> CoreResult<()> {
        self.cache
            .evict(&feed::comments_feed_cache_key(), commit)
            .await
    }

    /// Evict the sitemap prerender cache entry (`prerender/listing/sitemap.json`) at commit
    /// `commit` — a tombstone no older build can replace. Called for every `Post`, `Page`,
    /// `Taxonomy` and `Term` change: any of them can add, drop, move or re-date a sitemap URL
    /// (membership edits are eventless links, so the scheme is blunt like the archives').
    pub(super) async fn evict_sitemap(&self, commit: u64) -> CoreResult<()> {
        self.cache
            .evict(&crate::sitemap::sitemap_cache_key(), commit)
            .await
    }

    /// Blunt-evict the ENTIRE term-archive cache subtree ([`TERM_ARCHIVE_CACHE_PREFIX`]) —
    /// one floor at commit `commit` over the subtree, the taxonomy slice's pinned invalidation strategy
    /// (membership/hierarchy edits are eventless links no precise scheme can track; see the
    /// call sites). Archives are lazily rebuilt on the next request. Idempotent (an empty
    /// subtree just gets the floor).
    pub(super) async fn evict_term_archives(&self, commit: u64) -> CoreResult<()> {
        let prefix = BlobKey(TERM_ARCHIVE_CACHE_PREFIX.to_owned());
        self.cache.evict_prefix(&prefix, commit).await
    }

    /// Blunt-evict the ENTIRE date-archive cache subtree ([`DATE_ARCHIVE_CACHE_PREFIX`]) at
    /// commit `commit`. Any post change can move a post into or out of a period (a publish, an
    /// unpublish, a re-dated `published_at`), and the settings that move every period's pages
    /// (posts per page, the timezone, the toggle) reshape all of them; they rebuild lazily.
    pub(super) async fn evict_date_archives(&self, commit: u64) -> CoreResult<()> {
        let prefix = BlobKey(DATE_ARCHIVE_CACHE_PREFIX.to_owned());
        self.cache.evict_prefix(&prefix, commit).await
    }

    /// Evict the WHOLE prerender cache at commit `commit` (one floor over [`CACHE_PREFIX`]):
    /// for a change every baked body depends on, the typography setting (bodies are baked
    /// with their quotes curled or as typed). Pages rebuild lazily, from the settings the
    /// loop has just refreshed.
    pub(super) async fn evict_everything(&self, commit: u64) -> CoreResult<()> {
        self.cache
            .evict_prefix(&BlobKey(CACHE_PREFIX.to_owned()), commit)
            .await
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
    /// A scan fault is contained to this change: without the scan nothing says which pages
    /// bake the plugin, so EVERY cached page is evicted at the commit (one floor over the
    /// whole cache, [`evict_prefix`](PrerenderCache::evict_prefix)). That fully applies the
    /// change, so the loop moves on. Escalating it to a rebuild instead would reload every
    /// live handle and refuse every instance's fills for one plugin's config edit, and a
    /// store that keeps failing that scan would fail the rebuild's own content reads too,
    /// stalling the loop until the data is fixed. A blob fault is returned (see the module
    /// docs): it can leave a page that bakes the old config cached, with nothing left to
    /// evict it. An unparseable/legacy block tree on one row is logged and skipped: that is
    /// the row's data, not a fault a retry would clear, and the row's own render cannot bake
    /// the plugin's output from a tree it cannot parse either.
    pub(super) async fn evict_pages_using_plugin(
        &self,
        plugin_id: &str,
        commit: u64,
    ) -> CoreResult<()> {
        let scanned = async {
            let posts = self.store.scan(&TypeName::from(POST_TYPE)).await?;
            let pages = self.store.scan(&TypeName::from(PAGE_TYPE)).await?;
            CoreResult::Ok([(POST_TYPE, posts), (PAGE_TYPE, pages)])
        };
        match scanned.await {
            Ok(content) => {
                self.evict_scanned_pages_using_plugin(plugin_id, content, commit)
                    .await
            }
            Err(e) => {
                tracing::error!(
                    plugin = plugin_id,
                    version = commit,
                    error = %e,
                    "could not scan for the pages that bake a plugin whose config changed; \
                     evicting every cached page at the change instead",
                );
                self.cache
                    .evict_prefix(&BlobKey(CACHE_PREFIX.to_owned()), commit)
                    .await
            }
        }
    }

    /// [`evict_pages_using_plugin`](Self::evict_pages_using_plugin) over the scanned posts
    /// and pages.
    async fn evict_scanned_pages_using_plugin(
        &self,
        plugin_id: &str,
        content: [(&'static str, Vec<Object>); 2],
        commit: u64,
    ) -> CoreResult<()> {
        // The configured static front page bakes its body into the `/` LISTING blob (a
        // different key than its own permalink), so if it uses the plugin we must ALSO evict
        // `/`. `Some(inner)` = we hold a settings handle and `inner` is the configured static
        // front (or `None` for a galley front, which bakes no plugin output); the outer `None`
        // = no handle, so we cannot identify the front and evict `/` conservatively — parity
        // with `invalidate_front_for_content` (the read path caches `/` regardless of handle).
        let front_page_id = self.settings.as_ref().map(|h| h.current().front_page_id);
        let mut front_uses_plugin = false;
        // The feed AND every listing (the home galley's pages, every term archive) bake
        // PUBLISHED post BODIES, which may contain this plugin's custom block — stale after a
        // config change, exactly like a permalink. Track whether any published post uses the
        // plugin so those listing caches are evicted once, after the scan.
        let mut listed_post_uses_plugin = false;
        let mut evicted = 0usize;

        for (type_name, objects) in content {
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
                // Only a PUBLISHED post is listed (over-eviction on a draft-only match would be
                // benign, but this matches the listings' published-only membership).
                if type_name == POST_TYPE && content::is_published(&obj) {
                    listed_post_uses_plugin = true;
                }
                let Some(path) = object_output_path(type_name, &obj) else {
                    // The page bakes the plugin but carries no slug/path -> no permalink key to
                    // evict (a not-yet-materialized row); the static-front check above still ran.
                    continue;
                };
                self.cache
                    .evict(&cache_key(&format!("/{path}")), commit)
                    .await?;
                evicted += 1;
            }
        }

        // Evict `/` precisely when the configured static front page bakes the plugin, when a
        // listed post does (`/` may be the galley that shows it), or conservatively when we have
        // no settings handle to identify the front page (idempotent delete).
        if front_uses_plugin || listed_post_uses_plugin || front_page_id.is_none() {
            self.evict_front(commit).await?;
        }
        // A published post that bakes the plugin is in the feed and may be on any listing page:
        // evict the feed, every later home page and every term archive, once each (blunt, like
        // a post edit's own listing eviction; they rebuild lazily on the next request).
        if listed_post_uses_plugin {
            self.evict_feed(commit).await?;
            self.evict_home_pagination(commit).await?;
            self.evict_term_archives(commit).await?;
            self.evict_date_archives(commit).await?;
        }

        tracing::debug!(
            plugin = plugin_id,
            evicted,
            "evicted prerender pages for a plugin-setting change",
        );
        Ok(())
    }
}
