//! Theme-declared block styles through the admin API: the active theme's styles are listed,
//! swapping to a theme that declares none empties the list, and a post keeps a block's
//! style through a save, whether or not the theme declares it.

use super::*;

/// Write an on-disk theme `styled` declaring `card` (cells, layouts) and `outline`
/// (buttons), the font sizes `medium` and `x-large`, and the colours `accent` and `rust`.
fn write_styled(themes: &Path) {
    let d = themes.join("styled");
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::write(
        d.join("theme.toml"),
        "id = \"styled\"\n\
         [block_styles.card]\nlabel = \"Card\"\nblocks = [\"layout\", \"cell\"]\n\
         [block_styles.outline]\nlabel = \"Outline\"\nblocks = [\"button\"]\n\
         [[font_sizes]]\nname = \"medium\"\nlabel = \"Medium\"\n\
         [[font_sizes]]\nname = \"x-large\"\nlabel = \"Extra large\"\n\
         [[colors]]\nname = \"accent\"\nlabel = \"Accent\"\nswatch = \"#1f4e5f\"\n\
         [[colors]]\nname = \"rust\"\nlabel = \"Rust\"\nswatch = \"#a1260d\"\n",
    )
    .unwrap();
    std::fs::write(
        d.join("assets/site.css"),
        ".fp-style-card{border:1px solid}.fp-style-outline .fp-button{outline:2px solid}\
         .fp-size-medium{font-size:1.2rem}.fp-size-x-large{font-size:2rem}\
         .fp-color-accent{color:#1f4e5f}.fp-color-rust{color:#a1260d}",
    )
    .unwrap();
    std::fs::write(
        d.join("base.html"),
        "<!doctype html><title>{{ page_title }}</title>{% block main %}{% endblock %}",
    )
    .unwrap();
    for name in ["single.html", "home.html", "page-wide.html"] {
        std::fs::write(
            d.join(name),
            "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}",
        )
        .unwrap();
    }
}

/// A theme handle whose live theme is `styled`, written under `dir`.
pub(crate) fn styled_theme(dir: &Path) -> ferropress_serve::ThemeHandle {
    let themes = dir.join("themes");
    write_styled(&themes);
    ferropress_serve::ThemeHandle::new(ferropress_serve::ThemeRegistry::load_dir(&themes), "styled")
        .expect("theme handle")
}

/// Boot an admin app whose live theme is the on-disk `styled`.
pub(crate) fn boot_with_styled(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let theme = styled_theme(dir);
    let (store, state) = boot(dir);
    (store, AppState { theme, ..state })
}

#[tokio::test]
async fn the_active_theme_s_block_styles_are_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, list) = req(&state, "GET", "/admin/api/block-styles", &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        list,
        serde_json::json!([
            {"name": "card", "label": "Card", "blocks": ["layout", "cell"]},
            {"name": "outline", "label": "Outline", "blocks": ["button"]},
        ])
    );

    state.theme.swap_to(ferropress_render_form::DEFAULT_THEME);
    let (_, list) = req(&state, "GET", "/admin/api/block-styles", &cookie, None).await;
    assert_eq!(list, serde_json::json!([]));
}

#[tokio::test]
async fn a_post_keeps_a_block_s_style_and_refuses_one_on_a_kind_that_takes_none() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let button = |style: &str| {
        serde_json::json!({"schema_version": 1, "blocks": [{
            "uid": "b1", "style": style,
            "kind": {"type": "button", "label": "Go", "href": "/go"},
        }]})
    };
    let post = |slug: &str, tree: serde_json::Value| {
        serde_json::json!({
            "title": "Styled", "slug": slug, "status": "draft", "block_tree": tree,
        })
    };
    // `shadow` isn't declared: kept all the same (it draws nothing under this theme).
    for style in ["outline", "shadow"] {
        let (code, saved) = req(
            &state,
            "POST",
            "/admin/api/posts",
            &cookie,
            Some(post(style, button(style))),
        )
        .await;
        assert_eq!(code, StatusCode::OK, "{saved}");
        let id = saved["id"].as_u64().unwrap();
        let (_, got) = req(
            &state,
            "GET",
            &format!("/admin/api/posts/{id}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(got["block_tree"]["blocks"][0]["style"], style, "{got}");
    }

    let tree = serde_json::json!({"schema_version": 1, "blocks": [{
        "uid": "p1", "style": "card",
        "kind": {"type": "paragraph", "runs": [{"text": "x"}]},
    }]});
    let (code, answer) = req(
        &state,
        "POST",
        "/admin/api/posts",
        &cookie,
        Some(post("paragraph", tree)),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{answer}");
    assert!(
        answer.to_string().contains("a paragraph takes no style"),
        "{answer}"
    );
}
