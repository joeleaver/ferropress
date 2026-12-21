//! The validation gate's real-page renders under a host that fails renders (issue #175): a
//! render that stalls past its wall-clock limit with CPU budget to spare is the server's
//! failure, not the theme's. It is retried a bounded number of times
//! (`themes::host_retry`), and when it still fails it is reported as a `server-busy` issue
//! naming no file, never as a `render-budget` fault of the template.
//!
//! Every render here stalls for real: a zero wall-clock limit has passed before a pool thread
//! takes the render, so the pool answers it with `ThemeError::Stalled`.

use std::time::Duration;

use ferropress_theme::{SandboxLimits, ThemeError};

use super::term_archives::seed_titled_post;
use super::*;
use crate::themes::files::ThemeFiles;
use crate::themes::gate::pages::{render_sample, theme_failure};
use crate::themes::gate::{GateSite, SampledPage, Severity};
use crate::{ChromeSnapshot, WidgetBoard};

/// Limits under which every render stalls.
fn stalling() -> SandboxLimits {
    SandboxLimits {
        render_wall_time: Duration::ZERO,
        ..SandboxLimits::default()
    }
}
// The loader's side (a smoke render the host stalls) is tested in `themes::gate::tests`.

/// The bundled example theme, which ships a `404.html`.
fn example() -> ThemeFiles {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal");
    ThemeFiles::read_dir(&dir).expect("the example theme reads")
}

/// The gate's view of `store`'s site, framed with its stored settings and content.
async fn gate_site(store: &Arc<dyn RhypeStore>) -> GateSite {
    GateSite {
        store: Arc::clone(store),
        custom: Arc::new(NoCustomBlocks),
        chrome: ChromeSnapshot {
            now: 0,
            settings: Arc::new(crate::settings::load_site_settings(store).await.unwrap()),
            authors: Arc::new(AuthorDirectory::default()),
            menus: Arc::new(crate::MenuSet::default()),
            comment_counts: Arc::default(),
            index: Arc::new(crate::load_content_index(store).await.unwrap()),
            taxonomies: Arc::new(crate::load_taxonomies(store).await.unwrap()),
            widgets: Arc::new(WidgetBoard::default()),
            features: crate::Features::default(),
        },
        theme_values: serde_json::Map::new(),
    }
}

/// A page the gate's renders stall through every retry is a `server-busy` issue on that page,
/// in no file; the pages after it, the 404 sample included, are reported unchecked, also as
/// `server-busy`, without spending retries of their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_page_the_host_stalls_is_a_server_busy_issue_on_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    seed_titled_post(&store, "post-1", "Gate Post 1", Status::Published).await;
    let site = gate_site(&store).await;
    let engine = crate::themes::engine_within(example(), stalling());

    let mut size_warnings = Vec::new();
    let started = std::time::Instant::now();
    let (sampled, issues) = render_sample(&site, &engine, &mut size_warnings).await;
    // The first page was retried before the host was given up on: the attempts waited out
    // the retry delays in between.
    let waited: Duration = crate::themes::host_retry::HOST_RETRY_DELAYS.iter().sum();
    let elapsed = started.elapsed();
    assert!(elapsed >= waited, "{elapsed:?}");
    assert!(
        elapsed < waited * 2,
        "the later pages were retried too: {elapsed:?}"
    );
    let pages: Vec<&str> = issues.iter().filter_map(|i| i.page.as_deref()).collect();
    assert!(pages.contains(&"/"), "{issues:#?}");
    assert!(pages.contains(&"/post-1"), "{issues:#?}");
    assert!(
        pages.contains(&crate::themes::gate::pages::NOT_FOUND_SAMPLE_PATH),
        "{issues:#?}"
    );
    // The front page is rendered first; the pages after it are reported, not rendered.
    let first = issues
        .iter()
        .find(|i| i.page.as_deref() == Some("/"))
        .unwrap();
    assert!(
        first.message.contains("could not be rendered"),
        "{first:#?}"
    );
    let later = issues.iter().filter(|i| i.page.as_deref() != Some("/"));
    for issue in later {
        assert!(
            issue.message.contains("was not rendered") && issue.message.contains("front page"),
            "{issue:#?}"
        );
    }
    for issue in &issues {
        assert_eq!(issue.check, "server-busy", "{issue:#?}");
        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(
            (issue.path.as_deref(), issue.line),
            (None, None),
            "{issue:#?}"
        );
        assert!(issue.page.is_some(), "{issue:#?}");
    }
    assert_eq!(sampled.len(), issues.len(), "{sampled:#?}");
    // One post fills one page: the front page has no page 2 to report.
    assert!(!pages.contains(&"/page/2"), "{issues:#?}");
}

/// Once the host is given up on, page 2 of the front page is reported unchecked when the
/// galley spans pages, as every other page the sample picked is: it is a page of this site.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn page_2_the_host_left_unrendered_is_reported_when_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(dir.path());
    let per_page = crate::settings::load_site_settings(&store)
        .await
        .unwrap()
        .posts_per_page;
    for n in 1..=per_page + 1 {
        seed_titled_post(
            &store,
            &format!("post-{n}"),
            &format!("Gate Post {n}"),
            Status::Published,
        )
        .await;
    }
    let site = gate_site(&store).await;
    let engine = crate::themes::engine_within(example(), stalling());

    let (sampled, issues) = render_sample(&site, &engine, &mut Vec::new()).await;
    let page_2 = issues
        .iter()
        .find(|i| i.page.as_deref() == Some("/page/2"))
        .unwrap_or_else(|| panic!("page 2 is reported unchecked: {issues:#?}"));
    assert_eq!(page_2.check, "server-busy", "{page_2:#?}");
    assert!(
        page_2.message.contains("was not rendered") && page_2.message.contains("front page"),
        "{page_2:#?}"
    );
    assert!(sampled.iter().any(|p| p.url == "/page/2"), "{sampled:#?}");
}

/// `theme_failure` tells a host failure from the template's own budget refusal.
#[test]
fn theme_failure_tells_a_stall_from_a_budget_refusal() {
    let page = SampledPage {
        label: "front page".to_owned(),
        url: "/".to_owned(),
    };
    let stalled = ThemeError::Stalled {
        template: "home.html".to_owned(),
        limit: Duration::from_secs(10),
        cpu_used: Some(Duration::from_millis(3)),
    };
    let issue = theme_failure(&stalled, &page, None);
    assert_eq!(issue.check, "server-busy");
    assert_eq!((issue.path, issue.page.as_deref()), (None, Some("/")));

    let overloaded = ThemeError::Overloaded {
        template: "home.html".to_owned(),
        capacity: 8,
    };
    assert_eq!(theme_failure(&overloaded, &page, None).check, "server-busy");

    let timeout = ThemeError::Timeout {
        template: "home.html".to_owned(),
        limit: Duration::from_millis(250),
    };
    let issue = theme_failure(&timeout, &page, None);
    assert_eq!(issue.check, "render-budget");
    assert_eq!(issue.path.as_deref(), Some("home.html"));
}
