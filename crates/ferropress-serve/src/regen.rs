//! The static-first regeneration loop: [`ServeEngine::regen_loop`] consumes the
//! change feed and write-throughs / evicts exactly the affected prerendered
//! pages, keeps the live in-memory handles current, and rebuilds all derived
//! state when the feed reports a gap ([`FeedEvent::Resync`]).

use super::*;

impl ServeEngine {
    /// Run the regeneration loop forever: subscribe to ALL changes and, for each
    /// committed change, write-through (regenerate) or evict exactly the affected
    /// prerendered pages. Never a full rebuild.
    ///
    /// Per change (the cache path key comes off the change feed's `fields` — the engine
    /// publishes the changed scalar fields, so no extra read is needed; a re-`get` is only
    /// a fallback when the feed somehow carried no key). A `Post` keys on its `slug`
    /// (`/<slug>`); a `Page` keys on its full nested `path` (`/parent/child`):
    ///   * **Create / Update** of a `Post`/`Page`: derive its path and
    ///     [`build_page`](Self::build_page) its envelope. `Some(_)` -> `put`
    ///     (regenerate); `None` (the entity is no longer published) -> `delete`
    ///     (evict). This makes an unpublish/trash a cache eviction, not a stale
    ///     page.
    ///   * **Delete**: the object is gone, but the change carries its (pre-delete)
    ///     scalar `fields`, so we read the path key from there and evict the cached
    ///     page. This closes the previously-unfixable "deleted page stays cached"
    ///     gap (which needed either this engine feature or a reverse index).
    ///
    /// The loop runs forever. A per-change error is logged and the loop continues
    /// — one bad change must never tear down regeneration for the whole site.
    ///
    /// This is [`start_regen`](Self::start_regen) followed by
    /// [`run_regen`](Self::run_regen). A server that must not serve before its
    /// state is current (the composition root) awaits `start_regen` itself
    /// before going live, then spawns `run_regen`.
    pub async fn regen_loop(&self) -> ferropress_core::error::Result<()> {
        let feed = self.start_regen().await?;
        self.run_regen(feed).await
    }

    /// Consume a feed opened by [`start_regen`](Self::start_regen), applying
    /// each change (see [`regen_loop`](Self::regen_loop)) until the feed ends.
    pub async fn run_regen(&self, feed: RegenFeed) -> ferropress_core::error::Result<()> {
        // `tokio-stream`'s `StreamExt::next` drives the `BoxStream`, which is
        // `Unpin` (Box-pinned), so `next().await` on a plain `&mut` binding
        // works without an explicit `pin!`.
        use tokio_stream::StreamExt;

        let mut stream = feed.stream;
        while let Some(item) = stream.next().await {
            let change = match item {
                FeedEvent::Change(change) => change,
                FeedEvent::Resync { reason } => {
                    // Fold every report (and change) already queued into this
                    // one rebuild; see `resync`'s module docs.
                    let queued = resync::drain_queued(&mut stream);
                    self.resync_all(&queued.reason(&reason)).await;
                    if queued.ended {
                        break;
                    }
                    continue;
                }
            };
            if let Err(e) = self.apply_change(&change).await {
                // Best-effort regen: log and keep consuming. The next request for
                // an un-regenerated page falls back to render-on-demand via
                // `serve_path`, so a missed regen degrades to SSR, never to stale.
                tracing::error!(
                    version = change.version,
                    type_name = %change.type_name.as_str(),
                    object_id = change.object_id.0,
                    error = %e,
                    "regen step failed; continuing",
                );
            }
        }

        // The stream ends only when the store (hence the whole process) is going
        // away; returning Ok lets the spawned task exit quietly.
        tracing::info!("serve regen loop change feed ended");
        Ok(())
    }

