//! The theme-editing validation gate (`themes::gate`), end to end: real theme trees, a real
//! embedded store with seeded posts, pages and terms, and the site renders of step 7.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::counting_store::CountingStore;
use super::term_archives::seed_titled_post;
use super::terms::{link_term, seed_child_term, seed_term};
use super::*;
use crate::themes::files::ThemeFiles;
use crate::themes::gate::{self, GateInput, GateReport, GateSite, Severity, Step, StepStatus};
use crate::{ChromeSnapshot, WidgetBoard};

/// The example theme's folder.
fn example_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal")
}

/// The example theme as a tree.
pub(super) fn example_tree() -> BTreeMap<String, Vec<u8>> {
    ThemeFiles::read_dir(&example_dir())
        .expect("the example theme reads")
        .into_map()
}

/// The built-in letterpress theme as a tree, as a fork of it would hold it: its templates and
/// a manifest declaring what [`crate::themes::ThemeRegistry::builtin`] declares.
fn builtin_tree() -> BTreeMap<String, Vec<u8>> {
    use crate::templates::*;
    let manifest = format!(
        "id = \"{}\"\nname = \"Composing Room\"\n\n[menus]\nprimary = \"Primary Navigation\"\n\
         footer = \"Footer Navigation\"\n\n[widget_areas]\nfooter = \"Footer\"\nsidebar = \"Sidebar\"\n",
        ferropress_render_form::DEFAULT_THEME
    );
    BTreeMap::from([
        ("theme.toml".to_owned(), manifest.into_bytes()),
        (BASE_TEMPLATE.to_owned(), BASE_SRC.as_bytes().to_vec()),
        (SINGLE_TEMPLATE.to_owned(), SINGLE_SRC.as_bytes().to_vec()),
        (HOME_TEMPLATE.to_owned(), HOME_SRC.as_bytes().to_vec()),
        (
            PAGE_WIDE_TEMPLATE.to_owned(),
            PAGE_WIDE_SRC.as_bytes().to_vec(),
        ),
        (
            NOT_FOUND_TEMPLATE.to_owned(),
            NOT_FOUND_SRC.as_bytes().to_vec(),
        ),
        (
            FORM_RESULT_TEMPLATE.to_owned(),
            FORM_RESULT_SRC.as_bytes().to_vec(),
        ),
    ])
}

fn files(tree: BTreeMap<String, Vec<u8>>) -> ThemeFiles {
    ThemeFiles::new(tree).expect("a valid theme tree")
}

/// `tree` with `file`'s text passed through `edit`.
pub(super) fn edited(
    mut tree: BTreeMap<String, Vec<u8>>,
    file: &str,
    edit: impl FnOnce(String) -> String,
) -> BTreeMap<String, Vec<u8>> {
    let text = String::from_utf8(tree.remove(file).expect("the file exists")).unwrap();
    tree.insert(file.to_owned(), edit(text).into_bytes());
    tree
}

