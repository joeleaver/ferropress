//! A page template that opts in to `recent_posts`: the table form of a `[page_templates]`
//! entry loads beside the label form, carries its count to the engine, is smoke-rendered with
//! rows and with none, and every malformed entry is refused with an error naming it.

use std::collections::BTreeMap;

use super::files::ThemeFiles;
use super::load::{LoadError, LoadStage, Loaded, load_theme_detailed};
use super::*;

/// Lists the rows' titles, so a broken loop over them fails the load.
const SHOWCASE: &str = "{% extends \"base.html\" %}{% block main %}{{ body | safe }}\
    {% for post in recent_posts %}<h2>{{ post.title }}</h2>{% endfor %}{% endblock %}";
const PLAIN: &str = "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}";

fn load(manifest_tail: &str, files: &[(&str, &str)]) -> Result<Loaded, LoadError> {
    let mut map = BTreeMap::new();
    let mut put = |path: &str, text: &str| {
        map.insert(path.to_owned(), text.as_bytes().to_vec());
    };
    put("theme.toml", &format!("id = \"shown\"\n{manifest_tail}"));
    put(
        "base.html",
        "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>",
    );
    for file in ["single.html", "page-wide.html"] {
        put(file, PLAIN);
    }
    put(
        "home.html",
        "{% extends \"base.html\" %}{% block main %}home{% endblock %}",
    );
    for (path, text) in files {
        put(path, text);
    }
    load_theme_detailed(ThemeFiles::new(map).expect("admissible paths"))
}

fn refused(manifest_tail: &str) -> String {
    let error = load(manifest_tail, &[("page-showcase.html", SHOWCASE)])
        .err()
        .expect("the manifest is refused");
    assert_eq!(error.stage, LoadStage::Manifest, "{}", error.message);
    error.message
}

#[test]
fn both_table_forms_load_beside_a_label_and_reach_the_engine() {
    for manifest in [
        "[page_templates]\nplain = \"Plain\"\nshowcase = { label = \"Showcase\", recent_posts = 3 }\n",
        "[page_templates]\nplain = \"Plain\"\n\n[page_templates.showcase]\nlabel = \"Showcase\"\nrecent_posts = 3\n",
    ] {
        let loaded = load(
            manifest,
            &[("page-plain.html", PLAIN), ("page-showcase.html", SHOWCASE)],
        )
        .unwrap_or_else(|e| panic!("{manifest}: {}", e.message));
        assert_eq!(
            loaded.sources.declared_page_templates(),
            vec![
                ("plain".to_owned(), "Plain".to_owned()),
                ("showcase".to_owned(), "Showcase".to_owned()),
            ]
        );
        assert_eq!(
            loaded.sources.recent_posts_templates(),
            vec![("showcase".to_owned(), 3)]
        );
        let engine = register_engine(&loaded.id, &loaded.sources, &serde_json::Map::new())
            .expect("it builds");
        assert_eq!(engine.recent_posts_for("page-showcase.html"), Some(3));
        assert_eq!(engine.recent_posts_for("page-plain.html"), None);
        assert_eq!(engine.recent_posts_for("single.html"), None);
        let labels: Vec<&str> = loaded
            .smoke_outputs
            .iter()
            .map(|(label, _, _)| label.as_str())
            .collect();
        for shape in [
            "plain page template",
            "showcase page template, recent posts",
            "showcase page template, no recent posts",
        ] {
            assert!(labels.contains(&shape), "{shape} in {labels:?}");
        }
    }
}

#[test]
fn a_table_without_a_label_or_a_count_is_an_ordinary_template_named_for_itself() {
    let loaded = load(
        "[page_templates.showcase]\n",
        &[("page-showcase.html", PLAIN)],
    )
    .unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(
        loaded.sources.declared_page_templates(),
        vec![("showcase".to_owned(), "showcase".to_owned())]
    );
    assert!(loaded.sources.recent_posts_templates().is_empty());
}

#[test]
fn the_count_is_bounded_and_every_malformed_entry_is_named() {
    let max = crate::page_templates::MAX_RECENT_POSTS;
    for (tail, says) in [
        (
            "showcase = { recent_posts = 0 }",
            "recent_posts is 0; it must be from 1 to",
        ),
        (
            &format!("showcase = {{ recent_posts = {} }}", max + 1) as &str,
            "it must be from 1 to",
        ),
        ("showcase = { recent_posts = -2 }", "recent_posts is -2"),
        (
            "showcase = { recent_posts = \"5\" }",
            "recent_posts is a string",
        ),
        (
            "showcase = { recent_posts = 2.5 }",
            "recent_posts is a number",
        ),
        ("showcase = { label = 5 }", "label is a number"),
        ("showcase = { posts = 5 }", "unknown key \"posts\""),
        ("showcase = 5", "\"showcase\" is a number"),
        ("showcase = true", "\"showcase\" is a boolean"),
    ] {
        let message = refused(&format!("[page_templates]\n{tail}\n"));
        assert!(
            message.contains("\"showcase\"") && message.contains(says),
            "{tail}: {message}"
        );
    }
    // The largest count loads.
    load(
        &format!("[page_templates]\nshowcase = {{ recent_posts = {max} }}\n"),
        &[("page-showcase.html", SHOWCASE)],
    )
    .unwrap_or_else(|e| panic!("{}", e.message));
}

#[test]
fn a_missing_file_points_at_the_templates_own_table_header() {
    let error = load(
        "name = \"Shown\"\n\n[page_templates.showcase]\nrecent_posts = 2\n",
        &[],
    )
    .err()
    .expect("refused");
    assert_eq!(error.path.as_deref(), Some("theme.toml"));
    assert_eq!(error.line, Some(4), "{}", error.message);
}

#[test]
fn a_template_whose_rows_do_not_render_is_refused_at_load() {
    let broken = "{% extends \"base.html\" %}{% block main %}\
        {% for post in recent_posts %}{{ post.title | int(\"x\", \"y\", \"z\") }}{% endfor %}\
        {% endblock %}";
    let error = load(
        "[page_templates]\nshowcase = { recent_posts = 2 }\n",
        &[("page-showcase.html", broken)],
    )
    .err()
    .expect("a template that fails on its rows is refused");
    assert_eq!(error.stage, LoadStage::SmokeRender, "{}", error.message);
}
