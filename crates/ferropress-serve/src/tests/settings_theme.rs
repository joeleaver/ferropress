//! Live site settings and the live theme handle.

use super::*;

/// `load_site_settings` overlays stored `Setting`s onto the schema defaults and
/// projects the typed view the theme consumes.
#[tokio::test]
async fn load_site_settings_overlays_stored_on_defaults() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());

    // Before any Setting exists, every field is the schema default.
    let defaults = crate::settings::load_site_settings(&store).await.unwrap();
    assert_eq!(defaults.title, "");
    assert_eq!(defaults.posts_per_page, 10);
    assert_eq!(defaults.timezone, "UTC");

    seed_setting(&store, "site.title", "\"The Composing Room\"").await;
    seed_setting(&store, "reading.posts_per_page", "5").await;
    seed_setting(&store, "reading.search_engine_visible", "false").await;

    let loaded = crate::settings::load_site_settings(&store).await.unwrap();
    assert_eq!(loaded.title, "The Composing Room");
    assert_eq!(loaded.posts_per_page, 5);
    assert!(!loaded.search_engine_visible);
}

/// A `Setting` change on the feed refreshes the live snapshot the read path holds. A
/// CHROME-only key (`site.title`) composes live, so it does NOT bust the page cache — the
/// front page's cache-eviction dimension is covered by
/// [`setting_change_evicts_home_only_for_front_shaping_keys`].
#[tokio::test]
async fn regen_loop_refreshes_settings_snapshot_on_setting_change() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());

    let handle = SettingsHandle::new(SiteSettings::defaults());
    assert_eq!(handle.current().title_or_default(), "Ferropress");

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(handle.clone());

    // A settings edit lands in the store, then the change arrives on the feed carrying its key.
    seed_setting(&store, "site.title", "\"Live Title\"").await;
    engine
        .apply_change(&setting_change_with_key(ChangeKind::Update, "site.title"))
        .await
        .expect("a Setting change must refresh cleanly");

    // The read path's handle now sees the new value — no cache regeneration.
    assert_eq!(handle.current().title, "Live Title");
}

/// A minimal `HomeCtx`-shaped context (see `content.rs` / `themes.rs`) as JSON, enough to
/// render `home.html` so a test can assert *which* theme framed it (by a theme-only marker).
fn minimal_home_ctx() -> serde_json::Value {
    serde_json::json!({
        "page_title": "Home",
        "page_description": null,
        "site": {"title": "Site", "tagline": "", "url": "", "logo": null, "noindex": false},
        "is_home": true,
        "preview_status": null,
        "posts": []
    })
}

/// Write a minimal, valid on-disk theme (`theme.toml` + the four canonical templates) under
/// `dir/<id>/`, its base carrying `marker` so a render can be attributed to it. Local to this
/// module (`#[cfg(test)]` helpers don't cross module boundaries; the registry unit tests carry
/// their own copy).
fn write_test_theme(dir: &Path, id: &str, marker: &str) {
    let d = dir.join(id);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("theme.toml"),
        format!("id = \"{id}\"\nname = \"{id} theme\"\n"),
    )
    .unwrap();
    std::fs::write(
        d.join("base.html"),
        format!(
            "<!doctype html><html><head><title>{{{{ page_title }}}}</title><!--{marker}--></head>\
             <body>{{% block main %}}{{% endblock %}}</body></html>"
        ),
    )
    .unwrap();
    std::fs::write(
        d.join("single.html"),
        "{% extends \"base.html\" %}{% block main %}<h1>{{ title }}</h1>{{ body | safe }}{% endblock %}",
    )
    .unwrap();
    std::fs::write(
        d.join("home.html"),
        "{% extends \"base.html\" %}{% block main %}{% for post in posts %}<a href=\"{{ post.url }}\">{{ post.title }}</a>{% endfor %}{% endblock %}",
    )
    .unwrap();
    std::fs::write(
        d.join("page-wide.html"),
        "{% extends \"base.html\" %}{% block main %}<article>{{ body | safe }}</article>{% endblock %}",
    )
    .unwrap();
}

/// A `ThemeHandle` over a registry loaded from `themes_dir`, seeded at the default theme.
fn themed_handle(themes_dir: &Path) -> crate::ThemeHandle {
    crate::ThemeHandle::new(
        crate::ThemeRegistry::load_dir(themes_dir),
        ferropress_render_form::DEFAULT_THEME,
    )
    .expect("theme handle builds")
}

