//! The uploads archive on the Import screen: a zip or tar.gz of the old site's
//! `wp-content/uploads` folder, for a site that no longer serves its files. It is sent
//! as soon as it is picked, in parts of [`PART_BYTES`] cut from the file as they go (so
//! gigabytes never pass through the page's memory at once), and a part lost on the way
//! is sent again. The import then names it.

use gloo_timers::future::TimeoutFuture;
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::media_upload::{human_size, open_file_picker};
use super::super::{AuthCtx, api};
use super::ImportScreen;
use crate::api::{ImportArchive, PartError, SaveError};

/// The size of one part (the server takes up to 16 MiB).
const PART_BYTES: u64 = 8 << 20;
/// How long to wait before each new try of a lost part; then give up.
const RETRY_MS: [u32; 5] = [1_000, 2_000, 5_000, 10_000, 20_000];

/// The archive's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ArchiveSlot {
    /// The archive picked, as the server last answered it (no id until it has).
    shown: Signal<Option<ImportArchive>>,
    error: Signal<Option<String>>,
    /// Bumped whenever another archive (or none) takes this one's place, so a part
    /// still on its way touches nothing.
    generation: Signal<u64>,
    auth: AuthCtx,
}

impl ArchiveSlot {
    pub(super) fn new(auth: AuthCtx) -> Self {
        ArchiveSlot {
            shown: Signal::new(None),
            error: Signal::new(None),
            generation: Signal::new(0),
            auth,
        }
    }

    /// The archive an import is to read, once it is whole.
    pub(super) fn id(self) -> Option<String> {
        self.shown
            .with(|a| a.as_ref().filter(|a| a.ready).map(|a| a.id.clone()))
    }

    /// Whether an archive is on its way: an import started now would go without it.
    pub(super) fn sending(self) -> bool {
        self.shown.with(|a| a.as_ref().is_some_and(|a| !a.ready))
    }

    /// Show `archive` (a job's, picked up again) or none, whatever was here before.
    /// The server's copy is left alone.
    pub(super) fn show(self, archive: Option<ImportArchive>) {
        self.generation.update(|g| *g += 1);
        self.error.set(None);
        self.shown.set(archive);
    }

    /// The server no longer has it, or will not: say why.
    pub(super) fn lost(self, why: String) {
        self.show(None);
        self.error.set(Some(why));
    }

    /// Take the archive away, here and on the server.
    pub(super) fn remove(self) {
        let id = self
            .shown
            .with(|a| a.as_ref().map(|a| a.id.clone()))
            .filter(|id| !id.is_empty());
        self.show(None);
        if let Some(id) = id {
            // One that could not be deleted goes by itself within the hour.
            spawn_local(async move {
                let _ = api::delete_import_archive(&id).await;
            });
        }
    }

    fn current(self, generation: u64) -> bool {
        self.shown.is_alive() && self.generation.get() == generation
    }

    /// Send `file`, in place of any archive here.
    fn send(self, file: web_sys::File) {
        let (name, size) = (file.name(), file.size() as u64);
        self.show(Some(ImportArchive {
            name: name.clone(),
            size,
            ..ImportArchive::default()
        }));
        let generation = self.generation.get();
        spawn_local(async move {
            let mut archive = match api::begin_import_archive(&name, size).await {
                Ok(archive) => archive,
                Err(e) => return self.failed(generation, e),
            };
            let mut tries = RETRY_MS.iter();
            loop {
                if !self.current(generation) {
                    // Removed or replaced before the server's answer named it.
                    let _ = api::delete_import_archive(&archive.id).await;
                    return;
                }
                self.shown.set(Some(archive.clone()));
                if archive.ready {
                    return;
                }
                let (from, to) = next_part(archive.received, size);
                let Ok(part) = file.slice_with_f64_and_f64(from as f64, to as f64) else {
                    return self.gave_up(
                        generation,
                        &archive.id,
                        format!("Your browser couldn\u{2019}t read {name}."),
                    );
                };
                match api::send_import_archive_part(&archive.id, from, &part).await {
                    Ok(next) => {
                        archive = next;
                        tries = RETRY_MS.iter();
                    }
                    Err(PartError::Refused(SaveError::Rejected(r))) => {
                        return self.gave_up(generation, &archive.id, r.message);
                    }
                    Err(PartError::Refused(e)) => return self.failed(generation, e),
                    Err(PartError::Lost(why)) => match tries.next() {
                        Some(wait) => TimeoutFuture::new(*wait).await,
                        None => {
                            return self.gave_up(
                                generation,
                                &archive.id,
                                format!("The uploads archive didn\u{2019}t arrive: {why}"),
                            );
                        }
                    },
                }
            }
        });
    }

    fn failed(self, generation: u64, e: SaveError) {
        if !self.current(generation) {
            return;
        }
        match e {
            SaveError::Unauthorized => {
                self.show(None);
                self.auth.session_expired();
            }
            SaveError::Rejected(r) => self.lost(r.message),
        }
    }

