//! Getting image files out of the browser and into the media library: the OS file
//! picker, a file dropped on a drop zone, and the multipart upload they share.
//!
//! The media screen's "Upload images", the picker's Upload tab and the editor's
//! paste/drop path all end in [`upload`], so there is one way an image enters the
//! library. The server sniffs the bytes for the image type, so a file's own media
//! type (which a drop may not carry) does not matter here. The theme editor's
//! image and font upload uses the same picker ([`open_file_picker`]) and
//! [`file_bytes`].

use rinch::prelude::*;

use super::api;

/// An image the user picked or dropped, not yet uploaded.
#[derive(Clone)]
pub(super) enum ImageFile {
    /// From the OS file picker (`<input type=file>`).
    Picked(web_sys::File),
    /// Dropped on a drop zone (rinch's `ondropfiles`).
    Dropped(LocalFile),
}

impl ImageFile {
    /// The file's own name.
    pub(super) fn name(&self) -> String {
        match self {
            ImageFile::Picked(f) => f.name(),
            ImageFile::Dropped(f) => f.name().to_owned(),
        }
    }

    /// The file's size in bytes.
    pub(super) fn size(&self) -> u64 {
        match self {
            // A `File`'s size is a JS number of bytes, always a whole number.
            ImageFile::Picked(f) => f.size() as u64,
            ImageFile::Dropped(f) => f.size(),
        }
    }

    /// The file as a `Blob` for the multipart body: a picked `File` is one already;
    /// a dropped file is read first.
    async fn blob(&self) -> Result<web_sys::Blob, String> {
        match self {
            ImageFile::Picked(f) => Ok(f.clone().into()),
            ImageFile::Dropped(f) => {
                let bytes = f
                    .bytes()
                    .await
                    .map_err(|e| format!("couldn\u{2019}t read {}: {e}", f.name()))?;
                blob_of(&bytes, "application/octet-stream")
                    .ok_or_else(|| "your browser couldn\u{2019}t read that image".to_owned())
            }
        }
    }
}

/// Upload `file` to the media library with `alt`.
pub(super) async fn upload(
    file: &ImageFile,
    alt: &str,
) -> Result<api::UploadResponse, api::ApiError> {
    let blob = file.blob().await.map_err(api::ApiError::Message)?;
    upload_blob(&blob, &file.name(), alt).await
}

/// Upload already-encoded image bytes (`blob`, named `name`) with `alt`.
pub(super) async fn upload_blob(
    blob: &web_sys::Blob,
    name: &str,
    alt: &str,
) -> Result<api::UploadResponse, api::ApiError> {
    let form = web_sys::FormData::new()
        .map_err(|_| api::ApiError::Message("your browser blocked the upload form".to_owned()))?;
    let _ = form.append_with_blob_and_filename("file", blob, name);
    let _ = form.append_with_str("alt", alt);
    api::upload_media(form).await
}

/// `bytes` as a `Blob` of type `mime`, the multipart upload's file part.
pub(super) fn blob_of(bytes: &[u8], mime: &str) -> Option<web_sys::Blob> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()
}

/// Open the OS image picker and hand the chosen files to `on_pick` (one file unless
/// `multiple`). Call it from a click handler ([`open_file_picker`]).
pub(super) fn open_image_picker(multiple: bool, on_pick: impl FnOnce(Vec<ImageFile>) + 'static) {
    open_file_picker("image/*", multiple, move |files| {
        on_pick(files.into_iter().map(ImageFile::Picked).collect());
    });
}

/// Open the OS file picker offering `accept` (an `<input accept>` list) and hand
/// the chosen files to `on_pick` (one file unless `multiple`).
///
/// The `<input type=file>` is created and `.click()`ed SYNCHRONOUSLY, so call this
/// from a trusted click handler: a browser opens a file dialog only within a user
/// gesture. The change handler is a one-shot `Closure::once_into_js`, freed when it
/// runs; a dialog the user cancels never fires it.
pub(super) fn open_file_picker(
    accept: &str,
    multiple: bool,
    on_pick: impl FnOnce(Vec<web_sys::File>) + 'static,
) {
    use wasm_bindgen::JsCast;

    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Some(input) = document
        .create_element("input")
        .ok()
        .and_then(|el| el.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        return;
    };
    input.set_type("file");
    input.set_multiple(multiple);
    let _ = input.set_attribute("accept", accept);
    let picker = input.clone();
    let on_change = wasm_bindgen::closure::Closure::once_into_js(move || {
        let Some(list) = picker.files() else {
            return;
        };
        let files: Vec<web_sys::File> = (0..list.length()).filter_map(|i| list.get(i)).collect();
        if !files.is_empty() {
            on_pick(files);
        }
    });
    input.set_onchange(Some(on_change.unchecked_ref()));
    input.click();
}

/// The bytes of a picked `file`.
pub(super) async fn file_bytes(file: &web_sys::File) -> Result<Vec<u8>, String> {
    let buffer = wasm_bindgen_futures::JsFuture::from(file.array_buffer())
        .await
        .map_err(|_| format!("Your browser couldn\u{2019}t read {}.", file.name()))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// A byte count the way a person reads it: "812 B", "41 KB", "1.2 MB".
pub(super) fn human_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{} KB", (bytes + KB / 2) / KB)
    } else {
        // One decimal place, rounded half up, in integer arithmetic.
        let tenths = (bytes * 10 + MB / 2) / MB;
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    use super::human_size;

    #[test]
    fn sizes_read_in_the_nearest_unit() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1024), "1 KB");
        assert_eq!(human_size(412 * 1024 + 300), "412 KB");
        assert_eq!(human_size(1024 * 1024), "1.0 MB");
        assert_eq!(human_size(1_258_291), "1.2 MB");
    }
}
