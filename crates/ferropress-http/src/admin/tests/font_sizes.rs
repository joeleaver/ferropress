//! Theme-declared font sizes through the admin API: the active theme's sizes are listed in
//! its order, and a post keeps a paragraph's or heading's size through a save, whether or
//! not the theme declares it.

use super::block_styles::boot_with_styled;
use super::*;

#[tokio::test]
async fn the_active_theme_s_font_sizes_are_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, list) = req(&state, "GET", "/admin/api/font-sizes", &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        list,
        serde_json::json!([
            {"name": "medium", "label": "Medium"},
            {"name": "x-large", "label": "Extra large"},
        ])
    );

    state.theme.swap_to(ferropress_render_form::DEFAULT_THEME);
    let (_, list) = req(&state, "GET", "/admin/api/font-sizes", &cookie, None).await;
    assert_eq!(list, serde_json::json!([]));
}

#[tokio::test]
async fn a_post_keeps_a_font_size_and_refuses_one_that_is_no_name() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let post = |slug: &str, size: &str| {
        serde_json::json!({
            "title": "Sized", "slug": slug, "status": "draft",
            "block_tree": {"schema_version": 1, "blocks": [{
                "uid": "h1",
                "kind": {"type": "heading", "level": 2, "font_size": size,
                         "runs": [{"text": "x"}]},
            }]},
        })
    };
    // `huge` isn't declared: kept all the same (it draws nothing under this theme).
    for size in ["medium", "huge"] {
        let body = Some(post(size, size));
        let (code, saved) = req(&state, "POST", "/admin/api/posts", &cookie, body).await;
        assert_eq!(code, StatusCode::OK, "{saved}");
        let path = format!("/admin/api/posts/{}", saved["id"].as_u64().unwrap());
        let (_, got) = req(&state, "GET", &path, &cookie, None).await;
        let kind = &got["block_tree"]["blocks"][0]["kind"];
        assert_eq!(kind["font_size"], size, "{got}");
    }

    let body = Some(post("pixels", "22px; color: red"));
    let (code, answer) = req(&state, "POST", "/admin/api/posts", &cookie, body).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{answer}");
    assert!(answer.to_string().contains("font_size"), "{answer}");
}
