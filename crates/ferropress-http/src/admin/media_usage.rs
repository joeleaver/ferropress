//! Where a `Media` is used — the "attached to" list the media library's detail
//! panel shows, and the guard that refuses to delete media still in use.
//!
//! A media object is reachable from eight places, and each is checked:
//!
//! * a Post's or Page's **featured image** (the `featured_media` to-one relation);
//! * an **image block** inside a Post's or Page's `block_tree` (keyed by the media's
//!   `uuid`, not its id — see [`BlockKind::Image`]);
//! * a plugin's **custom block** inside a `block_tree` that names it under `fp_media`
//!   (`ferropress_core::media_usage::CUSTOM_MEDIA_KEY`);
//! * a Post's or Page's **social image** (`seo.og_image_media_id`);
//! * a User's **avatar** (`avatar_media`);
//! * a **site setting** whose form widget is a `MediaPicker` (the site logo);
//! * a **plugin setting** whose form widget is a `MediaPicker`, or an `EntityRef` to
//!   media;
//! * a **widget** whose kind's config schema has a `MediaPicker` field.
//!
//! Every content entity is checked in every status (draft, scheduled, trash too):
//! a trashed post can be restored, and it would come back with a broken image.
//!
//! ## Why deletion refuses rather than cascading
//!
//! A cascade that dropped a featured-image link would emit no change event, so the
//! regen loop would keep serving the prerendered page with an `<img>` that now 404s;
//! and image blocks, settings and widget configs hold the id or uuid as plain data that
//! no cascade reaches at all. So a use refuses the delete, and the author removes the
//! uses (the list names each one) and then deletes.
//!
//! The refusal is the store's, atomic with every save: the featured image and avatar
//! links are `@on_delete(deny)`, and every other use above is in the media usage index
//! (`ferropress_core::media_usage`, written with each holder by
//! [`super::media_holders`]). This scan is what the library shows, and what a refused
//! delete answers with: [`super::media::service::delete`] runs it first and answers 409
//! while it finds a use, and again when the store refuses a delete it did not foresee.
//!
//! ## What a caller is told
//!
//! The list goes to anyone allowed to manage the media — an Author for their own
//! uploads. An Author's image may be used by another author's post; that post's
//! title (possibly an unpublished draft) is not the Author's to read, so such an
//! entry is returned with `hidden: true`, its id, label and status blanked (a draft
//! or trashed status says something about a post that isn't theirs). The count
//! still tells them why the delete is refused.
//!
//! ## What is not scanned
//!
//! A custom block's media anywhere in its payload other than under `fp_media`: core
//! can't read a plugin's payload, so `fp_media` is the contract for a block that uses
//! media. Theme settings hold no media (no theme setting kind picks one). Anything
//! that names media only by URL (a link or HTML a block holds verbatim) is not a use:
//! the library can't tell it from an external address.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value as JsonValue;

use ferropress_core::media_usage::MediaRefs;
use ferropress_core::query::Edge;
use ferropress_core::value::{Object, ObjectId, TypeName};
use ferropress_core::{Block, BlockKind, BlockTree, PAGE_TYPE, POST_TYPE, USER_TYPE};
use ferropress_render_form::{FormSchema, schema_for_settings};
use ferropress_serve::widget_specs;

use super::media_holders::holds_media;
use super::{AdminError, AuthedUser};
use crate::AppState;
use crate::fields::{json_field, str_field};

/// How a place uses the media.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UseKind {
    /// A post's or page's featured image.
    Featured,
    /// An image block in a post's or page's body.
    Inline,
    /// A plugin's custom block in a post's or page's body (`fp_media`).
    Block,
    /// A post's or page's social image (`seo.og_image_media_id`).
    SocialImage,
    /// A user's avatar.
    Avatar,
    /// A site or plugin setting (a `MediaPicker` field).
    Setting,
    /// A widget's config (a `MediaPicker` field).
    Widget,
}

