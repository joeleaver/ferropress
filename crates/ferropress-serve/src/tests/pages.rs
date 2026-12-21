//! Page hierarchy, nested permalinks, redirects, and page templates.

use super::*;
use crate::{Chrome, WidgetBoard};

// --- Page hierarchy: materialized-path backfill + the self-inverse `children` edge ---

/// Link `child`'s `parent` to-one edge to `parent` (page hierarchy).
pub(super) async fn link_parent(store: &Arc<dyn RhypeStore>, child: ObjectId, parent: ObjectId) {
    let edge = Edge {
        type_name: TypeName::from(PAGE_TYPE),
        id: child,
        field: "parent".to_owned(),
    };
    store
        .link(&edge, parent, HashMap::new())
        .await
        .expect("linking a page parent must succeed");
}

/// Read a page's stored `path` scalar (empty when unset).
async fn page_path(store: &Arc<dyn RhypeStore>, id: ObjectId) -> String {
    match store
        .get(&TypeName::from(PAGE_TYPE), id)
        .await
        .expect("get page")
        .get("path")
    {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

#[tokio::test]
async fn backfill_computes_flat_and_nested_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());

    // A three-deep chain about -> team -> history, all created BEFORE any `path`
    // (seed_page writes none), i.e. the legacy/pre-field state the backfill repairs.
    let about = seed_page(&store, "about", Status::Published, "About.").await;
    let team = seed_page(&store, "team", Status::Published, "Team.").await;
    let history = seed_page(&store, "history", Status::Published, "History.").await;
    link_parent(&store, team, about).await;
    link_parent(&store, history, team).await;

    assert_eq!(
        page_path(&store, history).await,
        "",
        "no path before backfill"
    );

    let report = crate::backfill_page_paths(&store).await.expect("backfill");
    assert_eq!(report.scanned, 3);
    assert_eq!(report.updated, 3);
    assert!(report.collisions.is_empty());
    assert_eq!(report.cyclic, 0);

    assert_eq!(page_path(&store, about).await, "about");
    assert_eq!(page_path(&store, team).await, "about/team");
    assert_eq!(page_path(&store, history).await, "about/team/history");
}

#[tokio::test]
async fn backfill_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    let about = seed_page(&store, "about", Status::Published, "About.").await;
    let team = seed_page(&store, "team", Status::Published, "Team.").await;
    link_parent(&store, team, about).await;

    let first = crate::backfill_page_paths(&store).await.expect("backfill");
    assert_eq!(first.updated, 2);
    let second = crate::backfill_page_paths(&store).await.expect("backfill");
    assert_eq!(second.updated, 0, "a steady-state re-run writes nothing");
    assert_eq!(second.scanned, 2);
}

#[tokio::test]
async fn backfill_reports_a_cycle_without_hanging() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    // Two pages each the other's parent — a corrupt cycle. The bounded walk must report
    // them and never spin.
    let a = seed_page(&store, "a", Status::Published, "A.").await;
    let b = seed_page(&store, "b", Status::Published, "B.").await;
    link_parent(&store, a, b).await;
    link_parent(&store, b, a).await;

    let report = crate::backfill_page_paths(&store).await.expect("backfill");
    assert_eq!(report.scanned, 2);
    assert_eq!(report.cyclic, 2, "both pages are on the cycle");
    assert_eq!(report.updated, 0, "no path is written for a cyclic page");
}

#[tokio::test]
async fn backfill_detects_duplicate_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    // Two top-level pages sharing a slug (legacy: Page.slug was @indexed-not-unique) both
    // compute path "dup" — a collision the report surfaces for reconciliation.
    seed_page(&store, "dup", Status::Published, "One.").await;
    seed_page(&store, "dup", Status::Published, "Two.").await;

    let report = crate::backfill_page_paths(&store).await.expect("backfill");
    assert_eq!(report.collisions, vec!["dup".to_owned()]);
}

