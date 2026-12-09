//! The Media inspector's "Old URLs" section: the paths this item used to be served at
//! (one per line), each of which redirects (301) to the item's media URL. Edited as one
//! list and saved with `PUT /admin/api/media/{id}/aliases`, which replaces the set.
//!
//! The paths are checked here with the same rules the server applies
//! (`ferropress_core::media_aliases`), so a typo is named before the request is sent;
//! the server still decides, and refuses a path something else already answers.
//!
//! Each old path is a public redirect, so only an administrator (`ManageRedirects`) may
//! change them; anyone else who can open the item sees them listed, read-only.

use ferropress_core::media_aliases::{paths_from_lines, validate_alias_set};
use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::session::is_admin;
use super::{AuthCtx, api};

/// Where the edit stands.
#[derive(Clone, Copy, PartialEq, Debug)]
enum SaveState {
    Idle,
    Saving,
    Saved,
}

/// The textarea's text for a set of paths: one per line.
pub(super) fn lines_of(paths: &[String]) -> String {
    paths.join("\n")
}

/// The paths typed in `text`, validated and normalized the way the server will store
/// them, or the message naming the first bad one.
pub(super) fn parse_paths(text: &str) -> Result<Vec<String>, String> {
    validate_alias_set(&paths_from_lines(text)).map_err(|e| e.message)
}

/// The section for item `id`, which currently answers at `initial`. The inspector is
/// rebuilt for each detail, so the section's state is its own.
#[component]
pub(super) fn old_paths(id: u64, initial: Vec<String>, auth: AuthCtx) -> NodeHandle {
    // Read once: the inspector is rebuilt for each detail, and the server decides anyway.
    if !is_admin(&auth.me_user.get()) {
        return read_only(__scope, initial);
    }
    let text = Signal::new(lines_of(&initial));
    let state = Signal::new(SaveState::Idle);
    let error = Signal::new(String::new());
    let save = move || {
        if state.get() == SaveState::Saving {
            return;
        }
        let paths = match parse_paths(&text.get()) {
            Ok(paths) => paths,
            Err(e) => {
                error.set(e);
                return;
            }
        };
        error.set(String::new());
        state.set(SaveState::Saving);
        spawn_local(async move {
            let result = api::set_media_aliases(id, &paths).await;
            if !text.is_alive() {
                return;
            }
            match result {
                Ok(d) => {
                    text.set(lines_of(&d.aliases));
                    state.set(SaveState::Saved);
                }
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    state.set(SaveState::Idle);
                    error.set(e);
                }
            }
        });
    };
    rsx! {
        div {
            label { class: "media-label", r#for: "fp-media-old-paths", "Old URLs" }
            textarea {
                id: "fp-media-old-paths",
                class: "input old-paths",
                rows: "4",
                wrap: "off",
                spellcheck: "false",
                placeholder: "/wp-content/uploads/2016/06/photo.jpg",
                value: {move || text.get()},
                oninput: move |v: String| {
                    text.set(v);
                    state.set(SaveState::Idle);
                    error.set(String::new());
                },
            }
            p { class: "media-help", "Paths this image used to live at, one per line. Each redirects here permanently." }
            p { class: "old-paths__error", role: "alert", {move || error.get()} }
            div { class: "alt__row",
                button {
                    class: "btn btn--ghost",
                    disabled: {move || state.get() == SaveState::Saving},
                    onclick: save,
                    {move || if state.get() == SaveState::Saving { "Saving\u{2026}" } else { "Save old URLs" }}
                }
                span { class: "alt__status", role: "status",
                    {move || if state.get() == SaveState::Saved { "Saved" } else { "" }}
                }
            }
        }
    }
}

/// The paths as a list, for someone who may not change them; nothing when there are none.
#[component]
fn read_only(paths: Vec<String>) -> NodeHandle {
    if paths.is_empty() {
        return rsx! {};
    }
    let items: Vec<NodeHandle> = paths.into_iter().map(|p| rsx! { li { {p} } }).collect();
    rsx! {
        div {
            span { class: "media-label", "Old URLs" }
            ul { class: "old-paths__list", {items} }
            p { class: "media-help", "Each redirects here permanently. Only an administrator can change them." }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_round_trip_and_blank_lines_are_ignored() {
        let paths = vec!["/a.png".to_owned(), "/b/c.jpg".to_owned()];
        assert_eq!(parse_paths(&lines_of(&paths)).unwrap(), paths);
        assert_eq!(parse_paths("\n  /b/c.jpg  \n\n/a.png\n").unwrap(), paths);
        assert_eq!(parse_paths("").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_bad_path_is_named_before_sending() {
        let e = parse_paths("/ok.png\nhttps://example.com/x.png").unwrap_err();
        assert!(e.contains("https://example.com/x.png"), "{e}");
    }
}