    /// Apply ONE change to the cache: regenerate or evict its affected pages.
    /// Split out of [`regen_loop`](Self::regen_loop) so a per-change failure is a
    /// recoverable `Err` the loop logs, not a loop-killing `?` at the top level.
    pub(crate) async fn apply_change(&self, change: &Change) -> ferropress_core::error::Result<()> {
        // A `Setting` change refreshes the live snapshots the read path composes from — NOT
        // a broad page-cache eviction. Global chrome (title, tagline, robots) and date
        // formatting are applied live at request time, and the active THEME is likewise held
        // in a live handle, so a settings edit — including a theme switch — is reflected
        // without regenerating cached pages (the serving model's no-global-coupling
        // guardrail; envelopes hold theme-agnostic body HTML). The ONE exception is the home
        // page, whose cached CONTENT a few `reading.*` keys reshape (see the key-gated
        // `evict_front` below); every other key still busts nothing.
        if change.type_name.as_str() == ferropress_core::SETTING_TYPE {
            // Both the settings snapshot and the theme derive from ONE settings reload, so
            // load once and drive both (either handle being wired justifies the read). Do the
            // theme swap BEFORE `settings.set(next)` — that call consumes `next` — and read
            // the theme id by CLONE, never partial-moving `next.theme` out from under it.
            if self.settings.is_some() || self.theme.is_some() {
                match settings::load_site_settings(&self.store).await {
                    Ok(next) => {
                        // Live theme swap: rebuild + swap the shared handle when the active
                        // `appearance.theme` changed. `swap_to` no-ops when unchanged, keeps the
                        // current theme on a build error, and holds no lock across the rebuild —
                        // and it takes `&str`, so `next` stays fully owned for `settings.set`
                        // below (a co-edited title is never dropped by a theme change).
                        if let Some(theme) = &self.theme {
                            theme.swap_to(&next.theme);
                        }
                        if let Some(handle) = &self.settings {
                            handle.set(next);
                            tracing::debug!("refreshed live site settings from change feed");
                        }
                    }
                    Err(e) => tracing::warn!(error = %e, "failed to refresh site settings"),
                }
            }
            // The front page is the ONE cached page whose CONTENT a setting can reshape:
            // `reading.posts_per_page` / `show_on_front` / `page_on_front` change which and
            // how many entries `/` lists (and whether it is a static page or the galley).
            // Evict `/` for those keys so the next request rebuilds from the (just-refreshed)
            // settings — ordered AFTER the refresh above. This is keyed off the CHANGE, not
            // the engine's snapshot, so it stays correct whether or not THIS engine holds a
            // settings handle (the read path carries its own). Every OTHER setting (title,
            // tagline, robots, timezone, date_format, logo, …) composes live in the chrome and
            // must NOT bust the cache: the serving model's "a settings change regenerates no
            // pages" guardrail. `evict_front` is best-effort, so a cache fault never fails the
            // change apply.
            if setting_reshapes_front(change) {
                self.evict_front().await;
                self.evict_home_pagination().await;
            }
            // `reading.posts_per_page` ALSO moves every OTHER paginated listing's page
            // boundaries — the home pagination evict above only covers page 1's sibling home
            // pages; every term archive slices on this same live value (`build_archive`'s
            // `limit`), so widening/narrowing it re-slices those boundaries too. Distinct from
            // `setting_reshapes_front` above: `show_on_front`/`page_on_front` reshape WHICH
            // page 1 shows but never move a page boundary, so they must NOT bust archives.
            if setting_reshapes_pagination(change) {
                self.evict_term_archives().await;
            }
            // `reading.feed_items` is the ONE `Setting` that reshapes the cached FEED's content
            // (how many entries it lists — the feed analogue of `reading.posts_per_page`
            // reshaping `/`). Every other setting composes live in the feed (title/description/
            // links) or is irrelevant to it (the feed uses fixed RFC date formats, so
            // `site.date_format`/`site.timezone` never apply), so it must not bust the feed cache.
            // Evict for that key so the next request rebuilds with the new count. Best-effort.
            if setting_reshapes_feed(change) {
                self.evict_feed().await;
            }
            // A plugin CONFIG change (`plugin.{id}.*`) is the ONE `Setting` sub-case that
            // reshapes baked CONTENT, not just live chrome: a plugin's custom-block output
            // (e.g. a callout's variant class) is rendered INTO the page HTML from its config
            // (read at render time via `fp_get_setting`). Refreshing the live snapshot above
            // does nothing for it — the stale bytes are already in the cached body — so evict
            // the pages that bake this plugin's blocks and let the read path rebuild them with
            // the new config. Deliberately kind-agnostic: a config DELETE reverts the plugin to
            // its compiled-in default, an equally-stale change. Ordered AFTER the snapshot
            // refresh so the static-front precision inside sees the current `front_page_id`.
            // Best-effort (see the method) — a scan/blob fault never fails the change apply.
            if let Some(plugin_id) = setting_change_plugin_id(change) {
                self.evict_pages_using_plugin(&plugin_id).await;
            }
            return Ok(());
        }

        // A `User` change refreshes the live author directory the read path resolves
        // bylines from — NOT a page-cache eviction. A post's byline name is composed
        // live at request time (only the author's *id* is cached in the envelope), so
        // an author rename is reflected on every one of their posts without
        // regenerating any page — the cross-entity analogue of the settings guardrail
        // above (and it avoids the guardrail-2 trap of regenerating a prolific
        // author's entire back catalogue on a single rename).
        if change.type_name.as_str() == USER_TYPE {
            if let Some(authors) = &self.authors {
                authors.apply_user_change(change);
                tracing::debug!(
                    user_id = change.object_id.0,
                    "refreshed author directory from change feed",
                );
            }
            return Ok(());
        }

        // A `Redirect` change reloads the live redirect table the HTTP read path 301s a moved
        // URL from — NOT a page-cache eviction. A rename records a `Redirect` row whose
        // create/delete rides the feed to EVERY instance, so each node honors (or retires) the
        // 301 with no page regeneration. Full reload (not incremental): redirects are
        // low-volume, so a rescan is cheap and immune to from-path-edit staleness — the same
        // discipline the settings snapshot uses.
        if change.type_name.as_str() == REDIRECT_TYPE {
            if let Some(redirects) = &self.redirects {
                match redirects::load_redirects(&self.store).await {
                    Ok(next) => {
                        redirects.set(next);
                        tracing::debug!("reloaded redirect table from change feed");
                    }
                    Err(e) => tracing::warn!(error = %e, "failed to reload redirect table"),
                }
            }
            return Ok(());
        }

        // A `Menu`/`MenuItem`/`MenuLocation` change FULL-reloads the live menu set the read
        // path frames navigation from — and EVICTS NOTHING. Menus are live chrome (composed at
        // request time from this set + the content index, never baked into a page envelope), so
        // a menu edit matches none of the cache-reshaping key sets and must not regenerate any
        // page — the serving model's no-global-coupling guardrail, exactly like the redirect
        // reload above. Full reload (not incremental): menus are low-volume, so a rescan is
        // cheap and immune to structural-edit staleness (a re-parent/reorder/reassign is easiest
        // to get right by rebuilding). Rides the default subscribe filter, so every instance
        // converges off the shared feed.
        let ty = change.type_name.as_str();
        if ty == MENU_TYPE || ty == MENU_ITEM_TYPE || ty == MENU_LOCATION_TYPE {
            if let Some(menus) = &self.menus {
                match menus::load_menus(&self.store).await {
                    Ok(next) => {
                        menus.set(next);
                        tracing::debug!("reloaded nav menus from change feed");
                    }
                    Err(e) => tracing::warn!(error = %e, "failed to reload nav menus"),
                }
            }
            return Ok(());
        }

        // A `Taxonomy`/`Term` change FULL-reloads the live taxonomy set (chips, archive
        // headings, and nav Term targets re-resolve live — no permalink is evicted for a
        // rename, the byline discipline) AND blunt-evicts the whole term-archive cache
        // subtree. The blunt evict is the pinned strategy, not imprecision: membership
        // edits are eventless links invisible to any precise scheme (a re-parent is
        // link-only even with the `_rev` touch; unlink emits nothing), rollup couples
        // every ancestor archive to a descendant move, and a slug change moves its own +
        // all descendants' URLs — so ANY Term change evicts ALL archives. Over-evicting
        // ~dozens of lazily-rebuilt listing pages is cheap; a stale rolled-up archive is
        // silent wrongness. Permalinks are never touched. Reload BEFORE evict so a
        // rebuild racing the evict composes from the fresh forest.
        if ty == TAXONOMY_TYPE || ty == TERM_TYPE {
            if let Some(taxonomies) = &self.taxonomies {
                match taxonomies::load_taxonomies(&self.store).await {
                    Ok(next) => {
                        taxonomies.set(next);
                        tracing::debug!("reloaded taxonomy set from change feed");
                    }
                    Err(e) => tracing::warn!(error = %e, "failed to reload taxonomy set"),
                }
            }
            // NOT gated on the handle: the read path caches archives regardless of what
            // THIS engine holds (the evict_front discipline).
            self.evict_term_archives().await;
            return Ok(());
        }

        // Only content types map to a page in permalinks v1.
        if ty != POST_TYPE && ty != PAGE_TYPE {
            return Ok(());
        }

        // Keep the live content index current for nav-target resolution — ALONGSIDE (not
        // instead of) the page-cache handling below. A menu item stores only a Post/Page *id*;
        // its live href + title come from this index, so a rename/publish/unpublish is reflected
        // in every menu targeting it with no menu edit and no menu reload. O(1), read straight
        // off the change's scalar snapshot (no store round-trip) — the byline-directory
        // discipline. Skipped when no index is wired (tests).
        if let Some(index) = &self.content_index {
            index.apply_content_change(change);
        }

        // The front page is a LISTING page this content change may also touch — a post
        // joins/leaves the galley, or the configured static front page itself changed.
        // Evict `/` (settings-gated + I/O-free) BEFORE the slug-dependent permalink handling
        // below, so even a slug-less delete still invalidates the home page. Eviction (not
        // eager rebuild) is the guardrail-2 strategy for this fan-in-N shared page: an
        // idempotent, coalescing delete whose next-request rebuild is the sole populator.
        self.invalidate_front_for_content(change).await;

        // The syndication feed lists PUBLISHED POSTS only (never pages), so ONLY a post change
        // can reshape it — a create/update/delete/publish/unpublish, or a newer post pushing an
        // older one out of the `feed_items` window (that newer post's OWN change is the trigger;
        // the pushed-out post needs no event). Evict here (before the slug-gated permalink
        // handling below, so even a slug-less post DELETE still evicts); the read path rebuilds.
        // A PAGE change never touches the feed. Best-effort, like `evict_front`.
        //
        // The same post change also blunt-evicts EVERY term archive: the post's membership
        // (which archives list it) lives in eventless `Post.terms` links absent from this
        // change's scalar snapshot — precise eviction could see terms JOINED but never LEFT —
        // and the save's settling Update fires after the links precisely so THIS evict runs
        // against the reconciled membership. Any-post-change (not published-only): an
        // unpublish must evict, and the previous status isn't on the snapshot.
        if ty == POST_TYPE {
            self.evict_feed().await;
            self.evict_term_archives().await;
        }

        match change.kind {
            ChangeKind::Create | ChangeKind::Update => {
                // Prefer the cache path key off the change feed (no extra read): a Page's
                // full nested `path`, else a Post's `slug`. Fall back to re-`get`ting the
                // object only if the event carried no usable key.
                let key_path = match cache_path_key_from_change(change) {
                    Some(key) => key,
                    None => {
                        let obj = self.store.get(&change.type_name, change.object_id).await?;
                        match object_output_path(change.type_name.as_str(), &obj) {
                            Some(key) => key,
                            // No usable key -> no permalink to (in)validate; skip.
                            None => return Ok(()),
                        }
                    }
                };
                let page = OutputPage {
                    path: format!("/{key_path}"),
                };

                // `build_page` applies the publish gate: `Some` envelope for a
                // published entity, `None` once it is draft/trashed/etc.
                match self.build_page(&page).await? {
                    Some(cached) => {
                        // Write-through: the regenerated envelope replaces any cached
                        // copy so the next request composes it straight from blobs.
                        let bytes = serde_json::to_vec(&cached).map_err(|e| {
                            ferropress_core::error::CoreError::Store(format!(
                                "serializing page envelope for the cache: {e}"
                            ))
                        })?;
                        self.blobs.put(&page_blob_key(&page), bytes).await?;
                        tracing::debug!(path = %page.path, "regenerated prerender cache entry");
                    }
                    None => {
                        // The entity became unpublished -> evict the cached page so
                        // a stale render can't keep being served. `delete` is
                        // idempotent (no-op if never cached).
                        self.blobs.delete(&page_blob_key(&page)).await?;
                        tracing::debug!(path = %page.path, "evicted prerender cache entry (unpublished)");
                    }
                }
                Ok(())
            }
            ChangeKind::Delete => {
                // The engine publishes the deleted object's (pre-delete) scalar
                // fields on the change, so we can map the deletion back to its page
                // and evict the cached HTML — the fix for the former persistent-stale
                // case (a deleted page, or a slug-collision sibling, served stale
                // from cache with no event able to dislodge it). `delete` is
                // idempotent (no-op if never cached).
                match cache_path_key_from_change(change) {
                    Some(key_path) => {
                        let page = OutputPage {
                            path: format!("/{key_path}"),
                        };
                        self.blobs.delete(&page_blob_key(&page)).await?;
                        tracing::debug!(path = %page.path, "evicted prerender cache entry (deleted)");
                    }
                    None => {
                        // No path key on the event (e.g. a type without a slug/path field)
                        // -> nothing to key the cache on. Safe to skip: such an entity has
                        // no permalink to go stale.
                        tracing::debug!(
                            type_name = %change.type_name.as_str(),
                            object_id = change.object_id.0,
                            "delete change carried no path key; nothing to evict",
                        );
                    }
                }
                Ok(())
            }
        }
    }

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
    async fn invalidate_front_for_content(&self, change: &Change) {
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
            self.evict_front().await;
            self.evict_home_pagination().await;
        }
    }

    /// Evict the home page's prerender cache entry (`/`). **Best-effort**: a blob delete
    /// failure is logged and swallowed — the read path rebuilds `/` on the next request
    /// regardless, and the cache is best-effort throughout, so a cache fault must never fail
    /// the change apply. Idempotent (a no-op if `/` was never cached).
    async fn evict_front(&self) {
        if let Err(e) = self.blobs.delete(&cache_key("/")).await {
            tracing::warn!(error = %e, "evicting the home prerender cache failed");
        }
    }

    /// Blunt-evict every cached home LISTING page BEYOND page 1
    /// ([`HOME_PAGINATION_CACHE_PREFIX`]) — one recursive `delete_prefix`. Page 1 itself is
    /// [`evict_front`](Self::evict_front)'s job (a separate key, outside this prefix); the two
    /// together cover the whole paginated home listing. **Best-effort**, idempotent — mirrors
    /// [`evict_term_archives`](Self::evict_term_archives).
    async fn evict_home_pagination(&self) {
        let prefix = BlobKey(HOME_PAGINATION_CACHE_PREFIX.to_owned());
        if let Err(e) = self.blobs.delete_prefix(&prefix).await {
            tracing::warn!(error = %e, "evicting the home-pagination prerender cache subtree failed");
        }
    }

    /// Evict the syndication-feed prerender cache entry (`prerender/listing/feed.json`).
    /// **Best-effort**: an idempotent delete whose failure is logged and swallowed — the read
    /// path rebuilds the feed on the next request regardless, and the cache is best-effort
    /// throughout, so a cache fault must never fail the change apply. Mirrors
    /// [`evict_front`](Self::evict_front); a no-op if the feed was never cached.
    async fn evict_feed(&self) {
        if let Err(e) = self.blobs.delete(&feed::feed_cache_key()).await {
            tracing::warn!(error = %e, "evicting the syndication feed prerender cache failed");
        }
    }

    /// Blunt-evict the ENTIRE term-archive cache subtree ([`TERM_ARCHIVE_CACHE_PREFIX`]) —
    /// one recursive `delete_prefix`, the taxonomy slice's pinned invalidation strategy
    /// (membership/hierarchy edits are eventless links no precise scheme can track; see the
    /// call sites). **Best-effort** like [`evict_front`](Self::evict_front): archives are
    /// lazily rebuilt on the next request, so a cache fault is logged, never propagated.
    /// Idempotent (an empty subtree is a no-op).
    async fn evict_term_archives(&self) {
        let prefix = BlobKey(TERM_ARCHIVE_CACHE_PREFIX.to_owned());
        if let Err(e) = self.blobs.delete_prefix(&prefix).await {
            tracing::warn!(error = %e, "evicting the term-archive prerender cache subtree failed");
        }
    }

    /// Evict every cached page whose block tree bakes a [`Custom`](ferropress_core::BlockKind::Custom)
    /// block owned by `plugin_id` — the fan-OUT invalidation for a plugin-config change.
    ///
    /// EVICT, not eager regenerate: a widely-used plugin's config change touches N pages,
    /// and rebuilding them here would fan one admin edit out into N synchronous WASM
    /// `render_block` calls, head-of-line-blocking the single sequential regen loop. So this
    /// deletes each affected page's cache entry and lets the read path lazily rebuild it (with
    /// the new config) on next request — the fan-OUT analogue of the fan-IN `/` strategy in
    /// [`invalidate_front_for_content`], the same serving-model guardrail-2 reasoning. Because
    /// the action is a pure delete, any imprecision is benign: an over-eviction only triggers a
    /// rebuild of byte-identical content, never wrong output. (So a `Post` slug and a `Page`
    /// path that share a permalink key, or a draft that was never cached, cost at most one
    /// idempotent no-op delete — this is a positive argument for EVICT over REGEN, not a bug.)
    ///
    /// Discovery is a full `Post` + `Page` scan: block trees are opaque `Json` with no
    /// store-side "uses plugin X" query, and the content tables are small (already full-scanned
    /// for the galley). This runs ONLY on a rare plugin-config change, never on the hot save
    /// path — the opposite tradeoff to a maintained reverse index (which would tax every save).
    /// One plugin-config form save emits one `Setting` change per changed key, so it can drive
    /// a few scans in a burst; bounded and rare, so no coalescing is warranted.
    ///
    /// BEST-EFFORT throughout (mirrors [`evict_front`]): a scan fault on one type, an
    /// unparseable/legacy block tree on one object, or a blob-delete fault on one page is
    /// logged and skipped — NEVER propagated — so one bad row can't leave the rest of the
    /// plugin's pages stale (a silent partial miss would be worse than the pre-fix status quo).
    async fn evict_pages_using_plugin(&self, plugin_id: &str) {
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
                if let Err(e) = self.blobs.delete(&key).await {
                    tracing::warn!(error = %e, key = %key.0, "evicting a plugin page's cache failed");
                } else {
                    evicted += 1;
                }
            }
        }

        // Evict `/` precisely when the configured static front page bakes the plugin, or
        // conservatively when we have no settings handle to identify it (idempotent delete).
        if front_uses_plugin || front_page_id.is_none() {
            self.evict_front().await;
        }
        // Evict the feed once if any published post bakes the plugin (the feed is a single cache
        // entry over all posts, so one delete covers every affected item).
        if feed_uses_plugin {
            self.evict_feed().await;
        }

        tracing::debug!(
            plugin = plugin_id,
            evicted,
            "evicted prerender pages for a plugin-setting change",
        );
    }
}

