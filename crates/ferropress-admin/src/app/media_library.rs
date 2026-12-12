//! The Media screen (`View::Media`): every image the user may manage, a page at a
//! time, with search and upload; selecting one opens the inspector beside the grid
//! (its facts, its alt text, its old URLs, where it is used, and Delete).
//!
//! Delete is offered only while nothing uses the image. The server refuses a delete
//! of media still in use (409, naming each use) because a cascade would leave
//! published pages with broken images; the inspector shows the same list up front,
//! so the button is disabled with the reason beside it rather than failing on click.
//!
//! Design: `design/media-mockup.html`.

use std::rc::Rc;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::media_browse::{Browser, count_label, media_search, proof_grid, proof_name};
use super::media_old_paths::old_paths;
use super::media_upload::{ImageFile, human_size, open_image_picker, upload};
use super::modal::close_on_escape;
use super::{AuthCtx, Load, View, api, confirm, focus_field};

/// The inspector's Close button, focused when the details open as a sheet.
const CLOSE_ID: &str = "fp-media-close";

/// Below this the details open as a sheet over the grid (`styles/media.rs`).
const SHEET_QUERY: &str = "(max-width: 899px)";

/// Whether the details show as a sheet covering the grid (a narrow window).
fn shows_as_sheet() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media(SHEET_QUERY).ok().flatten())
        .is_some_and(|q| q.matches())
}

