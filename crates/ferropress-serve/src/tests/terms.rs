//! Taxonomies, the archive-subtree evict, and live term chips.

use super::*;

// ---------------------------------------------------------------------------
// Taxonomies: the live TaxonomyHandle reload + the blunt archive-subtree evict
// ---------------------------------------------------------------------------

/// Seed a Taxonomy row + one Term linked to it (the migrate tool's / admin's
/// shape, reduced to the fields the serve loader reads). Returns the term's id.
pub(super) async fn seed_term(
    store: &Arc<dyn RhypeStore>,
    taxonomy_key: &str,
    slug: &str,
    name: &str,
) -> ObjectId {
    let mut t: HashMap<String, Value> = HashMap::new();
    t.insert("key".to_owned(), Value::String(taxonomy_key.to_owned()));
    t.insert("label".to_owned(), Value::String(taxonomy_key.to_owned()));
    t.insert("hierarchical".to_owned(), Value::Bool(true));
    t.insert("multiple".to_owned(), Value::Bool(true));
    t.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let tax_id = store
        .create(&TypeName::from(ferropress_core::TAXONOMY_TYPE), t)
        .await
        .expect("seed taxonomy");

    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("name".to_owned(), Value::String(name.to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String(name.to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let term_id = store
        .create(&TypeName::from(ferropress_core::TERM_TYPE), f)
        .await
        .expect("seed term");
    store
        .link(
            &Edge {
                type_name: TypeName::from(ferropress_core::TERM_TYPE),
                id: term_id,
                field: "taxonomy".to_owned(),
            },
            tax_id,
            HashMap::new(),
        )
        .await
        .expect("link term to taxonomy");
    term_id
}

#[tokio::test]
async fn a_term_change_reloads_the_handle_and_blunt_evicts_only_the_archive_subtree() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let term_id = seed_term(&store, "category", "news", "News").await;

    // A stale handle (empty) + a warmed cache: two fake archive entries under the
    // term subtree, plus a permalink and the front page that must SURVIVE.
    let handle = crate::TaxonomyHandle::default();
    assert!(handle.current().is_empty());
    let archive1 =
        ferropress_core::ports::BlobKey("prerender/listing/term/category/news.html".to_owned());
    let archive2 = ferropress_core::ports::BlobKey(
        "prerender/listing/term/category/news/page/2.html".to_owned(),
    );
    let permalink = cache_key("/hello-world");
    let front = cache_key("/");
    for key in [&archive1, &archive2, &permalink, &front] {
        blobs.put(key, b"cached".to_vec()).await.unwrap();
    }

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_taxonomies(handle.clone());

    engine
        .apply_change(&Change {
            version: 1,
            kind: ChangeKind::Update,
            type_name: TypeName::from(ferropress_core::TERM_TYPE),
            object_id: term_id,
            fields: None,
            origin: None,
        })
        .await
        .expect("term change applies");

    // The handle was full-reloaded from the store…
    let set = handle.current();
    assert_eq!(
        set.archive_href(term_id.0).as_deref(),
        Some("/category/news"),
        "the reloaded set resolves the seeded term",
    );
    assert_eq!(set.resolve_archive_path("category/news"), Some(term_id.0));
    // …the whole archive subtree is gone…
    assert!(!blobs.exists(&archive1).await.unwrap());
    assert!(!blobs.exists(&archive2).await.unwrap());
    // …and nothing else was touched.
    assert!(
        blobs.exists(&permalink).await.unwrap(),
        "permalinks survive"
    );
    assert!(
        blobs.exists(&front).await.unwrap(),
        "the front page survives"
    );
}

#[tokio::test]
async fn a_post_change_blunt_evicts_the_archive_subtree_too() {
    // A post's archive membership lives in eventless Post.terms links absent from
    // the change snapshot, so ANY post change must evict every archive (the
    // pinned blunt strategy) — while permalink handling proceeds as before.
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let archive =
        ferropress_core::ports::BlobKey("prerender/listing/term/category/news.html".to_owned());
    blobs.put(&archive, b"cached".to_vec()).await.unwrap();

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    engine
        .apply_change(&change(ChangeKind::Update, id))
        .await
        .expect("post change applies");

    assert!(
        !blobs.exists(&archive).await.unwrap(),
        "a post change must blunt-evict the term-archive subtree",
    );
    assert!(
        blobs.exists(&cache_key(&format!("/{SLUG}"))).await.unwrap(),
        "the post's own permalink regen still ran (write-through)",
    );
}

// ---------------------------------------------------------------------------
// Term chips: baked ids, resolved LIVE from the TaxonomySet at compose time
// ---------------------------------------------------------------------------

/// Link a post's to-many `terms` relation to a term — the M:N membership
/// [`content::cached_page_from_object`] bakes into `CachedPage::term_ids` /
/// [`content::recent_published_posts`] batches into `CachedHomePost::term_ids`.
pub(super) async fn link_term(store: &Arc<dyn RhypeStore>, post_id: ObjectId, term_id: ObjectId) {
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post_id,
        field: "terms".to_owned(),
    };
    store
        .link(&edge, term_id, HashMap::new())
        .await
        .expect("linking the post term must succeed");
}

/// Seed a Term as a CHILD of `parent_id`, in the SAME taxonomy as the parent — the
/// ancestor-chain case [`seed_term`] (roots only) can't produce. Returns the child's id.
pub(super) async fn seed_child_term(
    store: &Arc<dyn RhypeStore>,
    parent_id: ObjectId,
    slug: &str,
    name: &str,
) -> ObjectId {
    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("name".to_owned(), Value::String(name.to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String(name.to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let term_id = store
        .create(&TypeName::from(ferropress_core::TERM_TYPE), f)
        .await
        .expect("seed child term");

    let tax_links = store
        .get_links(&Edge {
            type_name: TypeName::from(ferropress_core::TERM_TYPE),
            id: parent_id,
            field: "taxonomy".to_owned(),
        })
        .await
        .expect("read the parent term's taxonomy link");
    let tax_id = tax_links
        .first()
        .expect("the parent term must have a taxonomy")
        .0;
    store
        .link(
            &Edge {
                type_name: TypeName::from(ferropress_core::TERM_TYPE),
                id: term_id,
                field: "taxonomy".to_owned(),
            },
            tax_id,
            HashMap::new(),
        )
        .await
        .expect("link child term to the parent's taxonomy");
    store
        .link(
            &Edge {
                type_name: TypeName::from(ferropress_core::TERM_TYPE),
                id: term_id,
                field: "parent".to_owned(),
            },
            parent_id,
            HashMap::new(),
        )
        .await
        .expect("link child term to its parent");
    term_id
}

/// A post's chips render the term NAME and its canonical archive href, resolved live from
/// the [`TaxonomySet`](crate::TaxonomySet) — the envelope bakes only ids, never the resolved
/// name/href (mirrors the byline id/name split). Covers a term in each of two DIFFERENT
/// taxonomies, a CHILD term whose href must be the full ancestor chain (not just its own
/// slug), and the name-sorted, case-insensitive DISPLAY ORDER (`Debut` / `Fiction` / `Space
/// Opera`) — deterministic regardless of link-creation order.
#[tokio::test]
async fn term_chips_render_with_name_and_href() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());

    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let space_opera_id = seed_child_term(&store, fiction_id, "space-opera", "Space Opera").await;
    let debut_id = seed_term(&store, "tag", "debut", "Debut").await;
    let post_id = seed_post(&store, SLUG, Status::Published).await;
    // Link in a DELIBERATELY non-alphabetical order — the render order must come from the
    // name sort, not the link order.
    link_term(&store, post_id, space_opera_id).await;
    link_term(&store, post_id, fiction_id).await;
    link_term(&store, post_id, debut_id).await;

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let settings = SiteSettings::defaults();
    let path = format!("/{SLUG}");

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &settings,
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        &taxonomies,
        &path,
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    assert!(
        html.contains("class=\"chips\""),
        "the chip list must render; was:\n{html}"
    );
    // Hrefs are HTML-entity-escaped by the theme's autoescape (`/` -> `&#x2f;`, the same
    // discipline every other chrome URL — canonical, featured image, logo — already carries),
    // which the browser decodes back to `/`.
    let debut_chip = "class=\"chip\" href=\"&#x2f;tag&#x2f;debut\">Debut</a>";
    let fiction_chip = "class=\"chip\" href=\"&#x2f;category&#x2f;fiction\">Fiction</a>";
    let space_opera_chip =
        "class=\"chip\" href=\"&#x2f;category&#x2f;fiction&#x2f;space-opera\">Space Opera</a>";
    assert!(
        html.contains(debut_chip),
        "the Debut chip (a different taxonomy) must show its name + archive href; was:\n{html}"
    );
    assert!(
        html.contains(fiction_chip),
        "the Fiction chip must show its name + archive href; was:\n{html}"
    );
    assert!(
        html.contains(space_opera_chip),
        "the Space Opera chip's href must be the FULL ancestor chain, not just its own slug; was:\n{html}"
    );
    let (debut_pos, fiction_pos, space_opera_pos) = (
        html.find(debut_chip).unwrap(),
        html.find(fiction_chip).unwrap(),
        html.find(space_opera_chip).unwrap(),
    );
    assert!(
        debut_pos < fiction_pos && fiction_pos < space_opera_pos,
        "chips must render name-sorted (Debut, Fiction, Space Opera), not link order; was:\n{html}"
    );

    // The envelope bakes only the ids — Term.slug/name/parent are NOT stored redundantly.
    // Link order is unspecified (Term has no ordinal column), so compare as a set.
    let envelope: crate::content::CachedPage =
        serde_json::from_slice(&blobs.get(&cache_key(&path)).await.unwrap()).unwrap();
    let baked: HashSet<u64> = envelope.term_ids.iter().copied().collect();
    assert_eq!(
        baked,
        HashSet::from([fiction_id.0, space_opera_id.0, debut_id.0]),
        "the envelope must bake exactly the linked term ids"
    );
}

/// THE term-chip fix: a chip is resolved LIVE from the taxonomy set, so renaming a term
/// updates its chip on the ALREADY-CACHED page with NO regeneration — the envelope caches
/// only the term id, never the name (mirrors the byline live-resolve pair).
#[tokio::test]
async fn term_chips_resolve_live_and_survive_a_rename_without_regen() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());

    let term_id = seed_term(&store, "category", "news", "News").await;
    let post_id = seed_post(&store, SLUG, Status::Published).await;
    link_term(&store, post_id, term_id).await;

    let path = format!("/{SLUG}");
    let key = cache_key(&path);
    let settings = SiteSettings::defaults();

    // First render (a MISS): the taxonomy set reflects the original name.
    let taxonomies1 = crate::load_taxonomies(&store).await.unwrap();
    let html1 = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &settings,
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        &taxonomies1,
        &path,
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(
        html1.contains(">News</a>"),
        "the original term name must render; was:\n{html1}"
    );
    let envelope: crate::content::CachedPage =
        serde_json::from_slice(&blobs.get(&key).await.unwrap()).unwrap();

    // Rename the term in the store, then rebuild the taxonomy set exactly as the regen
    // loop's `Term`-change handler does (`load_taxonomies` full-reload) — WITHOUT touching
    // the page cache at all.
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert(
        "name".to_owned(),
        Value::String("Current Events".to_owned()),
    );
    store
        .update(&TypeName::from(ferropress_core::TERM_TYPE), term_id, patch)
        .await
        .unwrap();
    let taxonomies2 = crate::load_taxonomies(&store).await.unwrap();

    // Render AGAIN — a cache HIT (no regeneration): the chip reflects the new name purely
    // because it is composed live from the taxonomy set.
    let html2 = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &settings,
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        &taxonomies2,
        &path,
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(
        html2.contains(">Current Events</a>"),
        "the renamed term must render live; was:\n{html2}"
    );
    assert!(
        !html2.contains(">News</a>"),
        "the stale name must be gone; was:\n{html2}"
    );

    // Prove no regeneration happened: the cached envelope is byte-for-byte unchanged.
    let envelope_after: crate::content::CachedPage =
        serde_json::from_slice(&blobs.get(&key).await.unwrap()).unwrap();
    assert_eq!(
        envelope_after, envelope,
        "the chip changed with NO page regeneration — the cached envelope is unchanged"
    );
}