#[tokio::test]
async fn children_inverse_edge_traverses() {
    // Prove the self-referential `children: [Page] @inverse(Page.parent)` edge returns a
    // parent's children — the Phase-4 cascade relies on this reverse traversal, and there
    // is no other self-inverse in the schema to lean on for precedent.
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    let parent = seed_page(&store, "parent", Status::Published, "P.").await;
    let child_a = seed_page(&store, "child-a", Status::Published, "A.").await;
    let child_b = seed_page(&store, "child-b", Status::Published, "B.").await;
    link_parent(&store, child_a, parent).await;
    link_parent(&store, child_b, parent).await;

    let edge = Edge {
        type_name: TypeName::from(PAGE_TYPE),
        id: parent,
        field: "children".to_owned(),
    };
    let mut kids: Vec<u64> = store
        .get_links(&edge)
        .await
        .expect("children inverse traverses")
        .into_iter()
        .map(|(id, _)| id.0)
        .collect();
    kids.sort();
    let mut want = vec![child_a.0, child_b.0];
    want.sort();
    assert_eq!(kids, want, "the children inverse returns both children");
}

// --- Nested-permalink resolution + regen path-keying (Phase 2) ---

/// A synthetic Page change carrying its full nested `path` in `fields`, matching what the
/// embedded adapter publishes for a page write — so the regen loop keys the cache off the
/// nested path directly (no re-`get`).
pub(super) fn page_change(kind: ChangeKind, id: ObjectId, path: &str) -> Change {
    Change {
        version: 1,
        kind,
        type_name: TypeName::from(PAGE_TYPE),
        object_id: id,
        fields: Some(serde_json::json!({ "path": path })),
        origin: None,
    }
}

#[tokio::test]
async fn nested_page_resolves_at_its_full_path_only() {
    let dir = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(dir.path());
    let _about = seed_page(&store, "about", Status::Published, "About.").await;
    let team = seed_page(&store, "team", Status::Published, "The team.").await;
    link_parent(&store, team, _about).await;
    crate::backfill_page_paths(&store).await.expect("backfill");

    let serve = |path: &'static str| {
        let (store, blobs, theme) = (store.clone(), blobs.clone(), theme.clone());
        async move {
            serve_path(
                &store,
                &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
                &theme,
                &NoCustomBlocks,
                &Chrome {
                    now: 0,
                    settings: &SiteSettings::defaults(),
                    authors: &AuthorDirectory::default(),
                    menus: &crate::MenuSet::default(),
                    index: &crate::ContentIndex::default(),
                    comment_counts: &crate::CommentCounts::default(),
                    taxonomies: &crate::TaxonomySet::default(),
                    widgets: &WidgetBoard::default(),
                    features: crate::Features::default(),
                },
                path,
            )
            .await
        }
    };

    // The nested page is served at /about/team AND cached at the NESTED blob key.
    assert!(
        matches!(serve("/about/team").await, crate::Resolved::Found(_)),
        "nested page resolves at its full path",
    );
    assert!(
        blobs.exists(&cache_key("/about/team")).await.unwrap(),
        "nested page is cached at the nested permalink key",
    );

    // It is NOT reachable at its bare leaf slug — posts own the flat namespace; a nested
    // page has no flat /team URL.
    assert!(
        matches!(serve("/team").await, crate::Resolved::NotFound),
        "a nested page is not served at its leaf slug",
    );

    // The parent still resolves at its own top-level path.
    assert!(
        matches!(serve("/about").await, crate::Resolved::Found(_)),
        "the parent resolves at /about",
    );
}

#[tokio::test]
async fn single_segment_post_wins_over_a_top_level_page() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    // A published Post AND a published top-level Page both claim the flat key "x".
    seed_post(&store, "x", Status::Published).await;
    seed_page(&store, "x", Status::Published, "Page x.").await;
    crate::backfill_page_paths(&store).await.expect("backfill");

    let resolved = content::resolve_published_entity(&store, "x")
        .await
        .expect("resolve");
    assert_eq!(
        resolved.map(|(ty, _)| ty),
        Some(POST_TYPE),
        "a single-segment path resolves the Post first (established precedence)",
    );
}

