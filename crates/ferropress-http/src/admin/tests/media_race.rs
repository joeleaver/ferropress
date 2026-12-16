//! A save that starts using an image, and a delete of that image, raced deterministically
//! for every kind of use the admin writes (`crate::admin::media_holders`): a
//! [`RacingStore`] runs one of them at the exact point inside the other where the old
//! check-then-delete let both through.
//!
//! * **The use lands first:** the delete has run its usage scan and found nothing, and
//!   the save commits just before the delete reaches the store. The store refuses the
//!   delete (a `@on_delete(deny)` link, or the usage index), and the answer is the 409
//!   naming the use.
//! * **The delete lands first:** the save has checked the image exists, and the image is
//!   deleted just before the save commits. The save's commit fails, it reads again, and
//!   it is refused with a 400 on the field that named the image; nothing of it is kept.

use ferropress_core::id_fence::delete_retiring_id;
use ferropress_render_form::{
    ControlKind, Field, FormSchema, FormSection, PluginCatalog, PluginDescriptor,
};

use super::media_library::{cookie_for, upload};
use super::racing_store::{RacingStore, Trigger};
use super::*;

/// Every kind of use the admin writes.
#[derive(Debug, Clone, Copy)]
enum Use {
    /// An image block in a post's body.
    Inline,
    /// A plugin's custom block naming it under `fp_media`.
    Block,
    /// A post's featured image (a typed link).
    Featured,
    /// The site logo.
    Logo,
    /// A plugin setting's `MediaPicker`.
    PluginPicker,
    /// A plugin setting's `EntityRef { entity: "media" }`.
    PluginEntityRef,
    /// A widget's `MediaPicker`.
    Widget,
    /// An image block in a page's body.
    PageInline,
    /// A page's featured image.
    PageFeatured,
    /// A page created with a featured image.
    PageCreated,
}

const ALL: [Use; 10] = [
    Use::Inline,
    Use::Block,
    Use::Featured,
    Use::Logo,
    Use::PluginPicker,
    Use::PluginEntityRef,
    Use::Widget,
    Use::PageInline,
    Use::PageFeatured,
    Use::PageCreated,
];

/// The slug of the page [`Use::PageCreated`] creates.
const CREATED: &str = "fresh";