/// A term id the current [`TaxonomySet`](crate::TaxonomySet) can't resolve (a deleted term
/// whose cache eviction hasn't landed yet, or corrupt data) is silently dropped from the
/// chip list — a listing degrades, it never breaks the page.
#[tokio::test]
async fn an_unresolvable_term_id_is_dropped_from_chips() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;

    let path = format!("/{SLUG}");
    let key = cache_key(&path);

    // Pre-put an envelope whose term_ids references a term nobody seeded.
    let envelope = crate::content::CachedPage {
        title: "Title".to_owned(),
        excerpt: String::new(),
        published_at: None,
        author_id: None,
        featured_image: None,
        is_post: true,
        term_ids: vec![999_999],
        template: None,
        seo: None,
        body: "<p>Body</p>".to_owned(),
    };
    blobs
        .put(&key, serde_json::to_vec(&envelope).unwrap())
        .await
        .unwrap();

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        &crate::TaxonomySet::default(),
        &path,
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(
        !html.contains("class=\"chips\""),
        "an unresolvable term id must be dropped, not rendered as a broken chip; was:\n{html}"
    );
}

/// The front-page galley's chips are the twin of the single-page chips: baked per-row term
/// ids, resolved live in `compose_front` — exercising [`content::build_galley`]'s batched
/// `terms` link read alongside its batched `author` read.
#[tokio::test]
async fn galley_rows_render_term_chips_from_baked_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, _blobs, theme) = boot(tmp.path());

    let term_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let post_id = seed_post(&store, SLUG, Status::Published).await;
    link_term(&store, post_id, term_id).await;

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match content::resolve_path(
        &store,
        &theme,
        &NoCustomBlocks,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        &taxonomies,
        "/",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(
        html.contains("class=\"chip\" href=\"&#x2f;category&#x2f;fiction\">Fiction</a>"),
        "the galley row's chip must show its name + archive href; was:\n{html}"
    );
}

