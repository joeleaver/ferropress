//! Images and fonts in the editor, the browser side: showing one picked in the
//! tree (an image on a checkerboard, a font as a specimen set in it), Replace,
//! and the Upload dialog. The picked file's bytes are read in the browser and
//! written to the draft base64, like any other draft write. The rules (types,
//! limits, paths, what the preview says) are in [`super::asset`].
//!
//! Design: `docs/design/mockups/theme-editing/assets.html`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::super::copy_text;
use super::super::super::media_upload::{file_bytes, open_file_picker};
use super::super::shared::arm_dialog;
use super::asset::{self, ACCEPT, Asset, Kind, Replaced};
use super::dialogs::dialog_error;
use super::{Dialog, EditorState};
use crate::api::themes::{self as api, At, FileContent, FileEntry, FileWrite};

/// A file picked for upload, read and encoded (shared, so reading the signal does not
/// copy the bytes).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Picked {
    name: String,
    size: u64,
    encoded: Rc<String>,
}

thread_local! {
    /// The font face loaded for the specimen on screen, so the next one
    /// replaces it rather than piling up in the page.
    static PREVIEW_FACE: RefCell<Option<web_sys::FontFace>> = const { RefCell::new(None) };
}

/// Load font `bytes` into the page under a family of its own, for its
/// specimen, in place of the last one loaded. None when the browser can't
/// read it as a font.
fn load_font(bytes: &[u8]) -> Option<String> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let family = format!("fp-font-preview-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let face = web_sys::FontFace::new_with_u8_array(&family, bytes).ok()?;
    let fonts = web_sys::window()?.document()?.fonts();
    fonts.add(&face).ok()?;
    if let Some(old) = PREVIEW_FACE.with(|f| f.replace(Some(face))) {
        fonts.delete(&old);
    }
    Some(family)
}

/// Pick one image or font, read it and hand its name and bytes (or why it
/// couldn't be read) to `then`. Call from a click handler: the browser opens a
/// picker only then.
fn pick_asset(then: impl FnOnce(Result<(String, Vec<u8>), String>) + 'static) {
    open_file_picker(ACCEPT, false, move |files| {
        let Some(file) = files.into_iter().next() else {
            return;
        };
        spawn_local(async move {
            let read = file_bytes(&file).await;
            then(read.map(|bytes| (file.name(), bytes)));
        });
    });
}

impl EditorState {
    /// Show `file`, which isn't text, over the code area.
    pub(super) fn show_asset(self, path: String, file: FileContent) {
        match asset::decode(&file.content) {
            Ok(bytes) => self.show_bytes(path, &bytes, Rc::new(file.content)),
            Err(message) => self.open_error.set(Some((path, message))),
        }
    }

    /// Show the image or font at `path` whose bytes are `bytes` (`encoded` in base64).
    fn show_bytes(self, path: String, bytes: &[u8], encoded: Rc<String>) {
        let mut shown = Asset::new(path, bytes, encoded);
        if shown.kind == Kind::Font {
            shown.family = load_font(bytes);
        }
        self.asset.set(Some(shown));
    }

    /// Whether the asset shown is the one at `path`.
    fn showing(self, path: &str) -> bool {
        self.asset
            .with(|a| a.as_ref().is_some_and(|a| a.path == path))
    }

    /// Open the Upload dialog, starting in the picked file's folder.
    pub(super) fn open_upload(self) {
        self.action_error.set(String::new());
        self.picked.set(None);
        let selected = self.selected.get();
        self.upload_folder
            .set(asset::default_folder(selected.as_deref()));
        self.open_dialog(Dialog::Upload);
    }

    /// The dialog's "Choose a file…".
    fn choose_upload(self) {
        pick_asset(move |read| {
            if self.dialog.get() != Dialog::Upload {
                return;
            }
            let (name, bytes) = match read {
                Ok(read) => read,
                Err(why) => return self.action_error.set(why),
            };
            let size = bytes.len() as u64;
            match asset::check_pick(&name, size) {
                Ok(()) => {
                    self.action_error.set(String::new());
                    self.picked.set(Some(Picked {
                        name,
                        size,
                        encoded: asset::encode(&bytes),
                    }));
                }
                Err(why) => {
                    self.picked.set(None);
                    self.action_error.set(why);
                }
            }
        });
    }

