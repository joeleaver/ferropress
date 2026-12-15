//! Responsive variants through the real router (`GET /media/{token}.{width}w`): made on the
//! first request for an item that has none, served from the blob store after that under the
//! immutable cache, the original (briefly cached) for an item core doesn't resize, and the
//! not-found page for any width off the ladder. Plus the startup sweep that backfills
//! existing media.

use axum::http::HeaderMap;
use ferropress_core::ports::BlobKey;
use ferropress_core::{MEDIA_META_NO_VARIANTS, MEDIA_TYPE, media_variant_key};
use ferropress_imaging::fixtures::{exif_with_orientation, jpeg, photo, photo_jpeg};

use super::media_serving::fetch;
use super::*;
use crate::media::variants::MAX_CONCURRENT_RUNS;
use crate::media::{Ensured, SweepReport};

const PHOTO: &str = "0192abcd-0000-7000-8000-0000000000a1";
const OTHER: &str = "0192abcd-0000-7000-8000-0000000000a2";
const THIRD: &str = "0192abcd-0000-7000-8000-0000000000a3";

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const FALLBACK: &str = "public, max-age=3600";

/// Store `bytes` as the original of a `Media` row with this token, type and recorded size,
/// as an upload leaves it. Returns the row's id.
async fn seed(
    state: &AppState,
    store: &Arc<dyn RhypeStore>,
    token: &str,
    mime: &str,
    (width, height): (u32, u32),
    bytes: Vec<u8>,
) -> ObjectId {
    let blob_key = format!("media/{token}");
    state
        .blobs
        .put(&BlobKey(blob_key.clone()), bytes)
        .await
        .expect("store the original");
    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("uuid".to_owned(), Value::String(token.to_owned()));
    f.insert("slug".to_owned(), Value::String(token.to_owned()));
    f.insert("blob_key".to_owned(), Value::String(blob_key));
    f.insert("mime_type".to_owned(), Value::String(mime.to_owned()));
    f.insert("width".to_owned(), Value::U32(width));
    f.insert("height".to_owned(), Value::U32(height));
    store
        .create(&TypeName::from(MEDIA_TYPE), f)
        .await
        .expect("seed media row")
}

fn header<'a>(headers: &'a HeaderMap, name: &header::HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The pixel size an encoded image declares.
fn size_of(bytes: &[u8]) -> (usize, usize) {
    let size = imagesize::blob_size(bytes).expect("a readable image");
    (size.width, size.height)
}

async fn variant_stored(state: &AppState, token: &str, width: u32) -> bool {
    state
        .blobs
        .exists(&BlobKey(media_variant_key(token, width)))
        .await
        .expect("blob exists check")
}

/// The case this exists for: a listing shows a photo at 150 px, and a high-density screen
/// asks for the 320 px variant. It is tens of kilobytes where the original is megabytes.
#[tokio::test]
async fn a_listing_thumbnail_is_served_at_tens_of_kilobytes_not_megabytes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let original = photo_jpeg(3000, 3750);
    let original_len = original.len();
    seed(&state, &store, PHOTO, "image/jpeg", (3000, 3750), original).await;

    // Nothing stored yet: the first request makes the variants and serves the one asked for.
    assert!(!variant_stored(&state, PHOTO, 320).await);
    let (status, headers, body) = fetch(&state, &format!("/media/{PHOTO}.320w")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, &header::CONTENT_TYPE), Some("image/jpeg"));
    assert_eq!(header(&headers, &header::CACHE_CONTROL), Some(IMMUTABLE));
    assert_eq!(
        size_of(&body),
        (320, 400),
        "the original's shape, 320 px wide"
    );
    assert!(
        body.len() < 60_000 && original_len > 1_000_000,
        "variant {} bytes vs original {original_len}",
        body.len()
    );

    // Every width below the original's was made in that one run and is now stored.
    for width in [320, 640, 1024, 1600] {
        assert!(
            variant_stored(&state, PHOTO, width).await,
            "{width}w stored"
        );
    }
    // The next request is served from the store: the same bytes.
    let (status, _, again) = fetch(&state, &format!("/media/{PHOTO}.320w")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again, body);
}

