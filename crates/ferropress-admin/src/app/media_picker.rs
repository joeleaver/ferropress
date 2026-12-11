//! The media picker: one modal, opened by anything that needs an image — Set
//! featured image, a settings form's `MediaPicker` field, the editor's Insert image
//! button — with two tabs:
//!
//! * **Media library**: search, a page of proofs, a pager. A click marks a proof (crop
//!   marks); the footer names it and the action button commits it.
//! * **Upload**: choose or drop one image, give it alt text, "Upload and use".
//!
//! Either way the opener's [`OnChoose`] gets a [`Chosen`] and the modal closes. The
//! opener names the title and the action ("Featured image" / "Set featured image"),
//! so the button says what will happen.
//!
//! The request remembers the view it was opened from, and the modal shows only while
//! that view is showing: leaving the view (a session expiry, any navigation) drops
//! the pick instead of landing it on whatever is open by then.

use std::rc::Rc;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::media_browse::{Browser, media_search, proof_grid, proof_name};
use super::media_upload::{ImageFile, human_size, open_image_picker, upload};
use super::modal::{close_on_escape, keep_focus_inside};
use rinch::reactive::{Effect, untracked};

use super::{AuthCtx, View, api, can_upload_media, focus_field, focus_first_modal_input};

/// The Upload tab's alt-text field id.
const UPLOAD_ALT_ID: &str = "fp-picker-alt";

/// What the picker hands back: the media's id (the value a `MediaPicker` field or
/// `featured_media` stores), its served URL, and its alt text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chosen {
    pub(super) id: u64,
    pub(super) url: String,
    pub(super) alt: String,
}

/// The opener's callback for a [`Chosen`] image.
pub(super) type OnChoose = Rc<dyn Fn(Chosen)>;

/// The picker's two tabs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum PickerTab {
    Library,
    Upload,
}

/// One open picker: what it is for and where its answer goes.
#[derive(Clone)]
struct PickRequest {
    title: &'static str,
    action: &'static str,
    /// The view it was opened over; leaving that view ends the request.
    from: View,
    on_choose: OnChoose,
}

/// The picker's state. All signals, so it is `Copy` and any handler can open it.
#[derive(Clone, Copy)]
pub(super) struct Picker {
    request: Signal<Option<PickRequest>>,
    tab: Signal<PickerTab>,
    browser: Browser,
    /// The Upload tab's file, and its alt text.
    file: Signal<Option<ImageFile>>,
    alt: Signal<String>,
    /// An upload is in flight.
    busy: Signal<bool>,
    /// The Upload tab's error line.
    error: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl Picker {
    pub(super) fn new(view: Signal<View>, auth: AuthCtx) -> Self {
        let request: Signal<Option<PickRequest>> = Signal::new(None);
        // A request belongs to the view it was opened over. Leaving that view (the
        // nav, a back button, an expired session) ends it, so it can never reappear
        // later over a different document. Only `view` is tracked: opening the
        // picker must not re-run this.
        Effect::new(move || {
            let now = view.get();
            let stale = untracked(|| request.with(|r| r.as_ref().is_some_and(|r| r.from != now)));
            if stale {
                request.set(None);
            }
        });
        Picker {
            request,
            tab: Signal::new(PickerTab::Library),
            browser: Browser::new(),
            file: Signal::new(None),
            alt: Signal::new(String::new()),
            busy: Signal::new(false),
            error: Signal::new(String::new()),
            view,
            auth,
        }
    }

    /// Open the picker on its library tab. `title` heads the modal, `action` labels
    /// the commit button, and `on_choose` gets the image the user commits.
    pub(super) fn open(self, title: &'static str, action: &'static str, on_choose: OnChoose) {
        self.request.set(Some(PickRequest {
            title,
            action,
            from: self.view.get(),
            on_choose,
        }));
        self.tab.set(PickerTab::Library);
        self.file.set(None);
        self.alt.set(String::new());
        self.busy.set(false);
        self.error.set(String::new());
        self.browser.open(self.auth);
        // Focus into the modal (its search box), so Escape closes it straight away.
        focus_first_modal_input();
    }

    /// Whether the signed-in user may add images (`UploadMedia`: Author+). Openers
    /// disable themselves otherwise; the server enforces it regardless.
    pub(super) fn can_upload(self) -> bool {
        can_upload_media(&self.auth.me_user.get())
    }

    /// Close without choosing.
    pub(super) fn close(self) {
        self.request.set(None);
    }

    /// Whether the picker is open. (A request never outlives its view: see `new`.)
    fn showing(self) -> bool {
        self.request.with(Option::is_some)
    }

    fn title(self) -> &'static str {
        self.request.with(|r| r.as_ref().map_or("", |r| r.title))
    }

