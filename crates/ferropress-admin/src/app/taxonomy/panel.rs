//! The per-taxonomy panel in the post editor: a category checklist (hierarchical
//! taxonomies, [`checklist`](super::checklist)) or a tag token field (flat ones,
//! [`tag_field`](super::tag_field)).

use rinch::prelude::*;

use super::TermsCtx;
use super::checklist::CategoryChecklist;
use super::tag_field::TagField;
use crate::api;

/// One taxonomy's assignment panel — a checklist when `tax.hierarchical`, else a
/// token field. Called once per TAXONOMY (1-2 times) with the whole `TermsCtx`
/// bundle as a prop.
#[component]
pub(in crate::app) fn TaxonomyPanel(tax: api::TaxonomyDto, terms: TermsCtx) -> NodeHandle {
    rsx! {
        div { class: "panel",
            if tax.hierarchical {
                CategoryChecklist { tax: tax.clone(), terms: terms }
            } else {
                TagField { tax: tax.clone(), terms: terms }
            }
        }
    }
}
