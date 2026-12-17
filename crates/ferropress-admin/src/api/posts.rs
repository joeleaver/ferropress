//! Posts: the list/editor DTOs and their fetch helpers (mirrors
//! `ferropress-http/src/admin/posts/`).

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::FeaturedMedia;
use super::{ApiError, NETWORK_ERROR, SaveError, classify, send_save};

/// One term (category/tag) assigned to a post, resolved for the editor: the
/// assignment panel's current-selection seed AND the chip/checklist label — mirrors
/// `ferropress-http::admin::posts::TermRefDto`. `taxonomy` is the owning taxonomy's
/// KEY, so a pooled `PostDetail.terms` (all taxonomies together, matching how the
/// server stores membership) can be split back out per-panel client-side.
#[derive(Clone, PartialEq, Deserialize)]
pub struct TermRefDto {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub taxonomy: String,
}

/// An inline new-tag request riding a post save/create (WP's "add new tag" box):
/// create-or-reuse a root term in a FLAT taxonomy and assign it. Mirrors
/// `ferropress-http::admin::posts::NewTermRequest`. Tags-only server-side (a
/// hierarchical taxonomy 400s) — see the ADMIN+AUTH pinned design.
#[derive(Serialize)]
pub struct NewTermRequest {
    /// The FLAT taxonomy's key (e.g. `"tag"`).
    pub taxonomy: String,
    pub name: String,
}

/// One row of `GET /admin/api/posts`.
#[derive(Clone, PartialEq, Deserialize)]
pub struct PostSummary {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub status: String,
    /// Last-touched instant, epoch millis (or `None`).
    #[serde(default)]
    pub updated_at: Option<i64>,
    /// The featured image, for the galley-row thumbnail.
    #[serde(default)]
    pub featured_media: Option<FeaturedMedia>,
    /// The author's name (display name, else username); `None` for an entry
    /// with no author (CLI-seeded or legacy).
    #[serde(default)]
    pub author: Option<String>,
    /// The publish date as a wall-clock in the site's time zone
    /// (`YYYY-MM-DDTHH:MM:SS`): when it went out, or when a scheduled one will.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// When it was moved to the trash (epoch millis); `None` unless it is there.
    #[serde(default)]
    pub trashed_at: Option<i64>,
}

/// `GET /admin/api/posts/{id}` — a post with its body, for the editor to load.
#[derive(Deserialize)]
pub struct PostDetail {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub status: String,
    /// The canonical Ferropress `BlockTree` JSON (the bridge converts it editor-side).
    #[serde(default)]
    pub block_tree: serde_json::Value,
    /// The hand-written summary listings and feeds show (empty: none).
    #[serde(default)]
    pub excerpt: String,
    /// Whether it takes new comments. A server from before the setting sends none: open.
    #[serde(default = "super::comments_open_default")]
    pub comments_open: bool,
    /// The root-relative public path (`/slug`).
    #[serde(default)]
    pub permalink: String,
    /// When it was last saved (epoch millis).
    #[serde(default)]
    pub updated_at: Option<i64>,
    /// The featured image, shown in the editor's featured-image control.
    #[serde(default)]
    pub featured_media: Option<FeaturedMedia>,
    /// The post's currently assigned terms, pooled across every taxonomy (mirrors
    /// how the server stores membership) — the assignment panels' initial seed.
    #[serde(default)]
    pub terms: Vec<TermRefDto>,
    /// The publish date as a wall-clock in the site's time zone
    /// (`YYYY-MM-DDTHH:MM:SS`), or `None` when the entry has none.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// The site time zone `publish_date` is in.
    #[serde(default)]
    pub timezone: String,
}

/// `PUT /admin/api/posts/{id}` body.
#[derive(Serialize)]
pub struct SaveRequest {
    pub title: String,
    pub slug: String,
    pub status: String,
    pub block_tree: serde_json::Value,
    /// The featured image's Media id, or `None` to clear it.
    pub featured_media: Option<u64>,
    /// Desired term memberships (term ids), SF1 "dirty-send" — build this with
    /// [`dirty_terms`]. `None` = LEAVE UNCHANGED (an absent/unchanged field must
    /// never clear a post's categories/tags); `Some(v)` set-reconciles the
    /// membership to exactly `v` (plus any `new_terms`); `Some([])` is the
    /// deliberate "clear everything" signal. Mirrors
    /// `ferropress-http::admin::posts::SaveRequest::terms` exactly.
    pub terms: Option<Vec<u64>>,
    /// Inline new tags to create-or-reuse and assign, ADDITIVE on top of `terms` (or
    /// the current membership when `terms` is `None`). Flat taxonomies only.
    pub new_terms: Option<Vec<NewTermRequest>>,
    /// The publish date to set (see [`super::DateSend`]); left out of the body when
    /// the author didn't touch the date, so the stored one is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publish_date: super::DateSend,
    /// The excerpt: `Some("")` clears it; `None` leaves the stored one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    /// Open (`true`) or close (`false`) comments on it; `None` leaves the setting as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments_open: Option<bool>,
}