/// One place that uses the media.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MediaUse {
    pub kind: UseKind,
    /// What holds the reference: `"post"`, `"page"`, `"user"`, `"settings"`,
    /// `"plugin"` or `"widget"`.
    pub entity: &'static str,
    /// The holder's object id (a post, page, user or widget), so the client can
    /// link to it. `None` for settings, and for a hidden entry.
    pub id: Option<u64>,
    /// A human label: the post/page title, the user's name, "Site settings ›
    /// Logo", the plugin and field, or the widget's title. Empty when hidden.
    pub label: String,
    /// The post's/page's status (`draft`, `published`, `trash`…); `None` for other
    /// kinds of use and for a hidden entry.
    pub status: Option<String>,
    /// `true` when the caller may not see this holder (another author's post or
    /// page): `id`, `label` and `status` are blanked and only the fact of the use
    /// remains.
    pub hidden: bool,
}

/// Every place that uses media `id` (whose public token is `uuid`), as `who` may
/// see them. Ordered: posts and pages first (featured before inline, by id), then
/// avatars, settings and widgets.
pub(crate) async fn usage_of(
    state: &AppState,
    who: &AuthedUser,
    id: ObjectId,
    uuid: &str,
) -> Result<Vec<MediaUse>, AdminError> {
    let mut uses = Vec::new();
    for (type_name, entity) in [(POST_TYPE, "post"), (PAGE_TYPE, "page")] {
        content_uses(state, who, type_name, entity, id, uuid, &mut uses).await?;
    }
    avatar_uses(state, id, &mut uses).await?;
    setting_uses(state, id, &mut uses).await?;
    widget_uses(state, id, &mut uses).await?;
    Ok(uses)
}

/// Featured-image and image-block uses across every row of one content type.
async fn content_uses(
    state: &AppState,
    who: &AuthedUser,
    type_name: &str,
    entity: &'static str,
    media: ObjectId,
    uuid: &str,
    out: &mut Vec<MediaUse>,
) -> Result<(), AdminError> {
    let ty = TypeName::from(type_name);
    let rows: Vec<Object> = state.store.scan(&ty).await?;
    let ids: Vec<ObjectId> = rows.iter().map(|o| o.id).collect();
    // One batched link read for every row's featured image (no N+1).
    let featured = state
        .store
        .get_links_many(&ty, &ids, "featured_media")
        .await?;

    for (row, featured) in rows.iter().zip(featured) {
        let body = body_uses(row, uuid);
        let kinds: Vec<UseKind> = [
            featured.contains(&media).then_some(UseKind::Featured),
            body.image.then_some(UseKind::Inline),
            body.custom.then_some(UseKind::Block),
            social_image_is(row, media).then_some(UseKind::SocialImage),
        ]
        .into_iter()
        .flatten()
        .collect();
        if kinds.is_empty() {
            continue;
        }
        // Visibility is only worked out for rows that actually use the media.
        let visible = who.can_edit_others() || {
            let edge = Edge {
                type_name: ty.clone(),
                id: row.id,
                field: "author".to_owned(),
            };
            let author = state.store.get_links(&edge).await?.first().map(|(a, _)| *a);
            who.owns(author)
        };
        for kind in kinds {
            out.push(MediaUse {
                kind,
                entity,
                id: visible.then_some(row.id.0),
                label: if visible {
                    content_label(row)
                } else {
                    String::new()
                },
                status: if visible {
                    str_field(row, "status")
                } else {
                    None
                },
                hidden: !visible,
            });
        }
    }
    Ok(())
}

/// The title of a post/page, or its slug when it has none.
fn content_label(row: &Object) -> String {
    match str_field(row, "title") {
        Some(t) if !t.trim().is_empty() => t,
        _ => str_field(row, "slug").unwrap_or_default(),
    }
}

/// How a content row's body uses one media item.
#[derive(Debug, Default, PartialEq)]
struct BodyUses {
    /// An image block shows it.
    image: bool,
    /// A custom block names it under `fp_media`.
    custom: bool,
}

/// How a content row's `block_tree` uses the media whose token is `uuid`. A tree that
/// fails to parse can't render an image either, so it uses nothing.
fn body_uses(row: &Object, uuid: &str) -> BodyUses {
    let mut uses = BodyUses::default();
    if let Some(tree) =
        json_field(row, "block_tree").and_then(|j| BlockTree::from_json_value(j).ok())
    {
        for block in &tree.blocks {
            block_uses(block, uuid, &mut uses);
        }
    }
    uses
}