    fn action(self) -> &'static str {
        self.request.with(|r| r.as_ref().map_or("", |r| r.action))
    }

    /// Hand `chosen` to the opener and close.
    fn deliver(self, chosen: Chosen) {
        let Some(request) = self.request.get() else {
            return;
        };
        self.request.set(None);
        (request.on_choose)(chosen);
    }

    /// The library tab's commit: the marked proof, if any.
    fn use_selected(self) {
        if let Some(chosen) = chosen_from(&self.browser.items.get(), self.browser.selected.get()) {
            self.deliver(chosen);
        }
    }

    /// The upload tab's commit: upload the file with its alt text, then hand the new
    /// image over. The request is captured first, so a picker closed and reopened
    /// for something else meanwhile does not get this upload.
    fn upload_and_use(self) {
        let (Some(file), Some(request)) = (self.file.get(), self.request.get()) else {
            return;
        };
        if self.busy.get() {
            return;
        }
        let alt = self.alt.get().trim().to_owned();
        self.busy.set(true);
        self.error.set(String::new());
        spawn_local(async move {
            let result = upload(&file, &alt).await;
            if !self.busy.is_alive() {
                return;
            }
            if let Err(api::ApiError::Unauthorized) = result {
                return self.auth.session_expired();
            }
            // Only the request that started this upload hears how it went. If the
            // picker was closed (or reopened for something else) meanwhile, the
            // image just stays in the library: this answer must not touch the
            // new request's busy state or error line.
            let same = self.request.with(|r| {
                r.as_ref()
                    .is_some_and(|r| Rc::ptr_eq(&r.on_choose, &request.on_choose))
            });
            if !same {
                return;
            }
            self.busy.set(false);
            match result {
                Ok(resp) => self.deliver(Chosen {
                    id: resp.id,
                    url: resp.url,
                    alt,
                }),
                Err(api::ApiError::Unauthorized) => {}
                Err(api::ApiError::Message(e)) => self.error.set(format!("Upload failed: {e}")),
            }
        });
    }

    /// Keep the first of `files` as the Upload tab's file.
    fn take_file(self, files: Vec<ImageFile>) {
        if let Some(file) = files.into_iter().next() {
            self.file.set(Some(file));
            self.error.set(String::new());
            focus_field(UPLOAD_ALT_ID);
        }
    }
}

/// The [`Chosen`] for the proof `selected` among `items`, if it is there.
pub(super) fn chosen_from(items: &[api::MediaSummary], selected: Option<u64>) -> Option<Chosen> {
    let id = selected?;
    items.iter().find(|m| m.id == id).map(|m| Chosen {
        id: m.id,
        url: m.url.clone(),
        alt: m.alt.clone(),
    })
}

/// The featured image a picker choice sets: the chosen media, unless the editor has
/// since opened another document (`now_gen`, its `editor_session`, moved on from
/// `pick_gen`, the session the picker was opened in).
pub(super) fn featured_choice(
    chosen: &Chosen,
    pick_gen: u64,
    now_gen: u64,
) -> Option<api::FeaturedMedia> {
    (pick_gen == now_gen).then(|| api::FeaturedMedia {
        id: chosen.id,
        url: chosen.url.clone(),
    })
}

/// The library footer's text: the marked proof's name, or a prompt.
fn picked_label(item: Option<&api::MediaSummary>) -> String {
    match item {
        Some(m) => format!("Selected: {}", proof_name(m)),
        None => "Click an image to select it.".to_owned(),
    }
}