    /// Stop sending archive `id`, which the server still holds part of.
    fn gave_up(self, generation: u64, id: &str, why: String) {
        let id = id.to_owned();
        spawn_local(async move {
            let _ = api::delete_import_archive(&id).await;
        });
        if self.current(generation) {
            self.lost(why);
        }
    }
}

/// The part that follows the first `received` of `size` bytes: from where to where.
fn next_part(received: u64, size: u64) -> (u64, u64) {
    (received, (received + PART_BYTES).min(size))
}

/// How much of `archive` has arrived, in percent.
fn percent(archive: &ImportArchive) -> u64 {
    archive.received * 100 / archive.size.max(1)
}

/// What is known of `archive`: how far it has got, then what it holds.
fn status_line(archive: &ImportArchive) -> String {
    let size = human_size(archive.size);
    match archive.files {
        Some(1) => format!("{size} \u{b7} 1 file"),
        Some(n) => format!("{size} \u{b7} {n} files"),
        None if archive.received + PART_BYTES >= archive.size && archive.received > 0 => {
            format!("{size} \u{b7} sending the last part and reading it\u{2026}")
        }
        None => format!("Sending: {} of {size}", human_size(archive.received)),
    }
}

impl ImportScreen {
    /// Open the file picker; the chosen archive is sent at once. Call from a click.
    fn choose_archive(self) {
        if self.running() {
            return;
        }
        open_file_picker(
            ".zip,.tgz,.gz,.tar,application/zip,application/gzip,application/x-tar",
            false,
            move |files| {
                if let Some(file) = files.into_iter().next() {
                    self.set_option(|s| s.archive.send(file));
                }
            },
        );
    }
}

/// The archive's row under the export: what it is for and the button to add one, or
/// the one there with how far it has got, and Remove.
#[component]
pub(super) fn archive_row(screen: ImportScreen) -> NodeHandle {
    let ArchiveSlot { shown, error, .. } = screen.archive;
    let shown_percent = move || shown.with(|a| a.as_ref().map(percent).unwrap_or_default());
    rsx! {
        div { class: "imp__archive",
            if let Some(name) = shown.with(|a| a.as_ref().map(|a| a.name.clone())) {
                div { class: "imp__archive-head",
                    span { class: "imp__archive-title", {name} }
                    span { class: "imp__archive-note", role: "status",
                        {move || shown.with(|a| a.as_ref().map(status_line).unwrap_or_default())}
                    }
                    button {
                        class: "btn btn--quiet",
                        r#type: "button",
                        disabled: {move || screen.running()},
                        onclick: move || screen.set_option(|s| s.archive.remove()),
                        {move || if screen.archive.sending() { "Cancel" } else { "Remove" }}
                    }
                    if screen.archive.sending() {
                        div {
                            class: "imp__seg imp__archive-bar",
                            role: "progressbar",
                            aria-label: "Uploads archive sent",
                            aria-valuenow: {move || shown_percent().to_string()},
                            i { style: {move || format!("width:{}%", shown_percent())} }
                        }
                    }
                }
            } else {
                div { class: "imp__archive-head",
                    span { class: "imp__archive-title", "Is the old site gone?" }
                    span { class: "imp__archive-note",
                        "Images and documents are downloaded from it. If it no longer serves them, add a zip or \
                         tar.gz of its wp-content/uploads folder, up to 4 GB: files are read from \
                         there first."
                    }
                    button {
                        class: "btn btn--ghost",
                        r#type: "button",
                        disabled: {move || screen.running()},
                        onclick: move || screen.choose_archive(),
                        "Add uploads archive"
                    }
                }
            }
            if let Some(message) = error.get() {
                p { class: "imp__err", role: "alert", {message} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(size: u64, received: u64, files: Option<usize>) -> ImportArchive {
        ImportArchive {
            size,
            received,
            files,
            ready: files.is_some(),
            ..ImportArchive::default()
        }
    }

    #[test]
    fn parts_follow_each_other_to_the_end() {
        let size = 2 * PART_BYTES + 5;
        let mut at = 0;
        let mut parts = Vec::new();
        while at < size {
            let (from, to) = next_part(at, size);
            assert_eq!(from, at);
            parts.push(to - from);
            at = to;
        }
        assert_eq!(parts, [PART_BYTES, PART_BYTES, 5]);
    }

    #[test]
    fn the_row_says_how_far_it_has_got_then_what_it_holds() {
        let size = 10 * PART_BYTES;
        assert_eq!(
            status_line(&archive(size, 0, None)),
            "Sending: 0 B of 80.0 MB"
        );
        assert_eq!(
            status_line(&archive(size, 9 * PART_BYTES, None)),
            "80.0 MB \u{b7} sending the last part and reading it\u{2026}"
        );
        assert_eq!(
            status_line(&archive(size, size, Some(1))),
            "80.0 MB \u{b7} 1 file"
        );
        assert_eq!(
            status_line(&archive(size, size, Some(12))),
            "80.0 MB \u{b7} 12 files"
        );
        assert_eq!(percent(&archive(size, size / 2, None)), 50);
        assert_eq!(percent(&archive(0, 0, None)), 0);
    }
}
