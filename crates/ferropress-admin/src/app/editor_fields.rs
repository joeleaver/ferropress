//! The post/page editor's per-field state: the slug that follows the title until
//! the author takes it over, and which control a failed save names.
//!
//! **Slug follows title (WordPress behavior).** While a draft's slug is untouched it
//! is the title run through [`ferropress_core::slugify`] — the SAME function the
//! server uses to derive a missing slug (`content_ops::resolve_slug`) and to slug
//! term names, so the slug the editor shows is the one the server would store. It
//! stops following once the author types in the slug field, or once the entry is
//! published (a live permalink must not move because the headline was retouched).
//!
//! **Field errors.** The server names the field a 400/409 is about (`field` in its
//! error body). [`EditorField::from_wire`] maps that onto the editor control, which
//! is outlined and focused. Before this, the generic banner rendered just under
//! the meta strip, so whatever sat above it (Status) looked like the culprit.

use ferropress_core::{Status, slugify};
use rinch::prelude::*;

/// The slug input's id (the meta strip's "Slug" label points at it).
pub(super) const SLUG_INPUT_ID: &str = "fp-post-slug";
/// The Status picker's trigger id.
pub(super) const STATUS_ID: &str = "fp-editor-status";
/// The featured-image control's id (the "Set featured image" or "Remove" button,
/// whichever is showing).
pub(super) const FEATURED_ID: &str = "fp-featured";
/// The page Parent picker's trigger id.
pub(super) const PARENT_ID: &str = "fp-page-parent";
/// The page Template picker's trigger id.
pub(super) const TEMPLATE_ID: &str = "fp-page-template";
/// The publish date control (the date/time input, or "Set date" while it has none).
pub(super) const PUBLISH_DATE_ID: &str = "fp-publish-date";
/// The Excerpt textarea in the settings panel.
pub(super) const EXCERPT_ID: &str = "fp-excerpt";
/// The editor's error banner, which an invalid control names in `aria-describedby`.
pub(super) const ERROR_BANNER_ID: &str = "fp-editor-error";

/// An editor control a save can fail on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditorField {
    Slug,
    Status,
    /// The document itself (an invalid block tree).
    Body,
    FeaturedImage,
    /// The Categories/Tags panels (an assigned term or a new inline tag).
    Terms,
    Parent,
    Template,
    /// The publish date (a malformed or nonexistent time, or a schedule without one).
    PublishDate,
    /// The excerpt (too long).
    Excerpt,
}

impl EditorField {
    /// The control a server error's `field` names; `None` for a name the editor
    /// has no control for (the banner alone then carries the message).
    pub(super) fn from_wire(field: &str) -> Option<Self> {
        Some(match field {
            "slug" => Self::Slug,
            "status" => Self::Status,
            "block_tree" => Self::Body,
            "featured_media" => Self::FeaturedImage,
            "terms" | "new_terms" => Self::Terms,
            "parent" => Self::Parent,
            "template" => Self::Template,
            "publish_date" => Self::PublishDate,
            "excerpt" => Self::Excerpt,
            _ => return None,
        })
    }

    /// Whether the field's control is in the editor's settings panel (everything
    /// but the document itself, which is the sheet).
    pub(super) fn in_settings_panel(self) -> bool {
        !matches!(self, Self::Body)
    }

    /// The id of the element to focus when this field is rejected. The document
    /// body and the taxonomy panels are regions, not one control, so they are only
    /// outlined.
    pub(super) fn control_id(self) -> Option<&'static str> {
        match self {
            Self::Slug => Some(SLUG_INPUT_ID),
            Self::Status => Some(STATUS_ID),
            Self::FeaturedImage => Some(FEATURED_ID),
            Self::Parent => Some(PARENT_ID),
            Self::Template => Some(TEMPLATE_ID),
            Self::PublishDate => Some(PUBLISH_DATE_ID),
            Self::Excerpt => Some(EXCERPT_ID),
            Self::Body | Self::Terms => None,
        }
    }
}

