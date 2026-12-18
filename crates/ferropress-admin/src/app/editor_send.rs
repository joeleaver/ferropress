//! What the post and page editors share around loading a document and sending a
//! save or preview: reading the sheet, clearing the last error, showing a rejection
//! on the field it names, the "Saved" toast, and the preview tab.

use ferropress_editor_bridge as bridge;
use gloo_timers::future::TimeoutFuture;
use rinch_editor_core::Schema;

use super::editor_fields::{self, EditorField};
use super::editor_screen::save_state;
use super::publish_date;
use super::{EditorCtx, View, api, figure_store, focus_field};

/// An empty `BlockTree`: what a new entry starts from, and the fallback when a
/// stored document can't be loaded.
pub(super) fn empty_tree() -> serde_json::Value {
    serde_json::json!({ "schema_version": 1, "blocks": [] })
}

/// Load `block_tree` into the shared editor. A tree the editor can't load leaves an
/// EMPTY document and a warning (naming `noun`, "post" or "page") rather than
/// corrupting the content.
pub(super) fn load_document(ectx: EditorCtx, block_tree: &serde_json::Value, noun: &str) {
    let schema = Schema::starter_kit();
    let handle = ectx.editor.get();
    match figure_store::with(|figures| {
        bridge::block_tree_json_to_node(&schema, block_tree, figures)
    }) {
        Ok(node) => handle.load_doc(node),
        Err(e) => {
            if let Ok(node) = figure_store::with(|figures| {
                bridge::block_tree_json_to_node(&schema, &empty_tree(), figures)
            }) {
                handle.load_doc(node);
            }
            ectx.notice.set(format!(
                "This {noun} uses content the editor couldn't load ({e}). Saving will overwrite it."
            ));
        }
    }
    // A load starts a new history: the last document's figures can go.
    figure_store::collect_now();
}

/// Reset the fields every entry has to a blank draft and clear the shared editor.
/// A fresh document takes over the editor, so the session is bumped: a
/// still-in-flight save or open can no longer write its result back here. The
/// caller sets its own fields, then [`show_new`].
pub(super) fn start_blank(ectx: EditorCtx) {
    ectx.editor_session.update(|g| *g += 1);
    ectx.notice.set(String::new());
    ectx.invalid.set(None);
    ectx.title.set(String::new());
    ectx.slug.set(String::new());
    ectx.slug_follows.set(true);
    ectx.status.set("draft".to_owned());
    ectx.featured.set(None);
    ectx.excerpt.set(String::new());
    ectx.comments_open.set(true);
    ectx.publish.seed(None);
    ectx.current_id.set(None);
    let schema = Schema::starter_kit();
    if let Ok(node) = figure_store::with(|figures| {
        bridge::block_tree_json_to_node(&schema, &empty_tree(), figures)
    }) {
        ectx.editor.get().load_doc(node);
    }
    figure_store::collect_now();
}

/// The fields every entry has, as an entry was loaded with them.
pub(super) struct Common {
    pub id: u64,
    pub title: String,
    pub slug: String,
    pub status: String,
    pub featured: Option<api::FeaturedMedia>,
    /// The publish date, a site wall-clock, and the site zone it is in.
    pub publish_date: Option<String>,
    pub timezone: String,
    pub excerpt: String,
    pub comments_open: bool,
}

/// What the server said about a loaded or saved entry beyond its fields: when it
/// stored it and the address it is served at.
pub(super) struct Stored {
    pub updated_at: Option<i64>,
    pub permalink: String,
}

/// Seed the fields every entry has from a loaded one; the slug follows the title
/// only while the entry is unpublished and its slug is still the title's.
pub(super) fn seed_common(ectx: EditorCtx, loaded: Common) {
    let Common {
        id,
        title,
        slug,
        status,
        featured,
        publish_date,
        timezone,
        excerpt,
        comments_open,
    } = loaded;
    ectx.invalid.set(None);
    ectx.excerpt.set(excerpt);
    ectx.comments_open.set(comments_open);
    ectx.slug_follows
        .set(editor_fields::follows_title(&status, &slug, &title));
    ectx.title.set(title);
    ectx.slug.set(slug);
    ectx.status.set(status);
    ectx.featured.set(featured);
    publish_date::seed_loaded(ectx, publish_date, timezone);
    ectx.current_id.set(Some(id));
}

/// Read the sheet back as `BlockTree` JSON. A document the bridge can't convert is
/// shown as a Body error and gives `None`.
pub(super) fn read_sheet(ectx: EditorCtx) -> Option<serde_json::Value> {
    let node = ectx.editor.get().doc();
    match figure_store::with(|figures| bridge::node_to_block_tree_json(&node, figures)) {
        Ok(tree) => Some(tree),
        Err(e) => {
            show_rejection(
                ectx,
                Some(EditorField::Body),
                format!("Couldn't prepare the document to save: {e}"),
            );
            None
        }
    }
}

/// The slug as the author left it (compared after the save, see
/// [`editor_fields::after_saved`]) and as sent: trimmed, and empty when the server
/// should derive it from the title.
pub(super) fn slug_to_send(ectx: EditorCtx) -> (String, String) {
    let raw = ectx.slug.get();
    let sent = raw.trim().to_owned();
    (raw, sent)
}

/// A send is starting: the last error no longer applies.
pub(super) fn start_sending(ectx: EditorCtx) {
    ectx.notice.set(String::new());
    ectx.invalid.set(None);
    ectx.saving.set(true);
}