fn tab_selected(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

/// The picker modal. Mount it once, at the app root; it shows itself while a
/// request is open over the current view.
#[component]
pub(super) fn media_picker(picker: Picker) -> NodeHandle {
    rsx! {
        div {
            if picker.showing() {
                {picker_overlay(__scope, picker)}
            }
        }
    }
}

/// The open picker: the overlay and its dialog, mounted while a request is open.
#[component]
fn picker_overlay(picker: Picker) -> NodeHandle {
    let Picker {
        tab,
        browser,
        file,
        alt,
        busy,
        error,
        auth,
        ..
    } = picker;
    let on_select: Rc<dyn Fn(u64)> = Rc::new(|_| {});
    let root = rsx! {
        // The overlay covers the viewport and is focusable (`tabindex=-1`), so
        // a click anywhere in it keeps the focus inside. Escape and the focus
        // are armed below, on rinch's dismiss stack (`super::modal`).
        div { class: "media-modal", tabindex: "-1",
            div {
                class: "media-modal__plate media-modal__plate--picker",
                role: "dialog",
                aria-modal: "true",
                aria-labelledby: "fp-picker-title",
                div { class: "media-modal__head picker__head",
                    h3 { class: "media-modal__title", id: "fp-picker-title", {move || picker.title()} }
                    div { class: "picker__tabs", role: "tablist",
                        button {
                            class: "picker__tab", role: "tab",
                            aria-selected: {move || tab_selected(tab.get() == PickerTab::Library)},
                            onclick: move || tab.set(PickerTab::Library),
                            "Media library"
                        }
                        button {
                            class: "picker__tab", role: "tab",
                            aria-selected: {move || tab_selected(tab.get() == PickerTab::Upload)},
                            onclick: move || tab.set(PickerTab::Upload),
                            "Upload"
                        }
                    }
                }
                if tab.get() == PickerTab::Library {
                    div { class: "media-modal__body",
                        div { class: "library__tools library__tools--flush",
                            {media_search(__scope, browser, auth)}
                        }
                        {proof_grid(__scope, browser, auth, on_select.clone(), "No images yet. Upload one on the Upload tab.")}
                    }
                    div { class: "media-modal__foot",
                        span { class: "picker__picked",
                            {move || picked_label(browser.selected_item().as_ref())}
                        }
                        button { class: "btn btn--quiet", onclick: move || picker.close(), "Cancel" }
                        button {
                            class: "btn btn--primary", style: "width:auto",
                            disabled: {move || browser.selected_item().is_none()},
                            onclick: move || picker.use_selected(),
                            {move || picker.action()}
                        }
                    }
                } else {
                    div { class: "media-modal__body",
                        div {
                            class: "drop",
                            ondropfiles: move |files: Vec<LocalFile>| {
                                picker.take_file(files.into_iter().map(ImageFile::Dropped).collect())
                            },
                            span { "Drop an image here, or" }
                            button {
                                class: "btn btn--ghost",
                                onclick: move || open_image_picker(false, move |files| {
                                    if file.is_alive() {
                                        picker.take_file(files);
                                    }
                                }),
                                "Choose a file"
                            }
                            if let Some(f) = file.get() {
                                span { class: "drop__file",
                                    {format!("{} \u{00B7} {}", f.name(), human_size(f.size()))}
                                }
                            }
                        }
                        div { class: "upload__alt",
                            label { class: "media-label", r#for: UPLOAD_ALT_ID, "Alt text" }
                            input {
                                id: UPLOAD_ALT_ID,
                                class: "input",
                                autocomplete: "off",
                                placeholder: "Describe it; leave empty if it is decorative",
                                value: {move || alt.get()},
                                oninput: move |v: String| alt.set(v),
                            }
                        }
                        if !error.get().is_empty() {
                            p { class: "galley__state err", role: "alert", {move || error.get()} }
                        }
                    }
                    div { class: "media-modal__foot",
                        span { class: "picker__picked" }
                        button { class: "btn btn--quiet", onclick: move || picker.close(), "Cancel" }
                        button {
                            class: "btn btn--primary", style: "width:auto",
                            disabled: {move || file.with(Option::is_none) || busy.get()},
                            onclick: move || picker.upload_and_use(),
                            {move || if busy.get() { "Uploading\u{2026}" } else { "Upload and use" }}
                        }
                    }
                }
            }
        }
    };
    // Mounted only while open, so the Escape entry has no closed state to decline in.
    close_on_escape(__scope, &root, || true, move || picker.close());
    keep_focus_inside(__scope, &root);
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picker opened over the editor must end when the editor is left (here, an
    /// expired session), and must not come back when an editor shows again: it
    /// would pop up over a different post, and its choice would go nowhere.
    #[test]
    fn leaving_the_view_ends_the_pick_for_good() {
        let scope = rinch::Scope::new();
        scope.run(|| {
            let auth = AuthCtx::default();
            let view = auth.view;
            view.set(View::Editor);
            let picker = Picker::new(view, auth);
            picker.request.set(Some(PickRequest {
                title: "Featured image",
                action: "Set featured image",
                from: View::Editor,
                on_choose: Rc::new(|_| {}),
            }));
            assert!(picker.showing(), "opening over the editor shows it");

            view.set(View::Login);
            assert!(!picker.showing());
            view.set(View::List);
            view.set(View::Editor);
            assert!(
                !picker.showing(),
                "a pick from the earlier editor came back"
            );
        });
        scope.dispose();
    }

    /// The open picker is on rinch's dismiss stack (#13): Escape closes it with
    /// nothing in it focused, and its dialog traps Tab. Mounted on rinch-core's
    /// headless document, as `app/modal_tests.rs` mounts the helpers alone.
    #[test]
    fn escape_closes_the_open_picker_wherever_the_focus_is() {
        use std::cell::RefCell;

        use rinch_core::dom::mock::MockDomDocument;
        use rinch_core::dom::traits::DomTree;
        use rinch_core::events::dispatch_dismiss;

        let doc = Rc::new(RefCell::new(MockDomDocument::new()));
        let body = doc.borrow().body();
        let mut scope = RenderScope::new(doc.clone(), body);
        let auth = AuthCtx::default();
        let view = auth.view;
        view.set(View::Editor);
        let picker = Picker::new(view, auth);
        let root = media_picker(&mut scope, picker);
        scope.parent().append_child(&root);
        let overlay = || {
            root.children()
                .into_iter()
                .flat_map(|n| std::iter::once(n.clone()).chain(n.children()))
                .find(|n| n.get_attribute("class").as_deref() == Some("media-modal"))
        };
        assert!(!dispatch_dismiss(), "closed: Escape is not the picker's");

        picker.request.set(Some(PickRequest {
            title: "Featured image",
            action: "Set featured image",
            from: View::Editor,
            on_choose: Rc::new(|_| {}),
        }));
        let open = overlay().expect("the open picker's overlay");
        assert!(open.get_attribute("data-trap-focus").is_some());
        // The focus on the page behind it, as when a removed element dropped it.
        scope.parent().focus();

        assert!(dispatch_dismiss(), "the open picker consumes Escape");
        assert!(!picker.showing(), "Escape closed it");
        assert!(overlay().is_none(), "and unmounted the overlay");
        assert!(!dispatch_dismiss(), "its entry went with it");
        scope.dispose();
    }

    fn media(id: u64, name: &str, alt: &str) -> api::MediaSummary {
        api::MediaSummary {
            id,
            url: format!("/media/u{id}"),
            filename: name.to_owned(),
            alt: alt.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn the_marked_proof_is_what_gets_chosen() {
        let items = vec![media(1, "a.png", ""), media(2, "b.png", "Boats")];
        assert_eq!(
            chosen_from(&items, Some(2)),
            Some(Chosen {
                id: 2,
                url: "/media/u2".to_owned(),
                alt: "Boats".to_owned()
            })
        );
        assert_eq!(chosen_from(&items, None), None);
        // A selection no longer on the showing page (a search changed it) chooses
        // nothing rather than a neighbour.
        assert_eq!(chosen_from(&items, Some(9)), None);
    }

    #[test]
    fn choosing_a_library_image_sets_it_as_the_featured_image() {
        let items = vec![media(1, "a.png", ""), media(2, "b.png", "Boats")];
        let chosen = chosen_from(&items, Some(2)).expect("the marked proof");
        // The existing media's own id and URL: no new upload, no copy.
        assert_eq!(
            featured_choice(&chosen, 4, 4),
            Some(api::FeaturedMedia {
                id: 2,
                url: "/media/u2".to_owned()
            })
        );
        // The editor opened another post meanwhile: nothing is set.
        assert_eq!(featured_choice(&chosen, 4, 5), None);
    }

    #[test]
    fn the_footer_names_the_marked_proof() {
        assert_eq!(
            picked_label(Some(&media(2, "b.png", ""))),
            "Selected: b.png"
        );
        assert_eq!(picked_label(None), "Click an image to select it.");
    }
}