/// Where the alt-text edit stands.
#[derive(Clone, Copy, PartialEq, Debug)]
enum AltState {
    Idle,
    Saving,
    Saved,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct MediaScreen {
    browser: Browser,
    /// The inspected image's detail (its usage included).
    detail: Signal<Option<api::MediaDetail>>,
    detail_load: Signal<Load>,
    /// Bumped per detail fetch, so a slow answer for an image no longer selected is
    /// dropped.
    detail_generation: Signal<u64>,
    alt: Signal<String>,
    alt_state: Signal<AltState>,
    deleting: Signal<bool>,
    /// Uploads still in flight.
    uploading: Signal<usize>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl MediaScreen {
    pub(super) fn new(notice: Signal<String>, view: Signal<View>, auth: AuthCtx) -> Self {
        MediaScreen {
            browser: Browser::new(),
            detail: Signal::new(None),
            detail_load: Signal::new(Load::Loading),
            detail_generation: Signal::new(0),
            alt: Signal::new(String::new()),
            alt_state: Signal::new(AltState::Idle),
            deleting: Signal::new(false),
            uploading: Signal::new(0),
            notice,
            view,
            auth,
        }
    }

    /// Show the screen from its first page, nothing inspected.
    pub(super) fn open(self) {
        self.notice.set(String::new());
        self.close_detail();
        self.view.set(View::Media);
        self.browser.open(self.auth);
    }

    /// Inspect image `id`: fetch its detail (and usage).
    fn inspect(self, id: u64) {
        self.browser.selected.set(Some(id));
        self.detail_generation.update(|g| *g += 1);
        let generation = self.detail_generation.get();
        // Drop the previous image's detail now, so its alt field and Delete button
        // can't act on it while this one loads.
        self.detail.set(None);
        self.detail_load.set(Load::Loading);
        self.alt_state.set(AltState::Idle);
        // As a sheet the details cover the grid, so focus moves into them (Close,
        // which Escape also does) rather than staying on a proof underneath.
        if shows_as_sheet() {
            focus_field(CLOSE_ID);
        }
        spawn_local(async move {
            let result = api::get_media(id).await;
            if !self.detail.is_alive() || self.detail_generation.get() != generation {
                return;
            }
            match result {
                Ok(d) => {
                    self.alt.set(d.summary.alt.clone());
                    self.detail.set(Some(d));
                    self.detail_load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.detail_load.set(Load::Error);
                    // Only worth saying while the Media screen is showing.
                    if self.view.get() == View::Media {
                        self.notice.set(e);
                    }
                }
            }
        });
    }

    /// Close the inspector.
    fn close_detail(self) {
        self.detail_generation.update(|g| *g += 1);
        self.browser.selected.set(None);
        self.detail.set(None);
        self.alt_state.set(AltState::Idle);
    }

    /// Save the alt text of the inspected image.
    fn save_alt(self) {
        let Some(id) = self.detail.with(|d| d.as_ref().map(|d| d.summary.id)) else {
            return;
        };
        if self.alt_state.get() == AltState::Saving {
            return;
        }
        let text = self.alt.get().trim().to_owned();
        self.alt_state.set(AltState::Saving);
        self.notice.set(String::new());
        spawn_local(async move {
            let result = api::update_media_alt(id, &text).await;
            if !self.detail.is_alive() {
                return;
            }
            match result {
                Ok(d) => {
                    // The grid's "No alt text" note follows the saved text.
                    self.browser.items.update(|items| {
                        if let Some(m) = items.iter_mut().find(|m| m.id == id) {
                            m.alt = d.summary.alt.clone();
                        }
                    });
                    if self.browser.selected.get() == Some(id) {
                        self.alt.set(d.summary.alt.clone());
                        self.detail.set(Some(d));
                        self.alt_state.set(AltState::Saved);
                    }
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.alt_state.set(AltState::Idle);
                    self.notice.set(format!("Alt text not saved: {e}"));
                }
            }
        });
    }

    /// Delete the inspected image, after the user confirms.
    fn delete(self) {
        let Some(d) = self.detail.get() else {
            return;
        };
        if self.deleting.get() || !d.usage.is_empty() {
            return;
        }
        let id = d.summary.id;
        if !confirm(&format!(
            "Delete \u{201c}{}\u{201d}? Its file is removed and this can\u{2019}t be undone.",
            proof_name(&d.summary)
        )) {
            return;
        }
        self.deleting.set(true);
        self.notice.set(String::new());
        spawn_local(async move {
            let result = api::delete_media(id).await;
            if !self.deleting.is_alive() {
                return;
            }
            self.deleting.set(false);
            match result {
                // The user may have moved on to another image meanwhile: only the
                // deleted image's own inspector closes or refreshes.
                Ok(()) => {
                    if self.browser.selected.get() == Some(id) {
                        self.close_detail();
                    }
                    self.browser.reload(self.auth);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    // Most likely it came into use since it was opened: show why,
                    // and refresh the usage list so the inspector agrees.
                    self.notice.set(e);
                    if self.browser.selected.get() == Some(id) {
                        self.inspect(id);
                    }
                }
            }
        });
    }

    /// Upload `files` one after another (no alt text yet), then show the first page
    /// and inspect the first upload, so its alt text is the next thing to write.
    fn upload_files(self, files: Vec<ImageFile>) {
        let count = files.len();
        if count == 0 {
            return;
        }
        self.uploading.update(|n| *n += count);
        self.notice.set(String::new());
        spawn_local(async move {
            let mut first = None;
            let mut failures = Vec::new();
            for (done, file) in files.iter().enumerate() {
                let result = upload(file, "").await;
                if !self.uploading.is_alive() {
                    return;
                }
                self.uploading.update(|n| *n = n.saturating_sub(1));
                match result {
                    Ok(resp) => {
                        first.get_or_insert(resp.id);
                    }
                    Err(api::ApiError::Unauthorized) => {
                        // The rest are never tried: stop counting them too, or the
                        // button stays "Uploading…" into the next session.
                        let skipped = count - done - 1;
                        self.uploading.update(|n| *n = n.saturating_sub(skipped));
                        return self.auth.session_expired();
                    }
                    Err(api::ApiError::Message(e)) => {
                        failures.push(format!("{}: {e}", file.name()))
                    }
                }
            }
            if !failures.is_empty() {
                self.notice
                    .set(format!("Not uploaded \u{2014} {}", failures.join("; ")));
            }
            if self.view.get() != View::Media {
                return;
            }
            self.browser.query.set(String::new());
            self.browser.go(1, self.auth);
            if let Some(id) = first {
                self.inspect(id);
            }
        });
    }
}

/// How an image is used, as the inspector's left column says it.
pub(super) fn use_how(kind: api::UseKind) -> &'static str {
    match kind {
        api::UseKind::Featured => "Featured image",
        api::UseKind::Inline => "In the text",
        api::UseKind::Block => "In a block",
        api::UseKind::SocialImage => "Social image",
        api::UseKind::Avatar => "Avatar",
        api::UseKind::Setting => "Setting",
        api::UseKind::Widget => "Widget",
    }
}

/// What uses it: the post's or page's title (with its status when it isn't
/// published), the setting or widget, or — for another author's content, which the
/// server does not name — just what kind of thing it is.
pub(super) fn use_holder(u: &api::MediaUse) -> String {
    if u.hidden {
        return format!("Another author\u{2019}s {}", u.entity);
    }
    let label = if u.label.trim().is_empty() {
        format!("Untitled {}", u.entity)
    } else {
        u.label.clone()
    };
    match u.status.as_deref() {
        Some(status) if status != "published" => format!("{label} ({status})"),
        _ => label,
    }
}

/// Why Delete is disabled, when the image is in use.
pub(super) fn delete_blocked_reason(uses: usize) -> Option<String> {
    match uses {
        0 => None,
        1 => Some("Remove it from the place above before deleting it.".to_owned()),
        n => Some(format!(
            "Remove it from the {n} places above before deleting it."
        )),
    }
}

/// The image's pixel size, or a dash when the server could not read it.
pub(super) fn dimensions(width: u32, height: u32) -> String {
    if width == 0 || height == 0 {
        "\u{2014}".to_owned()
    } else {
        format!("{width} \u{00D7} {height}")
    }
}

/// "3d ago by Ada" — when it was uploaded, and by whom when the server says.
pub(super) fn uploaded_line(when: &str, by: Option<&str>) -> String {
    let when = if when.is_empty() { "\u{2014}" } else { when };
    match by {
        Some(name) if !name.trim().is_empty() => format!("{when} by {name}"),
        _ => when.to_owned(),
    }
}

/// The inspector's heading: the image's name, or a plain label before it is known.
pub(super) fn inspector_title(name: Option<String>) -> String {
    name.unwrap_or_else(|| "Image details".to_owned())
}

/// The upload button's text while uploads are in flight.
pub(super) fn upload_label(in_flight: usize) -> String {
    match in_flight {
        0 => "Upload images".to_owned(),
        1 => "Uploading 1 image\u{2026}".to_owned(),
        n => format!("Uploading {n} images\u{2026}"),
    }
}

/// The whole Media view: the page bar (with Upload, the one primary action), the
/// search row, the grid and the inspector.
#[component]
pub(super) fn media_view(screen: MediaScreen) -> NodeHandle {
    let MediaScreen {
        browser,
        uploading,
        notice,
        auth,
        ..
    } = screen;
    let on_select: Rc<dyn Fn(u64)> = Rc::new(move |id| screen.inspect(id));
    let pick = move || {
        open_image_picker(true, move |files| {
            if uploading.is_alive() {
                screen.upload_files(files);
            }
        })
    };
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Media" }
                    span { class: "masthead__spacer" }
                    button {
                        class: "btn btn--primary library__upload",
                        disabled: {move || uploading.get() > 0},
                        onclick: pick,
                        {move || upload_label(uploading.get())}
                    }
                }
            }
            div { class: "wrap",
                div { class: "library__tools",
                    {media_search(__scope, browser, auth)}
                    span { class: "library__count", role: "status",
                        {move || match browser.load.get() {
                            Load::Ready => count_label(browser.total.get()),
                            _ => String::new(),
                        }}
                    }
                }
                if !notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || notice.get()} }
                }
                if matches!(browser.load.get(), Load::Ready)
                    && browser.total.get() == 0
                    && browser.query.get().trim().is_empty()
                {
                    div { class: "media-empty",
                        p { class: "media-empty__title", "No images yet" }
                        p { "Images you upload here can be used as featured images and in posts." }
                    }
                }
                div {
                    class: {move || if browser.selected.get().is_some() { "library" } else { "library library--closed" }},
                    {proof_grid(__scope, browser, auth, on_select.clone(), "")}
                    if browser.selected.get().is_some() {
                        // On a phone the details open as a sheet over the grid; the
                        // scrim behind it closes them (hidden on wider windows).
                        div {
                            class: "library__scrim",
                            aria-hidden: "true",
                            onclick: move || screen.close_detail(),
                        }
                        {inspector_panel(__scope, screen)}
                    }
                }
            }
        }
    }
}