#[tokio::test]
async fn regen_keys_a_page_on_its_nested_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(dir.path());
    let _about = seed_page(&store, "about", Status::Published, "About.").await;
    let team = seed_page(&store, "team", Status::Published, "The team.").await;
    link_parent(&store, team, _about).await;
    crate::backfill_page_paths(&store).await.expect("backfill");

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    let nested = cache_key("/about/team");
    let leaf = cache_key("/team");

    // Update: the regen step writes the envelope through to the NESTED key, never the slug.
    engine
        .apply_change(&page_change(ChangeKind::Update, team, "about/team"))
        .await
        .expect("regen a published nested page");
    assert!(
        blobs.exists(&nested).await.unwrap(),
        "regen writes the nested key",
    );
    assert!(
        !blobs.exists(&leaf).await.unwrap(),
        "regen must NOT key a page on its bare slug",
    );

    // Delete: the regen step evicts the NESTED key (the old slug-keyed path would miss it).
    engine
        .apply_change(&page_change(ChangeKind::Delete, team, "about/team"))
        .await
        .expect("evict a deleted nested page");
    assert!(
        !blobs.exists(&nested).await.unwrap(),
        "delete evicts the nested key",
    );
}

// --- Redirect table live reload (Phase 3) ---

/// Seed one `Redirect` row (from_path/to_path/status_code), matching the admin handler shape.
async fn seed_redirect(store: &Arc<dyn RhypeStore>, from: &str, to: &str, status: u32) {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("from_path".to_owned(), Value::String(from.to_owned()));
    fields.insert("to_path".to_owned(), Value::String(to.to_owned()));
    fields.insert("status_code".to_owned(), Value::U32(status));
    store
        .create(&TypeName::from(REDIRECT_TYPE), fields)
        .await
        .expect("seeding a redirect must succeed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_redirect_follower_reloads_the_table_on_a_redirect_change() {
    let dir = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(dir.path());
    // One redirect from before the loop starts: the startup load serves it.
    seed_redirect(&store, "/before", "/company", 301).await;
    let handle = crate::RedirectHandle::default();
    assert!(handle.lookup("/before").is_none(), "empty until loaded");

    let engine = Arc::new(
        ServeEngine::new(
            Arc::clone(&store),
            Arc::clone(&blobs),
            Arc::new(NoCustomBlocks),
        )
        .with_redirects(handle.clone()),
    );
    let feed = engine.start_regen().await.expect("start the regen loop");
    assert!(handle.lookup("/before").is_some(), "loaded at startup");
    let regen = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move { engine.run_regen(feed).await }
    });

    // A rename records a Redirect; the follower beside the loop reloads the whole table off
    // the store on its change.
    seed_redirect(&store, "/about", "/company", 301).await;
    let hit = super::redirect_feed::served_soon(&handle, "/about")
        .await
        .expect("redirect present after the follower's reload");
    assert_eq!(hit.to, "/company");
    assert_eq!(hit.status, 301);
    // A trailing slash still matches (normalized keying).
    assert_eq!(
        handle.lookup("/about/").map(|t| t.to),
        Some("/company".to_owned())
    );
    regen.abort();
}

// --- Page theme templates (Phase 5) ---

/// Set a page's `template` scalar (as the admin save does).
async fn set_template(store: &Arc<dyn RhypeStore>, id: ObjectId, template: &str) {
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("template".to_owned(), Value::String(template.to_owned()));
    store
        .update(&TypeName::from(PAGE_TYPE), id, patch)
        .await
        .expect("setting a page template must succeed");
}