/// Record in `uses` how `block`, and every block nested under it, uses `uuid`.
fn block_uses(block: &Block, uuid: &str, uses: &mut BodyUses) {
    match &block.kind {
        BlockKind::Image { media, .. } if media == uuid => uses.image = true,
        BlockKind::Custom { data, .. } if MediaRefs::of_custom(data).uuids.contains(uuid) => {
            uses.custom = true;
        }
        _ => {}
    }
    for child in &block.children {
        block_uses(child, uuid, uses);
    }
}

/// Whether a content row's social image (`seo.og_image_media_id`) is `media`.
fn social_image_is(row: &Object, media: ObjectId) -> bool {
    MediaRefs::social_image(row.fields.get("seo")) == Some(media.0)
}

/// Users whose avatar is this media.
async fn avatar_uses(
    state: &AppState,
    media: ObjectId,
    out: &mut Vec<MediaUse>,
) -> Result<(), AdminError> {
    let ty = TypeName::from(USER_TYPE);
    let users: Vec<Object> = state.store.scan(&ty).await?;
    let ids: Vec<ObjectId> = users.iter().map(|o| o.id).collect();
    let avatars = state
        .store
        .get_links_many(&ty, &ids, "avatar_media")
        .await?;
    for (user, avatar) in users.iter().zip(avatars) {
        if avatar.contains(&media) {
            let name = str_field(user, "display_name")
                .filter(|n| !n.trim().is_empty())
                .or_else(|| str_field(user, "slug"))
                .unwrap_or_default();
            out.push(MediaUse {
                kind: UseKind::Avatar,
                entity: "user",
                id: Some(user.id.0),
                label: name,
                status: None,
                hidden: false,
            });
        }
    }
    Ok(())
}

/// Site settings and every plugin's settings whose `MediaPicker` holds this id.
async fn setting_uses(
    state: &AppState,
    media: ObjectId,
    out: &mut Vec<MediaUse>,
) -> Result<(), AdminError> {
    let site = schema_for_settings(&state.theme.choices());
    let values = ferropress_serve::load_values(&state.store).await?;
    for label in picker_fields_holding(&site, &values, media) {
        out.push(setting_use(
            "settings",
            format!("Site settings \u{203a} {label}"),
        ));
    }

    for plugin in state.plugins.plugins() {
        let Some(schema) = state.plugins.settings_schema(&plugin.id) else {
            continue;
        };
        let values = super::plugins::read_plugin_values(state, &plugin.id, &schema).await?;
        for label in picker_fields_holding(&schema, &values, media) {
            out.push(setting_use(
                "plugin",
                format!("{} \u{203a} {label}", plugin.name),
            ));
        }
    }
    Ok(())
}

fn setting_use(entity: &'static str, label: String) -> MediaUse {
    MediaUse {
        kind: UseKind::Setting,
        entity,
        id: None,
        label,
        status: None,
        hidden: false,
    }
}

/// The labels of `schema`'s media fields ([`holds_media`]) whose value in `values` is `media`.
fn picker_fields_holding(
    schema: &FormSchema,
    values: &serde_json::Map<String, JsonValue>,
    media: ObjectId,
) -> Vec<String> {
    schema
        .fields()
        .filter(|f| holds_media(f))
        .filter(|f| values.get(&f.key).and_then(JsonValue::as_u64) == Some(media.0))
        .map(|f| f.label.clone())
        .collect()
}

/// Widgets whose config holds this id in a field their kind declares a `MediaPicker`.
async fn widget_uses(
    state: &AppState,
    media: ObjectId,
    out: &mut Vec<MediaUse>,
) -> Result<(), AdminError> {
    let specs = widget_specs();
    let rows = super::widgets::load_widget_rows(state).await?;
    for row in rows {
        let Some(spec) = specs.iter().find(|s| s.kind == row.kind) else {
            continue; // an unknown kind renders nothing, so it uses nothing
        };
        let Some(config) = row.config.as_object() else {
            continue;
        };
        if picker_fields_holding(&spec.schema, config, media).is_empty() {
            continue;
        }
        let label = if row.title.trim().is_empty() {
            spec.label.to_owned()
        } else {
            format!("{} ({})", row.title, spec.label)
        };
        out.push(MediaUse {
            kind: UseKind::Widget,
            entity: "widget",
            id: Some(row.id),
            label,
            status: None,
            hidden: false,
        });
    }
    Ok(())
}