/// The details panel beside the grid (a sheet over it on a narrow window),
/// mounted while an image is selected. Its head (and Close) shows in every
/// state, so the details can be closed while loading or after a failure.
///
/// Escape closes it wherever the focus is, on rinch's dismiss stack
/// (`super::modal`): on a narrow window it is a sheet over the grid, and on a
/// wide one the focus is often outside it (on the proof just clicked) or
/// nowhere (its focused element was replaced as the details reloaded).
#[component]
fn inspector_panel(screen: MediaScreen) -> NodeHandle {
    let MediaScreen {
        browser,
        detail,
        detail_load,
        ..
    } = screen;
    let panel = rsx! {
        aside {
            class: "inspector",
            aria-label: "Image details",
            div { class: "inspector__head",
                h3 { class: "inspector__title",
                    {move || inspector_title(
                        detail.with(|d| d.as_ref().map(|d| proof_name(&d.summary)))
                            .or_else(|| browser.selected_item().map(|m| proof_name(&m))),
                    )}
                }
                button {
                    id: CLOSE_ID,
                    class: "btn btn--quiet",
                    aria-label: "Close details",
                    onclick: move || screen.close_detail(),
                    "Close"
                }
            }
            if let Some(d) = detail.get() {
                {inspector(__scope, screen, d)}
            } else {
                div { class: "inspector__state",
                    {move || match detail_load.get() {
                        Load::Error => "These details couldn\u{2019}t be loaded.",
                        _ => "Loading details\u{2026}",
                    }}
                }
            }
        }
    };
    // Mounted only while an image is selected: nothing closed to decline in.
    close_on_escape(__scope, &panel, || true, move || screen.close_detail());
    panel
}