impl Use {
    /// The `kind` the media detail's usage list names it by.
    fn kind(self) -> &'static str {
        match self {
            Use::Inline | Use::PageInline => "inline",
            Use::Block => "block",
            Use::Featured | Use::PageFeatured | Use::PageCreated => "featured",
            Use::Logo | Use::PluginPicker | Use::PluginEntityRef => "setting",
            Use::Widget => "widget",
        }
    }

    /// The request field a refusal names.
    fn field(self) -> &'static str {
        match self {
            Use::Inline | Use::Block | Use::PageInline => "block_tree",
            Use::Featured | Use::PageFeatured | Use::PageCreated => "featured_media",
            Use::Logo => "site.logo",
            Use::PluginPicker => "badge",
            Use::PluginEntityRef => "poster",
            Use::Widget => "config",
        }
    }

    /// Where a delete-first race runs the delete: just before the save's first link of
    /// the typed relation, or its first transaction (the one carrying its usage set).
    fn commit_point(self) -> Trigger {
        match self {
            Use::Featured | Use::PageFeatured | Use::PageCreated => Trigger::Link("featured_media"),
            _ => Trigger::Transaction,
        }
    }

    /// Put image `id` (token `uuid`) to this use, through the API.
    async fn apply(
        self,
        site: &Fixture,
        state: &AppState,
        id: u64,
        uuid: &str,
    ) -> (StatusCode, serde_json::Value) {
        let cookie = site.cookie.as_str();
        let save_post = |extra: serde_json::Value| {
            let body = post_save_body("racer", extra);
            let uri = format!("/admin/api/posts/{}", site.post.0);
            async move { do_json(state, "PUT", &uri, cookie, Some(body)).await }
        };
        let page = |extra: serde_json::Value| {
            let mut body = serde_json::json!({
                "title": "Racer page",
                "slug": "racer-page",
                "status": "draft",
                "block_tree": one_paragraph("body"),
            });
            for (k, v) in extra.as_object().unwrap() {
                body[k] = v.clone();
            }
            body
        };
        match self {
            Use::PageInline | Use::PageFeatured => {
                let extra = if matches!(self, Use::PageInline) {
                    serde_json::json!({ "block_tree": tree(image_block(uuid)) })
                } else {
                    serde_json::json!({ "featured_media": id })
                };
                let uri = format!("/admin/api/pages/{}", site.page);
                do_json(state, "PUT", &uri, cookie, Some(page(extra))).await
            }
            Use::PageCreated => {
                let mut body = page(serde_json::json!({ "featured_media": id }));
                body["slug"] = serde_json::json!(CREATED);
                do_json(state, "POST", "/admin/api/pages", cookie, Some(body)).await
            }
            Use::Inline => {
                save_post(serde_json::json!({ "block_tree": tree(image_block(uuid)) })).await
            }
            Use::Block => {
                save_post(serde_json::json!({ "block_tree": tree(custom_block(uuid)) })).await
            }
            Use::Featured => save_post(serde_json::json!({ "featured_media": id })).await,
            Use::Logo => {
                let values = serde_json::json!({ "values": { "site.logo": id } });
                do_json(state, "PUT", "/admin/api/settings", cookie, Some(values)).await
            }
            Use::PluginPicker => {
                do_put_plugin_settings(state, "badges", cookie, serde_json::json!({ "badge": id }))
                    .await
            }
            Use::PluginEntityRef => {
                do_put_plugin_settings(state, "badges", cookie, serde_json::json!({ "poster": id }))
                    .await
            }
            Use::Widget => {
                let config = serde_json::json!({ "media": id });
                create_widget(state, cookie, "sidebar", "image", None, Some(config)).await
            }
        }
    }

    /// Whether the use is in place now (read through the API, never the scan alone).
    async fn in_place(self, site: &Fixture, id: u64, uuid: &str) -> bool {
        let state = &site.state;
        match self {
            Use::Inline | Use::Block | Use::Featured => {
                let uri = format!("/admin/api/posts/{}", site.post.0);
                let (_, post) = do_json(state, "GET", &uri, &site.cookie, None).await;
                match self {
                    Use::Featured => post["featured_media"]["id"].as_u64() == Some(id),
                    _ => post["block_tree"].to_string().contains(uuid),
                }
            }
            Use::Logo => {
                let (_, s) = do_json(state, "GET", "/admin/api/settings", &site.cookie, None).await;
                s["values"]["site.logo"].as_u64() == Some(id)
            }
            Use::PluginPicker | Use::PluginEntityRef => {
                let uri = "/admin/api/plugins/badges/settings";
                let (_, s) = do_json(state, "GET", uri, &site.cookie, None).await;
                let key = if matches!(self, Use::PluginPicker) {
                    "badge"
                } else {
                    "poster"
                };
                s["values"][key].as_u64() == Some(id)
            }
            Use::Widget => {
                let (_, w) = do_json(state, "GET", "/admin/api/widgets", &site.cookie, None).await;
                w.to_string().contains(&format!("\"media\":{id}"))
            }
            Use::PageInline | Use::PageFeatured => {
                let uri = format!("/admin/api/pages/{}", site.page);
                let (_, page) = do_json(state, "GET", &uri, &site.cookie, None).await;
                match self {
                    Use::PageFeatured => page["featured_media"]["id"].as_u64() == Some(id),
                    _ => page["block_tree"].to_string().contains(uuid),
                }
            }
            Use::PageCreated => {
                let pages = site.store.scan(&TypeName::from(PAGE_TYPE)).await.unwrap();
                pages
                    .iter()
                    .any(|p| p.fields.get("slug") == Some(&Value::String(CREATED.to_owned())))
            }
        }
    }
}

fn tree(block: Block) -> serde_json::Value {
    BlockTree::from_blocks(vec![block])
        .to_json_value()
        .expect("tree json")
}

fn image_block(uuid: &str) -> Block {
    Block {
        uid: "01J0000000000000000000IMGE".to_owned(),
        kind: BlockKind::image(uuid.to_owned(), "a picture".to_owned()),
        children: Vec::new(),
        style: None,
    }
}

fn custom_block(uuid: &str) -> Block {
    Block {
        uid: "01J0000000000000000000CUST".to_owned(),
        kind: BlockKind::Custom {
            plugin: "decks".to_owned(),
            name: "slides".to_owned(),
            data: serde_json::json!({ "slides": [{ "title": "One", "fp_media": uuid }] }),
        },
        children: Vec::new(),
        style: None,
    }
}

/// A plugin whose settings form picks media twice: a `MediaPicker` (`badge`) and an
/// `EntityRef` to media (`poster`).
pub(super) struct BadgeCatalog;

fn media_field(key: &str, label: &str, widget: ControlKind) -> Field {
    Field {
        key: key.to_owned(),
        label: label.to_owned(),
        help: None,
        default: serde_json::Value::Null,
        widget,
        visible_when: None,
    }
}

impl PluginCatalog for BadgeCatalog {
    fn plugins(&self) -> Vec<PluginDescriptor> {
        vec![PluginDescriptor {
            id: "badges".to_owned(),
            name: "Badges".to_owned(),
            has_settings: true,
        }]
    }

    fn settings_schema(&self, id: &str) -> Option<FormSchema> {
        (id == "badges").then(|| FormSchema {
            sections: vec![FormSection {
                id: "look".to_owned(),
                title: "Look".to_owned(),
                help: None,
                fields: vec![
                    media_field("badge", "Badge image", ControlKind::MediaPicker),
                    media_field(
                        "poster",
                        "Poster",
                        ControlKind::EntityRef {
                            entity: "media".to_owned(),
                        },
                    ),
                ],
            }],
        })
    }
}