#[tokio::test]
async fn a_page_template_renders_a_different_layout() {
    let dir = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(dir.path());
    let _plain = seed_page(&store, "about", Status::Published, "About.").await;
    let wide = seed_page(&store, "showcase", Status::Published, "Showcase.").await;
    set_template(&store, wide, "page-wide").await;
    crate::backfill_page_paths(&store).await.expect("backfill");

    let render = |path: &'static str| {
        let (store, blobs, theme) = (store.clone(), blobs.clone(), theme.clone());
        async move {
            match serve_path(
                &store,
                &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
                &theme,
                &NoCustomBlocks,
                &Chrome {
                    now: 0,
                    settings: &SiteSettings::defaults(),
                    authors: &AuthorDirectory::default(),
                    menus: &crate::MenuSet::default(),
                    index: &crate::ContentIndex::default(),
                    comment_counts: &crate::CommentCounts::default(),
                    taxonomies: &crate::TaxonomySet::default(),
                    widgets: &WidgetBoard::default(),
                    features: crate::Features::default(),
                },
                path,
            )
            .await
            {
                crate::Resolved::Found(html) => html,
                other => panic!("expected Found, got {other:?}"),
            }
        }
    };

    let default_html = render("/about").await;
    let wide_html = render("/showcase").await;
    // Match the class USAGE, not the substring — `.article--wide` also appears as a CSS
    // selector in every page's inlined stylesheet.
    assert!(
        !default_html.contains("class=\"article--wide\""),
        "the default page uses the single template",
    );
    assert!(
        wide_html.contains("class=\"article--wide\""),
        "the page-wide page renders through the full-width template",
    );
}

/// Render `path` through `theme` with a fresh render cache.
async fn render_page_with(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    path: &str,
) -> String {
    let chrome = Chrome {
        now: 0,
        settings: &SiteSettings::defaults(),
        authors: &AuthorDirectory::default(),
        menus: &crate::MenuSet::default(),
        index: &crate::ContentIndex::default(),
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &crate::TaxonomySet::default(),
        widgets: &WidgetBoard::default(),
        features: crate::Features::default(),
    };
    let ticket = PrerenderCache::new(Arc::clone(blobs)).begin_render();
    match serve_path(store, &ticket, theme, &NoCustomBlocks, &chrome, path).await {
        crate::Resolved::Found(html) => html,
        other => panic!("expected Found, got {other:?}"),
    }
}

/// A theme that declares a `chapter` page template, as `<dir>/paged`.
fn write_paged_theme(dir: &Path) {
    let theme = dir.join("paged");
    std::fs::create_dir_all(&theme).unwrap();
    let write = |name: &str, text: &str| std::fs::write(theme.join(name), text).unwrap();
    write(
        "theme.toml",
        "id = \"paged\"\n[page_templates]\nchapter = \"Chapter\"\n",
    );
    write(
        "base.html",
        "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>",
    );
    write(
        "single.html",
        "{% extends \"base.html\" %}{% block main %}<main class=\"single\">{{ body | safe }}</main>{% endblock %}",
    );
    write(
        "home.html",
        "{% extends \"base.html\" %}{% block main %}home{% endblock %}",
    );
    write(
        "page-wide.html",
        "{% extends \"base.html\" %}{% block main %}<main class=\"wide\">{{ body | safe }}</main>{% endblock %}",
    );
    write(
        "page-chapter.html",
        "{% extends \"base.html\" %}{% block main %}<main class=\"chapter\">{{ title }}{{ body | safe }}</main>{% endblock %}",
    );
}

#[tokio::test]
async fn a_declared_page_template_renders_and_falls_back_when_the_theme_lacks_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, blobs, builtin) = boot(dir.path());
    let page = seed_page(&store, "story", Status::Published, "Once.").await;
    set_template(&store, page, "page-chapter").await;
    crate::backfill_page_paths(&store).await.expect("backfill");

    let themes = dir.path().join("themes");
    write_paged_theme(&themes);
    let paged = crate::themes::ThemeRegistry::load_dir(&themes)
        .build("paged")
        .expect("the paged theme builds");

    let html = render_page_with(&store, &blobs, &paged, "/story").await;
    assert!(
        html.contains("class=\"chapter\"") && html.contains("Once."),
        "the page renders through page-chapter.html: {html}"
    );
    // A theme with no `chapter` renders the same page with Default (its single
    // template), and the page keeps its stored value.
    let html = render_page_with(&store, &blobs, &builtin, "/story").await;
    assert!(
        !html.contains("class=\"chapter\"") && html.contains("Once."),
        "the built-in theme falls back to single.html: {html}"
    );
}