    /// Write the picked file to the draft, then open it.
    fn upload(self) {
        let Some(picked) = self.picked.get() else {
            self.action_error.set("Choose a file to upload.".to_owned());
            return;
        };
        match asset::upload_path(&self.upload_folder.get(), &picked.name) {
            Err(why) => self.action_error.set(why.to_owned()),
            Ok(path) => {
                let open = path.clone();
                self.write_now(
                    vec![FileWrite::base64_shared(path, picked.encoded)],
                    move |state| {
                        state.dialog.set(Dialog::None);
                        state.picked.set(None);
                        state.open_file(open, None);
                    },
                );
            }
        }
    }

    /// Replace the shown asset's bytes with a picked file of the same type.
    fn replace_asset(self, path: String) {
        pick_asset(move |read| {
            if !self.showing(&path) {
                return;
            }
            let checked = read.and_then(|(name, bytes)| {
                asset::check_replacement(&path, &name)?;
                asset::check_pick(&name, bytes.len() as u64)?;
                Ok(bytes)
            });
            let bytes = match checked {
                Ok(bytes) => bytes,
                Err(why) => {
                    self.action_error.set(why);
                    return;
                }
            };
            let encoded = asset::encode(&bytes);
            let write = FileWrite::base64_shared(path.clone(), encoded.clone());
            let compared = path.clone();
            self.write_now_listed(
                vec![write],
                move |state| {
                    // The draft now holds exactly these bytes: show them, not a read of them
                    // back.
                    if state.showing(&path) {
                        state.show_bytes(path.clone(), &bytes, encoded);
                        state.replaced.set(Some(Replaced {
                            path,
                            against_live: None,
                        }));
                    }
                },
                move |state, draft| state.check_replaced(compared, draft.to_vec()),
            );
        });
    }

    /// Say in the Replace banner for `path` how the draft's file, as the `draft` listing
    /// the write re-read has it, stands against the one the site serves: the same file (a
    /// replacement may put back exactly the live file), another, or none (a file only the
    /// draft has). Only live's listing is read for it.
    fn check_replaced(self, path: String, draft: Vec<FileEntry>) {
        if !self
            .replaced
            .with(|r| r.as_ref().is_some_and(|r| r.path == path))
        {
            return;
        }
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let live = api::list_files(&id, At::Live).await;
            if !self.ctx.current(generation) {
                return;
            }
            // An unread listing leaves the banner saying only what is certain.
            let Ok(live) = live else {
                return;
            };
            let copy = asset::live_copy(&live, &draft, &path);
            self.replaced.update(|r| {
                if let Some(r) = r.as_mut().filter(|r| r.path == path) {
                    r.against_live = Some(copy);
                }
            });
        });
    }
}

/// The shown image or font, over the code area.
#[component]
pub(super) fn asset_panel(state: EditorState, shown: Asset) -> NodeHandle {
    let EditorState { replaced, busy, .. } = state;
    let editable = !state.read_only();
    let facts = shown.facts();
    let link = asset::asset_link(&shown.path);
    let path = shown.path.clone();
    let kind = shown.kind;
    let alt = shown.path.clone();
    let src = shown.data_url();
    let note = {
        let path = shown.path.clone();
        Memo::new(move || {
            replaced.with(|r| {
                r.as_ref()
                    .filter(|r| r.path == path)
                    .map(|r| asset::replaced_note(r.against_live))
            })
        })
    };
    let stage = match (kind, shown.family.clone()) {
        (Kind::Image, _) => rsx! {
            div { class: "asset__stage asset__stage--check",
                img { class: "asset__img", alt: alt, src: src }
            }
        },
        (Kind::Font, Some(family)) => rsx! {
            div { class: "asset__stage asset__specimen", style: {format!("font-family:\"{family}\"")},
                p { class: "asset__big", "Aa Gg Rr" }
                p { class: "asset__line", "The quick brown fox jumps over the lazy dog" }
                p { class: "asset__glyphs", "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789 & ! ? \u{201C} \u{201D} \u{2014} \u{2026}" }
            }
        },
        (Kind::Font, None) => rsx! {
            p { class: "code__note", "Your browser couldn\u{2019}t read this font, so there\u{2019}s no specimen. The site still serves the file." }
        },
        (Kind::Other, _) => rsx! {
            p { class: "code__note", "This file isn\u{2019}t text, an image or a font, so it can\u{2019}t be shown or edited here." }
        },
    };
    let copied = Signal::new(false);
    let link_bar = link.map(|link| {
        let copy = link.clone();
        rsx! {
            div { class: "asset__link",
                span { class: "muted small", "Link it in a template" }
                code { {link} }
                button { class: "linkbtn small", r#type: "button",
                    onclick: move || {
                        let text = copy.clone();
                        spawn_local(async move {
                            if copy_text(&text).await {
                                copied.set(true);
                            } else {
                                state.action_error.set(
                                    "Your browser didn\u{2019}t allow copying. Select the text and copy it.".to_owned(),
                                );
                            }
                        });
                    },
                    {move || if copied.get() { "Copied" } else { "Copy" }}
                }
            }
        }
    });
    rsx! {
        div { class: "asset",
            div { class: "asset__bar",
                span { class: "asset__facts",
                    b { {path.clone()} }
                    span { {facts} }
                }
                span { class: "ed__spacer" }
                if editable && kind != Kind::Other {
                    button { class: "btn btn--ghost btn--sm", r#type: "button",
                        disabled: {move || busy.get()},
                        onclick: {
                            let path = path.clone();
                            move || state.replace_asset(path.clone())
                        },
                        "Replace\u{2026}"
                    }
                }
            }
            if let Some((title, detail)) = note.get() {
                div { class: "banner banner--ok", role: "status", style: "margin:0;border-radius:0;border-width:0 0 1px 4px",
                    div { class: "banner__body",
                        strong { {title} }
                        if let Some(detail) = detail {
                            p { {detail} }
                        }
                    }
                }
            }
            {stage}
            {link_bar}
        }
    }
}

