//! The forms a body embeds, read for the renderer (`docs/design/forms.md`, 2.6).
//!
//! `ferropress-render` has no store: a page's bake reads the forms its body names here and
//! hands them over as a [`FormResolver`](ferropress_render::FormResolver). A form in the
//! trash, or one that is gone, is left out, so its embed renders nothing (1.5). Saving a
//! form re-bakes every page that embeds it (`crate::evict::evict_pages_embedding_form`), so
//! what a page shows follows the form.

use std::collections::{BTreeMap, BTreeSet};

use ferropress_core::BlockTree;
use ferropress_core::error::CoreError;
use ferropress_core::forms::{FORM_TYPE, FormStatus};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_render::EmbeddedForm;

use super::FormRecord;

/// The forms `trees` embed, by uuid, ready to render: each read once however many trees
/// name it. A form in the trash, gone, or whose row can't be read (logged) is left out. A
/// store fault fails the call: a page baked without its form would be cached as if the
/// form were gone.
pub async fn embedded_forms<'a>(
    store: &dyn RhypeStore,
    trees: impl IntoIterator<Item = &'a BlockTree>,
) -> Result<BTreeMap<String, EmbeddedForm>, CoreError> {
    let uuids: BTreeSet<String> = trees
        .into_iter()
        .flat_map(BlockTree::referenced_forms)
        .collect();
    let mut out = BTreeMap::new();
    for uuid in uuids {
        let rows = store
            .filter(FilterSpec {
                type_name: TypeName::from(FORM_TYPE),
                field: "uuid".to_owned(),
                op: Compare::Eq,
                value: Value::String(uuid.clone()),
                limit: Some(1),
            })
            .await?;
        let Some(row) = rows.first() else { continue };
        let form = match FormRecord::from_object(row) {
            Ok(form) => form,
            // `from_object` reads the row it was given: its only failure is a malformed row.
            Err(e) => {
                tracing::warn!(form = %uuid, error = %e, "unreadable form row; its embeds render nothing");
                continue;
            }
        };
        if form.trashed_at.is_some() {
            continue;
        }
        out.insert(
            uuid,
            EmbeddedForm {
                uuid: form.uuid,
                version: form.definition_version,
                open: form.status == FormStatus::Open,
                closed_message: form.settings.closed_message,
                body: form.body,
            },
        );
    }
    Ok(out)
}