#[test]
fn legacy_envelope_without_template_deserializes_to_none() {
    // An envelope written before `template` existed carries no `template` key.
    // `deny_unknown_fields` rejects only EXTRA keys, and serde defaults a missing `Option` to
    // `None` — so a legacy envelope loads cleanly with `template: None` and renders the
    // default, with NO re-render herd.
    let json = serde_json::json!({
        "id": 1,
        "title": "Legacy",
        "excerpt": "",
        "published_at": null,
        "author_id": null,
        "featured": null,
        "is_post": false,
        "summary": "",
        "seo": null,
        "body": "<p>x</p>",
        "body_format": crate::content::BODY_FORMAT
    });
    let page: crate::content::CachedPage =
        serde_json::from_value(json).expect("a pre-template envelope must still deserialize");
    assert_eq!(page.template, None);
}

/// Envelopes baked before responsive images stored the featured image as a bare
/// `featured_image` URL and their bodies' `<img>`s without a `srcset`. Both the page and the
/// listing-row envelope must reject that shape, so the read path re-renders them after an
/// upgrade and every cached page gains its `srcset`s without a purge.
#[test]
fn a_pre_responsive_image_envelope_is_rejected_so_it_rebuilds() {
    let page = serde_json::json!({
        "id": 1, "title": "Legacy", "excerpt": "", "published_at": null, "author_id": null,
        "featured_image": "/media/00000000-0000-4000-8000-000000000000",
        "is_post": true, "summary": "", "seo": null, "body": "<p>x</p>"
    });
    assert!(serde_json::from_value::<crate::content::CachedPage>(page).is_err());

    let row = serde_json::json!({
        "title": "Legacy", "url": "/legacy", "own_excerpt": "", "summary_head": "",
        "body": "", "published_at": null, "author_id": null, "term_ids": [],
        "featured_image": "/media/00000000-0000-4000-8000-000000000000"
    });
    assert!(serde_json::from_value::<crate::content::CachedHomePost>(row).is_err());

    // The current shape, with every featured-image field set, still round-trips.
    let current = serde_json::json!({
        "id": 1, "title": "Now", "excerpt": "", "published_at": null, "author_id": null,
        "featured": {
            "url": "/media/00000000-0000-4000-8000-000000000000", "width": 800, "height": 600,
            "srcset": "/media/00000000-0000-4000-8000-000000000000.320w 320w"
        },
        "is_post": true, "summary": "", "seo": null, "body": "<p>x</p>",
        "body_format": crate::content::BODY_FORMAT
    });
    let page: crate::content::CachedPage =
        serde_json::from_value(current).expect("the current envelope deserializes");
    let featured = page.featured.expect("featured image kept");
    assert_eq!((featured.width, featured.height), (Some(800), Some(600)));
}

/// Unlike `template`, `summary` has NO serde default: an envelope cached before it existed
/// must fail to deserialize, so the read path rebuilds it and the page gets its derived
/// `<meta name="description">` — a defaulted empty summary would silently serve none.
#[test]
fn a_pre_summary_envelope_is_rejected_so_it_rebuilds() {
    let json = serde_json::json!({
        "id": 1,
        "title": "Legacy",
        "excerpt": "",
        "published_at": null,
        "author_id": null,
        "featured": null,
        "is_post": false,
        "seo": null,
        "body": "<p>x</p>"
    });
    assert!(serde_json::from_value::<crate::content::CachedPage>(json).is_err());
}

#[tokio::test]
async fn front_page_that_is_a_page_honors_its_template() {
    let dir = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(dir.path());
    let front = seed_page(&store, "landing", Status::Published, "Welcome.").await;
    set_template(&store, front, "page-wide").await;
    crate::backfill_page_paths(&store).await.expect("backfill");

    // Configure this page as the static front page.
    let mut settings = SiteSettings::defaults();
    settings.front_page_id = Some(front.0);

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/",
    )
    .await
    {
        crate::Resolved::Found(html) => html,
        other => panic!("expected Found at the front page, got {other:?}"),
    };
    assert!(
        html.contains("class=\"article--wide\""),
        "a page set as the front page renders with its chosen template (is_home)",
    );
    // And it is framed as the home page (the nav marks the front-page link current).
    assert!(
        html.contains("aria-current=\"page\""),
        "the front page still marks the home nav current",
    );
}
