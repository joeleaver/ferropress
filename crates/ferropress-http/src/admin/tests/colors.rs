//! Theme-declared text colours through the admin API: the active theme's colours are
//! listed in its order, and a post keeps a run's colour (a theme colour's name or an exact
//! one) through a save, whether or not the theme declares it, and refuses any other value.

use super::block_styles::boot_with_styled;
use super::*;

#[tokio::test]
async fn the_active_theme_s_colors_are_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, list) = req(&state, "GET", "/admin/api/colors", &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        list,
        serde_json::json!([
            {"name": "accent", "label": "Accent", "swatch": "#1f4e5f"},
            {"name": "rust", "label": "Rust", "swatch": "#a1260d"},
        ])
    );

    state.theme.swap_to(ferropress_render_form::DEFAULT_THEME);
    let (_, list) = req(&state, "GET", "/admin/api/colors", &cookie, None).await;
    assert_eq!(list, serde_json::json!([]));
}

fn colored(slug: &str, color: &str) -> serde_json::Value {
    serde_json::json!({
        "title": "Coloured", "slug": slug, "status": "draft",
        "block_tree": {"schema_version": 1, "blocks": [{
            "uid": "p1",
            "kind": {"type": "paragraph", "runs": [
                {"text": "plain "}, {"text": "coloured", "color": color},
            ]},
        }]},
    })
}

#[tokio::test]
async fn a_post_keeps_a_run_colour_and_refuses_one_that_is_no_text_colour() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    // `forest` isn't declared: kept all the same (it draws nothing under this theme).
    for (slug, color) in [
        ("theme", "accent"),
        ("missing", "forest"),
        ("exact", "#33cccc"),
        ("alpha", "#33cccc80"),
    ] {
        let body = Some(colored(slug, color));
        let (code, saved) = req(&state, "POST", "/admin/api/posts", &cookie, body).await;
        assert_eq!(code, StatusCode::OK, "{saved}");
        let path = format!("/admin/api/posts/{}", saved["id"].as_u64().unwrap());
        let (_, got) = req(&state, "GET", &path, &cookie, None).await;
        let runs = &got["block_tree"]["blocks"][0]["kind"]["runs"];
        assert_eq!(runs[1]["color"], color, "{got}");
        assert!(runs[0].get("color").is_none(), "{got}");
    }

    for (slug, hostile) in [
        ("css", "red; background: url(x)"),
        ("upper", "#33CCCC"),
        ("short", "#3cc"),
        ("quote", "#000000\" onmouseover=\"x"),
        ("var", "var(--x)"),
        ("digits", "accent2"),
        ("long", &"a".repeat(41)),
        ("empty", ""),
    ] {
        let body = Some(colored(slug, hostile));
        let (code, answer) = req(&state, "POST", "/admin/api/posts", &cookie, body).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{hostile}: {answer}");
        assert!(answer.to_string().contains("not a text colour"), "{answer}");
    }
}
