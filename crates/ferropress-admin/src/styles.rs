//! One-time injection of the admin stylesheet, ported from the HTML-first
//! mockups (CLAUDE.md §2): the sidebar shell in `design/revamp/`, and each
//! screen's own mockup before it.
//!
//! The stylesheet is one string built from a module per responsibility:
//! [`foundation`] (the tokens, light and dark, and the shared parts) and
//! [`shell`] (the sidebar and page frame) first, then each screen's own. Every
//! colour goes through a token, so dark mode is a token swap.
//!
//! The form fields are rinch's components (`TextInput`, `Select`, `Switch`, …),
//! dressed in the admin's look by [`rinch_skin`], appended last.
//!
//! The editor content (`[data-pm-editor]`, projected by rinch-editor-view) is styled
//! under `.sheet` so those rules out-specify the editor's own injected defaults.

use web_sys::Document;

mod comments;
mod editor;
mod editor_blocks;
mod figure;
mod forms;
mod foundation;
mod home;
mod import;
mod layout_block;
mod lists;
mod login;
mod media;
mod menus;
mod redirects;
mod rinch_skin;
mod settings_tables;
mod shell;
mod site_forms;
mod terms;
mod themes;
mod themes_diff;
mod themes_editor;
mod themes_fork;
mod themes_merge;
mod tokens;
mod widgets;

const STYLE_ID: &str = "fp-admin-style";

/// Inject the admin stylesheet into `<head>` exactly once (guarded by element id).
pub fn inject_admin_styles() {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if doc.get_element_by_id(STYLE_ID).is_some() {
        return;
    }
    append_style(&doc);
}

fn append_style(doc: &Document) {
    let Ok(style) = doc.create_element("style") else {
        return;
    };
    let _ = style.set_attribute("id", STYLE_ID);
    style.set_text_content(Some(
        &[
            foundation::FOUNDATION_CSS,
            shell::SHELL_CSS,
            login::LOGIN_CSS,
            lists::LISTS_CSS,
            settings_tables::SETTINGS_TABLES_CSS,
            home::HOME_CSS,
            editor::EDITOR_CSS,
            editor_blocks::EDITOR_BLOCKS_CSS,
            figure::FIGURE_CSS,
            layout_block::LAYOUT_BLOCK_CSS,
            forms::FORMS_CSS,
            site_forms::SITE_FORMS_CSS,
            media::MEDIA_CSS,
            menus::MENUS_CSS,
            widgets::WIDGETS_CSS,
            terms::TERMS_CSS,
            comments::COMMENTS_CSS,
            redirects::REDIRECTS_CSS,
            import::IMPORT_CSS,
            themes::THEMES_CSS,
            themes_editor::THEMES_EDITOR_CSS,
            themes_editor::THEMES_PORT_CSS,
            themes_diff::THEMES_DIFF_CSS,
            themes_fork::THEMES_FORK_CSS,
            themes_merge::THEMES_MERGE_CSS,
            tokens::TOKENS_CSS,
            rinch_skin::RINCH_SKIN_CSS,
        ]
        .concat(),
    ));
    if let Some(head) = doc.head() {
        let _ = head.append_child(&style);
    }
}