/// Show `message` in the banner and mark and focus `field`, if any — opening the
/// settings panel first when the field is in it.
pub(super) fn show_rejection(ectx: EditorCtx, field: Option<EditorField>, message: String) {
    if field.is_some_and(EditorField::in_settings_panel) {
        ectx.panel.set(true);
    }
    if let Some(id) = editor_fields::reject(ectx.invalid, ectx.notice, field, message) {
        focus_field(id);
    }
}

/// Show a save the server refused, on the field it named.
pub(super) fn show_server_rejection(ectx: EditorCtx, rejection: api::Rejection) {
    let field = rejection.field.as_deref().and_then(EditorField::from_wire);
    show_rejection(ectx, field, rejection.message);
}

/// A save landed on the entry still open: show the slug the server stored and
/// stop following the title once it is published.
pub(super) fn settle_slug(ectx: EditorCtx, sent_slug: &str, saved_slug: String, status: &str) {
    editor_fields::after_saved(ectx.slug, ectx.slug_follows, sent_slug, saved_slug, status);
}

/// Stamp the "Saved" toast for a moment.
pub(super) async fn flash_saved(ectx: EditorCtx) {
    ectx.toast.set(true);
    TimeoutFuture::new(1600).await;
    ectx.toast.set(false);
}

/// The Preview button's tooltip. Preview SAVES first (the preview route renders the
/// stored entry), so it says what that save does for the status the entry is about
/// to be saved with: a published entry's live page changes too. `noun` is "post" or
/// "page".
pub(super) fn preview_title(status: &str, noun: &str) -> String {
    match status {
        "published" => format!(
            "Save your changes, then open this {noun} in a new tab. Saving updates the live {noun} too."
        ),
        "scheduled" => {
            format!(
                "Save, then open this scheduled {noun} in a new tab, as it will look when it goes live."
            )
        }
        "private" => format!("Save, then open this private {noun} in a new tab."),
        "draft" => {
            "Save this draft, then open it in a new tab to see how it will look on the site."
                .to_owned()
        }
        _ => {
            format!("Save, then open this {noun} in a new tab to see how it will look on the site.")
        }
    }
}

/// Open the preview tab NOW, in the trusted click, so the pop-up blocker lets it
/// through (an `open()` from an async continuation isn't user-initiated). It starts
/// blank; [`steer_preview`] points it at the draft once the save lands.
pub(super) fn open_preview_tab(ectx: EditorCtx) -> Option<web_sys::Window> {
    let win =
        web_sys::window().and_then(|w| w.open_with_url_and_target("", "_blank").ok().flatten());
    if win.is_none() {
        show_rejection(
            ectx,
            None,
            "Couldn't open a preview tab — allow pop-ups for this site.".to_owned(),
        );
    }
    win
}

/// Point the preview tab at the saved draft.
pub(super) fn steer_preview(ectx: EditorCtx, win: &web_sys::Window, path: &str) {
    if win.location().set_href(path).is_err() {
        ectx.notice
            .set("Saved, but couldn't open the preview.".to_owned());
    }
}

/// Close the preview tab after a failed save, and route a 401 back to login.
/// Returns the rejection to show, if there is one.
pub(super) fn preview_failed(
    ectx: EditorCtx,
    win: &web_sys::Window,
    error: api::SaveError,
) -> Option<api::Rejection> {
    let _ = win.close();
    rejection_or_login(ectx, error)
}

/// A 401 routes back to login (`None`); any other failure is the rejection to show.
pub(super) fn rejection_or_login(ectx: EditorCtx, error: api::SaveError) -> Option<api::Rejection> {
    match error {
        api::SaveError::Unauthorized => {
            ectx.auth.session_expired();
            None
        }
        api::SaveError::Rejected(rejection) => Some(rejection),
    }
}

/// Show a loaded entry in the editor, once every field and the document are in:
/// what is on screen is what the server has.
pub(super) fn show_loaded(ectx: EditorCtx, stored: Stored) {
    save_state::mark_clean(ectx, stored.updated_at, Some(stored.permalink));
    ectx.auth.view.set(View::Editor);
}

/// Show a new entry in the editor, once its blank fields are set: nothing of it
/// is on the server yet.
pub(super) fn show_new(ectx: EditorCtx) {
    save_state::mark_clean(ectx, None, None);
    ectx.auth.view.set(View::Editor);
}

/// A save landed on the entry still open. `sent` is the entry as sent and
/// `unchanged` whether it still was when the answer came; call this after the
/// answer's slug, date and terms are settled.
pub(super) fn saved(ectx: EditorCtx, sent: save_state::Snapshot, unchanged: bool, stored: Stored) {
    save_state::mark_saved(ectx, sent, unchanged, stored.updated_at, stored.permalink);
}

#[cfg(test)]
mod tests {
    use super::preview_title;

    #[test]
    fn a_published_entry_is_never_called_a_draft() {
        let title = preview_title("published", "post");
        assert!(!title.contains("draft"), "{title}");
        assert!(title.contains("live post"), "{title}");
    }

    #[test]
    fn each_status_names_what_the_save_does() {
        assert!(preview_title("draft", "page").contains("draft"));
        assert!(preview_title("pending", "post").contains("this post"));
        assert!(preview_title("scheduled", "page").contains("scheduled page"));
        assert!(preview_title("private", "post").contains("private post"));
    }
}