/// Seed a root term in the same taxonomy as the root term `sibling` ([`seed_term`] makes a
/// new taxonomy each time, and a taxonomy key is unique).
async fn seed_root_term_beside(
    store: &Arc<dyn RhypeStore>,
    sibling: ObjectId,
    slug: &str,
    name: &str,
) -> ObjectId {
    let term_type = TypeName::from(ferropress_core::TERM_TYPE);
    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("name".to_owned(), Value::String(name.to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String(name.to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let term = store.create(&term_type, f).await.expect("seed term");
    let edge = |id| Edge {
        type_name: term_type.clone(),
        id,
        field: "taxonomy".to_owned(),
    };
    let (taxonomy, _) = store.get_links(&edge(sibling)).await.unwrap()[0].clone();
    store
        .link(&edge(term), taxonomy, HashMap::new())
        .await
        .expect("link the term to its taxonomy");
    term
}

/// A seeded site: twelve published posts (so the front page has a page 2), a draft, three
/// pages (one Wide, the oldest, so the sample must reach for it), a category with a child, and
/// a tag.
pub(super) struct Site {
    _dir: tempfile::TempDir,
    counting: Arc<CountingStore>,
    gate: GateSite,
}

pub(super) async fn seeded_site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    let mut posts = Vec::new();
    for n in 1..=12 {
        posts.push(
            seed_titled_post(
                &store,
                &format!("post-{n}"),
                &format!("Gate Post {n}"),
                Status::Published,
            )
            .await,
        );
    }
    seed_titled_post(&store, "unpublished", "Unpublished Draft", Status::Draft).await;

    let wide = seed_page(&store, "wide", Status::Published, "A wide page.").await;
    seed_page(&store, "about", Status::Published, "About us.").await;
    seed_page(&store, "contact", Status::Published, "Contact us.").await;
    seed_page(&store, "colophon", Status::Published, "Colophon.").await;
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("template".to_owned(), Value::String("page-wide".to_owned()));
    store
        .update(&TypeName::from(PAGE_TYPE), wide, patch)
        .await
        .unwrap();
    crate::backfill_page_paths(&store)
        .await
        .expect("page paths");

    let fiction = seed_term(&store, "category", "fiction", "Fiction").await;
    let space = seed_child_term(&store, fiction, "space-opera", "Space Opera").await;
    let notes = seed_root_term_beside(&store, fiction, "notes", "Notes").await;
    let tagged = seed_term(&store, "tag", "rust", "Rust").await;
    // Fiction rolls up four posts (two of its own, two via its child); Notes has three.
    for &post in &posts[0..2] {
        link_term(&store, post, fiction).await;
    }
    for &post in &posts[2..4] {
        link_term(&store, post, space).await;
    }
    for &post in &posts[4..7] {
        link_term(&store, post, notes).await;
    }
    link_term(&store, posts[0], tagged).await;

    let counting = Arc::new(CountingStore {
        scans: AtomicUsize::new(0),
        inner: Arc::clone(&store),
        writes: AtomicUsize::new(0),
        id_reads: AtomicUsize::new(0),
    });
    let read_store: Arc<dyn RhypeStore> = counting.clone();
    let chrome = ChromeSnapshot {
        now: 0,
        settings: Arc::new(crate::settings::load_site_settings(&store).await.unwrap()),
        authors: Arc::new(AuthorDirectory::default()),
        menus: Arc::new(crate::MenuSet::default()),
        comment_counts: Arc::default(),
        index: Arc::new(crate::load_content_index(&store).await.unwrap()),
        taxonomies: Arc::new(crate::load_taxonomies(&store).await.unwrap()),
        widgets: Arc::new(WidgetBoard::default()),
        features: crate::Features::default(),
    };
    let gate = GateSite {
        store: read_store,
        custom: Arc::new(NoCustomBlocks),
        chrome,
        theme_values: crate::load_theme_values(&store).await.unwrap(),
    };
    Site {
        _dir: dir,
        counting,
        gate,
    }
}

pub(super) async fn run(
    site: &Site,
    theme_id: &str,
    live: BTreeMap<String, Vec<u8>>,
    draft: BTreeMap<String, Vec<u8>>,
) -> GateReport {
    gate::validate(
        GateInput {
            theme_id: theme_id.to_owned(),
            live: files(live),
            draft: files(draft),
        },
        &site.gate,
    )
    .await
}

/// Every step passed with no issue at all.
pub(super) fn assert_clean(report: &GateReport) {
    let issues: Vec<_> = report.issues().collect();
    assert!(
        issues.is_empty(),
        "expected a clean report, got {issues:#?}"
    );
    for step in &report.steps {
        assert_eq!(step.status, StepStatus::Pass, "{:?}", step.step);
    }
    assert!(report.passed());
}

#[tokio::test]
async fn the_built_in_theme_passes_clean() {
    let site = seeded_site().await;
    let report = run(
        &site,
        ferropress_render_form::DEFAULT_THEME,
        builtin_tree(),
        builtin_tree(),
    )
    .await;
    assert_clean(&report);
}

#[tokio::test]
async fn the_example_theme_passes_clean() {
    let site = seeded_site().await;
    let report = run(&site, "minimal", example_tree(), example_tree()).await;
    assert_clean(&report);
}

/// Step 7 renders the site's own pages: the front page and its page 2, the newest five posts,
/// the newest three pages plus the newest page of each other template in use (the Wide one), the largest category archive (by its
/// rollup), the tag archive, a 404, a form's result page and a page of search results. A draft that breaks only on real content fails there,
/// naming the page.
#[tokio::test]
async fn the_sample_renders_use_real_site_content() {
    let site = seeded_site().await;
    let report = run(&site, "minimal", example_tree(), example_tree()).await;
    let urls: Vec<&str> = report
        .sampled_pages
        .iter()
        .map(|p| p.url.as_str())
        .collect();
    assert_eq!(
        urls,
        [
            "/",
            "/page/2",
            "/post-12",
            "/post-11",
            "/post-10",
            "/post-9",
            "/post-8",
            "/colophon",
            "/contact",
            "/about",
            "/wide",
            "/category/fiction",
            "/tag/rust",
            "/_fp/theme-gate/no-such-page",
            "/_fp/theme-gate/form-result",
            "/_fp/theme-gate/search-results",
        ],
        "{:#?}",
        report.sampled_pages
    );

    // A template that fails only for a title no sample shape or contract probe uses.
    let draft = edited(example_tree(), "single.html", |s| {
        format!(
            "{{% if \"Gate Post 11\" in title %}}{{{{ no_such_function() }}}}{{% endif %}}\n{s}"
        )
    });
    let report = run(&site, "minimal", example_tree(), draft).await;
    for step in [Step::Compile, Step::SmokeRenders, Step::Contract] {
        assert_eq!(
            report.step(step).status,
            StepStatus::Pass,
            "{step:?}: {report:#?}"
        );
    }
    let real = report.step(Step::RealPages);
    assert_eq!(real.status, StepStatus::Fail);
    assert_eq!(real.issues.len(), 1, "{:#?}", real.issues);
    assert_eq!(real.issues[0].page.as_deref(), Some("/post-11"));
    assert_eq!(real.issues[0].check, "real-page");
    // The theme's own error comes through whole: the template and line it blames.
    assert_eq!(real.issues[0].path.as_deref(), Some("single.html"));
    assert_eq!(real.issues[0].line, Some(1));
    assert!(
        real.issues[0].message.contains("Gate Post 11"),
        "{}",
        real.issues[0].message
    );
    assert!(!report.passed());
}

#[tokio::test]
async fn a_broken_template_is_refused_with_its_line() {
    let site = seeded_site().await;
    let draft = edited(example_tree(), "single.html", |s| {
        let mut lines: Vec<&str> = s.lines().collect();
        lines.insert(2, "{% if %}broken{% endif %}");
        lines.join("\n")
    });
    let report = run(&site, "minimal", example_tree(), draft).await;
    assert!(!report.passed());
    let compile = report.step(Step::Compile);
    assert_eq!(compile.status, StepStatus::Fail);
    assert_eq!(compile.issues.len(), 1, "{:#?}", compile.issues);
    let issue = &compile.issues[0];
    assert_eq!(issue.severity, Severity::Error);
    assert_eq!(issue.check, "compile");
    assert_eq!(issue.path.as_deref(), Some("single.html"));
    assert_eq!(issue.line, Some(3), "{issue:#?}");
    assert_eq!(report.step(Step::Manifest).status, StepStatus::Pass);
    for step in [
        Step::SmokeRenders,
        Step::Contract,
        Step::AssetReferences,
        Step::RealPages,
    ] {
        assert_eq!(report.step(step).status, StepStatus::Skipped, "{step:?}");
    }
}

/// Q9: removing the pager's `data-fp-rows` hook from a theme that had it blocks; a theme that
/// never had it is not blocked for it on an unrelated edit, only warned.
#[tokio::test]
async fn removing_data_fp_rows_blocks_but_an_inherited_gap_only_warns() {
    let site = seeded_site().await;
    let strip = |tree| edited(tree, "home.html", |s| s.replace(" data-fp-rows", ""));

    let report = run(&site, "minimal", example_tree(), strip(example_tree())).await;
    let contract = report.step(Step::Contract);
    assert_eq!(contract.status, StepStatus::Fail, "{contract:#?}");
    assert!(
        contract
            .issues
            .iter()
            .all(|i| i.check == "pager-hooks" && i.severity == Severity::Error),
        "{:#?}",
        contract.issues
    );
    assert_eq!(contract.issues[0].path.as_deref(), Some("home.html"));
    assert!(!report.passed());

    let gap = strip(example_tree());
    let unrelated = edited(gap.clone(), "assets/css/site.css", |s| {
        s + "\n.extra { color: red; }\n"
    });
    let report = run(&site, "minimal", gap, unrelated).await;
    let contract = report.step(Step::Contract);
    assert_eq!(contract.status, StepStatus::Warn, "{contract:#?}");
    assert!(
        contract
            .issues
            .iter()
            .all(|i| i.check == "pager-hooks" && i.severity == Severity::Warning),
        "{:#?}",
        contract.issues
    );
    assert!(report.passed(), "{report:#?}");
}

/// The message is one of the engine's two budget refusals. The loops in the budget tests below
/// spend the whole fuel budget, but the 250 ms time budget can trip first on a slow or busy
/// machine. Which one wins depends on the machine, and the gate treats both the same way
/// (`ThemeError::is_budget`). The fuel refusal itself is pinned deterministically by
/// `ferropress-theme`'s `burning_fuel_fails_with_out_of_fuel_every_time`.
#[track_caller]
fn assert_names_a_budget(message: &str) {
    assert!(
        message.contains("fuel budget") || message.contains("time budget"),
        "not a budget refusal: {message}"
    );
}

/// A template whose loops spend the whole fuel budget fails the smoke renders as a budget
/// error, instead of running on.
#[tokio::test]
async fn render_budget_errors_are_gate_failures() {
    let site = seeded_site().await;
    let draft = edited(example_tree(), "home.html", |s| {
        format!(
            "{s}\n{{% for i in range(1000) %}}{{% for j in range(1000) %}}{{% endfor %}}{{% endfor %}}\n"
        )
    });
    let report = run(&site, "minimal", example_tree(), draft).await;
    let smoke = report.step(Step::SmokeRenders);
    assert_eq!(smoke.status, StepStatus::Fail, "{smoke:#?}");
    assert_eq!(
        smoke.issues[0].check, "render-budget",
        "{:#?}",
        smoke.issues
    );
    assert_eq!(smoke.issues[0].path.as_deref(), Some("home.html"));
    assert_names_a_budget(&smoke.issues[0].message);
    assert!(!report.passed());
}

/// A real page the render budget refuses is a `render-budget` failure at its template and line,
/// even when no sample shape trips it.
#[tokio::test]
async fn a_real_page_over_the_render_budget_is_a_budget_failure() {
    let site = seeded_site().await;
    let draft = edited(example_tree(), "single.html", |s| {
        format!(
            "{s}\n{{% if \"Gate Post 11\" in title %}}{{% for i in range(1000) %}}{{% for j in range(1000) %}}{{% endfor %}}{{% endfor %}}{{% endif %}}\n"
        )
    });
    let report = run(&site, "minimal", example_tree(), draft).await;
    assert_eq!(report.step(Step::SmokeRenders).status, StepStatus::Pass);
    let real = report.step(Step::RealPages);
    assert_eq!(real.status, StepStatus::Fail, "{real:#?}");
    assert_eq!(real.issues.len(), 1, "{:#?}", real.issues);
    let issue = &real.issues[0];
    assert_eq!(issue.check, "render-budget", "{issue:#?}");
    assert_eq!(issue.page.as_deref(), Some("/post-11"));
    assert_eq!(issue.path.as_deref(), Some("single.html"));
    assert_names_a_budget(&issue.message);
    assert!(!report.passed());
}

/// The gate reads the site and writes nothing: not a row, not a link, not a transaction. (It
/// can't touch the live theme: [`GateSite`] holds no registry or handle, and the draft engine is
/// built apart from any registry.)
#[tokio::test]
async fn the_gate_changes_nothing_shared() {
    let site = seeded_site().await;
    let draft = edited(example_tree(), "assets/css/site.css", |s| {
        s + "\nbody { color: red; }\n"
    });
    let report = run(&site, "minimal", example_tree(), draft).await;
    assert!(report.passed(), "{report:#?}");
    assert!(report.sampled_pages.len() > 5, "the gate rendered the site");
    assert_eq!(site.counting.writes.load(Ordering::SeqCst), 0);
}

/// A file problem both step 1 and the loader see is reported once: an oversized asset (the
/// loader refuses the whole asset set) and a template that isn't UTF-8 (the same file).
#[tokio::test]
async fn a_file_problem_is_reported_once() {
    let site = seeded_site().await;
    let big = crate::themes::assets::MAX_ASSET_BYTES as usize + 1;
    let mut draft = example_tree();
    draft.insert("assets/huge.png".to_owned(), vec![0; big]);
    let report = run(&site, "minimal", example_tree(), draft).await;
    let limits = report.step(Step::Limits);
    assert_eq!(limits.status, StepStatus::Fail);
    assert_eq!(limits.issues.len(), 1, "{:#?}", limits.issues);
    assert_eq!(limits.issues[0].check, "asset-size");
    assert_eq!(report.step(Step::Manifest).status, StepStatus::Skipped);

    let mut draft = example_tree();
    draft.insert("single.html".to_owned(), b"<p>ok</p>\n<p>\xff</p>".to_vec());
    let report = run(&site, "minimal", example_tree(), draft).await;
    let limits = report.step(Step::Limits);
    assert_eq!(limits.issues.len(), 1, "{:#?}", limits.issues);
    assert_eq!(limits.issues[0].check, "text-encoding");
    assert_eq!(limits.issues[0].path.as_deref(), Some("single.html"));
    assert_eq!(limits.issues[0].line, Some(2));
}

/// A draft may not rename its theme; the error points at the `id` line.
#[tokio::test]
async fn a_changed_theme_id_is_refused_at_its_line() {
    let site = seeded_site().await;
    let draft = edited(example_tree(), "theme.toml", |s| {
        s.replace("id = \"minimal\"", "id = \"renamed\"")
    });
    let report = run(&site, "minimal", example_tree(), draft).await;
    let manifest = report.step(Step::Manifest);
    assert_eq!(manifest.status, StepStatus::Fail);
    assert_eq!(manifest.issues[0].check, "theme-id");
    assert_eq!(manifest.issues[0].path.as_deref(), Some("theme.toml"));
    assert_eq!(manifest.issues[0].line, Some(3));
}

/// Q6: a stored theme refuses an `.html` asset, before anything renders.
#[tokio::test]
async fn an_html_asset_is_refused() {
    let site = seeded_site().await;
    let mut draft = example_tree();
    draft.insert("assets/landing.html".to_owned(), b"<p>hi</p>".to_vec());
    let report = run(&site, "minimal", example_tree(), draft).await;
    let limits = report.step(Step::Limits);
    assert_eq!(limits.status, StepStatus::Fail);
    assert_eq!(limits.issues[0].check, "asset-type");
    assert_eq!(
        limits.issues[0].path.as_deref(),
        Some("assets/landing.html")
    );
    assert!(!report.passed());
}

/// Step 6 judges a literal `asset_url` to a missing file in a branch no render reaches, with
/// its line; step 8 warns about a stylesheet `url()` to a missing file.
#[tokio::test]
async fn missing_asset_references_are_found_statically() {
    let site = seeded_site().await;
    let draft = edited(example_tree(), "single.html", |s| {
        format!("{s}\n{{% if false %}}{{{{ asset_url('img/gone.png') }}}}{{% endif %}}\n")
    });
    let line = String::from_utf8(draft["single.html"].clone())
        .unwrap()
        .lines()
        .position(|l| l.contains("gone.png"))
        .unwrap()
        + 1;
    let draft = edited(draft, "assets/css/site.css", |s| {
        s + "\n.x { background: url(\"../img/nope.svg\"); }\n"
    });
    let report = run(&site, "minimal", example_tree(), draft).await;
    let refs = report.step(Step::AssetReferences);
    assert_eq!(refs.status, StepStatus::Fail, "{refs:#?}");
    assert_eq!(refs.issues[0].path.as_deref(), Some("single.html"));
    assert_eq!(refs.issues[0].line, Some(line));
    let warnings = report.step(Step::Warnings);
    assert_eq!(warnings.status, StepStatus::Warn, "{warnings:#?}");
    assert_eq!(warnings.issues[0].check, "css-url");
    assert_eq!(
        warnings.issues[0].path.as_deref(),
        Some("assets/css/site.css")
    );
    assert!(warnings.issues[0].message.contains("assets/img/nope.svg"));
}

/// Set the page at `slug`'s stored template value, as the admin save does.
async fn set_page_template(site: &Site, slug: &str, value: &str) {
    let store = &site.gate.store;
    let page = store
        .scan(&TypeName::from(PAGE_TYPE))
        .await
        .unwrap()
        .into_iter()
        .find(|p| crate::content::str_field(p, "slug") == slug)
        .expect("the page exists");
    let mut patch = HashMap::new();
    patch.insert("template".to_owned(), Value::String(value.to_owned()));
    store
        .update(&TypeName::from(PAGE_TYPE), page.id, patch)
        .await
        .expect("set the template");
}

/// The example theme with a declared `chapter` page template.
fn with_chapter(tree: BTreeMap<String, Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
    let mut tree = edited(tree, "theme.toml", |s| {
        format!("{s}\n[page_templates]\nchapter = \"Chapter\"\n")
    });
    tree.insert(
        "page-chapter.html".to_owned(),
        b"{% extends \"base.html\" %}{% block main %}<article class=\"chapter\">{{ body | safe }}</article>{% endblock %}"
            .to_vec(),
    );
    tree
}

/// A page using a template the draft declares is sampled through it, with no warning.
#[tokio::test]
async fn a_declared_page_template_in_use_is_sampled() {
    let site = seeded_site().await;
    set_page_template(&site, "contact", "page-chapter").await;
    let report = run(
        &site,
        "minimal",
        example_tree(),
        with_chapter(example_tree()),
    )
    .await;
    assert_clean(&report);
    assert!(
        report
            .sampled_pages
            .iter()
            .any(|p| p.url == "/contact" && p.label.contains("(page-chapter template)")),
        "{:#?}",
        report.sampled_pages
    );
}

/// A draft that drops a template pages use passes, with a warning that counts them. A stored
/// value that is no page template at all never named one, so it draws no warning.
#[tokio::test]
async fn a_draft_that_drops_a_template_in_use_warns() {
    let site = seeded_site().await;
    set_page_template(&site, "contact", "page-chapter").await;
    set_page_template(&site, "about", "page-chapter").await;
    set_page_template(&site, "colophon", "not-a-template").await;
    let report = run(
        &site,
        "minimal",
        with_chapter(example_tree()),
        example_tree(),
    )
    .await;
    assert!(report.passed(), "{report:#?}");
    let warnings: Vec<_> = report.warnings().map(|(_, i)| i).collect();
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    assert_eq!(warnings[0].check, "page-template-dropped");
    assert!(
        warnings[0]
            .message
            .starts_with("2 page(s) use the page template \"page-chapter\""),
        "{}",
        warnings[0].message
    );
}

/// The example theme with `area` declared and drawn only by `file`, whose source is passed
/// through `draw` (given the loop that draws the area).
fn with_area_only_in(
    tree: BTreeMap<String, Vec<u8>>,
    area: &str,
    file: &str,
    draw: impl FnOnce(String, &str) -> String,
) -> BTreeMap<String, Vec<u8>> {
    let tree = edited(tree, "theme.toml", |s| {
        s.replace(
            "[widget_areas]\nsidebar = \"Sidebar\"\n",
            &format!("[widget_areas]\nsidebar = \"Sidebar\"\n{area} = \"{area}\"\n"),
        )
    });
    let draws = format!(
        "{{% for w in widgets[\"{area}\"] %}}<h2>{{{{ w.title }}}}</h2>{{{{ w.html | safe }}}}{{% endfor %}}"
    );
    edited(tree, file, |s| draw(s, &draws))
}

/// An area drawn only by `404.html` or only by a declared page template publishes (#291); one
/// drawn nowhere is still refused.
#[tokio::test]
async fn an_area_drawn_only_by_404_or_a_page_template_publishes_and_one_drawn_nowhere_fails() {
    let site = seeded_site().await;
    let in_404 = with_area_only_in(example_tree(), "not-found", "404.html", |s, draws| {
        s.replacen("{% endblock %}", &format!("{draws}{{% endblock %}}"), 1)
    });
    let in_template = with_area_only_in(
        with_chapter(in_404),
        "promo",
        "page-chapter.html",
        |s, draws| s.replacen("{% endblock %}", &format!("{draws}{{% endblock %}}"), 1),
    );
    let report = run(&site, "minimal", example_tree(), in_template).await;
    assert_clean(&report);

    let nowhere = with_area_only_in(example_tree(), "nowhere", "404.html", |s, _| s);
    let report = run(&site, "minimal", example_tree(), nowhere).await;
    assert!(!report.passed());
    let contract = report.step(Step::Contract);
    assert_eq!(contract.status, StepStatus::Fail, "{contract:#?}");
    assert_eq!(contract.issues.len(), 1, "{:#?}", contract.issues);
    let issue = &contract.issues[0];
    assert_eq!(issue.check, "widget-areas-render");
    assert_eq!(issue.severity, Severity::Error);
    assert!(issue.message.contains("`nowhere`"), "{issue:#?}");
}

/// An area the live theme already shows nowhere only warns on a draft that also adds a page
/// template and so tries more pages: the finding is the same one, not a new one.
#[tokio::test]
async fn an_area_the_live_theme_shows_nowhere_still_only_warns_when_a_draft_adds_a_template() {
    let site = seeded_site().await;
    let live = with_area_only_in(example_tree(), "nowhere", "404.html", |s, _| s);
    let draft = with_chapter(live.clone());
    let report = run(&site, "minimal", live, draft).await;
    assert!(report.passed(), "{report:#?}");
    let contract = report.step(Step::Contract);
    assert_eq!(contract.status, StepStatus::Warn, "{contract:#?}");
    assert_eq!(contract.issues.len(), 1, "{:#?}", contract.issues);
    assert_eq!(contract.issues[0].check, "widget-areas-render");
    assert_eq!(contract.issues[0].severity, Severity::Warning);
    assert!(contract.issues[0].message.contains("page-chapter.html"));
}
