//! How a theme file's bytes travel in JSON: the one rule every theme answer that carries
//! file content uses (`read_theme_file` and the admin's file view, the export's changed
//! files), so the answers can't drift apart.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// `bytes` as JSON carries them: `("base64", …)` for a binary file (`binary`: an image or a
/// font, whatever its bytes happen to be), else `("utf8", text)`, or `("base64", …)` for
/// bytes that are not UTF-8.
pub(super) fn encode_content(bytes: Vec<u8>, binary: bool) -> (&'static str, String) {
    if binary {
        return ("base64", STANDARD.encode(bytes));
    }
    match String::from_utf8(bytes) {
        Ok(text) => ("utf8", text),
        Err(e) => ("base64", STANDARD.encode(e.into_bytes())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_files_are_base64_and_text_is_utf8_unless_it_is_not() {
        assert_eq!(
            encode_content(b"a{}".to_vec(), false),
            ("utf8", "a{}".to_owned())
        );
        assert_eq!(
            encode_content(b"GIF89a".to_vec(), true),
            ("base64", "R0lGODlh".to_owned()),
            "an image is base64 even when its bytes happen to be UTF-8"
        );
        assert_eq!(
            encode_content(vec![0xff], false),
            ("base64", "/w==".to_owned())
        );
    }
}