/// An envelope written before `term_ids` existed carries no `term_ids` key.
/// `deny_unknown_fields` rejects only EXTRA keys, and `#[serde(default)]` defaults a missing
/// `Vec` to empty — so a legacy envelope loads cleanly with `term_ids: vec![]` and renders no
/// chips, with NO re-render herd (mirrors `legacy_envelope_without_template_deserializes_to_none`).
#[test]
fn legacy_envelope_without_term_ids_deserializes_to_empty() {
    let json = serde_json::json!({
        "title": "Legacy",
        "excerpt": "",
        "published_at": null,
        "author_id": null,
        "featured_image": null,
        "is_post": true,
        "template": null,
        "seo": null,
        "body": "<p>x</p>"
    });
    let page: crate::content::CachedPage =
        serde_json::from_value(json).expect("a pre-term_ids envelope must still deserialize");
    assert_eq!(page.term_ids, Vec::<u64>::new());
}

/// A `Page` has no `terms` relation at all — only `Post` carries taxonomy membership (WP
/// parity) — so its served HTML must never contain chip markup, and its envelope must bake
/// an empty `term_ids` (the `is_post` gate mirroring `author_id`'s).
#[tokio::test]
async fn a_page_renders_no_chip_markup() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());

    seed_page(&store, "about", Status::Published, "About the Press body.").await;
    crate::backfill_page_paths(&store)
        .await
        .expect("backfill page paths");

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        &crate::TaxonomySet::default(),
        "/about",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };
    assert!(
        !html.contains("class=\"chips\""),
        "a Page must never render chip markup; was:\n{html}"
    );

    let envelope: crate::content::CachedPage =
        serde_json::from_slice(&blobs.get(&cache_key("/about")).await.unwrap()).unwrap();
    assert!(
        envelope.term_ids.is_empty(),
        "a Page's envelope must bake no term ids; was: {:?}",
        envelope.term_ids
    );
}
