//! A page whose theme template runs past the render budget, through the real router: the
//! visitor gets core's plain 500 page, and the log names the page and the budget that refused
//! it (theme-editing design, section 4.4, before P1's fallback engine exists).

use std::io;
use std::sync::Mutex;

use super::*;

/// A themes dir holding theme `runaway`, whose `single.html` loops for minutes, but only for
/// the post titled "Hello World" (the one [`seed_post`] writes). The boot smoke renders use
/// other titles, so the theme loads; only the real page trips the budget.
fn themes_dir(root: &Path) -> PathBuf {
    let themes = root.join("themes");
    let theme = themes.join("runaway");
    std::fs::create_dir_all(&theme).unwrap();
    std::fs::write(theme.join("theme.toml"), "id = \"runaway\"\n").unwrap();
    std::fs::write(
        theme.join("base.html"),
        "<html><body>{% block main %}{% endblock %}</body></html>",
    )
    .unwrap();
    std::fs::write(
        theme.join("single.html"),
        "{% extends \"base.html\" %}{% block main %}\
         {% if title == \"Hello World\" %}\
         {% for i in range(100000) %}{% for j in range(100000) %}{% endfor %}{% endfor %}\
         {% endif %}<h1>{{ title }}</h1>{% endblock %}",
    )
    .unwrap();
    for name in ["home.html", "page-wide.html"] {
        std::fs::write(
            theme.join(name),
            "{% extends \"base.html\" %}{% block main %}home{% endblock %}",
        )
        .unwrap();
    }
    themes
}

/// A `MakeWriter` collecting every formatted log line.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn a_page_over_the_render_budget_is_a_plain_500_and_a_logged_budget_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let registry = ferropress_serve::ThemeRegistry::load_dir(&themes_dir(tmp.path()));
    assert!(
        registry.choices().iter().any(|c| c.value == "runaway"),
        "the runaway theme passes its boot smoke renders and loads"
    );
    let theme = ferropress_serve::ThemeHandle::new(registry, "runaway").expect("theme builds");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let state = AppState::new(
        Arc::clone(&store),
        Arc::new(LocalFsBlobStore::new(tmp.path().join("blobs"))),
        theme,
    );
    seed_post(&store, PUBLISHED_SLUG, Status::Published).await;

    let logs = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let started = std::time::Instant::now();
    let (status, body) = get(&state, &format!("/{PUBLISHED_SLUG}")).await;
    let waited = started.elapsed();

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body.contains("<h1>Something went wrong</h1>"), "{body}");
    assert!(
        !body.contains("fuel") && !body.contains("single.html"),
        "the visitor sees nothing of the cause: {body}"
    );
    assert!(
        waited < std::time::Duration::from_secs(5),
        "the request was refused promptly, not run on ({waited:?})"
    );

    let logged = String::from_utf8(logs.0.lock().unwrap().clone()).expect("utf-8 log");
    let line = logged
        .lines()
        .find(|l| l.contains("page render failed"))
        .unwrap_or_else(|| panic!("no render-failure log line in:\n{logged}"));
    assert!(
        line.contains(PUBLISHED_SLUG),
        "the log names the page: {line}"
    );
    assert!(
        line.contains("theme render failed") && line.contains("single.html"),
        "the log says the theme failed, naming the template: {line}"
    );
    assert!(
        line.contains("fuel budget") || line.contains("time budget"),
        "the log names the budget that refused the render: {line}"
    );

    // The same theme still serves its other pages.
    let (status, body) = get(&state, "/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
