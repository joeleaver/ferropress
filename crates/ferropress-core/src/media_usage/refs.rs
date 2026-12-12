//! The media references a holder's fields hold, and resolving them to media ids.

use std::collections::BTreeSet;

use serde_json::Value as JsonValue;

use crate::block::{Block, BlockKind, BlockTree};
use crate::error::Result;
use crate::query::{Compare, FilterSpec};
use crate::store::RhypeStore;
use crate::value::{FieldMap, ObjectId, TypeName, Value};
use crate::{MEDIA_TYPE, is_media_token};

/// The member a plugin's [`Custom`](BlockKind::Custom) block names media under: anywhere in
/// its `data`, an object member `"fp_media"` whose value is a media `uuid`, or an array of
/// them, is a reference to that media, exactly like an image block's. Core can't read the
/// rest of a plugin's payload, so this is the one way for a custom block to use media
/// that the library then refuses to delete.
pub const CUSTOM_MEDIA_KEY: &str = "fp_media";

/// Media references, as the holder stores them: by `uuid` (image blocks, custom blocks)
/// and by object id (`seo.og_image_media_id`, settings, widget configs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaRefs {
    pub uuids: BTreeSet<String>,
    pub ids: BTreeSet<u64>,
}

impl MediaRefs {
    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.uuids.is_empty() && self.ids.is_empty()
    }

    /// The references of a post or page: every image block in its `block_tree` (nested
    /// ones too: a gallery's images are its children), every [`CUSTOM_MEDIA_KEY`] in a
    /// custom block's data, and its `seo.og_image_media_id`. A tree that does not parse
    /// can't render an image, so it holds none.
    pub fn of_content(fields: &FieldMap) -> Self {
        let mut refs = MediaRefs::default();
        if let Some(tree) = json_of(fields.get("block_tree"))
            .and_then(|j| BlockTree::from_json_value(j.into_owned()).ok())
        {
            for block in &tree.blocks {
                refs.collect_block(block);
            }
        }
        if let Some(id) = Self::social_image(fields.get("seo")) {
            refs.ids.insert(id);
        }
        refs
    }

    /// The media id a post's or page's `seo` field names as its social image
    /// (`og_image_media_id`), if any.
    pub fn social_image(seo: Option<&Value>) -> Option<u64> {
        json_of(seo).and_then(|seo| seo.get("og_image_media_id").and_then(JsonValue::as_u64))
    }

    /// The references in one custom block's `data` (every [`CUSTOM_MEDIA_KEY`]).
    pub fn of_custom(data: &JsonValue) -> Self {
        let mut refs = MediaRefs::default();
        refs.collect_custom(data);
        refs
    }

    /// Add one `uuid` reference. A value that could not be a media token names no media
    /// (the editor writes `""` for an image pasted from outside the library), so it is
    /// neither a use nor a missing reference.
    fn add_uuid(&mut self, uuid: &str) {
        if is_media_token(uuid) {
            self.uuids.insert(uuid.to_owned());
        }
    }

    fn collect_block(&mut self, block: &Block) {
        match &block.kind {
            BlockKind::Image { media, .. } => self.add_uuid(media),
            BlockKind::Custom { data, .. } => self.collect_custom(data),
            _ => {}
        }
        for child in &block.children {
            self.collect_block(child);
        }
    }

    fn collect_custom(&mut self, data: &JsonValue) {
        match data {
            JsonValue::Object(map) => {
                for (key, value) in map {
                    if key == CUSTOM_MEDIA_KEY {
                        match value {
                            JsonValue::String(uuid) => self.add_uuid(uuid),
                            JsonValue::Array(items) => items
                                .iter()
                                .filter_map(JsonValue::as_str)
                                .for_each(|uuid| self.add_uuid(uuid)),
                            _ => {}
                        }
                    }
                    self.collect_custom(value);
                }
            }
            JsonValue::Array(items) => items.iter().for_each(|i| self.collect_custom(i)),
            _ => {}
        }
    }

    /// The references in `self` that `before` does not hold.
    pub fn added_since(&self, before: &MediaRefs) -> MediaRefs {
        MediaRefs {
            uuids: self.uuids.difference(&before.uuids).cloned().collect(),
            ids: self.ids.difference(&before.ids).copied().collect(),
        }
    }

    /// A short list for a message: `image "abc…", media #5`.
    pub fn describe(&self) -> String {
        self.uuids
            .iter()
            .map(|u| format!("image {u:?}"))
            .chain(self.ids.iter().map(|id| format!("media #{id}")))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A `Value::Json` field, or a `Value::String` holding JSON (how a store written before a
/// field became `Json` may still hold it).
fn json_of(value: Option<&Value>) -> Option<std::borrow::Cow<'_, JsonValue>> {
    match value? {
        Value::Json(j) => Some(std::borrow::Cow::Borrowed(j)),
        Value::String(s) => serde_json::from_str(s).ok().map(std::borrow::Cow::Owned),
        _ => None,
    }
}

/// References resolved against the media library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    /// The media items the references name that exist.
    pub media: BTreeSet<ObjectId>,
    /// The references that name no media item.
    pub missing: MediaRefs,
}

/// Look every reference up: a `uuid` by the media's unique `uuid` field, an id by reading
/// it. A `uuid` that could not be a media token names nothing.
pub async fn resolve(store: &dyn RhypeStore, refs: &MediaRefs) -> Result<Resolved> {
    let media_type = TypeName::from(MEDIA_TYPE);
    let mut out = Resolved::default();
    for uuid in refs.uuids.iter().filter(|u| is_media_token(u)) {
        let found = store
            .filter(FilterSpec {
                type_name: media_type.clone(),
                field: "uuid".to_owned(),
                op: Compare::Eq,
                value: Value::String(uuid.clone()),
                limit: Some(1),
            })
            .await?
            .into_iter()
            .next()
            .map(|m| m.id);
        match found {
            Some(id) => {
                out.media.insert(id);
            }
            None => {
                out.missing.uuids.insert(uuid.clone());
            }
        }
    }
    if !refs.ids.is_empty() {
        let ids: Vec<ObjectId> = refs.ids.iter().copied().map(ObjectId).collect();
        let found: BTreeSet<u64> = store
            .get_many(&media_type, &ids)
            .await?
            .into_iter()
            .map(|m| m.id.0)
            .collect();
        for id in &refs.ids {
            if found.contains(id) {
                out.media.insert(ObjectId(*id));
            } else {
                out.missing.ids.insert(*id);
            }
        }
    }
    Ok(out)
}
