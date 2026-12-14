//! Theme-declared page templates: `[page_templates]` in `theme.toml` plus a `page-<name>.html`
//! per name. A declared template loads, is offered, is registered and is smoke-rendered with a
//! sectioned body; a declaration without its file, a file without its declaration, a bad name,
//! the reserved `wide` and too many templates are each refused with an error that says why.

use std::collections::BTreeMap;

use super::files::ThemeFiles;
use super::load::{LoadStage, load_theme_detailed};
use super::page_templates::{MAX_PAGE_TEMPLATES, PageTemplateOption};
use super::samples::page_template_sample_context;
use super::tests::write_theme;
use super::*;

const CHAPTER: &str = "{% extends \"base.html\" %}{% block main %}\
    <div class=\"chapter\">{% for part in body | split(\"<h2>\") %}<section>{{ part | safe }}</section>{% endfor %}</div>\
    {% endblock %}";

/// A minimal valid tree with `extra` appended to its manifest and `files` added.
fn tree(extra: &str, files: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    let mut put = |path: &str, text: &str| {
        map.insert(path.to_owned(), text.as_bytes().to_vec());
    };
    put("theme.toml", &format!("id = \"paged\"\n{extra}"));
    put(
        "base.html",
        "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>",
    );
    put(
        "single.html",
        "{% extends \"base.html\" %}{% block main %}<h1>{{ title }}</h1>{{ body | safe }}{% endblock %}",
    );
    put(
        "home.html",
        "{% extends \"base.html\" %}{% block main %}home{% endblock %}",
    );
    put(
        "page-wide.html",
        "{% extends \"base.html\" %}{% block main %}<article>{{ body | safe }}</article>{% endblock %}",
    );
    for (path, text) in files {
        put(path, text);
    }
    map
}

fn load(
    extra: &str,
    files: &[(&str, &str)],
) -> Result<super::load::Loaded, super::load::LoadError> {
    let files = ThemeFiles::new(tree(extra, files)).expect("the tree's paths are admissible");
    load_theme_detailed(files)
}

fn option(value: &str, label: &str) -> PageTemplateOption {
    PageTemplateOption {
        value: value.to_owned(),
        label: label.to_owned(),
    }
}

#[test]
fn a_declared_template_loads_and_is_smoke_rendered_with_sections() {
    let loaded = load(
        "[page_templates]\nchapter = \"Chapter\"\nabout-me = \"  \"\n",
        &[
            ("page-chapter.html", CHAPTER),
            ("page-about-me.html", CHAPTER),
        ],
    )
    .expect("the theme loads");
    assert_eq!(
        loaded.sources.declared_page_templates(),
        vec![
            ("about-me".to_owned(), "about-me".to_owned()),
            ("chapter".to_owned(), "Chapter".to_owned()),
        ],
        "name order; a blank label falls back to the name"
    );
    assert!(
        loaded
            .smoke_outputs
            .iter()
            .any(|(label, file, _)| label == "chapter page template" && file == "page-chapter.html"),
        "{:?}",
        loaded.smoke_outputs
    );

    let engine =
        register_engine(&loaded.id, &loaded.sources, &serde_json::Map::new()).expect("it builds");
    assert!(engine.has_template("page-chapter.html"));
    let html = engine
        .render("page-chapter.html", &page_template_sample_context())
        .expect("it renders");
    assert_eq!(
        html.matches("<section>").count(),
        4,
        "the sample body has an introduction and three <h2> sections: {html}"
    );
}

#[test]
fn a_missing_template_points_at_its_key_not_the_same_word_elsewhere() {
    let manifest =
        "# chapter pages read like a book\n[page_templates]\n\"chapter\" = \"Chapter\"\n";
    let error = load(manifest, &[]).err().expect("refused");
    assert_eq!(
        error.line,
        Some(4),
        "the quoted key, not the comment above it"
    );
}

#[test]
fn a_table_header_with_a_comment_still_points_at_the_key() {
    let manifest = "[page_templates] # offered in the page editor\n\nchapter = \"Chapter\"\n";
    let error = load(manifest, &[]).err().expect("refused");
    assert_eq!(
        error.line,
        Some(4),
        "the key under the commented header, not the header itself"
    );
}

#[test]
fn a_declared_template_without_its_file_names_the_declaration() {
    let error = load("[page_templates]\nchapter = \"Chapter\"\n", &[])
        .err()
        .expect("refused");
    assert_eq!(error.stage, LoadStage::Templates);
    assert_eq!(error.path.as_deref(), Some("theme.toml"));
    assert_eq!(error.line, Some(3), "the line that declares it");
    assert!(
        error.message.contains("declares \"chapter\"")
            && error.message.contains("page-chapter.html"),
        "{}",
        error.message
    );
}

#[test]
fn a_template_file_nothing_declares_is_refused() {
    let error = load("", &[("page-chapter.html", CHAPTER)])
        .err()
        .expect("refused");
    assert_eq!(error.stage, LoadStage::Templates);
    assert_eq!(error.path.as_deref(), Some("page-chapter.html"));
    assert!(
        error.message.contains("chapter = \"<label>\""),
        "it says how to declare it: {}",
        error.message
    );
}