/// The inspector's contents for one loaded image.
#[component]
fn inspector(screen: MediaScreen, d: api::MediaDetail) -> NodeHandle {
    let MediaScreen {
        alt,
        alt_state,
        deleting,
        ..
    } = screen;
    let uses = d.usage.len();
    let in_use = uses > 0;
    let reason = delete_blocked_reason(uses);
    let facts = [
        ("Dimensions", dimensions(d.summary.width, d.summary.height)),
        ("File size", human_size(d.summary.byte_size)),
        ("Type", d.summary.mime_type.clone()),
        (
            "Uploaded",
            uploaded_line(
                &api::fmt_relative(d.summary.uploaded_at),
                d.uploaded_by.as_deref(),
            ),
        ),
    ];
    let rows: Vec<NodeHandle> = facts
        .into_iter()
        .map(|(term, value)| rsx! { div { class: "facts__row", dt { {term} } dd { {value} } } })
        .collect();
    let use_rows: Vec<NodeHandle> = d
        .usage
        .iter()
        .map(|u| {
            let how = use_how(u.kind);
            let holder = use_holder(u);
            rsx! { li { span { class: "uses__how", {how} } span { {holder} } } }
        })
        .collect();
    // Fixed for this detail (the inspector is rebuilt when the detail changes), so
    // built once in plain Rust rather than as a reactive `if`.
    let used_in = if in_use {
        rsx! { ul { class: "uses", {use_rows} } }
    } else {
        rsx! { p { class: "uses__none", "Not used anywhere yet." } }
    };
    let why = reason.map(|why| rsx! { p { class: "inspector__why", {why} } });
    let preview = d.summary.url.clone();
    rsx! {
        div {
            img { class: "inspector__preview", src: preview, alt: "" }
            div { class: "inspector__body",
                dl { class: "facts", {rows} }
                div {
                    label { class: "media-label", r#for: "fp-media-alt", "Alt text" }
                    textarea {
                        id: "fp-media-alt",
                        class: "input",
                        rows: "2",
                        value: {move || alt.get()},
                        oninput: move |v: String| {
                            alt.set(v);
                            alt_state.set(AltState::Idle);
                        },
                    }
                    p { class: "media-help", "Describe the image for people who can\u{2019}t see it. Leave it empty if the image is decorative." }
                    div { class: "alt__row",
                        button {
                            class: "btn btn--ghost",
                            disabled: {move || alt_state.get() == AltState::Saving},
                            onclick: move || screen.save_alt(),
                            {move || if alt_state.get() == AltState::Saving { "Saving\u{2026}" } else { "Save alt text" }}
                        }
                        span { class: "alt__status", role: "status",
                            {move || if alt_state.get() == AltState::Saved { "Saved" } else { "" }}
                        }
                    }
                }
                {old_paths(__scope, d.summary.id, d.aliases.clone(), screen.auth)}
                div {
                    span { class: "media-label", "Used in" }
                    {used_in}
                }
            }
            div { class: "inspector__foot",
                button {
                    class: "btn btn--danger",
                    disabled: {move || in_use || deleting.get()},
                    onclick: move || screen.delete(),
                    {move || if deleting.get() { "Deleting\u{2026}" } else { "Delete image" }}
                }
                {why}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The details panel is on rinch's dismiss stack (#186): Escape closes it
    /// with the focus outside it (on the proof clicked, or nowhere once its
    /// focused element was replaced), and leaves the key alone once closed.
    #[test]
    fn escape_closes_the_details_wherever_the_focus_is() {
        use std::cell::RefCell;

        use rinch_core::dom::mock::MockDomDocument;
        use rinch_core::dom::traits::DomTree;
        use rinch_core::events::dispatch_dismiss;

        use super::super::modal::find_class;

        let doc = Rc::new(RefCell::new(MockDomDocument::new()));
        let body = doc.borrow().body();
        let mut scope = RenderScope::new(doc.clone(), body);
        let auth = AuthCtx::default();
        let screen = MediaScreen::new(Signal::new(String::new()), auth.view, auth);
        let selected = screen.browser.selected;
        let root = {
            let __scope = &mut scope;
            rsx! {
                div {
                    button { class: "proof", "a.png" }
                    if selected.get().is_some() {
                        {inspector_panel(__scope, screen)}
                    }
                }
            }
        };
        scope.parent().append_child(&root);
        assert!(
            !dispatch_dismiss(),
            "nothing selected: Escape is not the panel's"
        );

        selected.set(Some(1));
        assert!(find_class(&root, "inspector").is_some(), "the details show");
        // The focus on the proof just clicked, outside the panel.
        find_class(&root, "proof").expect("the proof").focus();

        assert!(dispatch_dismiss(), "the open details consume Escape");
        assert_eq!(selected.get(), None, "Escape closed them");
        assert!(find_class(&root, "inspector").is_none());
        assert!(!dispatch_dismiss(), "their entry went with them");
        scope.dispose();
    }

    fn a_use(kind: api::UseKind, label: &str, status: Option<&str>, hidden: bool) -> api::MediaUse {
        api::MediaUse {
            kind,
            entity: "post".to_owned(),
            id: (!hidden).then_some(3),
            label: label.to_owned(),
            status: status.map(str::to_owned),
            hidden,
        }
    }

    #[test]
    fn a_use_names_its_holder_and_hides_what_the_server_withholds() {
        let featured = a_use(api::UseKind::Featured, "A squall", Some("published"), false);
        assert_eq!(use_how(featured.kind), "Featured image");
        assert_eq!(use_holder(&featured), "A squall");
        let draft = a_use(api::UseKind::Inline, "Notes", Some("draft"), false);
        assert_eq!(use_how(draft.kind), "In the text");
        assert_eq!(use_holder(&draft), "Notes (draft)");
        let hidden = a_use(api::UseKind::Inline, "", None, true);
        assert_eq!(use_holder(&hidden), "Another author\u{2019}s post");
        let untitled = a_use(api::UseKind::Featured, " ", None, false);
        assert_eq!(use_holder(&untitled), "Untitled post");
    }

    #[test]
    fn delete_says_why_it_is_disabled() {
        assert_eq!(delete_blocked_reason(0), None);
        assert_eq!(
            delete_blocked_reason(1).as_deref(),
            Some("Remove it from the place above before deleting it.")
        );
        assert_eq!(
            delete_blocked_reason(2).as_deref(),
            Some("Remove it from the 2 places above before deleting it.")
        );
    }

    #[test]
    fn facts_read_plainly() {
        assert_eq!(dimensions(2400, 1600), "2400 \u{00D7} 1600");
        assert_eq!(dimensions(0, 0), "\u{2014}");
        assert_eq!(uploaded_line("3d ago", Some("Ada")), "3d ago by Ada");
        assert_eq!(uploaded_line("3d ago", None), "3d ago");
        assert_eq!(uploaded_line("", Some(" ")), "\u{2014}");
        assert_eq!(inspector_title(Some("cat.png".to_owned())), "cat.png");
        assert_eq!(inspector_title(None), "Image details");
        assert_eq!(upload_label(0), "Upload images");
        assert_eq!(upload_label(2), "Uploading 2 images\u{2026}");
    }
}
