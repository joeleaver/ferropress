//! The year a visitor is shown (`site.current_year`) comes from the server's clock, read for
//! each request, on a cached page and on a 404; and no header lets a browser or a proxy
//! keep the page with last year's.

use ferropress_serve::{Clock, ManualTime, ThemeHandle, ThemeRegistry};

use super::live_site::boot_live;
use super::*;

/// 2027-01-01T00:00:00Z.
const NEW_YEAR: i64 = 1_798_761_600_000;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pages_turn_at_new_year_and_carry_no_caching_headers() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut site = boot_live(tmp.path()).await;
    let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes");
    site.state.theme = ThemeHandle::new(ThemeRegistry::load_dir(&themes), "minimal")
        .expect("the example theme builds");
    let time = ManualTime::at(NEW_YEAR - 1);
    site.state.clock = Clock::manual(&time);

    for (now, year) in [(NEW_YEAR - 1, 2026), (NEW_YEAR, 2027)] {
        time.set(now);
        for (path, want) in [("/", StatusCode::OK), ("/nowhere", StatusCode::NOT_FOUND)] {
            let request = Request::builder().uri(path).body(Body::empty()).unwrap();
            let response = router(site.state.clone()).oneshot(request).await.unwrap();
            assert_eq!(response.status(), want, "{path}");
            for name in [
                header::ETAG,
                header::LAST_MODIFIED,
                header::EXPIRES,
                header::CACHE_CONTROL,
            ] {
                assert!(!response.headers().contains_key(&name), "{path}: {name}");
            }
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let html = String::from_utf8(body.to_vec()).unwrap();
            assert!(html.contains(&format!("&copy; {year} ")), "{path}:\n{html}");
        }
    }
}
