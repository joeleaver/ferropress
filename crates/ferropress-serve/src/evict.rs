//! The regen loop's cache evictions: the listing pages a change can reshape, and the
//! pages that bake a plugin's output or show a form.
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
use ferropress_core::form_usage;
use ferropress_core::forms::FORM_TYPE;
use ferropress_core::media_usage::HolderKind;
use ferropress_core::value::ObjectId;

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

    /// Evict `entry`'s own comments feed at commit `commit`.
    pub(super) async fn evict_entry_comments_feed(
        &self,
        entry: crate::comment_counts::Entry,
        commit: u64,
    ) -> CoreResult<()> {
        self.cache
            .evict(&feed::entry_comments_feed_cache_key(entry), commit)
            .await
    }

    /// Evict every post's and page's own comments feed at commit `commit`.
    pub(super) async fn evict_entry_comments_feeds(&self, commit: u64) -> CoreResult<()> {
        let prefix = BlobKey(crate::ENTRY_COMMENTS_FEED_CACHE_PREFIX.to_owned());
        self.cache.evict_prefix(&prefix, commit).await
    }

    /// Evict the comments feed of the entry a `Comment` change is on, keeping the comment
    /// counts current on the way. The counts handle remembers the entry of every comment it
    /// has seen, a deleted one's too; without it (tests), a create or update reads the entry
    /// from the store. When the entry cannot be known, every entry's feed is evicted: a feed
    /// may have been built from the store before the loop reached this change, so a comment
    /// created and deleted while the loop lags (a delete the handle never saw, or a create
    /// whose comment is already gone) may still be listed in some feed.
    pub(super) async fn apply_comment_to_entry_feed(&self, change: &Change) -> CoreResult<()> {
        let entry = match (&self.comment_counts, change.kind) {
            (Some(counts), _) => counts.apply_comment_change(&self.store, change).await?,
            (None, ChangeKind::Delete) => None,
            (None, ChangeKind::Create | ChangeKind::Update) => {
                crate::comment_counts::read_entry(&self.store, change.object_id).await?
            }
        };
        match entry {
            Some(entry) => self.evict_entry_comments_feed(entry, change.version).await,
            None => self.evict_entry_comments_feeds(change.version).await,
        }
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

    /// Blunt-evict the ENTIRE author-archive cache subtree ([`AUTHOR_ARCHIVE_CACHE_PREFIX`]),
    /// the archives' feeds included, at commit `commit`. Any post change can move a post into
    /// or out of an author's archive (its author is an eventless link, its status a scalar),
    /// any user change can move an author slug, and the settings that move every archive's
    /// pages or feed (posts per page, feed items, the toggle) reshape all of them; they
    /// rebuild lazily.
    pub(super) async fn evict_author_archives(&self, commit: u64) -> CoreResult<()> {
        let prefix = BlobKey(AUTHOR_ARCHIVE_CACHE_PREFIX.to_owned());
        self.cache.evict_prefix(&prefix, commit).await
    }

    /// Evict the WHOLE prerender cache at commit `commit` (one floor over [`CACHE_PREFIX`]):
    /// for a change every baked body depends on, the typography setting (bodies are baked
    /// with their quotes curled or as typed), and for one whose pages can't be found out. Pages
    /// rebuild lazily, from the settings the loop has just refreshed.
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
    /// Discovery is a full `Post` + `Page` + `Form` scan: block trees are opaque `Json` with no
    /// store-side "uses plugin X" query, and the content tables are small (already full-scanned
    /// for the galley). A form whose body holds the plugin's blocks adds the pages that embed
    /// it (from the form usage index), since each bakes the form's body. This runs ONLY on a
    /// rare plugin-config change, never on the hot save path — the opposite tradeoff to a maintained reverse index (which would tax every save).
    /// One plugin-config form save emits one `Setting` change per changed key, so it can drive
    /// a few scans in a burst; bounded and rare, so no coalescing is warranted.
    ///
    /// A scan or read fault is contained to this change: without the scan nothing says which pages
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
        let read = async {
            let posts = self.store.scan(&TypeName::from(POST_TYPE)).await?;
            let pages = self.store.scan(&TypeName::from(PAGE_TYPE)).await?;
            let forms = self.store.scan(&TypeName::from(FORM_TYPE)).await?;
            let mut rows = Vec::new();
            for (type_name, objects) in [(POST_TYPE, posts), (PAGE_TYPE, pages)] {
                rows.extend(
                    objects
                        .into_iter()
                        .filter(|obj| bakes_plugin(type_name, obj, plugin_id))
                        .map(|obj| (type_name, obj)),
                );
            }
            // A form's body may hold the plugin's blocks too, and every page that embeds the
            // form bakes them.
            for form in forms {
                if bakes_plugin(FORM_TYPE, &form, plugin_id) {
                    rows.extend(self.rows_embedding_form(form.id).await?);
                }
            }
            CoreResult::Ok(rows)
        };
        match read.await {
            Ok(rows) => {
                let evicted = self.evict_baking_rows(rows, commit).await?;
                tracing::debug!(
                    plugin = plugin_id,
                    evicted,
                    "evicted prerender pages for a plugin-setting change",
                );
                Ok(())
            }
            Err(e) => {
                tracing::error!(
                    plugin = plugin_id,
                    version = commit,
                    error = %e,
                    "could not scan for the pages that bake a plugin whose config changed; \
                     evicting every cached page at the change instead",
                );
                self.evict_everything(commit).await
            }
        }
    }

    /// The posts and pages that embed form `form`, from the form usage index
    /// ([`form_usage::holders_of`]). A holder that is gone by now is left out.
    async fn rows_embedding_form(&self, form: ObjectId) -> CoreResult<Vec<(&'static str, Object)>> {
        let holders = form_usage::holders_of(self.store.as_ref(), form).await?;
        let mut rows = Vec::new();
        for (kind, type_name) in [(HolderKind::Post, POST_TYPE), (HolderKind::Page, PAGE_TYPE)] {
            let Some(ids) = holders.get(&kind) else {
                continue;
            };
            let objects = self.store.get_many(&TypeName::from(type_name), ids).await?;
            rows.extend(objects.into_iter().map(|obj| (type_name, obj)));
        }
        Ok(rows)
    }

    /// Evict every cached page that shows form `form` — the fan-OUT invalidation for a form
    /// save, trash or restore (`docs/design/forms.md`, 1.6): the pages that embed it bake its
    /// markup (its fields, whether it is open, its definition version), so each is evicted at
    /// commit `commit` and rebuilt from the saved form on its next request. EVICT, not
    /// regenerate, for the reasons [`evict_pages_using_plugin`](Self::evict_pages_using_plugin)
    /// gives.
    ///
    /// Discovery is the form usage index, read from the form's side
    /// ([`form_usage::holders_of`]): one indexed traversal, not a content scan, since this runs
    /// on every form save. Widgets that embed it are not cached pages (widgets compose live),
    /// so only the posts and pages are evicted here.
    ///
    /// A read fault is contained as the plugin path contains a scan fault: without the index
    /// nothing says which pages show the form, so every cached page is evicted at the commit.
    pub(super) async fn evict_pages_embedding_form(
        &self,
        form: ObjectId,
        commit: u64,
    ) -> CoreResult<()> {
        let read = self.rows_embedding_form(form);
        match read.await {
            Ok(rows) => {
                let evicted = self.evict_baking_rows(rows, commit).await?;
                tracing::debug!(
                    form = form.0,
                    evicted,
                    "evicted prerender pages for a form change",
                );
                Ok(())
            }
            Err(e) => {
                tracing::error!(
                    form = form.0,
                    version = commit,
                    error = %e,
                    "could not read the pages that embed a changed form; \
                     evicting every cached page at the change instead",
                );
                self.evict_everything(commit).await
            }
        }
    }

    /// Evict, at commit `commit`, every cached page that bakes the body of one of `rows`
    /// (posts and pages, by store type): each row's permalink; `/` when a row is the
    /// configured static front page or a published post (`/` may be the galley that shows
    /// it); and, for a published post, the feed and every listing page that may show it.
    /// Returns how many permalinks were evicted.
    ///
    /// Because the action is a pure eviction, any imprecision is benign: an over-eviction only
    /// triggers a rebuild of byte-identical content, never wrong output. (So a `Post` slug and
    /// a `Page` path that share a permalink key, or a draft that was never cached, cost at most
    /// one idempotent tombstone.)
    async fn evict_baking_rows(
        &self,
        rows: Vec<(&'static str, Object)>,
        commit: u64,
    ) -> CoreResult<usize> {
        // The configured static front page bakes its body into the `/` LISTING blob (a
        // different key than its own permalink), so if it is one of the rows we must ALSO
        // evict `/`. `Some(inner)` = we hold a settings handle and `inner` is the configured
        // static front (or `None` for a galley front); the outer `None` = no handle, so we
        // cannot identify the front and evict `/` conservatively — parity with
        // `invalidate_front_for_content` (the read path caches `/` regardless of handle).
        let front_page_id = self.settings.as_ref().map(|h| h.current().front_page_id);
        let mut front_bakes = false;
        // The feed AND every listing (the home galley's pages, every term and date archive)
        // bake PUBLISHED post BODIES. Track whether any row is one, so those listing caches
        // are evicted once, after the loop.
        let mut listed_post_bakes = false;
        let mut evicted = 0usize;

        for (type_name, obj) in rows {
            if front_page_id == Some(Some(obj.id.0)) {
                front_bakes = true;
            }
            // Only a PUBLISHED post is listed (over-eviction on a draft would be benign, but
            // this matches the listings' published-only membership).
            if type_name == POST_TYPE && content::is_published(&obj) {
                listed_post_bakes = true;
            }
            let Some(path) = object_output_path(type_name, &obj) else {
                // No slug/path -> no permalink key to evict (a not-yet-materialized row); the
                // static-front check above still ran.
                continue;
            };
            self.cache
                .evict(&cache_key(&format!("/{path}")), commit)
                .await?;
            evicted += 1;
        }

        if front_bakes || listed_post_bakes || front_page_id.is_none() {
            self.evict_front(commit).await?;
        }
        // A published post among the rows is in the feed and may be on any listing page:
        // evict the feed, every later home page and every term, date and author archive, once each
        // (blunt, like a post edit's own listing eviction; they rebuild lazily on the next
        // request).
        if listed_post_bakes {
            self.evict_feed(commit).await?;
            self.evict_home_pagination(commit).await?;
            self.evict_term_archives(commit).await?;
            self.evict_date_archives(commit).await?;
            self.evict_author_archives(commit).await?;
        }
        Ok(evicted)
    }
}

/// Whether row `obj` (of store type `type_name`) has a body whose blocks include plugin
/// `plugin_id`'s. A missing, non-Json or legacy-unparseable block tree on ONE row is logged
/// and skipped, never aborting the scan (that would silently leave later plugin pages stale):
/// that is the row's data, not a fault a retry would clear, and the row's own render cannot
/// bake the plugin's output from a tree it cannot parse either.
fn bakes_plugin(type_name: &str, obj: &Object, plugin_id: &str) -> bool {
    match obj.get("block_tree") {
        Some(Value::Json(json)) => match BlockTree::from_json_value(json.clone()) {
            Ok(tree) => tree.referenced_plugin_ids().contains(plugin_id),
            Err(e) => {
                tracing::warn!(
                    error = %e, type_name, object_id = obj.id.0,
                    "skipping a row whose block tree failed to parse",
                );
                false
            }
        },
        _ => false,
    }
}