/// A field a failed save named, with the message that explains it. The highlight
/// shows only while that message is the one in the banner, so a later, unrelated
/// notice (an upload failure, say) never leaves a stale outline behind.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Invalid {
    pub field: EditorField,
    pub message: String,
}

/// Whether `field` is the one the banner's current message is about.
pub(super) fn is_invalid(
    invalid: Signal<Option<Invalid>>,
    notice: Signal<String>,
    field: EditorField,
) -> bool {
    invalid
        .get()
        .is_some_and(|i| i.field == field && i.message == notice.get())
}

/// The banner's message, repeated at the top of the settings panel, while it is
/// about a field there: below 1100px the panel overlays the sheet and covers
/// the banner itself. `None` while the message is about the document or there
/// is none.
pub(super) fn panel_notice(invalid: Option<Invalid>, notice: &str) -> Option<String> {
    invalid
        .filter(|i| i.field.in_settings_panel() && !notice.is_empty() && i.message == notice)
        .map(|i| i.message)
}

/// The `class` for an element whose look marks `field` invalid: `base`, plus the
/// BEM `base--invalid` modifier while the banner is about that field.
pub(super) fn field_class(
    invalid: Signal<Option<Invalid>>,
    notice: Signal<String>,
    field: EditorField,
    base: &str,
) -> String {
    if is_invalid(invalid, notice, field) {
        format!("{base} {base}--invalid")
    } else {
        base.to_owned()
    }
}

/// Show a failed save: the message in the banner and, when the server named one,
/// that field marked invalid. Returns the control to focus.
pub(super) fn reject(
    invalid: Signal<Option<Invalid>>,
    notice: Signal<String>,
    field: Option<EditorField>,
    message: String,
) -> Option<&'static str> {
    invalid.set(field.map(|field| Invalid {
        field,
        message: message.clone(),
    }));
    notice.set(message);
    field.and_then(EditorField::control_id)
}

/// The slug a title gives: [`slugify`]'s, or empty when nothing in the title
/// survives (the server then asks the author to enter one).
pub(super) fn slug_for_title(title: &str) -> String {
    slugify(title).unwrap_or_default()
}

/// Whether `status` is a published state (published, scheduled or private), by the
/// same [`Status::is_publish_state`] the server's publish checks use. An unknown
/// string is not.
pub(super) fn is_publish_state(status: &str) -> bool {
    serde_json::from_value::<Status>(serde_json::Value::String(status.to_owned()))
        .is_ok_and(Status::is_publish_state)
}

/// Whether a loaded entry's slug should keep following its title: it is not
/// published, and its slug is still exactly what its title gives (so the author
/// never set one of their own). A fresh entry (empty title and slug) follows.
pub(super) fn follows_title(status: &str, slug: &str, title: &str) -> bool {
    !is_publish_state(status) && slug == slug_for_title(title)
}

