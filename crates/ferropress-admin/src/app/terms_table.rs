//! The term table on `View::Terms`: one row per term of the resolved taxonomy,
//! nested terms indented under their parent, the name that opens the term in
//! the form beside the table, and SF9's "Published" count.

use rinch::prelude::*;

use super::terms_list::display_label;
use super::{Load, TermsViewCtx, api, edit_term, singularize};

/// One term row's presentation fields (mirrors `PageRowVm`). `depth` comes from
/// `TermDto.depth` (a flat taxonomy's rows are always depth 0). `count` is SF9's
/// "Published" column: `TermDto.count` is the live DIRECT published-post count.
/// Carries only `id`, not the whole term: the row's click handler looks the term
/// up again in `TermsViewCtx::list`, so it always acts on the current term.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct TermRowVm {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) slug: String,
    pub(super) description: String,
    pub(super) count: String,
    /// The name cell's indent, one step per level of nesting.
    pub(super) indent: String,
}

pub(super) fn term_row_vms(terms: &[api::TermDto]) -> Vec<TermRowVm> {
    terms
        .iter()
        .map(|t| TermRowVm {
            id: t.id,
            name: if t.name.trim().is_empty() {
                "(untitled)".to_owned()
            } else {
                t.name.clone()
            },
            slug: t.slug.clone(),
            description: t.description.trim().to_owned(),
            count: t.count.to_string(),
            indent: format!("padding-left: {:.2}rem", t.depth as f32 * 1.5),
        })
        .collect()
}

/// The empty-table text for a resolved taxonomy with no terms.
pub(super) fn empty_terms_text(tax: &api::TaxonomyDto) -> String {
    format!("No {} yet.", display_label(tax).to_lowercase())
}

/// SF9's "Published" column note, worded for the taxonomy showing (SF14e —
/// never a hardcoded "category"): a flat taxonomy has no parent rollup to
/// mention, so that sentence is left out.
pub(super) fn published_count_note(tax: &api::TaxonomyDto) -> String {
    let noun = singularize(&display_label(tax));
    let mut note = format!(
        "\u{201c}Published\u{201d} counts this {noun}'s own direct posts (drafts excluded)."
    );
    if tax.hierarchical {
        note.push_str(" A parent's public archive additionally rolls up its descendants.");
    }
    note
}

/// The count line above the table ("3 categories").
pub(super) fn term_count_text(tax: &api::TaxonomyDto, n: usize) -> String {
    if n == 1 {
        format!("1 {}", singularize(&display_label(tax)))
    } else {
        format!("{n} {}", display_label(tax).to_lowercase())
    }
}

/// The table for one resolved taxonomy, with its load states.
#[component]
pub(super) fn terms_table(tv: TermsViewCtx, tax: api::TaxonomyDto) -> NodeHandle {
    let empty_text = empty_terms_text(&tax);
    let note = published_count_note(&tax);
    let count_tax = tax.clone();
    rsx! {
        section { class: "termlist", aria-label: display_label(&tax),
            p { class: "termlist__count",
                {move || match tv.list_state.get() {
                    Load::Ready => term_count_text(&count_tax, tv.list.get().len()),
                    Load::Loading => "Loading\u{2026}".to_owned(),
                    Load::Error => String::new(),
                }}
            }
            if matches!(tv.list_state.get(), Load::Error) {
                p { class: "termlist__state err", "This list is unavailable right now." }
            }
            if matches!(tv.list_state.get(), Load::Ready) && tv.list.get().is_empty() {
                p { class: "termlist__state", {empty_text.clone()} }
            }
            if !tv.list.get().is_empty() {
                table { class: "table termtable",
                    thead {
                        tr {
                            th { scope: "col", "Name" }
                            th { scope: "col", class: "col-desc", "Description" }
                            // SF9: name the count column honestly — a DIRECT,
                            // published-only count (the note under the table).
                            th { scope: "col", class: "t-num", "Published" }
                        }
                    }
                    tbody {
                        for row in term_row_vms(&tv.list.get()) {
                            tr {
                                key: row.id,
                                class: {
                                    let id = row.id;
                                    move || if tv.edit_id.get() == Some(id) { "is-selected" } else { "" }
                                },
                                td {
                                    div { style: row.indent.clone(),
                                        button {
                                            r#type: "button",
                                            class: "t-title termtable__name",
                                            onclick: { let id = row.id; move || edit_term(tv, id) },
                                            {row.name.clone()}
                                        }
                                        span { class: "t-slug", {row.slug.clone()} }
                                    }
                                }
                                td { class: "col-desc t-meta", {row.description.clone()} }
                                td { class: "t-num", {row.count.clone()} }
                            }
                        }
                    }
                }
                p { class: "termlist__note", {note.clone()} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{api, empty_terms_text, published_count_note, term_count_text, term_row_vms};

    fn tax(hierarchical: bool) -> api::TaxonomyDto {
        api::TaxonomyDto {
            id: 1,
            key: "category".to_owned(),
            label: "Categories".to_owned(),
            hierarchical,
            multiple: true,
        }
    }

    fn term(id: u64, name: &str, depth: usize, count: usize) -> api::TermDto {
        api::TermDto {
            id,
            slug: format!("slug-{id}"),
            name: name.to_owned(),
            description: "  About it. ".to_owned(),
            parent: None,
            depth,
            count,
            rev: 0,
        }
    }

    #[test]
    fn rows_indent_by_depth_and_name_untitled_terms() {
        let rows = term_row_vms(&[term(1, "Fiction", 0, 4), term(2, "  ", 2, 0)]);
        assert_eq!(rows[0].name, "Fiction");
        assert_eq!(rows[0].indent, "padding-left: 0.00rem");
        assert_eq!(rows[0].count, "4");
        assert_eq!(rows[0].description, "About it.");
        assert_eq!(rows[1].name, "(untitled)");
        assert_eq!(rows[1].indent, "padding-left: 3.00rem");
    }

    #[test]
    fn the_count_line_uses_the_taxonomy_name() {
        assert_eq!(term_count_text(&tax(true), 0), "0 categories");
        assert_eq!(term_count_text(&tax(true), 1), "1 category");
        assert_eq!(term_count_text(&tax(true), 12), "12 categories");
        assert_eq!(empty_terms_text(&tax(true)), "No categories yet.");
    }

    #[test]
    fn only_a_hierarchical_taxonomy_mentions_the_rollup() {
        assert!(published_count_note(&tax(true)).contains("rolls up"));
        let flat = published_count_note(&tax(false));
        assert!(flat.contains("this category's own direct posts"));
        assert!(!flat.contains("rolls up"));
    }
}