/// Whether a `Setting` change altered a key that reshapes the cached front page's CONTENT
/// (which and how many entries `/` lists, and whether it is a static page or the galley).
/// Only these three `reading.*` keys do; every other setting composes live in the chrome
/// and must not bust the home cache.
///
/// The changed row's `key` is read off the change's scalar `fields` (rhypedb publishes the
/// full merged scalar snapshot, so an update to a Setting row carries its `key`). If the key
/// is somehow absent, we treat the change as reshaping and evict conservatively — a delete is
/// cheap and idempotent, and a stale front page is worse than a needless rebuild.
///
/// These key strings mirror the `reading.*` schema keys `SiteSettings::from_values` reads in
/// `ferropress-render-form`; keep them in sync.
pub(crate) fn setting_reshapes_front(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => matches!(
            key,
            "reading.posts_per_page" | "reading.show_on_front" | "reading.page_on_front"
        ),
        None => true,
    }
}

/// Whether a `Setting` change altered `reading.posts_per_page` specifically — the ONE key
/// that moves EVERY paginated listing's page boundaries (home page ≥2 AND every term
/// archive's own pages, both sliced from this same live value at build time), not just
/// what page 1 shows. Fails OPEN on an absent key (parity with [`setting_reshapes_front`]) —
/// under-eviction is the dangerous direction, and a needless archive rebuild is idempotent
/// and cheap.
fn setting_reshapes_pagination(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => key == "reading.posts_per_page",
        None => true,
    }
}

