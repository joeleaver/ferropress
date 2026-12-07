//! The Themes section's addresses. The admin has no router, so each theme screen
//! is named by the URL fragment (`#themes`, `#themes/<id>/edit`, …): a reload, the
//! back button or a pasted link lands on the same screen. Pure, so it is tested
//! here; the `hashchange` listener and the writes to `location.hash` live in the
//! screen's `mod.rs`.

use crate::api::themes::encode_component;

/// One screen of the Themes section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThemeRoute {
    /// The theme list.
    List,
    /// One theme's editor: its file tree, open files, validate and publish.
    Edit(String),
    /// Its revision timeline: diffs, files as of a revision, revert.
    History(String),
    /// Live (or the draft) against the theme's files, with reset.
    Modified(String),
    /// A waiting deploy (or rebase) and its conflicts.
    Conflicts(String),
    /// The patch download.
    Export(String),
}

/// The fragment's first segment, which marks an address as the Themes section's.
const PREFIX: &str = "themes";

impl ThemeRoute {
    /// The theme the screen is about (`None` on the list).
    pub(crate) fn theme(&self) -> Option<&str> {
        match self {
            ThemeRoute::List => None,
            ThemeRoute::Edit(id)
            | ThemeRoute::History(id)
            | ThemeRoute::Modified(id)
            | ThemeRoute::Conflicts(id)
            | ThemeRoute::Export(id) => Some(id),
        }
    }

    /// The fragment naming this screen, with its `#`.
    pub(crate) fn to_hash(&self) -> String {
        let (id, screen) = match self {
            ThemeRoute::List => return format!("#{PREFIX}"),
            ThemeRoute::Edit(id) => (id, "edit"),
            ThemeRoute::History(id) => (id, "history"),
            ThemeRoute::Modified(id) => (id, "modified"),
            ThemeRoute::Conflicts(id) => (id, "conflicts"),
            ThemeRoute::Export(id) => (id, "export"),
        };
        format!("#{PREFIX}/{}/{screen}", encode_component(id))
    }

    /// The screen a fragment names, or `None` when it is not a Themes address
    /// (another screen's, or malformed). Takes the fragment with or without its
    /// `#`.
    pub(crate) fn parse(hash: &str) -> Option<ThemeRoute> {
        let hash = hash.strip_prefix('#').unwrap_or(hash);
        let mut parts = hash.split('/');
        if parts.next()? != PREFIX {
            return None;
        }
        let Some(id) = parts.next() else {
            return Some(ThemeRoute::List);
        };
        let id = decode_component(id)?;
        // `.` and `..` would name the themes folder itself or its parent once
        // the id is joined into an API path; no theme can have those ids.
        if id.is_empty() || id == "." || id == ".." {
            return None;
        }
        let route = match parts.next()? {
            "edit" => ThemeRoute::Edit(id),
            "history" => ThemeRoute::History(id),
            "modified" => ThemeRoute::Modified(id),
            "conflicts" => ThemeRoute::Conflicts(id),
            "export" => ThemeRoute::Export(id),
            _ => return None,
        };
        parts.next().is_none().then_some(route)
    }
}

/// Undo [`encode_component`]: `%XX` escapes back to bytes, which must then be
/// UTF-8. `None` for a malformed escape or invalid UTF-8.
fn decode_component(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::ThemeRoute;

    #[test]
    fn every_route_round_trips_through_its_fragment() {
        for route in [
            ThemeRoute::List,
            ThemeRoute::Edit("minimal".into()),
            ThemeRoute::History("big-and-bold".into()),
            ThemeRoute::Modified("a.b_c".into()),
            ThemeRoute::Conflicts("odd id/ünï".into()),
            ThemeRoute::Export("x".into()),
        ] {
            assert_eq!(ThemeRoute::parse(&route.to_hash()), Some(route.clone()));
        }
    }

    #[test]
    fn fragments_are_spelled_as_documented() {
        assert_eq!(ThemeRoute::List.to_hash(), "#themes");
        assert_eq!(
            ThemeRoute::Edit("minimal".into()).to_hash(),
            "#themes/minimal/edit"
        );
        assert_eq!(
            ThemeRoute::Conflicts("a b".into()).to_hash(),
            "#themes/a%20b/conflicts"
        );
        assert_eq!(ThemeRoute::parse("themes"), Some(ThemeRoute::List));
    }

    #[test]
    fn other_or_malformed_fragments_are_not_theme_routes() {
        for hash in [
            "",
            "#",
            "#code-editor",
            "#themesx",
            "#themes/minimal",
            "#themes//edit",
            "#themes/minimal/edit/more",
            "#themes/minimal/delete",
            "#themes/%zz/edit",
            "#themes/%ff/edit",
            "#themes/./edit",
            "#themes/../history",
            "#themes/%2E%2E/export",
        ] {
            assert_eq!(ThemeRoute::parse(hash), None, "{hash}");
        }
    }

    #[test]
    fn the_theme_is_named_by_every_screen_but_the_list() {
        assert_eq!(ThemeRoute::List.theme(), None);
        assert_eq!(ThemeRoute::Export("m".into()).theme(), Some("m"));
    }
}
