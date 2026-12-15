//! The admin's side of the media usage index (`ferropress_core::media_usage`): what media
//! each kind of holder references here, writing a post, page or widget together with its
//! usage set, and the boot reconcile that fills the index in for content written before
//! it existed.
//!
//! The references, by holder:
//!
//! * a post or page: its image blocks, its custom blocks' `fp_media`, and its
//!   `seo.og_image_media_id` ([`MediaRefs::of_content`]);
//! * a widget: the fields its kind's config schema declares `MediaPicker`;
//! * a setting: its value, when its key is a site setting's `MediaPicker` field (the logo),
//!   or a plugin setting's `MediaPicker` or `EntityRef { entity: "media" }` field.
//!
//! A featured image and an avatar are typed links, guarded by the schema's
//! `@on_delete(deny)`; they need no index.

use std::collections::{HashMap, HashSet};

use serde_json::Value as JsonValue;

use ferropress_core::entity::plugin_setting_key;
use ferropress_core::error::CoreError;
use ferropress_core::form_usage;
use ferropress_core::media_usage::{self, HolderKind, MediaRefs, UsageError};
use ferropress_core::value::{FieldMap, ObjectId, Value};
use ferropress_render_form::{ControlKind, Field, schema_for_settings};
use ferropress_serve::widget_specs;

use super::AdminError;
use crate::AppState;

/// Whether a form field holds a media id: a `MediaPicker`, or an `EntityRef` to media.
pub(crate) fn holds_media(field: &Field) -> bool {
    match &field.widget {
        ControlKind::MediaPicker => true,
        ControlKind::EntityRef { entity } => entity.eq_ignore_ascii_case("media"),
        _ => false,
    }
}

/// Which settings and widget config fields hold media ids, read from the site settings
/// form, the installed plugins' settings forms and the widget kinds. All three are fixed
/// for the life of the process (a plugin's form is read when it loads, at boot).
pub(crate) struct MediaFields {
    /// The `Setting` keys whose value is a media id.
    settings: HashSet<String>,
    /// Per widget kind, its config keys that hold a media id.
    widgets: HashMap<String, Vec<String>>,
}

impl MediaFields {
    pub(crate) fn of(state: &AppState) -> Self {
        let mut settings: HashSet<String> = schema_for_settings(&state.theme.choices())
            .fields()
            .filter(|f| holds_media(f))
            .map(|f| f.key.clone())
            .collect();
        for plugin in state.plugins.plugins() {
            if let Some(schema) = state.plugins.settings_schema(&plugin.id) {
                settings.extend(
                    schema
                        .fields()
                        .filter(|f| holds_media(f))
                        .map(|f| plugin_setting_key(&plugin.id, &f.key)),
                );
            }
        }
        let widgets = widget_specs()
            .iter()
            .map(|spec| {
                let keys = spec
                    .schema
                    .fields()
                    .filter(|f| holds_media(f))
                    .map(|f| f.key.clone())
                    .collect();
                (spec.kind.to_owned(), keys)
            })
            .collect();
        Self { settings, widgets }
    }

    /// Whether the setting `key` holds a media id.
    pub(crate) fn is_media_setting(&self, key: &str) -> bool {
        self.settings.contains(key)
    }

    /// The media references a holder row of `kind` with these fields holds.
    pub(crate) fn refs(&self, kind: HolderKind, fields: &FieldMap) -> MediaRefs {
        match kind {
            HolderKind::Post | HolderKind::Page | HolderKind::Form => MediaRefs::of_content(fields),
            HolderKind::Widget => self.widget_refs(fields),
            HolderKind::Setting => self.setting_refs(fields),
        }
    }

    fn widget_refs(&self, fields: &FieldMap) -> MediaRefs {
        let mut refs = MediaRefs::default();
        let (Some(Value::String(kind)), Some(Value::Json(JsonValue::Object(config)))) =
            (fields.get("kind"), fields.get("config"))
        else {
            return refs;
        };
        for key in self.widgets.get(kind).into_iter().flatten() {
            if let Some(id) = config.get(key).and_then(JsonValue::as_u64) {
                refs.ids.insert(id);
            }
        }
        refs
    }

    fn setting_refs(&self, fields: &FieldMap) -> MediaRefs {
        let mut refs = MediaRefs::default();
        if let (Some(Value::String(key)), Some(Value::String(raw))) =
            (fields.get("key"), fields.get("value"))
            && self.settings.contains(key)
            && let Some(id) = serde_json::from_str::<JsonValue>(raw)
                .ok()
                .as_ref()
                .and_then(JsonValue::as_u64)
        {
            refs.ids.insert(id);
        }
        refs
    }
}