/// Each width on the ladder below the original's is its own variant; a width at or above the
/// original's answers the original (briefly cached, as there is no such variant); a width off
/// the ladder, a non-canonical spelling, or an unknown item is the not-found page.
#[tokio::test]
async fn the_ladder_widths_are_served_and_every_other_width_is_not() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let original = photo_jpeg(1200, 800);
    seed(
        &state,
        &store,
        PHOTO,
        "image/jpeg",
        (1200, 800),
        original.clone(),
    )
    .await;

    for (width, height) in [(320, 213), (640, 427), (1024, 683)] {
        let (status, headers, body) = fetch(&state, &format!("/media/{PHOTO}.{width}w")).await;
        assert_eq!(status, StatusCode::OK, "{width}w");
        assert_eq!(header(&headers, &header::CACHE_CONTROL), Some(IMMUTABLE));
        assert_eq!(size_of(&body), (width, height), "{width}w");
    }

    let (status, headers, body) = fetch(&state, &format!("/media/{PHOTO}.1600w")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, &header::CACHE_CONTROL), Some(FALLBACK));
    assert_eq!(body, original, "no 1600 px variant of a 1200 px original");

    for path in [
        format!("/media/{PHOTO}.300w"),
        format!("/media/{PHOTO}.0320w"),
        format!("/media/{PHOTO}.320"),
        format!("/media/{PHOTO}.w"),
        format!("/media/{OTHER}.320w"),
    ] {
        let (status, headers, _) = fetch(&state, &path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(
            header(&headers, &header::CACHE_CONTROL).is_none_or(|cc| !cc.contains("immutable")),
            "{path}: {headers:?}"
        );
    }
}

/// A GIF is never resized, and an original that does not decode is marked so it is never
/// tried again; both answer a variant request with the original under the short cache.
#[tokio::test]
async fn an_item_core_does_not_resize_answers_with_its_original() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let gif = b"GIF89a not decoded, never resized".to_vec();
    seed(
        &state,
        &store,
        PHOTO,
        "image/gif",
        (2000, 1000),
        gif.clone(),
    )
    .await;
    let corrupt = b"\xFF\xD8\xFF\xE0 a JPEG that ends here".to_vec();
    let id = seed(
        &state,
        &store,
        OTHER,
        "image/jpeg",
        (2000, 1000),
        corrupt.clone(),
    )
    .await;

    for (token, bytes) in [(PHOTO, gif), (OTHER, corrupt)] {
        let (status, headers, body) = fetch(&state, &format!("/media/{token}.640w")).await;
        assert_eq!(status, StatusCode::OK, "{token}");
        assert_eq!(header(&headers, &header::CACHE_CONTROL), Some(FALLBACK));
        assert_eq!(body, bytes, "{token}");
        assert!(!variant_stored(&state, token, 640).await, "{token}");
    }
    let row = store
        .get(&TypeName::from(MEDIA_TYPE), id)
        .await
        .expect("row");
    assert!(
        matches!(row.get("meta"), Some(Value::Json(m)) if m[MEDIA_META_NO_VARIANTS] == true),
        "the undecodable original is marked: {row:?}"
    );
}

