//! Envelope builders: read the store and produce the content-stable cached renders.

use super::*;
use ferropress_core::comments_open::comments_open;

/// Build the [`CachedPage`] envelope for a permalink, or `None` if no PUBLISHED
/// entity backs its slug. Resolves the entity, renders + media-rewrites its body,
/// and gathers its metadata (author, featured image, SEO). The body is baked with
/// `bake`. `pub(crate)` so the regen loop caches the
/// envelope it produces.
pub(crate) async fn build_page(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    bake: Bake,
    path: &str,
) -> Result<Option<CachedPage>, CoreError> {
    let slug = slug_from_path(path);
    let (type_name, object) = match resolve_published_entity(store, slug).await? {
        Some(pair) => pair,
        None => return Ok(None),
    };
    let permalink =
        crate::object_output_path(type_name, &object).map(|path| encode_path(&format!("/{path}")));
    Ok(Some(
        cached_page_from_object(
            store,
            custom,
            RenderMode::Publish,
            bake,
            type_name,
            &object,
            permalink.as_deref(),
        )
        .await?,
    ))
}

/// Build the [`CachedTermArchive`] envelope for `term_id`'s rolled-up listing, one `page`
/// (1-based). `Ok(None)` means `page` is OUT OF RANGE — `page >= 2` whose offset lands at or
/// past `total` (page 1 ALWAYS builds, even an empty rollup: the empty-galley shape is valid,
/// never "out of range"). `pub(crate)` so the regen loop could cache it directly in a future
/// increment; today only the read path ([`serve_archive`], and `resolve_path`'s archive
/// branch) builds it, on a miss.
pub(crate) async fn build_archive(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    taxonomies: &TaxonomySet,
    settings: &SiteSettings,
    term_id: u64,
    page: usize,
) -> Result<Option<CachedTermArchive>, CoreError> {
    let limit = settings.posts_per_page as usize;
    let offset = limit.saturating_mul(page.saturating_sub(1));
    let (published, links, total) =
        rollup_published_posts(store, taxonomies, term_id, offset, limit).await?;
    if page > 1 && offset >= total {
        return Ok(None);
    }

    let rows = to_cached_home_posts(store, &published, &links, custom, Bake::of(settings)).await?;

    Ok(Some(CachedTermArchive {
        term_id,
        rows,
        total,
        page,
    }))
}

/// Render `object` into a [`CachedPage`] envelope: the block body (media-rewritten)
/// plus the metadata the chrome needs. The block dispatch is solely
/// `ferropress_render::render_embeds` (the one-shared-renderer invariant); `custom`
/// resolves plugin blocks, and the forms the body embeds are read for it
/// ([`render_body_responsive`]). `bake` says whether the body's text is curled; the
/// title and excerpt are kept as stored, for the compose step to curl from the live setting.
/// `page_path` is where the page is shown (percent-encoded), which its forms post as
/// `fp_from`; `None` for a page with no public URL (a draft preview).
///
/// `mode` is threaded straight to the renderer. The public serve/regen paths pass
/// [`RenderMode::Publish`]; the authenticated draft preview passes
/// [`RenderMode::Preview`]. Block output is deliberately **mode-independent** — the
/// preview's whole value is showing exactly what will publish (the
/// what-you-see-is-what-you-publish invariant), so the "this is a preview" signal
/// lives in the chrome, never in the block HTML.
pub(crate) async fn cached_page_from_object(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    mode: RenderMode,
    bake: Bake,
    type_name: &'static str,
    obj: &Object,
    page_path: Option<&str>,
) -> Result<CachedPage, CoreError> {
    // `block_tree` is persisted as a native `Value::Json` (rhypedb Json scalar).
    let tree = match obj.get("block_tree") {
        Some(Value::Json(j)) => BlockTree::from_json_value(j.clone())?,
        other => {
            return Err(CoreError::TypeMismatch {
                type_name: obj.type_name.as_str().to_owned(),
                field: "block_tree".to_owned(),
                detail: format!("expected JSON, got {other:?}"),
            });
        }
    };

    // Render the block body, then rewrite `data-media-id` placeholders into real
    // media `src`s and `srcset`s — the serve layer's job, not the pure renderer's. This
    // runs pre-cache so cached envelopes always carry final URLs.
    let body = render_body_responsive(store, &tree, mode, custom, bake, page_path).await?;
    let summary = tree_summary(&tree);

    let is_post = type_name == POST_TYPE;

    Ok(CachedPage {
        id: obj.id.0,
        title: str_field(obj, "title"),
        excerpt: str_field(obj, "excerpt"),
        published_at: obj.get("published_at").and_then(Value::as_datetime),
        // A byline only makes sense on posts; pages have no author line (WP parity).
        // Cache only the author's *id* — the display name is resolved live at compose
        // time from the author directory, so a rename needs no page regeneration.
        author_id: if is_post {
            single_link(store, type_name, obj.id, "author")
                .await
                .map(|oid| oid.0)
        } else {
            None
        },
        featured: featured_image(store, type_name, obj.id).await,
        is_post,
        // `Post.terms` is a Post-only relation — a Page has no `terms` field at all, so it
        // always bakes an empty chip list (WP parity, mirroring the `author_id` gate above).
        term_ids: if is_post {
            multi_link(store, type_name, obj.id, "terms").await
        } else {
            Vec::new()
        },
        // The page's chosen template value (posts carry no `template` field → None). An empty
        // string is treated as the default (None), matching the "" default of [`crate::page_templates`].
        template: match obj.get("template") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        },
        comments_open: comments_open(obj),
        summary,
        seo: obj
            .get("seo")
            .and_then(Value::as_json)
            .and_then(|j| serde_json::from_value::<Seo>(j.clone()).ok()),
        body,
        body_format: BODY_FORMAT,
    })
}