/// A `Setting` change to `appearance.theme` rebuilds + swaps the live theme handle the read
/// path frames pages with — with no restart. Because cached envelopes hold only theme-agnostic
/// body HTML, this evicts nothing; the next request just re-frames the same body with the new
/// theme. The twin of [`regen_loop_refreshes_settings_snapshot_on_setting_change`] for the
/// theme half of the `Setting` branch.
#[tokio::test]
async fn setting_change_swaps_the_live_theme() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let themes = tmp.path().join("themes");
    write_test_theme(&themes, "aurora", "AURORA-MARK");

    let theme = themed_handle(&themes);
    assert_eq!(theme.current_id(), ferropress_render_form::DEFAULT_THEME);

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
    .with_theme(theme.clone());

    // The admin writes appearance.theme=aurora (JSON-encoded), then the change arrives.
    seed_setting(&store, "appearance.theme", "\"aurora\"").await;
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "appearance.theme",
        ))
        .await
        .expect("a theme Setting change must apply cleanly");

    // The shared handle now NAMES and RENDERS the loaded disk theme — no page regeneration.
    assert_eq!(theme.current_id(), "aurora");
    let home = theme
        .current()
        .render("home.html", &minimal_home_ctx())
        .expect("home renders through the swapped theme");
    assert!(
        home.contains("AURORA-MARK"),
        "the live engine is now the aurora disk theme, not the default: {home}"
    );
}

/// A live theme swap evicts NOTHING: cached page envelopes hold theme-agnostic body HTML, so
/// switching theme must not touch the prerender cache. Guards the no-page-eviction guardrail
/// (and the doc-comment's explicit "this evicts nothing" claim) against a future edit that wires
/// the swap to an eviction, or adds `appearance.*` to a `setting_reshapes_*` gate — either of
/// which would ship green past the other three tests (they only check `current_id` / engine
/// `Arc` identity / render output).
#[tokio::test]
async fn theme_swap_evicts_no_cached_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let themes = tmp.path().join("themes");
    write_test_theme(&themes, "aurora", "AURORA-MARK");

    // Warm a cached page envelope (any key in the permalink namespace).
    let key = cache_key("/hello");
    blobs
        .put(&key, b"cached-envelope".to_vec())
        .await
        .expect("warming the cache must succeed");

    let theme = themed_handle(&themes);
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
    .with_theme(theme.clone());

    seed_setting(&store, "appearance.theme", "\"aurora\"").await;
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "appearance.theme",
        ))
        .await
        .expect("a theme Setting change must apply cleanly");

    // The theme actually swapped…
    assert_eq!(theme.current_id(), "aurora");
    // …yet the warmed cache entry is untouched — a swap regenerates/evicts no page.
    assert!(
        blobs.exists(&key).await.unwrap(),
        "a theme swap must evict no cached page (envelopes are theme-agnostic)",
    );
}

/// A `Setting` change that does NOT alter `appearance.theme` (here `site.title`) leaves the
/// live theme untouched — `swap_to` short-circuits on the unchanged id, so the engine is NOT
/// rebuilt (the `Arc` is pointer-identical before and after).
#[tokio::test]
async fn non_theme_setting_change_does_not_rebuild_the_theme() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let themes = tmp.path().join("themes");
    write_test_theme(&themes, "aurora", "AURORA-MARK");

    let theme = themed_handle(&themes);
    let before = theme.current(); // capture the current engine's Arc identity

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
    .with_theme(theme.clone());

    seed_setting(&store, "site.title", "\"Live Title\"").await;
    engine
        .apply_change(&setting_change_with_key(ChangeKind::Update, "site.title"))
        .await
        .expect("a non-theme Setting change must apply cleanly");

    // appearance.theme is unchanged (still the default), so the engine is NOT rebuilt.
    assert_eq!(theme.current_id(), ferropress_render_form::DEFAULT_THEME);
    assert!(
        Arc::ptr_eq(&before, &theme.current()),
        "the theme engine must not be rebuilt when appearance.theme did not change",
    );
}