#[test]
fn bad_declarations_are_refused_in_the_manifest() {
    for (table, expect) in [
        ("wide = \"Wide\"", "built-in Full width"),
        ("Chapter = \"Chapter\"", "invalid page template name"),
        ("\"two--hyphens\" = \"X\"", "invalid page template name"),
        ("\"-lead\" = \"X\"", "invalid page template name"),
        ("\"under_score\" = \"X\"", "invalid page template name"),
    ] {
        let error = load(&format!("[page_templates]\n{table}\n"), &[])
            .err()
            .expect(table);
        assert_eq!(error.stage, LoadStage::Manifest, "{table}");
        assert_eq!(error.path.as_deref(), Some("theme.toml"), "{table}");
        assert!(error.message.contains(expect), "{table}: {}", error.message);
    }
}

#[test]
fn too_many_templates_are_refused() {
    let names: Vec<String> = (0..=MAX_PAGE_TEMPLATES).map(|i| format!("t{i}")).collect();
    let table: String = names.iter().map(|n| format!("{n} = \"{n}\"\n")).collect();
    let error = load(&format!("[page_templates]\n{table}"), &[])
        .err()
        .expect("refused");
    assert_eq!(error.stage, LoadStage::Manifest);
    assert!(error.message.contains("at most"), "{}", error.message);

    // The tree itself refuses that many files, so an archive or a draft can't carry them.
    let files: Vec<(String, &str)> = names
        .iter()
        .map(|n| (format!("page-{n}.html"), CHAPTER))
        .collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let error = ThemeFiles::new(tree("", &refs)).expect_err("refused");
    assert!(error.contains("page template files"), "{error}");
}

#[test]
fn a_declared_template_that_fails_to_render_rejects_the_theme() {
    let error = load(
        "[page_templates]\nchapter = \"Chapter\"\n",
        &[(
            "page-chapter.html",
            "{% extends \"base.html\" %}{% block main %}{% include \"nope.html\" %}{% endblock %}",
        )],
    )
    .err()
    .expect("refused");
    assert_eq!(error.stage, LoadStage::SmokeRender);
    assert_eq!(error.path.as_deref(), Some("page-chapter.html"));
}

#[test]
fn the_tree_admits_page_template_files_only_at_its_top() {
    for good in ["page-chapter.html", "page-a1-b2.html"] {
        assert!(ThemeFiles::new(tree("", &[(good, "")])).is_ok(), "{good}");
    }
    for bad in [
        "page-Chapter.html",
        "page-.html",
        "page-a--b.html",
        "parts/page-chapter.html",
        "chapter.html",
    ] {
        let error = ThemeFiles::new(tree("", &[(bad, "")])).expect_err(bad);
        assert!(error.contains("not part of a theme tree"), "{bad}: {error}");
    }
}

#[test]
fn a_folder_reads_its_page_template_files() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "paged", "PAGED");
    let dir = tmp.path().join("paged");
    std::fs::write(dir.join("page-chapter.html"), CHAPTER).unwrap();
    std::fs::write(dir.join("notes.html"), "not a theme file").unwrap();
    std::fs::create_dir(dir.join("page-folder.html")).unwrap();
    let files = ThemeFiles::read_dir(&dir).expect("it reads");
    let paths: Vec<&str> = files.paths().collect();
    assert!(paths.contains(&"page-chapter.html"), "{paths:?}");
    assert!(!paths.contains(&"notes.html"), "{paths:?}");
    assert!(
        !paths.contains(&"page-folder.html"),
        "a folder is no template: {paths:?}"
    );
}

#[test]
fn the_offered_templates_follow_the_active_theme() {
    let tmp = tempfile::tempdir().unwrap();
    write_theme(tmp.path(), "paged", "PAGED");
    let dir = tmp.path().join("paged");
    let manifest = std::fs::read_to_string(dir.join("theme.toml")).unwrap();
    std::fs::write(
        dir.join("theme.toml"),
        format!("{manifest}[page_templates]\nchapter = \"Chapter\"\n"),
    )
    .unwrap();
    std::fs::write(dir.join("page-chapter.html"), CHAPTER).unwrap();
    let reg = ThemeRegistry::load_dir(tmp.path());
    let builtins = vec![option("", "Default"), option("page-wide", "Full width")];
    let with_chapter = vec![
        option("", "Default"),
        option("page-wide", "Full width"),
        option("page-chapter", "Chapter"),
    ];
    assert_eq!(reg.page_templates(DEFAULT_THEME), builtins);
    assert_eq!(reg.page_templates("paged"), with_chapter);

    let handle = ThemeHandle::new(reg, DEFAULT_THEME).expect("handle builds");
    assert_eq!(handle.page_templates(), builtins);
    handle.swap_to("paged");
    assert_eq!(handle.page_templates(), with_chapter);
    handle.swap_to(DEFAULT_THEME);
    assert_eq!(handle.page_templates(), builtins);
}