/// A site with an administrator, the badges plugin and one post to put images in.
struct Fixture {
    _tmp: tempfile::TempDir,
    store: Arc<dyn RhypeStore>,
    state: AppState,
    cookie: String,
    post: ObjectId,
    page: u64,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let state = state.with_plugin_catalog(Arc::new(BadgeCatalog));
    seed_user(&store, "ada", "passwordpassword", "administrator").await;
    let cookie = cookie_for(&state, "ada").await;
    let post = seed_post(&store, "racer", Status::Draft).await;
    let page = create_page(&state, &cookie, "racer-page", None, "draft").await;
    Fixture {
        _tmp: tmp,
        store,
        state,
        cookie,
        post,
        page,
    }
}

/// `site`'s state, its store wrapped in a [`RacingStore`] running `interloper` at `trigger`.
fn racing(
    site: &Fixture,
    trigger: Trigger,
    interloper: super::racing_store::Interloper,
) -> (AppState, Arc<RacingStore>) {
    let racing = Arc::new(RacingStore::new(site.store.clone(), trigger, interloper));
    let mut state = site.state.clone();
    state.store = racing.clone();
    (state, racing)
}

/// The use commits after the delete's usage scan and before its store delete: the store
/// refuses the delete, and the 409 names the use, which the library then lists.
#[tokio::test]
async fn a_use_that_lands_before_the_delete_refuses_it() {
    for u in ALL {
        let site = Arc::new(fixture().await);
        let (id, uuid) = upload(&site.state, &site.cookie, "pic.png", "").await;
        let interloper = {
            let (site, uuid) = (Arc::clone(&site), uuid.clone());
            Box::new(move || -> futures_core::future::BoxFuture<'static, ()> {
                Box::pin(async move {
                    let (st, body) = u.apply(&site, &site.state, id, &uuid).await;
                    assert_eq!(st, StatusCode::OK, "{u:?}: the use saves: {body}");
                })
            })
        };
        let (state, race) = racing(&site, Trigger::Delete(MEDIA_TYPE), interloper);

        let uri = format!("/admin/api/media/{id}");
        let (st, body) = do_json(&state, "DELETE", &uri, &site.cookie, None).await;
        assert!(race.fired(), "{u:?}: the use ran inside the delete");
        assert_eq!(st, StatusCode::CONFLICT, "{u:?}: {body}");
        assert!(
            body["error"].as_str().unwrap().contains("still used"),
            "{u:?}: {body}"
        );
        assert!(u.in_place(&site, id, &uuid).await, "{u:?}: the use stands");
        let (st, detail) = do_json(&site.state, "GET", &uri, &site.cookie, None).await;
        assert_eq!(st, StatusCode::OK, "{u:?}: the image stands: {detail}");
        let kinds: Vec<&str> = detail["usage"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, [u.kind()], "{u:?}: {detail}");
    }
}

/// The image is deleted after the save checked it and before the save commits: the save
/// is refused on the field that named it, and nothing of it is kept.
#[tokio::test]
async fn a_delete_that_lands_before_the_use_refuses_the_use() {
    for u in ALL {
        let site = Arc::new(fixture().await);
        let (id, uuid) = upload(&site.state, &site.cookie, "pic.png", "").await;
        let interloper = {
            let store = site.store.clone();
            Box::new(move || -> futures_core::future::BoxFuture<'static, ()> {
                Box::pin(async move {
                    delete_retiring_id(store.as_ref(), &TypeName::from(MEDIA_TYPE), ObjectId(id))
                        .await
                        .expect("nothing uses the image yet");
                })
            })
        };
        let (state, race) = racing(&site, u.commit_point(), interloper);

        let (st, body) = u.apply(&site, &state, id, &uuid).await;
        assert!(race.fired(), "{u:?}: the delete ran inside the save");
        assert_eq!(st, StatusCode::BAD_REQUEST, "{u:?}: {body}");
        assert_eq!(body["field"], u.field(), "{u:?}: {body}");
        assert!(!u.in_place(&site, id, &uuid).await, "{u:?}: nothing kept");
        let usage_sets = site
            .store
            .scan(&TypeName::from(ferropress_core::MEDIA_USAGE_TYPE))
            .await
            .unwrap();
        let listing = site
            .store
            .get_links_many(
                &TypeName::from(ferropress_core::MEDIA_USAGE_TYPE),
                &usage_sets.iter().map(|s| s.id).collect::<Vec<_>>(),
                "media",
            )
            .await
            .unwrap();
        assert!(
            listing.iter().all(|m| !m.contains(&ObjectId(id))),
            "{u:?}: no usage set names the deleted image"
        );
    }
}