/// An upload from before sizes were read upright recorded a sideways photo's raw size. The
/// variant run reads the original's EXIF orientation, records the upright size, and makes
/// upright variants.
#[tokio::test]
async fn a_run_records_a_sideways_originals_upright_size() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    // Stored 1200×800, displayed rotated a quarter turn (EXIF orientation 6): 800×1200.
    let sideways = jpeg(&photo(1200, 800), Some(exif_with_orientation(6)), None);
    let id = seed(&state, &store, PHOTO, "image/jpeg", (1200, 800), sideways).await;

    let (status, _, body) = fetch(&state, &format!("/media/{PHOTO}.320w")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(size_of(&body), (320, 480), "an upright variant");
    let row = store
        .get(&TypeName::from(MEDIA_TYPE), id)
        .await
        .expect("row");
    assert_eq!(row.get("width"), Some(&Value::U32(800)));
    assert_eq!(row.get("height"), Some(&Value::U32(1200)));
    // 1024 is below the upright width no more: only 320 and 640 exist.
    assert!(variant_stored(&state, PHOTO, 640).await);
    assert!(!variant_stored(&state, PHOTO, 1024).await);
}

/// The backfill: media stored before variants existed gets them from the startup sweep,
/// without anyone asking for them; items that can't have any are counted, not retried.
#[tokio::test]
async fn the_startup_sweep_backfills_existing_media() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed(
        &state,
        &store,
        PHOTO,
        "image/jpeg",
        (2000, 1500),
        photo_jpeg(2000, 1500),
    )
    .await;
    seed(
        &state,
        &store,
        OTHER,
        "image/gif",
        (2000, 1500),
        b"GIF89a".to_vec(),
    )
    .await;
    seed(
        &state,
        &store,
        THIRD,
        "image/jpeg",
        (200, 150),
        photo_jpeg(200, 150),
    )
    .await;

    let report = state.media_variants.sweep().await;
    assert_eq!(
        report,
        SweepReport {
            items: 3,
            with_variants: 1,
            without_variants: 2,
            failed: 0
        }
    );
    for width in [320, 640, 1024, 1600] {
        assert!(variant_stored(&state, PHOTO, width).await, "{width}w");
    }
    assert!(
        !variant_stored(&state, THIRD, 320).await,
        "too small to resize"
    );

    // The next boot's sweep finds everything in place and makes nothing.
    let before = std::fs::metadata(tmp.path().join("blobs").join(media_variant_key(PHOTO, 320)))
        .and_then(|m| m.modified())
        .expect("variant file");
    assert_eq!(state.media_variants.sweep().await, report);
    let after = std::fs::metadata(tmp.path().join("blobs").join(media_variant_key(PHOTO, 320)))
        .and_then(|m| m.modified())
        .expect("variant file");
    assert_eq!(before, after, "a stored variant is not made again");
}

/// A visitor who closes the connection while their variant is being made must not cancel the
/// run, or free its decode slot while the decode goes on: otherwise each reconnect would
/// start another decode beside the last, unbounded. The run carries on, holding its slot,
/// and the next request joins it or finds its variants stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caller_that_goes_away_neither_cancels_nor_duplicates_the_run() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed(
        &state,
        &store,
        PHOTO,
        "image/jpeg",
        (4000, 5000),
        photo_jpeg(4000, 5000),
    )
    .await;
    let variants = state.media_variants.clone();

    let caller = {
        let variants = variants.clone();
        tokio::spawn(async move { variants.ensure(PHOTO).await })
    };
    // Wait for the run to take its slot, then drop the caller mid-run.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while variants.free_run_slots() == MAX_CONCURRENT_RUNS {
        assert!(
            std::time::Instant::now() < deadline,
            "the run never started"
        );
        tokio::task::yield_now().await;
    }
    caller.abort();
    let _ = caller.await;

    // Still decoding (its slot taken) or already done (its variants stored), never a slot
    // freed under a decode that is still running.
    let stored = variant_stored(&state, PHOTO, 320).await;
    assert!(
        variants.free_run_slots() == MAX_CONCURRENT_RUNS - 1 || stored,
        "the slot was freed while the decode went on"
    );
    assert_eq!(
        variants.ensure(PHOTO).await.expect("ensure"),
        Ensured::Stored(vec![320, 640, 1024, 1600])
    );
    assert_eq!(variants.free_run_slots(), MAX_CONCURRENT_RUNS);
}