/// `POST /admin/api/posts` body — create a new post. Same shape as [`SaveRequest`]
/// (the server derives the rest: `uuid`, `plaintext`, timestamps, `author`).
#[derive(Serialize)]
pub struct CreateRequest {
    pub title: String,
    pub slug: String,
    pub status: String,
    pub block_tree: serde_json::Value,
    /// An optional featured image (Media id) for the new post.
    pub featured_media: Option<u64>,
    /// Initial term memberships (term ids). Same contract as [`SaveRequest::terms`];
    /// on create, `None` simply means "no terms".
    pub terms: Option<Vec<u64>>,
    /// Inline new tags to create-or-reuse and assign (see [`NewTermRequest`]).
    pub new_terms: Option<Vec<NewTermRequest>>,
    /// The publish date to set (see [`super::DateSend`]); left out of the body when
    /// the author didn't touch the date, so the stored one is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publish_date: super::DateSend,
    /// The excerpt: `Some("")` clears it; `None` leaves the stored one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    /// Open (`true`) or close (`false`) comments on it; `None` leaves the setting as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments_open: Option<bool>,
}

/// `PUT /admin/api/posts/{id}` response (SF4): the AUTHORITATIVE terms after the
/// save's reconcile — an inline-created tag comes back with its real id, so the
/// editor re-seeds its assignment panel from this rather than trusting what it sent.
/// Mirrors `ferropress-http::admin::posts::SaveResponse`.
#[derive(Deserialize)]
pub struct PostSaveResponse {
    pub id: u64,
    /// The slug the post was saved under (the server derives one from the title
    /// when the editor sends an empty slug), so the editor shows what was stored.
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub terms: Vec<TermRefDto>,
    /// The status stored: a publish dated in the future comes back `scheduled`.
    #[serde(default)]
    pub status: String,
    /// The publish date as a wall-clock in the site's time zone
    /// (`YYYY-MM-DDTHH:MM:SS`), or `None` when the entry has none.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// The site time zone `publish_date` is in.
    #[serde(default)]
    pub timezone: String,
    /// The root-relative public path it is (or will be) served at.
    #[serde(default)]
    pub permalink: String,
    /// When the server stored this save (epoch millis): what the editor's
    /// "Saved …" reads. A create answers it as `created_at`.
    #[serde(default, alias = "created_at")]
    pub updated_at: Option<i64>,
}

/// `POST /admin/api/posts` response (SF4): the newly assigned id + the AUTHORITATIVE
/// terms after the create's reconcile. See [`CreateResponse`] for why this is NOT the
/// shared page-create shape.
#[derive(Deserialize)]
pub struct PostCreateResponse {
    pub id: u64,
    /// The slug the post was saved under (the server derives one from the title
    /// when the editor sends an empty slug), so the editor shows what was stored.
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub terms: Vec<TermRefDto>,
    /// The status stored: a publish dated in the future comes back `scheduled`.
    #[serde(default)]
    pub status: String,
    /// The publish date as a wall-clock in the site's time zone
    /// (`YYYY-MM-DDTHH:MM:SS`), or `None` when the entry has none.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// The site time zone `publish_date` is in.
    #[serde(default)]
    pub timezone: String,
    /// The root-relative public path it is (or will be) served at.
    #[serde(default)]
    pub permalink: String,
    /// When the server stored this save (epoch millis): what the editor's
    /// "Saved …" reads. A create answers it as `created_at`.
    #[serde(default, alias = "created_at")]
    pub updated_at: Option<i64>,
}