/// A one-line summary of `uses` for the 409 a refused delete returns, e.g.
/// "used in 2 places: featured image of post \"Hello\", Site settings › Logo".
pub(crate) fn describe(uses: &[MediaUse]) -> String {
    let parts: BTreeSet<String> = uses.iter().map(describe_one).collect();
    let n = uses.len();
    let places = if n == 1 { "place" } else { "places" };
    let list: Vec<String> = parts.into_iter().collect();
    format!(
        "this image is still used in {n} {places}: {}",
        list.join(", ")
    )
}

fn describe_one(u: &MediaUse) -> String {
    let what = match u.kind {
        UseKind::Featured => "featured image of",
        UseKind::Inline => "image in",
        UseKind::Block => "block in",
        UseKind::SocialImage => "social image of",
        UseKind::Avatar => "avatar of",
        UseKind::Setting => "",
        UseKind::Widget => "widget",
    };
    let holder = if u.hidden {
        format!("another author's {}", u.entity)
    } else if matches!(
        u.kind,
        UseKind::Featured | UseKind::Inline | UseKind::Block | UseKind::SocialImage
    ) {
        format!("{} {:?}", u.entity, u.label)
    } else {
        u.label.clone()
    };
    if what.is_empty() {
        holder
    } else {
        format!("{what} {holder}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(uuid: &str) -> Block {
        Block {
            uid: "u".to_owned(),
            kind: BlockKind::image(uuid.to_owned(), String::new()),
            children: Vec::new(),
            style: None,
        }
    }

    fn uses_of(block: &Block, uuid: &str) -> BodyUses {
        let mut uses = BodyUses::default();
        block_uses(block, uuid, &mut uses);
        uses
    }

    #[test]
    fn block_uses_finds_nested_images_and_custom_blocks_and_only_the_right_uuid() {
        let custom = Block {
            uid: "c".to_owned(),
            kind: BlockKind::Custom {
                plugin: "deck".to_owned(),
                name: "slides".to_owned(),
                data: serde_json::json!({"slides": [{"fp_media": ["c0"]}]}),
            },
            children: Vec::new(),
            style: None,
        };
        let list = Block {
            uid: "l".to_owned(),
            kind: BlockKind::List { ordered: false },
            children: vec![image("d0"), custom],
            style: None,
        };
        let image_use = BodyUses {
            image: true,
            custom: false,
        };
        assert_eq!(uses_of(&list, "d0"), image_use);
        assert_eq!(
            uses_of(&list, "c0"),
            BodyUses {
                image: false,
                custom: true
            }
        );
        assert_eq!(uses_of(&list, "ff"), BodyUses::default());
        assert_eq!(uses_of(&image("a0"), "a0"), image_use);
    }

    #[test]
    fn describe_names_each_place_and_redacts_hidden_ones() {
        let uses = vec![
            MediaUse {
                kind: UseKind::Featured,
                entity: "post",
                id: Some(3),
                label: "Hello".to_owned(),
                status: Some("draft".to_owned()),
                hidden: false,
            },
            MediaUse {
                kind: UseKind::Inline,
                entity: "page",
                id: None,
                label: String::new(),
                status: None,
                hidden: true,
            },
            setting_use("settings", "Site settings \u{203a} Logo".to_owned()),
        ];
        let text = describe(&uses);
        assert!(
            text.starts_with("this image is still used in 3 places: "),
            "{text}"
        );
        assert!(text.contains("featured image of post \"Hello\""), "{text}");
        assert!(text.contains("image in another author's page"), "{text}");
        assert!(text.contains("Site settings \u{203a} Logo"), "{text}");
    }
}
