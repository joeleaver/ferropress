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
    ///     [`build_page`](Self::build_page) its envelope. `Some(_)` -> write it at
    ///     the change's commit (regenerate); `None` (the entity is no longer
    ///     published) -> a tombstone at the commit (evict). This makes an
    ///     unpublish/trash a cache eviction, not a stale page.
    ///   * **Delete**: the object is gone, but the change carries its (pre-delete)
    ///     scalar `fields`, so we read the path key from there and evict the cached
    ///     page. This closes the previously-unfixable "deleted page stays cached"
    ///     gap (which needed either this engine feature or a reverse index).
    ///
    /// The loop runs forever. A change whose effects cannot all be applied (a live handle
    /// that fails to reload, a cache write or eviction that fails, a store read the
    /// eviction needs) is treated as a feed gap: the loop rebuilds every piece of derived
    /// state ([`resync_all`](Self::resync_all), retried until it succeeds) instead of
    /// moving on with a handle or a cache cell left behind that change. One bad change
    /// never stops regeneration, and never leaves state that no later event would fix.
    ///
    /// This is [`start_regen`](Self::start_regen) followed by
    /// [`run_regen`](Self::run_regen). A server that must not serve before its
    /// state is current (the composition root) awaits `start_regen` itself
    /// before going live, then spawns `run_regen`.
    pub async fn regen_loop(&self) -> ferropress_core::error::Result<()> {
        // Held across startup too: a loop that fails to start keeps nothing current.
        let _running = self.cache.regen_running();
        let feed = self.start_regen().await?;
        self.run_regen(feed).await
    }

    /// Consume a feed opened by [`start_regen`](Self::start_regen), applying
    /// each change (see [`regen_loop`](Self::regen_loop)) until the feed ends.
    ///
    /// However this returns (the feed ended, or the task panicked or was dropped), the
    /// cache clock is poisoned on the way out and request renders stop filling the cache:
    /// nothing is left to apply the next change (see [`PrerenderCache`], "A dead regen loop
    /// stops the fills and the reads"). The feed carries that mark from
    /// [`start_regen`](Self::start_regen) on, so a feed dropped before this ever ran (its
    /// task aborted unpolled) poisons the clock too.
    ///
    /// The redirect table's, the media-alias table's and the site-file table's feeds, when
    /// [`start_regen`](Self::start_regen) opened them, are each followed on a task of its own
    /// for as long as this call runs, so no table waits for the loop's cache work (see
    /// [`crate::redirect_feed`] and [`crate::media_alias_feed`] for what that trades away). If
    /// a follower stops while the loop runs (its feed ended, or it panicked), this returns an
    /// error: its table would otherwise freeze unnoticed, so it ends the same way a dead loop
    /// does ([`crate::feed_follower`]).
    pub async fn run_regen(&self, feed: RegenFeed) -> ferropress_core::error::Result<()> {
        let RegenFeed {
            stream,
            redirects,
            media_aliases,
            site_files,
            running: _running,
        } = feed;
        // Stopped when this call ends, however it ends (the loop's feed ended, or the call
        // was dropped).
        let mut following = Vec::new();
        if let (Some(feed), Some(handle)) = (redirects, &self.redirects) {
            following.push(redirect_feed::spawn(
                Arc::clone(&self.store),
                handle.clone(),
                feed,
                self.resync_backoff,
                self.cache.stalls().clone(),
            ));
        }
        if let (Some(feed), Some(handle)) = (media_aliases, &self.media_aliases) {
            following.push(media_alias_feed::spawn(
                Arc::clone(&self.store),
                handle.clone(),
                feed,
                self.resync_backoff,
                self.cache.stalls().clone(),
            ));
        }
        if let (Some(feed), Some(handle)) = (site_files, &self.site_files) {
            following.push(crate::site_files::spawn(
                Arc::clone(&self.store),
                handle.clone(),
                feed,
                self.resync_backoff,
                self.cache.stalls().clone(),
            ));
        }
        tokio::select! {
            result = self.apply_feed(stream) => result,
            stopped = feed_follower::first_ended(&mut following) => {
                tracing::error!(error = %stopped, "a table's feed follower stopped; ending the regen loop");
                Err(stopped)
            }
        }
    }

    /// The regen loop proper: apply each change on `stream` until it ends.
    async fn apply_feed(
        &self,
        mut stream: futures_core::stream::BoxStream<'static, FeedEvent>,
    ) -> ferropress_core::error::Result<()> {
        // `tokio-stream`'s `StreamExt::next` drives the `BoxStream`, which is
        // `Unpin` (Box-pinned), so `next().await` on a plain `&mut` binding
        // works without an explicit `pin!`.
        use tokio_stream::StreamExt;

        let mut since_compaction = 0u64;
        let mut compaction_bound = cache::CompactionBound::default();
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
                // The change is only partly applied, and nothing owes another event for
                // what it left behind (a term created while the taxonomy reload failed
                // is never reloaded by a later post change that links it). So take the
                // gap path: rebuild everything from the store, folding in whatever is
                // already queued. The clock did not advance past this change, so no
                // render tagged after it claims to have seen it.
                tracing::error!(
                    version = change.version,
                    type_name = %change.type_name.as_str(),
                    object_id = change.object_id.0,
                    error = %e,
                    "regen step failed; rebuilding all derived state",
                );
                let queued = resync::drain_queued(&mut stream);
                let reason = format!("change {} could not be fully applied: {e}", change.version);
                self.resync_all(&queued.reason(&reason)).await;
                if queued.ended {
                    break;
                }
                continue;
            }
            // Bound the tombstones evictions leave behind (see `cache`, "Tombstone growth").
            // Best-effort like every cache step: a failed compaction is retried next round.
            since_compaction += 1;
            if since_compaction >= cache::COMPACT_EVERY {
                since_compaction = 0;
                if let Err(e) = self.cache.compact(&mut compaction_bound).await {
                    tracing::warn!(error = %e, "compacting prerender cache tombstones failed");
                }
            }
        }

        // The stream ends only when the store (hence the whole process) is going
        // away; returning Ok lets the spawned task exit quietly.
        tracing::info!("serve regen loop change feed ended");
        Ok(())
    }

    /// Apply ONE change: refresh the live handles it touches, regenerate or evict its affected
    /// pages, then advance the cache clock to the change's commit.
    ///
    /// The clock advances only once EVERY effect succeeded. Request renders tagged with the
    /// clock claim to have seen this change, both in the live handles they bake and in the
    /// cache cells the change had to supersede; a handle that failed to reload, or a cell
    /// that failed to be rewritten or evicted, would make that claim false. On `Err` the
    /// change is partly applied and the caller must rebuild (see
    /// [`run_regen`](Self::run_regen)); the clock stays where it was until then.
    pub(crate) async fn apply_change(&self, change: &Change) -> ferropress_core::error::Result<()> {
        self.apply_effects(change).await?;
        self.refresh_widgets(change).await?;
        self.cache.advance_to(cache::commit_version(change.version));
        Ok(())
    }

    /// Rebuild the widget board when `change` can alter it: a `Widget` row, or a type a
    /// placed widget reads (the CURRENT board's needs; a board that needs nothing new is
    /// unaffected by a change it doesn't read). Runs after the change's other effects. A
    /// failed rebuild fails the change, so the loop's gap path rebuilds everything.
    async fn refresh_widgets(&self, change: &Change) -> ferropress_core::error::Result<()> {
        if let Some(widgets) = &self.widgets
            && widgets.current().depends_on(change.type_name.as_str())
        {
            widgets.set(crate::widgets::load_widget_board(&self.store).await?);
            tracing::debug!("rebuilt widget board from change feed");
        }
        Ok(())
    }

    /// [`apply_change`](Self::apply_change) without the clock advance. `Err` means some
    /// effect of the change was not applied.
    async fn apply_effects(&self, change: &Change) -> ferropress_core::error::Result<()> {
        // A `ThemeState` change (a publish, revert or deploy on any instance, or a
        // runtime-failure report) makes this instance serve that theme's live revision. Like
        // a theme switch it evicts nothing: cached envelopes hold no theme output, and the
        // next request frames them with the new engine. A store that cannot be read fails
        // the change, so the gap path reloads every theme.
        if let Some(live) = &self.live_themes
            && live.apply_change(change).await?
        {
            return Ok(());
        }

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
                // A failed reload fails the change (see `apply_change`): the handle would
                // otherwise keep the old settings with no later event owed to fix it.
                let next = settings::load_site_settings(&self.store).await?;
                // Live theme: make `appearance.theme` the active theme and the stored theme
                // options (`theme.<id>.<key>`) its `theme_settings`, in one step. `apply`
                // rebuilds the engine only if either changed, keeps the current theme on a
                // build error, and holds no reader lock across the rebuild. It takes `&str`,
                // so `next` stays fully owned for `settings.set` below (a co-edited title is
                // never dropped by a theme change). Both reads happen first, so a failed read
                // applies nothing. No cached page holds theme output, so nothing is evicted.
                if let Some(theme) = &self.theme {
                    let values = settings::load_theme_values(&self.store).await?;
                    theme.apply(&next.theme, values);
                }
                if let Some(handle) = &self.settings {
                    handle.set(next);
                    tracing::debug!("refreshed live site settings from change feed");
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
            // pages" guardrail. A failed eviction fails the change (see `apply_change`).
            if setting_reshapes_front(change) {
                self.evict_front(change.version).await?;
                self.evict_home_pagination(change.version).await?;
            }
            // `reading.posts_per_page` ALSO moves every OTHER paginated listing's page
            // boundaries — the home pagination evict above only covers page 1's sibling home
            // pages; every term archive slices on this same live value (`build_archive`'s
            // `limit`), so widening/narrowing it re-slices those boundaries too. Distinct from
            // `setting_reshapes_front` above: `show_on_front`/`page_on_front` reshape WHICH
            // page 1 shows but never move a page boundary, so they must NOT bust archives.
            if setting_reshapes_pagination(change) {
                self.evict_term_archives(change.version).await?;
            }
            if setting_reshapes_date_archives(change) {
                self.evict_date_archives(change.version).await?;
            }
            // `reading.feed_items` is the ONE `Setting` that reshapes the cached FEED's content
            // (how many entries it lists — the feed analogue of `reading.posts_per_page`
            // reshaping `/`). Every other setting composes live in the feed (title/description/
            // links) or is irrelevant to it (the feed uses fixed RFC date formats, so
            // `site.date_format`/`site.timezone` never apply), so it must not bust the feed cache.
            // Evict for that key so the next request rebuilds with the new count.
            if setting_reshapes_feed(change) {
                self.evict_feed(change.version).await?;
                self.evict_comments_feed(change.version).await?;
                // Every term archive's own feed lives in the term-archive subtree.
                self.evict_term_archives(change.version).await?;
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
            // A blob fault fails the change; a scan fault evicts every page (see the method).
            if let Some(plugin_id) = setting_change_plugin_id(change) {
                self.evict_pages_using_plugin(&plugin_id, change.version)
                    .await?;
            }
            // The typography setting is baked into every body (pages, listing rows, feeds),
            // so a change of it evicts the whole cache; the snapshot it rebuilds from was
            // refreshed above.
            if setting_reshapes_typography(change) {
                self.evict_everything(change.version).await?;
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

        // A `Redirect` or `MediaAlias` change has nothing for the loop to do. Each table is
        // kept on its own feed beside the loop ([`crate::redirect_feed`],
        // [`crate::media_alias_feed`]), so a redirect or an old media path is served without
        // waiting for whatever cache work is queued ahead of it here; and no cached page holds
        // either, so there is nothing to evict. (A `Media` delete, which the alias feed also
        // follows, goes on below to its own effects here.) The trade: a redirect can now be
        // served before the content it points to (a rename /a → /b while this loop is behind
        // 301s /a at once, while /b 404s until this loop applies the page change). It corrects
        // itself; see `redirect_feed`'s docs.
        let ty = change.type_name.as_str();
        // A `SiteFile` change is the same: the site-file table is kept on its own feed
        // ([`crate::site_files`]) and no cached page holds a site file.
        if ty == REDIRECT_TYPE || ty == MEDIA_ALIAS_TYPE || ty == SITE_FILE_TYPE {
            return Ok(());
        }

        // An `ImportRecord` change updates what the read path answers WordPress ID links from
        // ([`crate::imported_links`]); no cached page holds any of it.
        if ty == IMPORT_RECORD_TYPE {
            if let Some(links) = &self.imported_links {
                links.apply_change(&self.store, change).await?;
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
        if ty == MENU_TYPE || ty == MENU_ITEM_TYPE || ty == MENU_LOCATION_TYPE {
            if let Some(menus) = &self.menus {
                menus.set(menus::load_menus(&self.store).await?);
                tracing::debug!("reloaded nav menus from change feed");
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
                taxonomies.set(taxonomies::load_taxonomies(&self.store).await?);
                tracing::debug!("reloaded taxonomy set from change feed");
            }
            // NOT gated on the handle: the read path caches archives regardless of what
            // THIS engine holds (the evict_front discipline).
            self.evict_term_archives(change.version).await?;
            // The sitemap lists the non-empty archives (and their hrefs' parents roll up), so
            // any term edit can add, drop or move one of its URLs.
            self.evict_sitemap(change.version).await?;
            return Ok(());
        }

        // The comments feed lists the newest approved comments: any comment change (a new one,
        // a moderation decision, an edit, a delete) can reshape it.
        if ty == COMMENT_TYPE {
            self.evict_comments_feed(change.version).await?;
            return Ok(());
        }

        // A `Form` change (a save, trash or restore) reshapes every page that embeds it: the
        // form's markup is baked into their bodies. Evict them through the form usage index,
        // like a plugin config change evicts the pages that bake its blocks. Its definitions,
        // submissions and deliveries change no page.
        if ty == ferropress_core::forms::FORM_TYPE {
            self.evict_pages_embedding_form(change.object_id, change.version)
                .await?;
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
        //
        // The index also knows where a published object USED to live: when this change
        // moved it (a slug rename, a page re-parent), its old permalink is evicted at this
        // commit, so a request that rendered the old path before the move cannot cache it
        // afterwards.
        if let Some(index) = &self.content_index {
            let previous_href = index.current().href_of(ty, change.object_id.0);
            index.apply_content_change(change);
            self.evict_moved_permalink(previous_href, change).await?;
        }

        // The front page is a LISTING page this content change may also touch — a post
        // joins/leaves the galley, or the configured static front page itself changed.
        // Evict `/` (settings-gated + I/O-free) BEFORE the slug-dependent permalink handling
        // below, so even a slug-less delete still invalidates the home page. Eviction (not
        // eager rebuild) is the guardrail-2 strategy for this fan-in-N shared page: an
        // idempotent, coalescing eviction whose next-request rebuild is the sole populator.
        self.invalidate_front_for_content(change).await?;

        // The sitemap lists every published post and page with its lastmod, so ANY post or page
        // change (publish, unpublish, edit, slug move, delete) can reshape it. Evicted before the
        // slug-gated handling below so a slug-less delete still evicts; the read path rebuilds.
        self.evict_sitemap(change.version).await?;

        // The comments feed bakes each comment's target title and href, and lists only comments
        // on published posts and pages: any post or page change can reshape it.
        self.evict_comments_feed(change.version).await?;

        // The syndication feed lists PUBLISHED POSTS only (never pages), so ONLY a post change
        // can reshape it — a create/update/delete/publish/unpublish, or a newer post pushing an
        // older one out of the `feed_items` window (that newer post's OWN change is the trigger;
        // the pushed-out post needs no event). Evict here (before the slug-gated permalink
        // handling below, so even a slug-less post DELETE still evicts); the read path rebuilds.
        // A PAGE change never touches the feed.
        //
        // The same post change also blunt-evicts EVERY term archive: the post's membership
        // (which archives list it) lives in eventless `Post.terms` links absent from this
        // change's scalar snapshot — precise eviction could see terms JOINED but never LEFT —
        // and the save's settling Update fires after the links precisely so THIS evict runs
        // against the reconciled membership. Any-post-change (not published-only): an
        // unpublish must evict, and the previous status isn't on the snapshot.
        if ty == POST_TYPE {
            self.evict_feed(change.version).await?;
            self.evict_term_archives(change.version).await?;
            // A post's period membership (its status and `published_at`) moves with any post
            // change, and the date archives list posts only — blunt, like the term archives.
            self.evict_date_archives(change.version).await?;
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
                // published entity, `None` once it is draft/trashed/etc. If the build
                // fails, the cached entry (built before this change) must not outlive it:
                // evict it at this commit. That fully applies the change to this cell (a
                // request rendering it later fills it, or fails the same way), so the
                // build failure is logged rather than escalated to a rebuild, which would
                // throw away the whole cache on every edit of a page that cannot render.
                let built = match self.build_page(&page).await {
                    Ok(built) => built,
                    Err(e) => {
                        self.cache
                            .evict(&page_blob_key(&page), change.version)
                            .await?;
                        tracing::error!(
                            path = %page.path,
                            version = change.version,
                            error = %e,
                            "regenerating a page failed; evicted its cache entry",
                        );
                        return Ok(());
                    }
                };
                match built {
                    Some(cached) => {
                        // Write-through at this change's commit: the regenerated envelope
                        // replaces any older cached copy (a request render that predates
                        // this change can no longer replace it), so the next request
                        // composes it straight from the cache.
                        let bytes = serde_json::to_vec(&cached).map_err(|e| {
                            ferropress_core::error::CoreError::Store(format!(
                                "serializing page envelope for the cache: {e}"
                            ))
                        })?;
                        self.cache
                            .write(&page_blob_key(&page), change.version, bytes)
                            .await?;
                        tracing::debug!(path = %page.path, "regenerated prerender cache entry");
                    }
                    None => {
                        // The entity became unpublished -> evict the cached page so
                        // a stale render can't keep being served, nor be written back
                        // by a request that rendered it before this change.
                        self.cache
                            .evict(&page_blob_key(&page), change.version)
                            .await?;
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
                // from cache with no event able to dislodge it). The tombstone also
                // refuses a request render that predates the delete.
                match cache_path_key_from_change(change) {
                    Some(key_path) => {
                        let page = OutputPage {
                            path: format!("/{key_path}"),
                        };
                        self.cache
                            .evict(&page_blob_key(&page), change.version)
                            .await?;
                        tracing::debug!(path = %page.path, "evicted prerender cache entry (deleted)");
                    }
                    None => {
                        // No path key on the event. If the object was published, the live
                        // content index still knew its permalink and
                        // `evict_moved_permalink` above has already evicted it (a delete
                        // moves the object to nowhere). An object the index did not know
                        // was never published, so it has no cached permalink to go stale.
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
}

/// Whether a `Setting` change altered a key that reshapes the cached front page's CONTENT
/// (which and how many entries `/` lists, and whether it is a static page or the galley).
/// Only these three `reading.*` keys do; every other setting composes live in the chrome
/// and must not bust the home cache.
///
/// The changed row's `key` is read off the change's scalar `fields` (rhypedb publishes the
/// full merged scalar snapshot, so an update to a Setting row carries its `key`). If the key
/// is somehow absent, we treat the change as reshaping and evict conservatively — an eviction is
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

/// Whether a `Setting` change altered a key that reshapes every cached DATE archive: the page
/// size (`reading.posts_per_page`), the timezone whose calendar files posts into periods
/// (`site.timezone`), or the toggle itself (`reading.date_archives` — turned back on, it must
/// not serve pages cached before it was turned off). The heading's date format composes live.
/// Fails OPEN on an absent key, like [`setting_reshapes_pagination`].
fn setting_reshapes_date_archives(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => matches!(
            key,
            "reading.posts_per_page" | "site.timezone" | "reading.date_archives"
        ),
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

/// Whether a `Setting` change altered the typography setting
/// ([`TEXTURIZE_SETTING_KEY`](ferropress_core::typography::TEXTURIZE_SETTING_KEY)), which every
/// cached body is baked with. Fails OPEN on an absent key, like [`setting_reshapes_feed`].
fn setting_reshapes_typography(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => key == ferropress_core::typography::TEXTURIZE_SETTING_KEY,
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
