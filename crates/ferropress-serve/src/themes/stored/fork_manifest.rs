//! A fork's `theme.toml` (`docs/design/theme-editing.md`, section 3.7): the source's own
//! manifest with its `id` and `name` replaced, everything else (comments, options, menus,
//! layout) kept as the source wrote it.

use toml_edit::{DocumentMut, value};

use super::error::{Result, StoredThemeError};
use crate::themes::files::MANIFEST;

/// `manifest`, the source tree's `theme.toml`, with `id` set to `new_id` and `name` to
/// `name`. Refused with `invalid_input` when it is not UTF-8 TOML (a source revision that
/// was published always is; the gate checks the fork's manifest again after this).
pub(super) fn renamed_manifest(manifest: &[u8], new_id: &str, name: &str) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(manifest).map_err(|e| {
        StoredThemeError::invalid(format!("the source's {MANIFEST} is not UTF-8: {e}"))
    })?;
    let mut doc: DocumentMut = text.parse().map_err(|e| {
        StoredThemeError::invalid(format!("the source's {MANIFEST} does not parse: {e}"))
    })?;
    set_keeping_decor(&mut doc, "id", new_id);
    set_keeping_decor(&mut doc, "name", name);
    Ok(doc.to_string().into_bytes())
}

/// Set top-level string `key` to `text`, keeping the comment and spacing around the old
/// value when there was one. A new key is added among the other top-level keys.
fn set_keeping_decor(doc: &mut DocumentMut, key: &str, text: &str) {
    let mut new = value(text);
    if let Some(old) = doc.get(key).and_then(|item| item.as_value()) {
        let decor = old.decor().clone();
        if let Some(v) = new.as_value_mut() {
            *v.decor_mut() = decor;
        }
    }
    doc[key] = new;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_and_name_change_and_everything_else_stays() {
        let source = b"# My theme.\nid = \"bold\" # the id\nname = \"Bold\"\n\n\
                       [menus]\nprimary = \"Primary\"\n\n# Options.\n[settings.x]\ntype = \"text\"\n";
        let out = renamed_manifest(source, "bold-dark", "Bold \"Dark\"").unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!(
            out,
            "# My theme.\nid = \"bold-dark\" # the id\nname = 'Bold \"Dark\"'\n\n\
             [menus]\nprimary = \"Primary\"\n\n# Options.\n[settings.x]\ntype = \"text\"\n"
        );
    }

    #[test]
    fn a_manifest_without_a_name_gets_one() {
        let out = renamed_manifest(b"id = \"bold\"\n[menus]\nprimary = \"P\"\n", "b2", "B2");
        let parsed: toml::Table =
            toml::from_str(&String::from_utf8(out.unwrap()).unwrap()).expect("still TOML");
        assert_eq!(parsed["id"].as_str(), Some("b2"));
        assert_eq!(parsed["name"].as_str(), Some("B2"));
        assert_eq!(parsed["menus"]["primary"].as_str(), Some("P"));
    }

    #[test]
    fn a_manifest_that_does_not_parse_is_refused() {
        assert!(matches!(
            renamed_manifest(b"id = ", "x", "X"),
            Err(StoredThemeError::InvalidInput { .. })
        ));
        assert!(matches!(
            renamed_manifest(&[0xff, 0xfe], "x", "X"),
            Err(StoredThemeError::InvalidInput { .. })
        ));
    }
}