/// The admin answer to a failed holder write: references to media that does not exist
/// are a 400 on `field_of` the missing references, a new embed of a form that does not
/// exist or is in the trash a 400 on `block_tree` (the only field that embeds forms), a
/// write that kept losing races a 409, and anything else the store's own error.
pub(crate) fn usage_error(
    e: UsageError,
    field_of: impl Fn(&MediaRefs) -> &'static str,
) -> AdminError {
    match e {
        UsageError::Missing(refs) => {
            AdminError::BadRequest(format!("no such media: {}", refs.describe()))
                .on_field(field_of(&refs))
        }
        UsageError::MissingForms(uuids) => AdminError::BadRequest(format!(
            "no such form, or it is in the trash: {}",
            uuids.into_iter().collect::<Vec<_>>().join(", ")
        ))
        .on_field("block_tree"),
        UsageError::Store(e) => store_error(e),
    }
}

/// A store error from a holder write: a conflict that outlasted the retries is a 409.
pub(crate) fn store_error(e: CoreError) -> AdminError {
    match e {
        CoreError::Conflict(_) => AdminError::Conflict(
            "this changed again while it was being saved; try again".to_owned(),
        ),
        other => other.into(),
    }
}

/// The request field a post's or page's missing references were in: an image or custom
/// block names media by `uuid`, the social image by id.
pub(crate) fn content_field(refs: &MediaRefs) -> &'static str {
    if refs.uuids.is_empty() {
        "seo"
    } else {
        "block_tree"
    }
}

fn content_kind(type_name: &str) -> HolderKind {
    if type_name == ferropress_core::PAGE_TYPE {
        HolderKind::Page
    } else {
        HolderKind::Post
    }
}

/// Patch post or page `id` (`type_name`) and replace its usage set, in one transaction.
pub(crate) async fn update_content(
    state: &AppState,
    type_name: &str,
    id: ObjectId,
    patch: FieldMap,
) -> Result<(), AdminError> {
    media_usage::update_holder(
        state.store.as_ref(),
        content_kind(type_name),
        id,
        patch,
        MediaRefs::of_content,
    )
    .await
    .map_err(|e| usage_error(e, content_field))
}

/// Create a post or page (`type_name`) with `fields`, and its usage set, in one
/// transaction.
pub(crate) async fn create_content(
    state: &AppState,
    type_name: &str,
    fields: FieldMap,
) -> Result<ObjectId, AdminError> {
    media_usage::create_holder(
        state.store.as_ref(),
        content_kind(type_name),
        fields,
        MediaRefs::of_content,
    )
    .await
    .map_err(|e| usage_error(e, content_field))
}

/// Refuse, before anything is written, a save of a post or page whose fields go from
/// `before` to `after` and add a reference to media that does not exist, or an embed of a
/// form that does not exist or is in the trash. The write itself checks both again
/// ([`update_content`]); this is for a save that writes other things (its terms, its
/// featured image) before its fields, so a refused embed doesn't leave them half saved.
pub(crate) async fn check_added_content(
    state: &AppState,
    kind: HolderKind,
    before: &FieldMap,
    after: &FieldMap,
) -> Result<(), AdminError> {
    let added = MediaRefs::of_content(after).added_since(&MediaRefs::of_content(before));
    let missing = media_usage::resolve(state.store.as_ref(), &added)
        .await?
        .missing;
    if !missing.is_empty() {
        return Err(usage_error(UsageError::Missing(missing), content_field));
    }
    let before_forms = form_usage::refs_of(kind, before);
    let added_forms: form_usage::FormRefs = form_usage::refs_of(kind, after)
        .difference(&before_forms)
        .cloned()
        .collect();
    let unavailable = form_usage::resolve(state.store.as_ref(), &added_forms)
        .await?
        .unavailable;
    if unavailable.is_empty() {
        Ok(())
    } else {
        Err(usage_error(
            UsageError::MissingForms(unavailable),
            content_field,
        ))
    }
}

/// Reconcile the holders whose usage sets list `media` (`media_usage`'s
/// `reconcile_users_of`): for a media delete the index refused although the usage scan
/// finds no use.
pub(crate) async fn settle_uses_of(state: &AppState, media: ObjectId) -> Result<(), AdminError> {
    let fields = MediaFields::of(state);
    media_usage::reconcile_users_of(state.store.as_ref(), media, |kind, row| {
        fields.refs(kind, row)
    })
    .await
    .map_err(store_error)?;
    Ok(())
}

/// Bring the whole usage index in line with the holders as they are (`media_usage`'s
/// `reconcile_all`): run once at boot, after the plugins are loaded (their settings forms
/// say which settings hold media) and before the server answers.
pub async fn reconcile_media_usage(
    state: &AppState,
) -> Result<media_usage::ReconcileReport, CoreError> {
    let fields = MediaFields::of(state);
    media_usage::reconcile_all(state.store.as_ref(), |kind, row| fields.refs(kind, row)).await
}
