//! The Editor view, shared by posts and pages (`design/revamp/editor.html`):
//! [`EditorCtx`], the editor's per-document signals, and the view itself — the top
//! bar (back, the saved-state line, Preview, Settings, Save), the formatting
//! toolbar, the writing sheet (title, permalink line and document) with its word
//! count, and the settings panel beside it ([`panel`]). Opening, saving and
//! previewing live in `post_editor` and `page_editor`.

mod add_menu;
mod block_handles;
mod block_moves;
pub(super) mod discussion;
mod doc_stats;
mod entry_trash;
mod excerpt;
mod panel;
mod permalink;
pub(super) mod save_state;

pub(in crate::app) use block_handles::{BlockHover, block_handles};
pub(super) use panel::panel_open_default;
pub(super) use save_state::SaveState;

use rinch::prelude::*;
use rinch_web::{Editor, EditorHandle, TabBehavior};

use super::cell_editor::{CellEditor, cell_editor_host};
use super::content_list::{load_pages, load_posts};
use super::content_trash::TrashCall;
use super::editor_fields::{self, EditorField, Invalid};
use super::figure_card::{self, Nesting, style_menu};
use super::media_picker::{Chosen, Picker, featured_choice};
use super::page_editor::{PageMeta, preview_page, save_page};
use super::post_editor::{preview_post, save_post};
use super::publish_date::{PublishDate, save_label_now};
use super::taxonomy::{TermsCtx, before_leaving_editor};
use super::toolbar::{change_tick, color, editor_toolbar, font_size};
use super::{AuthCtx, EntityKind, Icon, Load, View, api, dom, editor_send, icon};
use crate::api::PostSummary;
use doc_stats::doc_stats;
use panel::{PANEL_ID, TOGGLE_ID, settings_panel};
use permalink::permalink_line;

/// The editor's per-document signals, shared by posts and pages, bundled so the
/// open/new/save/preview functions take ONE parameter instead of a dozen loose
/// ones (B5). `terms` (the taxonomy half) rides along so every post seed/save/
/// reseed path naturally includes it; a page leaves it alone and takes its own
/// hierarchy fields as a [`PageMeta`]. Passed only to lowercase `#[component]`
/// functions (no generated props struct), so it needs no `Default`.
#[derive(Clone, Copy)]
pub(super) struct EditorCtx {
    pub(super) editor: Signal<EditorHandle>,
    /// Which kind of entry is open (the List and Editor are shared).
    pub(super) kind: Signal<EntityKind>,
    pub(super) title: Signal<String>,
    pub(super) slug: Signal<String>,
    /// Whether the slug still follows the title (see [`editor_fields`]).
    pub(super) slug_follows: Signal<bool>,
    /// The field the last failed save named, with its message.
    pub(super) invalid: Signal<Option<Invalid>>,
    pub(super) status: Signal<String>,
    pub(super) featured: Signal<Option<api::FeaturedMedia>>,
    pub(super) current_id: Signal<Option<u64>>,
    pub(super) editor_session: Signal<u64>,
    pub(super) terms: TermsCtx,
    pub(super) saving: Signal<bool>,
    pub(super) notice: Signal<String>,
    pub(super) toast: Signal<bool>,
    pub(super) auth: AuthCtx,
    /// The media picker (Set featured image, Insert image).
    pub(super) picker: Picker,
    /// The publish date (backdating / scheduling).
    pub(super) publish: PublishDate,
    /// Whether the settings panel is open. Kept across entries, like the
    /// author's last choice; a save rejected on one of its fields opens it.
    pub(super) panel: Signal<bool>,
    /// The author's own summary, plain text (empty: none).
    pub(super) excerpt: Signal<String>,
    /// Whether the entry takes new comments (the Discussion section).
    pub(super) comments_open: Signal<bool>,
    /// What the server last had of the open entry, for the saved-state line.
    pub(super) save_state: SaveState,
    /// The trash, and what its actions reload.
    pub(super) trash: TrashCall,
}

