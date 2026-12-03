//! The Editor view (the sheet), shared by posts and pages: [`EditorCtx`], the
//! editor's per-document signals, and the view itself (masthead, meta fields,
//! toolbar and the rich-text sheet). Opening, saving and previewing live in
//! `post_editor` and `page_editor`.

use rinch::prelude::*;
use rinch_web::{Editor, EditorHandle, TabBehavior};

use super::content_list::{load_pages, load_posts};
use super::editor_fields::{self, EditorField, Invalid};
use super::media_picker::{Chosen, Picker, featured_choice};
use super::meta_fields::{featured_field, page_meta_fields, slug_field, status_field};
use super::page_editor::{PageMeta, preview_page, save_page};
use super::post_editor::{preview_post, save_post};
use super::publish_date::{PublishDate, publish_date_field, save_label_now};
use super::taxonomy::{TaxonomyPanel, TermsCtx, VocabLoad, before_leaving_editor};
use super::toolbar::editor_toolbar;
use super::{AuthCtx, EntityKind, Load, View, api, editor_send};
use crate::api::PostSummary;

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

/// The editor masthead's "you are here" label — the post title, or a neutral
/// placeholder while it's still empty (a fresh post, or one whose title was cleared).
fn masthead_title(title: &str) -> String {
    if title.trim().is_empty() {
        "Untitled".to_owned()
    } else {
        title.to_owned()
    }
}

/// The Editor view: the masthead (back, Preview, Save), the meta fields, the
/// toolbar and the sheet. A post also gets its taxonomy panels; a page gets
/// its hierarchy meta (parent, order, template) instead. `posts`, `page_list`
/// and `list_state` are the galley's, reloaded by the back button;
/// `page_list` and `templates` also feed the page meta pickers.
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
        terms,
        saving,
        notice,
        auth,
        picker,
        ..
    } = editor_ctx;
    let view = auth.view;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    button {
                        class: "btn btn--quiet",
                        onclick: move || {
                            notice.set(String::new());
                            before_leaving_editor(kind, terms);
                            match kind.get() {
                                EntityKind::Post => load_posts(posts, list_state, auth),
                                EntityKind::Page => load_pages(page_list, list_state, auth),
                            }
                            view.set(View::List);
                        },
                        {move || match kind.get() {
                            EntityKind::Post => "\u{2190} Posts",
                            EntityKind::Page => "\u{2190} Pages",
                        }}
                    }
                    span { class: "masthead__sep", "\u{00B7}" }
                    span { class: "masthead__here", {move || masthead_title(&title.get())} }
                    span { class: "masthead__spacer" }
                    button {
                        class: "btn btn--quiet",
                        style: "width:auto",
                        title: {move || editor_send::preview_title(&editor_ctx.status.get(), match kind.get() {
                            EntityKind::Post => "post",
                            EntityKind::Page => "page",
                        })},
                        onclick: move || match kind.get() {
                            EntityKind::Post => preview_post(editor_ctx),
                            EntityKind::Page => preview_page(editor_ctx, page_meta),
                        },
                        "Preview"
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
            div { class: "wrap",
                div { class: "editor__meta",
                    {slug_field(__scope, editor_ctx)}
                    {status_field(__scope, editor_ctx)}
                    {publish_date_field(__scope, editor_ctx)}
                    {featured_field(__scope, editor_ctx)}
                    // ── Page-only hierarchy meta (hidden while editing a Post) ──
                    if matches!(kind.get(), EntityKind::Page) {
                        {page_meta_fields(__scope, editor_ctx, page_meta, page_list, templates)}
                    }
                }
                if !notice.get().is_empty() {
                    // C13: matches the role="alert" already given to
                    // View::Terms/TermEditor/TaxonomyPanel's own
                    // notices (SF13) — this was the one surface left
                    // behind, despite carrying two of SF13's OWN named
                    // taxonomy error states (B10b's "category/tag no
                    // longer exists" and the inline-tag archive-path
                    // 409) plus B8's buffer-validation message.
                    div { class: "editor__error", id: editor_fields::ERROR_BANNER_ID, role: "alert", {move || notice.get()} }
                }
                {editor_toolbar(__scope, editor, editor_session, notice, auth, picker)}
                if matches!(kind.get(), EntityKind::Post) {
                    div { class: "editor__body",
                        div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Body, "sheet")},
                            div { class: "sheet__inner",
                                // The sheet's headline, not a form field: a plain
                                // input styled as the title (no label chrome).
                                input {
                                    class: "sheet__title",
                                    aria-label: "Title",
                                    value: {move || title.get()},
                                    placeholder: "Untitled",
                                    spellcheck: "false",
                                    oninput: move |v: String| editor_fields::retitle(title, slug, slug_follows, v),
                                }
                                Editor { editor: editor.get(), content: "", tab_behavior: TabBehavior::IndentInListsAndTables }
                            }
                        }
                        div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Terms, "editor__below")},
                            // C15/B7/Q5: ONE shared live region for every
                            // chip/checkbox/tag action across BOTH taxonomy
                            // panels (never per-panel — an action only ever
                            // touches one taxonomy at a time, so one region
                            // suffices and avoids two competing announcers).
                            div { class: "sr-only", aria-live: "polite", {move || terms.live_announce.get()} }
                            // SF3 remnant: `TaxonomyPanel` only exists per
                            // ENTRY of `terms.taxonomies` — while that list is
                            // empty (still loading, genuinely no taxonomies
                            // configured, OR the fetch failed), there is
                            // nothing to iterate and so no panel to show a
                            // Loading/Error/Empty state INSIDE. This covers
                            // exactly that gap, so a failed load reads as an
                            // honest error, not silence indistinguishable from
                            // "no taxonomies exist yet".
                            if terms.taxonomies.get().is_empty() {
                                match terms.vocab_load.get() {
                                    VocabLoad::Loading => p { class: "panelstate", "Loading categories\u{2026}" },
                                    VocabLoad::Error => p { class: "panelerror", role: "alert", "Couldn't load categories \u{2014} your existing assignments are preserved." },
                                    VocabLoad::Ready => p { class: "panelstate", "No categories or tags are set up yet." },
                                }
                            }
                            for tax in terms.taxonomies.get() {
                                TaxonomyPanel { key: tax.id, tax: tax, terms: terms }
                            }
                        }
                    }
                } else {
                    div { class: {move || editor_fields::field_class(invalid, notice, EditorField::Body, "sheet")},
                        div { class: "sheet__inner",
                            // The title is the headline set on the sheet (per the
                            // mockup). Controlled like the slug field: the reactive
                            // `value` reflects an `open_page`/`new_page` load and stays
                            // caret-safe (rinch writes the property only on a real change).
                            // Typing here live-updates the masthead, which reads the
                            // same signal.
                            input {
                                class: "sheet__title",
                                aria-label: "Title",
                                value: {move || title.get()},
                                placeholder: "Untitled",
                                spellcheck: "false",
                                oninput: move |v: String| editor_fields::retitle(title, slug, slug_follows, v),
                            }
                            Editor { editor: editor.get(), content: "", tab_behavior: TabBehavior::IndentInListsAndTables }
                        }
                    }
                }
            }
        }
    }
}
