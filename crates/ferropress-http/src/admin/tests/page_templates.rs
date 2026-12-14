//! Theme-declared page templates through the admin API: the active theme's templates are
//! listed and accepted, a value the active theme doesn't offer is refused unless the page
//! already holds it, and a page whose template the theme lacks says so (`template_unavailable`)
//! on read and on save.

use super::*;

/// Write an on-disk theme `paged` declaring a `chapter` page template.
fn write_paged(themes: &Path) {
    let d = themes.join("paged");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("theme.toml"),
        "id = \"paged\"\nname = \"Paged\"\n[page_templates]\nchapter = \"Chapter\"\n",
    )
    .unwrap();
    std::fs::write(
        d.join("base.html"),
        "<!doctype html><title>{{ page_title }}</title>{% block main %}{% endblock %}",
    )
    .unwrap();
    for name in [
        "single.html",
        "home.html",
        "page-wide.html",
        "page-chapter.html",
    ] {
        std::fs::write(
            d.join(name),
            "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}",
        )
        .unwrap();
    }
}

/// Boot an admin app whose live theme is the on-disk `paged`.
pub(crate) fn boot_with_paged(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let themes = dir.join("themes");
    write_paged(&themes);
    let theme = ferropress_serve::ThemeHandle::new(
        ferropress_serve::ThemeRegistry::load_dir(&themes),
        "paged",
    )
    .expect("theme handle");
    let (store, state) = boot(dir);
    (store, AppState { theme, ..state })
}

fn page_body(template: &str) -> serde_json::Value {
    serde_json::json!({
        "title": "Story", "slug": "story", "status": "draft",
        "block_tree": one_paragraph("x"), "template": template,
    })
}

#[tokio::test]
async fn the_active_theme_s_templates_are_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_paged(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, list) = req(&state, "GET", "/admin/api/templates", &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        list,
        serde_json::json!([
            {"value": "", "label": "Default"},
            {"value": "page-wide", "label": "Full width"},
            {"value": "page-chapter", "label": "Chapter"},
        ])
    );

    state.theme.swap_to(ferropress_render_form::DEFAULT_THEME);
    let (_, list) = req(&state, "GET", "/admin/api/templates", &cookie, None).await;
    assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
}

#[tokio::test]
async fn a_template_the_theme_drops_is_kept_and_flagged() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_paged(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, body) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(page_body("page-chapter")),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let id = body["id"].as_u64().unwrap();
    let uri = format!("/admin/api/pages/{id}");
    let (_, detail) = req(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(detail["template"], "page-chapter");
    assert_eq!(detail["template_unavailable"], false);

    // Another theme goes live: the page keeps its value, renders with Default, and says so.
    state.theme.swap_to(ferropress_render_form::DEFAULT_THEME);
    let (_, detail) = req(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(detail["template"], "page-chapter");
    assert_eq!(detail["template_unavailable"], true);

    // Saving with the value it already holds is accepted, and still flagged.
    let (code, saved) = req(
        &state,
        "PUT",
        &uri,
        &cookie,
        Some(page_body("page-chapter")),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{saved}");
    assert_eq!(saved["template_unavailable"], true, "{saved}");

    // A different value the theme lacks is refused, naming what it does offer.
    let (code, refused) = req(
        &state,
        "PUT",
        &uri,
        &cookie,
        Some(page_body("page-gallery")),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let message = refused.to_string();
    assert!(
        message.contains("page-gallery") && message.contains("page-wide"),
        "{message}"
    );

    // Switching back restores it, unflagged.
    state.theme.swap_to("paged");
    let (_, detail) = req(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(detail["template"], "page-chapter");
    assert_eq!(detail["template_unavailable"], false);

    // Choosing Default clears it.
    let (code, saved) = req(&state, "PUT", &uri, &cookie, Some(page_body(""))).await;
    assert_eq!(code, StatusCode::OK, "{saved}");
    assert_eq!(saved["template_unavailable"], false);
    let (_, detail) = req(&state, "GET", &uri, &cookie, None).await;
    assert!(
        detail["template"].is_null() || detail["template"] == "",
        "{detail}"
    );
}

#[tokio::test]
async fn a_new_page_can_t_take_a_template_the_theme_lacks() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let (code, body) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(page_body("page-chapter")),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{body}");
}
