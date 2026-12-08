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

/// The log lines emitted on one thread, while a [`capture_logs`] guard is held there.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).expect("utf-8 log")
    }
}

thread_local! {
    static CAPTURE: std::cell::RefCell<Option<Captured>> = const { std::cell::RefCell::new(None) };
}

/// Writes a log line into this thread's [`CAPTURE`], or drops it when none is set.
struct ThreadWriter(Option<Captured>);

impl io::Write for ThreadWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(captured) = &self.0 {
            captured.0.lock().unwrap().extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Capture the log lines emitted on this thread until the guard drops.
///
/// The subscriber is process-wide, installed once, and routes each line by thread. A
/// thread-scoped subscriber (`tracing::subscriber::set_default`) would miss events here:
/// while it is the only dispatcher registered, tracing-core computes a callsite's interest from
/// the global (no-op) dispatcher alone, so another test thread reaching the same `error!`
/// first caches it as never enabled, for every thread.
fn capture_logs() -> (Captured, impl Drop) {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_writer(|| ThreadWriter(CAPTURE.with(|c| c.borrow().clone())))
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global subscriber in this test binary");
    });
    let captured = Captured::default();
    CAPTURE.with(|c| *c.borrow_mut() = Some(captured.clone()));
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            CAPTURE.with(|c| *c.borrow_mut() = None);
        }
    }
    (captured, Release)
}

/// A site under `root` on the `runaway` theme, with a published post at each of `slugs`
/// (every one titled "Hello World", so every one of them runs past the budget).
async fn runaway_site(root: &Path, slugs: &[String]) -> AppState {
    let registry = ferropress_serve::ThemeRegistry::load_dir(&themes_dir(root));
    assert!(
        registry.choices().iter().any(|c| c.value == "runaway"),
        "the runaway theme passes its boot smoke renders and loads"
    );
    let theme = ferropress_serve::ThemeHandle::new(registry, "runaway").expect("theme builds");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let state = AppState::new(
        Arc::clone(&store),
        Arc::new(LocalFsBlobStore::new(root.join("blobs"))),
        theme,
    );
    for slug in slugs {
        seed_post(&store, slug, Status::Published).await;
    }
    state
}

#[tokio::test]
async fn a_page_over_the_render_budget_is_a_plain_500_and_a_logged_budget_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = runaway_site(tmp.path(), &[PUBLISHED_SLUG.to_owned()]).await;

    let (logs, _capturing) = capture_logs();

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

    let logged = logs.text();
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

/// A burst of requests for pages that each run to the end of their render budget leaves the
/// server answering other requests: renders run on the theme's render pool, and a request
/// awaits its render without holding one of the runtime's workers.
///
/// The proof is causal, not a stopwatch. A prober task asks for `/healthz` over and over
/// through the burst and, on the worker that just answered it, reads how many of the theme's
/// renders are still awaited. If awaiting a render held a worker, every awaited render would
/// pin one of the runtime's two workers, so the prober could only ever run with fewer than two
/// awaited. Seeing two or more is therefore impossible unless renders leave the workers free,
/// however loaded the machine is. (An earlier version bounded the prober's longest gap at
/// 100 ms, which failed whenever other processes kept the CPU busy: the burst's own request
/// handling, about 40 ms of worker CPU, stretched to hundreds of milliseconds of wall time.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_burst_of_slow_renders_does_not_stall_other_requests() {
    use std::sync::atomic::{AtomicBool, Ordering};

    const WORKERS: usize = 2;
    const BURST: usize = 24;
    /// Bursts to try before giving up. One almost always suffices; more only cover a machine
    /// so starved that a whole burst runs out its budget before the prober is scheduled.
    const ATTEMPTS: usize = 10;
    let tmp = tempfile::tempdir().expect("tempdir");
    // Distinct pages, so no render is shared between requests.
    let slugs: Vec<String> = (0..BURST).map(|i| format!("slow-{i}")).collect();
    let state = runaway_site(tmp.path(), &slugs).await;
    let engine = Arc::clone(state.theme.serving().engine());

    let mut answers = Vec::new();
    for _ in 0..ATTEMPTS {
        let burst_over = Arc::new(AtomicBool::new(false));
        // Spawned, so it runs on the runtime's workers alongside the burst, not on the test's
        // own thread.
        let prober = {
            let (state, engine, burst_over) =
                (state.clone(), Arc::clone(&engine), Arc::clone(&burst_over));
            tokio::spawn(async move {
                let (mut total, mut beside_renders) = (0_u32, 0_u32);
                while !burst_over.load(Ordering::Relaxed) {
                    let (status, body) = get(&state, "/healthz").await;
                    assert_eq!(status, StatusCode::OK, "{body}");
                    total += 1;
                    // Read on this worker, before yielding it.
                    if engine.renders_awaited() >= WORKERS {
                        beside_renders += 1;
                    }
                    tokio::task::yield_now().await;
                }
                (total, beside_renders)
            })
        };

        let slow: Vec<_> = slugs
            .iter()
            .map(|slug| {
                let (state, path) = (state.clone(), format!("/{slug}"));
                tokio::spawn(async move { get(&state, &path).await })
            })
            .collect();
        for request in slow {
            let (status, body) = request.await.expect("slow task");
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        }
        burst_over.store(true, Ordering::Relaxed);
        let (total, beside_renders) = prober.await.expect("prober");
        if beside_renders > 0 {
            return;
        }
        answers.push(total);
    }
    panic!(
        "in {ATTEMPTS} bursts, /healthz was never answered while {WORKERS} or more renders \
         were awaited (answers per burst: {answers:?}): awaiting a render holds a worker"
    );
}