/// Whether the open entry may be left: nothing unsaved, or the author agrees to
/// lose it. An uncommitted tag already counts as a change; it is committed only
/// once the author has agreed to leave, so staying changes nothing.
pub(super) fn editor_may_leave(ectx: EditorCtx) -> bool {
    if save_state::is_dirty(ectx) && !dom::confirm(&save_state::leave_question(&ectx.title.get())) {
        return false;
    }
    before_leaving_editor(ectx.kind, ectx.terms);
    save_state::forget(ectx);
    true
}

/// Open the media picker to set the post's featured image: an image already in the
/// library, or one uploaded from the picker's Upload tab — never a second copy of an
/// image that is already there.
///
/// If the editor has moved to a DIFFERENT document by the time the choice lands
/// (tracked via `editor_session`, like [`save_post`]'s stale guard), it is dropped
/// rather than featured on whatever post is now open.
pub(super) fn set_featured_via_picker(ectx: EditorCtx) {
    let EditorCtx {
        featured,
        editor_session,
        picker,
        ..
    } = ectx;
    let pick_gen = editor_session.get();
    picker.open(
        "Featured image",
        "Set featured image",
        std::rc::Rc::new(move |chosen: Chosen| {
            if let Some(f) = featured_choice(&chosen, pick_gen, editor_session.get()) {
                featured.set(Some(f));
            }
        }),
    );
}