/// `GET /admin/api/posts` — every non-trashed post, most-recently-touched first.
pub async fn list_posts() -> Result<Vec<PostSummary>, ApiError> {
    let resp = Request::get("/admin/api/posts")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<PostSummary>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/posts/{id}` — one post with its body.
pub async fn get_post(id: u64) -> Result<PostDetail, ApiError> {
    let resp = Request::get(&format!("/admin/api/posts/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<PostDetail>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/posts/{id}` — persist an edit; returns the AUTHORITATIVE post
/// (SF4) the editor's assignment panel re-seeds from, and the stored slug. On
/// failure the server's message and the field it names (e.g. a 409 slug clash, a
/// 400 bad status transition) come back as a [`SaveError::Rejected`]; a 401 routes
/// back to login.
pub async fn save_post(id: u64, body: &SaveRequest) -> Result<PostSaveResponse, SaveError> {
    send_save(Request::put(&format!("/admin/api/posts/{id}")), body).await
}

/// `POST /admin/api/posts` — create a new post; returns its new id, the
/// AUTHORITATIVE terms (SF4) and the stored slug. Failures as [`save_post`].
pub async fn create_post(body: &CreateRequest) -> Result<PostCreateResponse, SaveError> {
    send_save(Request::post("/admin/api/posts"), body).await
}

// ── request-shaping helpers ─────────────────────────────────────────────────────

/// The `SaveRequest`/`CreateRequest::terms` value to SEND (SF1 "dirty-send"): `None`
/// when `current` is UNCHANGED from `snapshot` (order-independent — a taxonomy panel
/// re-tick in a different order is not a change), `Some(current)` otherwise. An
/// untouched taxonomy panel must therefore never clear or touch a post's category/tag
/// membership on a body-only save, and every such save stays off the server's
/// process-global `taxonomy_lock` (`ferropress-http`'s `admin/posts/`). `Some(vec![])` is
/// returned — deliberately, not folded into `None` — exactly when `current` is empty
/// but `snapshot` was not: that is the explicit "clear everything" signal, distinct
/// from "the panel was never touched". `new_terms` is unaffected by this helper: it
/// stays additive and race-safe even when `terms` itself is sent as `None`.
pub fn dirty_terms(current: &[u64], snapshot: &[u64]) -> Option<Vec<u64>> {
    let mut c = current.to_vec();
    let mut s = snapshot.to_vec();
    c.sort_unstable();
    s.sort_unstable();
    if c == s { None } else { Some(current.to_vec()) }
}

#[cfg(test)]
mod tests {
    use super::{SaveRequest, dirty_terms};

    fn save_body(publish_date: super::super::DateSend) -> serde_json::Value {
        save_body_with(publish_date, None)
    }

    fn save_body_with(
        publish_date: super::super::DateSend,
        excerpt: Option<String>,
    ) -> serde_json::Value {
        serde_json::to_value(SaveRequest {
            title: "t".to_owned(),
            slug: "s".to_owned(),
            status: "published".to_owned(),
            block_tree: serde_json::json!({}),
            featured_media: None,
            terms: None,
            new_terms: None,
            publish_date,
            excerpt,
            comments_open: None,
        })
        .expect("serialize")
    }

    #[test]
    fn the_comment_setting_is_sent_when_set_and_left_out_otherwise() {
        assert!(save_body(None).get("comments_open").is_none());
        let closed = serde_json::to_value(SaveRequest {
            title: "t".to_owned(),
            slug: "s".to_owned(),
            status: "published".to_owned(),
            block_tree: serde_json::json!({}),
            featured_media: None,
            terms: None,
            new_terms: None,
            publish_date: None,
            excerpt: None,
            comments_open: Some(false),
        })
        .expect("serialize");
        assert_eq!(closed["comments_open"], false);
    }

    #[test]
    fn a_detail_without_the_setting_is_open() {
        let json = serde_json::json!({ "id": 1, "title": "t", "slug": "s", "status": "draft" });
        let detail: super::PostDetail = serde_json::from_value(json).expect("decodes");
        assert!(detail.comments_open);
        let closed: super::PostDetail =
            serde_json::from_value(serde_json::json!({ "id": 1, "comments_open": false }))
                .expect("decodes");
        assert!(!closed.comments_open);
    }

    #[test]
    fn an_excerpt_is_sent_as_given_and_none_keeps_the_stored_one() {
        assert!(save_body(None).get("excerpt").is_none());
        assert_eq!(save_body_with(None, Some(String::new()))["excerpt"], "");
        assert_eq!(
            save_body_with(None, Some("A summary".to_owned()))["excerpt"],
            "A summary"
        );
    }

    #[test]
    fn an_untouched_date_is_left_out_so_the_stored_one_is_kept() {
        let body = save_body(None);
        assert!(body.get("publish_date").is_none(), "{body}");
    }

    #[test]
    fn publish_immediately_sends_null_and_a_chosen_date_sends_the_wall_clock() {
        assert_eq!(
            save_body(Some(None))["publish_date"],
            serde_json::Value::Null
        );
        assert!(save_body(Some(None)).get("publish_date").is_some());
        assert_eq!(
            save_body(Some(Some("2027-03-04T05:06".to_owned())))["publish_date"],
            "2027-03-04T05:06"
        );
    }

    #[test]
    fn dirty_terms_unchanged_sends_none_regardless_of_order() {
        assert_eq!(dirty_terms(&[1, 2, 3], &[3, 2, 1]), None);
        assert_eq!(dirty_terms(&[], &[]), None);
        assert_eq!(dirty_terms(&[5], &[5]), None);
    }

    #[test]
    fn dirty_terms_changed_sends_the_current_selection_verbatim() {
        // Sent unsorted/as-is — the server doesn't care about order, and the
        // client's own selection order (e.g. checklist DFS order) is preserved.
        assert_eq!(dirty_terms(&[2, 1], &[1]), Some(vec![2, 1]));
    }

    #[test]
    fn dirty_terms_clearing_everything_is_some_empty_not_none() {
        // The deliberate "clear" signal must survive dirty-send — collapsing it to
        // `None` would silently leave the old membership in place.
        assert_eq!(dirty_terms(&[], &[1, 2]), Some(vec![]));
    }

    #[test]
    fn dirty_terms_newly_assigning_from_empty() {
        assert_eq!(dirty_terms(&[1, 2], &[]), Some(vec![1, 2]));
    }
}