/// Build the [`CachedFront`] envelope for home listing page `page` (1-based), or resolve which
/// shape it takes.
///
/// A configured static front page ([`settings.front_page_id`](SiteSettings)) wins when it
/// exists AND is published, producing a [`CachedFront::Static`] carrying the SAME per-object
/// envelope its own permalink caches (composed later with `is_home = true`) — but ONLY for
/// `page == 1`: a static front never paginates (there is nothing to paginate), so `page >= 2`
/// here is `Ok(None)` (a 404) without even reading the page object. A missing / unpublished /
/// trashed target FALLS BACK to the [`CachedFront::Galley`] rather than 404ing or leaking an
/// unpublished page — the front page is never a dead end. The by-id lookup bypasses the slug
/// publish gate (the id came from a trusted setting, not a public slug), so this re-checks
/// [`is_published`] itself.
///
/// `pub(crate)` so the read path ([`serve_front`], [`front_page`]) builds it on a miss. The
/// regen loop never calls this — it only *evicts* `/` and its paginated siblings.
pub(crate) async fn build_front(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    page: usize,
) -> Result<Option<CachedFront>, CoreError> {
    if let Some(page_id) = settings.front_page_id {
        match store
            .get(&TypeName::from(PAGE_TYPE), ObjectId(page_id))
            .await
        {
            Ok(obj) if is_published(&obj) => {
                if page > 1 {
                    return Ok(None); // a static front never paginates
                }
                // Shown at `/`: what its forms post as the page they were on.
                let cached = cached_page_from_object(
                    store,
                    custom,
                    RenderMode::Publish,
                    Bake::of(settings),
                    PAGE_TYPE,
                    &obj,
                    Some("/"),
                )
                .await?;
                return Ok(Some(CachedFront::Static(Box::new(cached))));
            }
            // Unpublished target -> galley fallback (must never surface publicly).
            Ok(_) => {}
            // Dangling id -> galley fallback.
            Err(CoreError::NotFound { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    match build_galley(store, custom, settings, page).await? {
        Some((rows, total)) => Ok(Some(CachedFront::Galley { rows, total, page })),
        None => Ok(None),
    }
}

/// One `page` (1-based) of the most-recent published posts for the galley, `settings.
/// posts_per_page` per page, as content-stable [`CachedHomePost`] rows (raw `published_at`
/// millis + the author *id* + the `terms` membership ids — the dateline is formatted and the
/// byline name + term chips resolved live in [`compose_front`], so a settings edit, an author
/// rename, or a term rename needs no `/` regeneration). `Ok(None)` means `page` is OUT OF
/// RANGE (`page >= 2` whose offset lands at or past the total — page 1 always builds, even an
/// empty result: the empty-galley shape is valid, never "out of range"). Returns `(rows,
/// total)`: `total` is the FULL published count, the pager's arithmetic.
///
/// Scans posts and filters/sorts in Rust: v1 has no compound "status == published ORDER BY
/// published_at DESC LIMIT n" query primitive, and the post table is small. Posts with no
/// `published_at` sort last (keyed as `i64::MIN`). Each row's author id + term ids are each
/// resolved with ONE batched link read (no N+1).
pub(super) async fn build_galley(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    page: usize,
) -> Result<Option<(Vec<CachedHomePost>, usize)>, CoreError> {
    let limit = settings.posts_per_page as usize;
    let offset = limit.saturating_mul(page.saturating_sub(1));
    let (published, links, total) = recent_published_posts(store, offset, limit).await?;
    if page > 1 && offset >= total {
        return Ok(None);
    }

    let rows = to_cached_home_posts(store, &published, &links, custom, Bake::of(settings)).await?;
    Ok(Some((rows, total)))
}

/// Project published posts + their batched [`RowLinks`] into [`CachedHomePost`] rows — the ONE
/// row-shaping rule [`build_galley`] and [`build_archive`] share, so a home row and an archive
/// row can never independently drift on which fields they carry. A row bakes the author's
/// excerpt and the head of its body's plain text ([`summary_head`]), from which the compose
/// step derives the excerpt at the theme's length; its `body` is the published render with its
/// media rewritten as [`render_body_responsive`] does for the permalink (the rows' images
/// looked up together), baked with `bake`; the title and excerpts stay as stored, for
/// the compose step to curl from the live setting.
///
/// A row's embedded forms render as on its permalink (a theme that shows whole posts on the
/// home page shows working forms), read together for the page of rows; each posts the row's
/// permalink as `fp_from`, since a listing is baked once for every page it is shown on.
///
/// A row whose block tree is missing or does not parse gets an empty summary and body (logged)
/// rather than failing the listing: one bad row must not take down every page it appears on.
/// Its own permalink still fails loudly ([`cached_page_from_object`]). A store fault reading
/// the rows' forms fails the listing, as it fails a permalink.
pub(super) async fn to_cached_home_posts(
    store: &Arc<dyn RhypeStore>,
    posts: &[Object],
    links: &RowLinks,
    custom: &dyn CustomBlockRenderer,
    bake: Bake,
) -> Result<Vec<CachedHomePost>, CoreError> {
    let trees: Vec<Option<BlockTree>> = posts.iter().map(listing_tree).collect();
    let forms = bake.forms(store, trees.iter().flatten()).await?;
    let urls: Vec<String> = posts
        .iter()
        .map(|obj| format!("/{}", str_field(obj, "slug")))
        .collect();
    let mut raw_leads: Vec<Option<String>> = Vec::with_capacity(posts.len());
    let raw_bodies: Vec<String> = trees
        .iter()
        .zip(posts.iter().zip(&urls))
        .map(|(tree, (obj, url))| {
            let permalink = encode_path(url);
            let id_prefix = format!("{}-", obj.id.0);
            let embeds = Embeds {
                custom,
                forms: &forms,
                page_path: Some(&permalink),
                id_prefix: &id_prefix,
                typography: bake.typography,
                frames: EmbedFrames::Shown,
            };
            // The body before its break, rendered alone: whole blocks, every tag closed.
            raw_leads.push(
                tree.as_ref()
                    .and_then(BlockTree::lead)
                    .map(|lead| render_embeds(&lead, RenderMode::Publish, &embeds).into_string()),
            );
            tree.as_ref()
                .map(|tree| render_embeds(tree, RenderMode::Publish, &embeds).into_string())
                .unwrap_or_default()
        })
        .collect();
    // One lookup for the whole page of rows: an image shown by several rows is read once.
    let sizes = MediaSizes::of_bodies(store, raw_bodies.iter().map(String::as_str)).await;
    Ok(posts
        .iter()
        .zip(trees.iter().zip(raw_bodies.iter().zip(urls)))
        .zip(raw_leads)
        .enumerate()
        .map(|(i, ((obj, (tree, (raw, url))), lead))| CachedHomePost {
            id: obj.id.0,
            title: str_field(obj, "title"),
            url,
            own_excerpt: str_field(obj, "excerpt"),
            summary_head: tree.as_ref().map(summary_head).unwrap_or_default(),
            body: rewrite_media_srcs(raw, &sizes),
            has_more: lead.is_some(),
            // The lead's images are the body's, so `sizes` holds them.
            lead: lead
                .map(|raw| rewrite_media_srcs(&raw, &sizes))
                .unwrap_or_default(),
            more_text: tree
                .as_ref()
                .and_then(BlockTree::more_text)
                .map(str::to_owned),
            body_format: BODY_FORMAT,
            published_at: obj.get("published_at").and_then(Value::as_datetime),
            author_id: links.authors[i].first().map(|id| id.0),
            term_ids: links.terms[i].iter().map(|id| id.0).collect(),
            featured: links.featured[i].clone(),
            comments_open: comments_open(obj),
        })
        .collect())
}

/// A listing row's block tree, or `None` (logged when present but unparseable).
fn listing_tree(obj: &Object) -> Option<BlockTree> {
    match obj.get("block_tree") {
        Some(Value::Json(json)) => match BlockTree::from_json_value(json.clone()) {
            Ok(tree) => Some(tree),
            Err(e) => {
                tracing::warn!(
                    error = %e, object_id = obj.id.0,
                    "could not parse a listed post's block tree; showing no summary or body",
                );
                None
            }
        },
        _ => None,
    }
}

/// One `offset..offset+limit` PAGE of the most-recent PUBLISHED posts (newest first) with each
/// row's [`RowLinks`] (author, terms, featured image) read in batches — the scan/filter/sort/
/// slice + no-N+1 link reads shared by BOTH the front-page galley ([`build_galley`]) and the
/// syndication feed ([`crate::feed::build_feed`], which always passes `offset = 0` — it is not
/// paginated), so the two listings can never drift on which posts they include or on the
/// batched-link discipline. The feed uses only the author links (and ignores `total`).
///
/// Scans posts and filters/sorts in Rust: v1 has no compound "status == published ORDER BY
/// published_at DESC LIMIT n OFFSET m" primitive, and the post table is small. Posts with no
/// `published_at` sort last (keyed `i64::MIN`). Returns the sliced objects, their positionally
/// aligned [`RowLinks`], and `total` — the FULL
/// published count *before* slicing, the pager's arithmetic.
pub(crate) async fn recent_published_posts(
    store: &Arc<dyn RhypeStore>,
    offset: usize,
    limit: usize,
) -> Result<(Vec<Object>, RowLinks, usize), CoreError> {
    let mut published: Vec<Object> = store
        .scan(&TypeName::from(POST_TYPE))
        .await?
        .into_iter()
        .filter(is_published)
        .collect();

    sort_newest_first(&mut published);
    let total = published.len();
    let page_slice: Vec<Object> = published.into_iter().skip(offset).take(limit).collect();

    let links = batch_row_links(store, &page_slice).await?;
    Ok((page_slice, links, total))
}

/// THE shared listing order: newest-first by publish instant (missing sorts last), with an id
/// DESCENDING tiebreak for determinism when two posts share a publish instant. Used by BOTH
/// [`recent_published_posts`] (the front-page galley + feed) and [`rollup_published_posts`]
/// (the term-archive listing), so the home page and every archive can never disagree on
/// tie-breaking — a single ordering, not two independently-maintained ones.
pub(crate) fn sort_newest_first(objects: &mut [Object]) {
    objects.sort_by(|a, b| {
        let key = |o: &Object| {
            (
                o.get("published_at")
                    .and_then(Value::as_datetime)
                    .unwrap_or(i64::MIN),
                o.id,
            )
        };
        key(b).cmp(&key(a))
    });
}

/// The batched relations of a page of listing rows, positionally aligned with the rows: each
/// post's `author` target ids, its `terms` membership ids, and its [`FeaturedImage`] (`None`
/// when unset or the media is gone).
pub(crate) struct RowLinks {
    pub(crate) authors: Vec<Vec<ObjectId>>,
    pub(crate) terms: Vec<Vec<ObjectId>>,
    pub(crate) featured: Vec<Option<FeaturedImage>>,
}

/// Resolve `posts`' author ids, term ids, and featured images in a FIXED number of batched
/// reads (no N+1): one link read per relation plus one `get_many` over the linked media — the
/// batching discipline [`recent_published_posts`] and [`rollup_published_posts`] share. Neither
/// the byline name nor the chip name/href is stored — both are looked up live at compose time
/// (the author directory / the SAME TaxonomySet the single-page path uses, so every listing and
/// the permalink can never disagree). The featured image IS baked (like the permalink's
/// own `featured`): choosing an image is a Post save, whose settling update evicts every
/// listing that shows the row.
pub(super) async fn batch_row_links(
    store: &Arc<dyn RhypeStore>,
    posts: &[Object],
) -> Result<RowLinks, CoreError> {
    let post_type = TypeName::from(POST_TYPE);
    let ids: Vec<ObjectId> = posts.iter().map(|o| o.id).collect();
    let authors = store.get_links_many(&post_type, &ids, "author").await?;
    let terms = store.get_links_many(&post_type, &ids, "terms").await?;
    let media_links = store
        .get_links_many(&post_type, &ids, "featured_media")
        .await?;

    let media_ids: Vec<ObjectId> = media_links
        .iter()
        .filter_map(|links| links.first().copied())
        .collect();
    let images: HashMap<ObjectId, FeaturedImage> = store
        .get_many(&TypeName::from(MEDIA_TYPE), &media_ids)
        .await?
        .into_iter()
        .filter_map(|media| Some((media.id, FeaturedImage::of_media(&media)?)))
        .collect();
    let featured = media_links
        .iter()
        .map(|links| links.first().and_then(|id| images.get(id).cloned()))
        .collect();
    Ok(RowLinks {
        authors,
        terms,
        featured,
    })
}

/// One `offset..offset+limit` PAGE of the rolled-up, published-only posts for a term ARCHIVE
/// (`/{taxonomy_key}/{chain}`): the term's own DIRECT `Post.terms` membership `∪` every
/// DESCENDANT term's (the WP "a parent category also lists its children's posts" convention),
/// deduped, then [`sort_newest_first`] — the SAME order [`recent_published_posts`] uses, so
/// the home page and every archive can never drift on tie-breaking. Returns `(rows, links,
/// total)`: `total` is the FULL deduped count *before* slicing —
/// the archive heading's count and the pager's page-count arithmetic.
///
/// Post membership is read off `Term.objects`, the `Post.terms` INVERSE relation ([`TERM_TYPE`]
/// docs) — one batched [`RhypeStore::get_links_many`] over `term_id ∪ descendants` resolves
/// every member post in a single round trip, no N+1 per term.
pub(crate) async fn rollup_published_posts(
    store: &Arc<dyn RhypeStore>,
    taxonomies: &TaxonomySet,
    term_id: u64,
    offset: usize,
    limit: usize,
) -> Result<(Vec<Object>, RowLinks, usize), CoreError> {
    let mut rollup_term_ids = taxonomies.descendants(term_id);
    rollup_term_ids.push(term_id);
    let rollup_term_object_ids: Vec<ObjectId> =
        rollup_term_ids.iter().map(|&id| ObjectId(id)).collect();

    let member_links = store
        .get_links_many(
            &TypeName::from(TERM_TYPE),
            &rollup_term_object_ids,
            "objects",
        )
        .await?;

    // Union + DEDUPE post ids across every term in the rollup — a post directly in BOTH a
    // parent and a child term (or in two sibling descendants) must appear exactly once.
    let mut seen: HashSet<ObjectId> = HashSet::new();
    let mut post_ids: Vec<ObjectId> = Vec::new();
    for links in &member_links {
        for &id in links {
            if seen.insert(id) {
                post_ids.push(id);
            }
        }
    }

    let mut published: Vec<Object> = store
        .get_many(&TypeName::from(POST_TYPE), &post_ids)
        .await?
        .into_iter()
        .filter(is_published)
        .collect();
    sort_newest_first(&mut published);
    let total = published.len();
    let page_slice: Vec<Object> = published.into_iter().skip(offset).take(limit).collect();

    let links = batch_row_links(store, &page_slice).await?;
    Ok((page_slice, links, total))
}
