//! The editor's settings panel (`design/revamp/editor.html`'s `.panelx`): a
//! right-hand column beside the writing sheet holding everything about the entry
//! that isn't its text — publishing (status, date), the slug, the excerpt, the
//! featured image, a post's categories and tags or a page's parent, template and
//! order, whether it takes comments, and Move to trash. The top bar's Settings button opens and closes it;
//! below 1100px it slides over the sheet.
//!
//! The panel is always in the page (hidden with a class while closed), so a save
//! rejected on one of its fields can open it and focus that field
//! (`editor_send::show_rejection`).

use rinch::prelude::*;

use super::super::meta_fields::{featured_field, page_meta_fields, slug_field, status_field};
use super::super::page_editor::PageMeta;
use super::super::publish_date::publish_date_field;
use super::super::taxonomy::{TaxonomyPanel, VocabLoad};
use super::super::{EntityKind, Icon, api, editor_fields, focus_field, icon};
use super::EditorCtx;
use super::discussion::discussion_field;
use super::entry_trash::trash_section;
use super::excerpt::excerpt_field;
use editor_fields::EditorField;

/// The panel's id (the Settings button's `aria-controls`).
pub(in crate::app) const PANEL_ID: &str = "fp-editor-settings";
/// The top bar's Settings toggle, which takes focus back when the panel closes.
pub(super) const TOGGLE_ID: &str = "fp-editor-settings-toggle";

/// Whether the panel starts open: when the window is wide enough to show it beside
/// the sheet without covering the text (the stylesheet's 1100px breakpoint).
pub(in crate::app) fn panel_open_default() -> bool {
    web_sys::window()
        .and_then(|w| w.inner_width().ok())
        .and_then(|w| w.as_f64())
        .is_some_and(opens_beside_sheet)
}

/// Whether a window `width` CSS pixels wide shows the panel beside the sheet.
fn opens_beside_sheet(width: f64) -> bool {
    width > 1100.0
}

/// The panel's heading for the entry kind open.
fn panel_heading(kind: EntityKind) -> &'static str {
    match kind {
        EntityKind::Post => "Post settings",
        EntityKind::Page => "Page settings",
    }
}

/// The settings panel. `page_list` and `templates` feed a page's Parent and
/// Template pickers.
#[component]
pub(super) fn settings_panel(
    ectx: EditorCtx,
    page_meta: PageMeta,
    page_list: Signal<Vec<api::PageSummary>>,
    templates: Signal<Vec<api::TemplateOption>>,
) -> NodeHandle {
    let EditorCtx {
        kind,
        panel,
        terms,
        invalid,
        notice,
        ..
    } = ectx;
    rsx! {
        aside {
            class: {move || if panel.get() { "panelx" } else { "panelx is-hidden" }},
            id: PANEL_ID,
            aria-label: {move || panel_heading(kind.get())},
            div { class: "panelx__head",
                h2 { {move || panel_heading(kind.get())} }
                button {
                    class: "iconbtn panelx__close",
                    r#type: "button",
                    aria-label: "Close settings",
                    // Closing hides the button itself: hand focus back to the
                    // toggle rather than drop it on the page.
                    onclick: move || {
                        panel.set(false);
                        focus_field(TOGGLE_ID);
                    },
                    {icon(__scope, Icon::Close)}
                }
            }
            // Seen, not announced: the banner is the alert, and the field's
            // `aria-describedby` already points at it.
            if editor_fields::panel_notice(invalid.get(), &notice.get()).is_some() {
                p { class: "panelx__notice", aria-hidden: "true",
                    {move || editor_fields::panel_notice(invalid.get(), &notice.get()).unwrap_or_default()}
                }
            }
            section { class: "sect",
                h3 { "Publishing" }
                {status_field(__scope, ectx)}
                {publish_date_field(__scope, ectx)}
            }
            section { class: "sect",
                {slug_field(__scope, ectx)}
            }
            {excerpt_field(__scope, ectx)}
            section { class: "sect",
                h3 { "Featured image" }
                {featured_field(__scope, ectx)}
            }
            if matches!(kind.get(), EntityKind::Page) {
                section { class: "sect",
                    h3 { "Page attributes" }
                    {page_meta_fields(__scope, ectx, page_meta, page_list, templates)}
                }
            } else {
                div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Terms, "panelx__terms")},
                    // ONE shared live region for every chip/checkbox/tag action
                    // across the taxonomy panels (an action only ever touches one
                    // taxonomy, so one region suffices and avoids two announcers).
                    div { class: "sr-only", aria-live: "polite", {move || terms.live_announce.get()} }
                    // A `TaxonomyPanel` exists per ENTRY of `terms.taxonomies`, so
                    // while that list is empty (loading, none configured, or the
                    // fetch failed) this says which, rather than showing nothing.
                    if terms.taxonomies.get().is_empty() {
                        section { class: "sect",
                            match terms.vocab_load.get() {
                                VocabLoad::Loading => p { class: "panelstate", "Loading categories\u{2026}" },
                                VocabLoad::Error => p { class: "panelerror", role: "alert", "Couldn't load categories \u{2014} your existing assignments are preserved." },
                                VocabLoad::Ready => p { class: "panelstate", "No categories or tags are set up yet." },
                            }
                        }
                    }
                    for tax in terms.taxonomies.get() {
                        section { key: tax.id, class: "sect",
                            TaxonomyPanel { tax: tax, terms: terms }
                        }
                    }
                }
            }
            {discussion_field(__scope, ectx)}
            {trash_section(__scope, ectx)}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_opens_beside_the_sheet_only_on_wide_windows() {
        assert!(opens_beside_sheet(1440.0));
        assert!(opens_beside_sheet(1101.0));
        assert!(!opens_beside_sheet(1100.0));
        assert!(!opens_beside_sheet(390.0));
    }

    #[test]
    fn the_heading_names_the_entry_kind() {
        assert_eq!(panel_heading(EntityKind::Post), "Post settings");
        assert_eq!(panel_heading(EntityKind::Page), "Page settings");
    }
}
