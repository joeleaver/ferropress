//! Responsive variants from the admin side: an upload starts making its variants (and records
//! the photo's upright size), and a delete removes them with the original.

use ferropress_core::ports::BlobKey;
use ferropress_core::{MEDIA_TYPE, media_variant_key};
use ferropress_imaging::fixtures::{exif_with_orientation, jpeg, photo};

use super::media::multipart_image;
use super::media_library::cookie_for;
use super::*;
use crate::media::Ensured;

/// Upload `bytes` as a JPEG through the real route; return (media id, uuid).
async fn upload_jpeg(state: &AppState, cookie: &str, bytes: &[u8]) -> (u64, String) {
    let (ct, body) = multipart_image("photo.jpg", "image/jpeg", bytes, "a photo");
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = to_json(resp).await;
    let uuid = json["url"]
        .as_str()
        .unwrap()
        .trim_start_matches("/media/")
        .to_owned();
    (json["id"].as_u64().unwrap(), uuid)
}

async fn stored(state: &AppState, uuid: &str, width: u32) -> bool {
    state
        .blobs
        .exists(&BlobKey(media_variant_key(uuid, width)))
        .await
        .unwrap()
}

#[tokio::test]
async fn an_upload_makes_its_variants_and_a_delete_removes_them() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "aya", "passwordpassword", "author").await;
    let cookie = cookie_for(&state, "aya").await;

    // A phone photo stored landscape and shown portrait (EXIF orientation 6).
    let sideways = jpeg(&photo(1200, 800), Some(exif_with_orientation(6)), None);
    let (id, uuid) = upload_jpeg(&state, &cookie, &sideways).await;

    // The row records the size the photo is shown at, which the `srcset` widths count on.
    let row = store
        .get(&TypeName::from(MEDIA_TYPE), ObjectId(id))
        .await
        .unwrap();
    assert_eq!(row.get("width"), Some(&Value::U32(800)));
    assert_eq!(row.get("height"), Some(&Value::U32(1200)));

    // The upload started a background run; joining it (single-flight) waits for it to end.
    assert_eq!(
        state.media_variants.ensure(&uuid).await.unwrap(),
        Ensured::Stored(vec![320, 640])
    );
    assert!(stored(&state, &uuid, 320).await && stored(&state, &uuid, 640).await);

    let (st, _) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/media/{id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert!(
        !stored(&state, &uuid, 320).await && !stored(&state, &uuid, 640).await,
        "a deleted item's variants go with it"
    );
}