/// Whether a `Setting` change altered the one key that reshapes the cached FEED's content —
/// `reading.feed_items` (how many entries the feed lists). The feed analogue of
/// [`setting_reshapes_front`]'s `reading.posts_per_page`. Every other setting composes live in the
/// feed (title/description/links) or does not apply (the feed uses fixed RFC date formats, so
/// `site.date_format`/`site.timezone` are irrelevant), and must not bust the feed cache.
///
/// Fails OPEN on an absent key (evict conservatively) — parity with [`setting_reshapes_front`];
/// under-eviction is the dangerous direction, and a needless feed rebuild is idempotent and cheap.
fn setting_reshapes_feed(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => key == "reading.feed_items",
        None => true,
    }
}

/// The plugin id a `Setting` change targets, if its key is a `plugin.{id}.*` config key.
///
/// Reads the changed row's `key` off the change's scalar snapshot (rhypedb publishes the
/// full merged fields, incl. on delete — the same field [`setting_reshapes_front`] reads)
/// and maps it to the owning plugin id via [`ferropress_core::plugin_id_from_setting_key`].
/// `None` for a core key (`site.*`, `reading.*`), a malformed key, or an absent one.
///
/// Note the DELIBERATE asymmetry with [`setting_reshapes_front`], which fails OPEN (an
/// absent key evicts `/` conservatively): this fails CLOSED. You cannot "regenerate the
/// pages using plugin ???", so an unparseable/non-plugin key must be a safe no-op — never
/// an over-eviction of all content. (Keep the two key-parses separate for this reason.)
fn setting_change_plugin_id(change: &Change) -> Option<String> {
    let key = change.fields.as_ref()?.get("key")?.as_str()?;
    ferropress_core::plugin_id_from_setting_key(key).map(str::to_owned)
}