/// Deleting the `appearance.theme` row reverts the live theme to the default: the reload sees
/// the row gone, `SiteSettings.theme` falls back to `DEFAULT_THEME`, and `swap_to` rebuilds the
/// default engine — a theme "unset" is a real state, not a stuck override.
#[tokio::test]
async fn deleting_the_theme_setting_reverts_to_the_default_theme() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let themes = tmp.path().join("themes");
    write_test_theme(&themes, "aurora", "AURORA-MARK");

    let theme = themed_handle(&themes);
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
    .with_theme(theme.clone());

    // Switch to the disk theme first…
    let setting_id = seed_setting(&store, "appearance.theme", "\"aurora\"").await;
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "appearance.theme",
        ))
        .await
        .expect("the theme switch must apply");
    assert_eq!(theme.current_id(), "aurora");

    // …then delete the row; the reload no longer sees it, so the theme reverts to default.
    store
        .delete(&TypeName::from(SETTING_TYPE), setting_id)
        .await
        .expect("deleting the setting row");
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Delete,
            "appearance.theme",
        ))
        .await
        .expect("a theme Setting delete must apply cleanly");
    assert_eq!(theme.current_id(), ferropress_render_form::DEFAULT_THEME);
}

/// A change to one of the active theme's own options (`theme.<id>.<key>`) reaches its
/// templates live: the regen loop reloads the stored values and rebuilds the engine with the
/// new `theme_settings` global. Like a theme swap, it evicts no cached page (envelopes hold
/// only theme-agnostic body HTML; the chrome is composed per request).
#[tokio::test]
async fn a_theme_option_change_reaches_the_templates_live_and_evicts_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let themes = tmp.path().join("themes");
    write_test_theme(&themes, "aurora", "AURORA-MARK");
    let d = themes.join("aurora");
    std::fs::write(
        d.join("theme.toml"),
        "id = \"aurora\"\nname = \"aurora theme\"\n\n[settings.count]\ntype = \"integer\"\n\
         label = \"Count\"\ndefault = 2\nmin = 0\nmax = 10\n",
    )
    .unwrap();
    std::fs::write(
        d.join("home.html"),
        "{% extends \"base.html\" %}{% block main %}COUNT={{ theme_settings.count }}{% endblock %}",
    )
    .unwrap();

    let key = cache_key("/hello");
    blobs
        .put(&key, b"cached-envelope".to_vec())
        .await
        .expect("warming the cache must succeed");

    let theme = themed_handle(&themes);
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
    .with_theme(theme.clone());

    seed_setting(&store, "appearance.theme", "\"aurora\"").await;
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "appearance.theme",
        ))
        .await
        .expect("the theme switch must apply");
    let render = |theme: &crate::ThemeHandle| {
        theme
            .current()
            .render("home.html", &minimal_home_ctx())
            .expect("home renders")
    };
    assert!(render(&theme).contains("COUNT=2"), "the declared default");

    seed_setting(&store, "theme.aurora.count", "7").await;
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "theme.aurora.count",
        ))
        .await
        .expect("a theme option change must apply cleanly");

    let home = render(&theme);
    assert!(home.contains("COUNT=7"), "the stored value, live: {home}");
    assert!(
        blobs.exists(&key).await.unwrap(),
        "a theme option change must evict no cached page",
    );
}

/// A resync (after a feed gap, and at startup) reloads the stored theme options as well as
/// the active theme, so an option written while the feed was down still reaches templates.
#[tokio::test]
async fn a_resync_picks_up_a_theme_option_the_feed_missed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let themes = tmp.path().join("themes");
    write_test_theme(&themes, "aurora", "AURORA-MARK");
    let d = themes.join("aurora");
    std::fs::write(
        d.join("theme.toml"),
        "id = \"aurora\"\nname = \"aurora theme\"\n\n[settings.count]\ntype = \"integer\"\n\
         label = \"Count\"\ndefault = 2\nmin = 0\nmax = 10\n",
    )
    .unwrap();
    std::fs::write(
        d.join("home.html"),
        "{% extends \"base.html\" %}{% block main %}COUNT={{ theme_settings.count }}{% endblock %}",
    )
    .unwrap();

    let theme = themed_handle(&themes);
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()))
    .with_theme(theme.clone());

    // Both rows land with no change event delivered (the feed gap), then the resync runs.
    seed_setting(&store, "appearance.theme", "\"aurora\"").await;
    seed_setting(&store, "theme.aurora.count", "7").await;
    engine.resync_all("test: feed gap").await;

    assert_eq!(theme.current_id(), "aurora");
    let home = theme
        .current()
        .render("home.html", &minimal_home_ctx())
        .expect("home renders");
    assert!(
        home.contains("COUNT=7"),
        "the missed option, applied: {home}"
    );
}