/// A title as one line: each line break (a pasted one; Enter adds none) is a
/// space, as a single-line field would have it.
fn one_line(value: String) -> String {
    if !value.contains(['\n', '\r']) {
        return value;
    }
    value.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

/// The title field changed: store it (as one line) and, while the slug
/// follows, re-derive it.
pub(super) fn retitle(
    title: Signal<String>,
    slug: Signal<String>,
    follows: Signal<bool>,
    value: String,
) {
    let value = one_line(value);
    if follows.get() {
        slug.set(slug_for_title(&value));
    }
    title.set(value);
}

/// The author typed in the slug field: it is theirs now and stops following.
pub(super) fn edit_slug(slug: Signal<String>, follows: Signal<bool>, value: String) {
    follows.set(false);
    slug.set(value);
}

/// A save landed. Show the slug the server stored (it derives one when the editor
/// sent an empty slug) unless the field changed while the save was in flight, and
/// stop following once the entry is published.
pub(super) fn after_saved(
    slug: Signal<String>,
    follows: Signal<bool>,
    sent_slug: &str,
    saved_slug: String,
    saved_status: &str,
) {
    if slug.get() == sent_slug && !saved_slug.is_empty() {
        slug.set(saved_slug);
    }
    if is_publish_state(saved_status) {
        follows.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_server_field_maps_to_its_control() {
        let cases = [
            ("slug", EditorField::Slug),
            ("status", EditorField::Status),
            ("block_tree", EditorField::Body),
            ("featured_media", EditorField::FeaturedImage),
            ("terms", EditorField::Terms),
            ("new_terms", EditorField::Terms),
            ("parent", EditorField::Parent),
            ("template", EditorField::Template),
            ("publish_date", EditorField::PublishDate),
            ("excerpt", EditorField::Excerpt),
        ];
        for (wire, field) in cases {
            assert_eq!(EditorField::from_wire(wire), Some(field), "{wire}");
        }
        assert_eq!(EditorField::from_wire("menu_order"), None);
        assert_eq!(EditorField::from_wire(""), None);
    }

    #[test]
    fn a_rejected_slug_marks_the_slug_not_the_status() {
        let invalid = Signal::new(None);
        let notice = Signal::new(String::new());
        let focus = reject(
            invalid,
            notice,
            EditorField::from_wire("slug"),
            "slug taken".to_owned(),
        );
        assert_eq!(focus, Some(SLUG_INPUT_ID));
        assert_eq!(notice.get(), "slug taken");
        assert!(is_invalid(invalid, notice, EditorField::Slug));
        assert!(!is_invalid(invalid, notice, EditorField::Status));
    }

    #[test]
    fn only_the_named_field_gets_the_invalid_modifier() {
        let invalid = Signal::new(None);
        let notice = Signal::new(String::new());
        reject(
            invalid,
            notice,
            Some(EditorField::Terms),
            "tag clash".to_owned(),
        );
        assert_eq!(
            field_class(invalid, notice, EditorField::Terms, "panelx__terms"),
            "panelx__terms panelx__terms--invalid"
        );
        assert_eq!(
            field_class(invalid, notice, EditorField::Body, "sheet"),
            "sheet"
        );
    }

    #[test]
    fn a_rejection_without_a_field_marks_nothing() {
        let invalid = Signal::new(None);
        let notice = Signal::new(String::new());
        assert_eq!(reject(invalid, notice, None, "boom".to_owned()), None);
        assert_eq!(notice.get(), "boom");
        assert_eq!(invalid.get(), None);
    }

    #[test]
    fn the_highlight_goes_when_its_message_does() {
        let invalid = Signal::new(None);
        let notice = Signal::new(String::new());
        reject(invalid, notice, Some(EditorField::Status), "bad".to_owned());
        notice.set("Featured image upload failed".to_owned());
        assert!(!is_invalid(invalid, notice, EditorField::Status));
        notice.set(String::new());
        assert!(!is_invalid(invalid, notice, EditorField::Status));
    }

    #[test]
    fn the_panel_repeats_only_a_current_message_about_one_of_its_fields() {
        let about = |field| {
            Some(Invalid {
                field,
                message: "That slug is taken.".into(),
            })
        };
        assert_eq!(
            panel_notice(about(EditorField::Slug), "That slug is taken."),
            Some("That slug is taken.".into())
        );
        // The document's own rejection stays on the sheet.
        assert_eq!(
            panel_notice(about(EditorField::Body), "That slug is taken."),
            None
        );
        // A newer notice replaced the message the field was flagged for.
        assert_eq!(panel_notice(about(EditorField::Slug), "Saved."), None);
        assert_eq!(panel_notice(about(EditorField::Slug), ""), None);
        assert_eq!(panel_notice(None, "That slug is taken."), None);
    }

    #[test]
    fn every_field_but_the_document_is_in_the_settings_panel() {
        assert!(!EditorField::Body.in_settings_panel());
        for field in [
            EditorField::Slug,
            EditorField::Status,
            EditorField::FeaturedImage,
            EditorField::Terms,
            EditorField::Parent,
            EditorField::Template,
            EditorField::PublishDate,
        ] {
            assert!(field.in_settings_panel(), "{field:?}");
        }
    }

    #[test]
    fn regions_are_outlined_not_focused() {
        assert_eq!(EditorField::Body.control_id(), None);
        assert_eq!(EditorField::Terms.control_id(), None);
    }

    #[test]
    fn a_pasted_line_break_in_a_title_is_a_space() {
        let title = Signal::new(String::new());
        let slug = Signal::new(String::new());
        let follows = Signal::new(true);
        retitle(title, slug, follows, "One\ntwo\r\nthree\rfour".to_owned());
        assert_eq!(title.get(), "One two three four");
        assert_eq!(slug.get(), "one-two-three-four");
    }

    #[test]
    fn a_new_drafts_slug_follows_its_title() {
        let title = Signal::new(String::new());
        let slug = Signal::new(String::new());
        let follows = Signal::new(follows_title("draft", "", ""));
        assert!(follows.get());
        retitle(title, slug, follows, "Hello, Slug World!".to_owned());
        assert_eq!(title.get(), "Hello, Slug World!");
        assert_eq!(slug.get(), "hello-slug-world");
        retitle(title, slug, follows, "Café 日本語".to_owned());
        assert_eq!(
            slug.get(),
            "cafe-日本語",
            "accents fold, other scripts stay"
        );
        retitle(title, slug, follows, "🎉 ★".to_owned());
        assert_eq!(slug.get(), "", "an unsluggable title leaves the slug empty");
    }

    #[test]
    fn typing_a_slug_stops_it_following() {
        let title = Signal::new(String::new());
        let slug = Signal::new(String::new());
        let follows = Signal::new(true);
        retitle(title, slug, follows, "First".to_owned());
        edit_slug(slug, follows, "my-own".to_owned());
        retitle(title, slug, follows, "Second".to_owned());
        assert_eq!(slug.get(), "my-own");
    }

    #[test]
    fn an_opened_entry_follows_only_while_unpublished_and_untouched() {
        assert!(follows_title("draft", "hello-world", "Hello world"));
        assert!(follows_title("pending", "hello-world", "Hello world"));
        assert!(!follows_title("draft", "custom", "Hello world"));
        for status in ["published", "scheduled", "private"] {
            assert!(
                !follows_title(status, "hello-world", "Hello world"),
                "{status}"
            );
        }
    }

    #[test]
    fn publishing_freezes_the_slug() {
        let title = Signal::new("Hello".to_owned());
        let slug = Signal::new("hello".to_owned());
        let follows = Signal::new(true);
        after_saved(slug, follows, "hello", "hello".to_owned(), "draft");
        assert!(follows.get(), "a saved draft keeps following");
        after_saved(slug, follows, "hello", "hello".to_owned(), "published");
        assert!(!follows.get());
        retitle(title, slug, follows, "Retitled".to_owned());
        assert_eq!(slug.get(), "hello");
    }

    #[test]
    fn the_stored_slug_replaces_an_empty_one() {
        let slug = Signal::new(String::new());
        let follows = Signal::new(false);
        after_saved(slug, follows, "", "derived-by-server".to_owned(), "draft");
        assert_eq!(slug.get(), "derived-by-server");
    }

    #[test]
    fn a_slug_edited_during_the_save_is_kept() {
        let slug = Signal::new("typed-meanwhile".to_owned());
        let follows = Signal::new(false);
        after_saved(slug, follows, "", "derived-by-server".to_owned(), "draft");
        assert_eq!(slug.get(), "typed-meanwhile");
    }
}