/// Upload an image or a font into the draft.
#[component]
pub(super) fn upload_dialog(state: EditorState) -> NodeHandle {
    let EditorState {
        upload_folder,
        picked,
        action_error,
        busy,
        dialog,
        ..
    } = state;
    let saved_as = move || {
        picked
            .with(|p| p.as_ref().map(|p| p.name.clone()))
            .and_then(|name| asset::upload_path(&upload_folder.get(), &name).ok())
    };
    let picked_label = move || {
        picked.with(|p| {
            p.as_ref().map(|p| {
                format!(
                    "{} \u{00B7} {}",
                    p.name,
                    super::super::diff_view::size_text(p.size)
                )
            })
        })
    };
    // Cancel, and Escape wherever the focus is.
    let cancel = move || {
        action_error.set(String::new());
        picked.set(None);
        dialog.set(Dialog::None);
    };
    let root = rsx! {
        div { class: "dialog", role: "dialog", aria-modal: "true", tabindex: "-1", aria-labelledby: "te-up-title", style: "width:min(34rem,100%)",
            div { class: "dialog__head",
                h2 { class: "dialog__title", id: "te-up-title", "Upload an image or a font" }
            }
            div { class: "dialog__body",
                div { class: "field",
                    span { class: "field__label", "File" }
                    div { class: "pick",
                        button { class: "btn btn--ghost btn--sm", r#type: "button",
                            onclick: move || state.choose_upload(),
                            "Choose a file\u{2026}"
                        }
                        if let Some(label) = picked_label() {
                            span { class: "mono small", {label} }
                        }
                    }
                }
                div { class: "field",
                    label { r#for: "te-up-folder", "Folder" }
                    input { class: "input mono", id: "te-up-folder", r#type: "text",
                        value: {move || upload_folder.get()},
                        oninput: move |v: String| upload_folder.set(v),
                    }
                    if let Some(path) = saved_as() {
                        p { class: "small muted", style: "margin:.3rem 0 0",
                            "Saved as "
                            code { {path} }
                            ". A file already there is replaced in the draft."
                        }
                    }
                }
                p { class: "small muted", style: "margin:0",
                    "Images: png, jpg, gif, webp, avif, ico. Fonts: woff, woff2, ttf, otf. At most 16 MB each. Text files (CSS, JS, SVG) are made with + File."
                }
                {dialog_error(__scope, action_error)}
            }
            div { class: "dialog__foot",
                button { class: "btn btn--ghost", r#type: "button",
                    onclick: cancel,
                    "Cancel"
                }
                button { class: "btn btn--primary", r#type: "button",
                    disabled: {move || busy.get() || picked.with(Option::is_none)},
                    onclick: move || state.upload(),
                    "Upload"
                }
            }
        }
    };
    arm_dialog(__scope, &root, cancel);
    root
}