/// The Editor view: the top bar, the toolbar, the sheet and the settings panel.
/// `posts`, `page_list` and `list_state` are the galley's, reloaded by the back
/// button; `page_list` and `templates` also feed the page settings' pickers.
#[component]
pub(super) fn editor_view(
    editor_ctx: EditorCtx,
    page_meta: PageMeta,
    posts: Signal<Vec<PostSummary>>,
    page_list: Signal<Vec<api::PageSummary>>,
    list_state: Signal<Load>,
    templates: Signal<Vec<api::TemplateOption>>,
) -> NodeHandle {
    let EditorCtx {
        editor,
        kind,
        title,
        slug,
        slug_follows,
        invalid,
        editor_session,
        saving,
        notice,
        auth,
        picker,
        panel,
        save_state,
        trash,
        ..
    } = editor_ctx;
    let view = auth.view;
    let tick = change_tick(editor);
    // Figures (images, galleries, layouts, spacers) are drawn as cards while the
    // editor shows; a layout's cells open in cell editors over the view.
    let colors = color::load(auth);
    let cells = CellEditor::new(
        picker,
        auth,
        style_menu::load(auth),
        font_size::load(auth),
        colors,
    );
    figure_card::register(editor, picker, Nesting { cells, depth: 0 });
    let hover = BlockHover::new();
    let shown = move || {
        tick.get();
        save_state::shown(
            saving.get(),
            editor_ctx.current_id.get().is_none(),
            save_state::is_dirty(editor_ctx),
        )
    };
    let noun = move || match kind.get() {
        EntityKind::Post => "post",
        EntityKind::Page => "page",
    };
    rsx! {
        // The theme's colours, for the text of every editor in the view (the post's own
        // and each cell's) to draw in.
        div { class: "ed", style: {move || color::color_vars(&colors.get())},
            div { class: "ed__work",
                div { class: "ed__top",
                header { class: "masthead",
                    div { class: "masthead__bar",
                        button {
                            class: "btn btn--quiet",
                            onclick: move || {
                                if !editor_may_leave(editor_ctx) {
                                    return;
                                }
                                notice.set(String::new());
                                trash.trash.flash.set(None);
                                match kind.get() {
                                    EntityKind::Post => load_posts(posts, list_state, trash.trash, auth),
                                    EntityKind::Page => load_pages(page_list, list_state, trash.trash, auth),
                                }
                                view.set(View::List);
                            },
                            {icon(__scope, Icon::Back)}
                            {move || match kind.get() {
                                EntityKind::Post => "Posts",
                                EntityKind::Page => "Pages",
                            }}
                        }
                        span { class: {move || shown().class()}, role: "status",
                            {move || save_state::words(shown(), save_state.saved_at.get(), save_state.now.get())}
                        }
                        span { class: "masthead__spacer" }
                        button {
                            class: "btn btn--quiet",
                            title: {move || editor_send::preview_title(&editor_ctx.status.get(), noun())},
                            onclick: move || match kind.get() {
                                EntityKind::Post => preview_post(editor_ctx),
                                EntityKind::Page => preview_page(editor_ctx, page_meta),
                            },
                            {icon(__scope, Icon::Eye)}
                            span { class: "btn-label", "Preview" }
                        }
                        button {
                            class: "btn btn--quiet ed__toggle",
                            id: TOGGLE_ID,
                            aria-pressed: {move || if panel.get() { "true" } else { "false" }},
                            aria-controls: PANEL_ID,
                            title: {move || if panel.get() { "Hide settings" } else { "Show settings" }},
                            onclick: move || panel.update(|open| *open = !*open),
                            {icon(__scope, Icon::Panel)}
                            span { class: "btn-label", "Settings" }
                        }
                        button {
                            class: "btn btn--primary",
                            style: "width:auto",
                            onclick: move || match kind.get() {
                                EntityKind::Post => save_post(editor_ctx),
                                EntityKind::Page => save_page(editor_ctx, page_meta),
                            },
                            {move || if saving.get() { "Saving\u{2026}" } else { save_label_now(editor_ctx) }}
                        }
                    }
                }
                {editor_toolbar(__scope, editor, tick, editor_session, notice, cells)}
                }
                if !notice.get().is_empty() {
                    // An alert, like the other screens' notices: it carries the
                    // save's refusals (a field the server named, a term that no
                    // longer exists, a document the bridge can't convert).
                    div { class: "editor__error", id: editor_fields::ERROR_BANNER_ID, role: "alert", {move || notice.get()} }
                }
                div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Body, "sheet")},
                    // The block handle follows the pointer anywhere over the sheet,
                    // its margins included, where the handle itself sits.
                    onmousemove: move || hover.track(),
                    onmouseleave: move || hover.leave(),
                    div { class: "sheet__col",
                        // The sheet's headline, not a form field: a one-row
                        // textarea set as the title, so a long title wraps. Its
                        // box grows with it: the wrapper's `data-value` mirrors
                        // the text into a hidden twin in the same grid cell
                        // (`.sheet__title-wrap` in styles/editor.rs). Controlled:
                        // the reactive `value` reflects an open or new entry and
                        // stays caret-safe (rinch writes the property only on a
                        // real change). A title is one line: Enter adds no break,
                        // and `retitle` folds a pasted one into a space.
                        div { class: "sheet__title-wrap", data-value: {move || title.get()},
                            textarea {
                                class: "sheet__title",
                                rows: "1",
                                aria-label: "Title",
                                value: {move || title.get()},
                                placeholder: "Untitled",
                                spellcheck: "false",
                                oninput: move |v: String| editor_fields::retitle(title, slug, slug_follows, v),
                                onkeydown: move |k: &KeyEventData| k.key == "Enter",
                            }
                        }
                        {permalink_line(__scope, editor_ctx, page_meta, page_list)}
                        Editor { editor: editor.get(), content: "", tab_behavior: TabBehavior::IndentInListsAndTables,
                            {block_handles(__scope, editor, tick, editor_session, notice, picker, hover)}
                        }
                    }
                }
                {doc_stats(__scope, editor, tick)}
            }
            {settings_panel(__scope, editor_ctx, page_meta, page_list, templates)}
            {cell_editor_host(__scope, cells, editor_session)}
        }
    }
}
