//! Reading one term by id, for a caller that holds only the id (a post's assigned
//! term, say) and not its taxonomy.

use ferropress_core::role::Capability;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{TAXONOMY_TYPE, TERM_TYPE};

use super::super::fields::single_link;
use super::super::model::TermDetail;
use super::super::tree::{archive_path, depth_of, load_term_rows};
use super::published_direct_counts;
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};
use crate::fields::str_field;

/// One term by id, with its taxonomy key, depth, live DIRECT published count and
/// archive URL. Readable by anyone who can edit content (the same gate as
/// [`fn@super::list`]); [`AdminError::NotFound`] for an id that is not a term.
pub async fn get(state: &AppState, who: &AuthedUser, id: u64) -> Result<TermDetail, AdminError> {
    who.require(Capability::EditOwnContent)?;

    // Only the existence check: an id that is no term (or another type's) is
    // `NotFound` here. The fields come from the taxonomy snapshot below.
    state
        .store
        .get(&TypeName::from(TERM_TYPE), ObjectId(id))
        .await?;
    let taxonomy_id = single_link(state, TERM_TYPE, ObjectId(id), "taxonomy")
        .await?
        .ok_or_else(|| {
            // Create always links one and a taxonomy delete cascades to its terms, so
            // a term without one is corrupt: report it rather than invent a taxonomy.
            AdminError::Internal(ferropress_core::CoreError::Store(format!(
                "term {id} has no taxonomy link"
            )))
        })?;
    let taxonomy = state
        .store
        .get(&TypeName::from(TAXONOMY_TYPE), taxonomy_id)
        .await?;
    let taxonomy_key = str_field(&taxonomy, "key").unwrap_or_default();

    // The same snapshot `list` reads, so depth, parent and path agree with it.
    let rows = load_term_rows(state, taxonomy_id).await?;
    let row = rows.get(&id).ok_or(AdminError::NotFound)?;
    let count = published_direct_counts(state, &[ObjectId(id)])
        .await?
        .get(&id)
        .copied()
        .unwrap_or(0);

    Ok(TermDetail {
        id,
        url: format!("/{}", archive_path(&taxonomy_key, &rows, id)),
        taxonomy: taxonomy_key,
        slug: row.slug.clone(),
        name: row.name.clone(),
        description: row.description.clone(),
        parent: row.parent,
        depth: depth_of(&rows, id),
        count,
        rev: row.rev,
    })
}
