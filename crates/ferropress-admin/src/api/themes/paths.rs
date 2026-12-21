//! Every theme route's path and query string, built from typed parts so a theme id or
//! file path with a reserved character can never break out of its segment.

/// A state of a theme, as `from` and `to` name it (surface section 7: `base`, `live`,
/// `draft` or a revision number).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    /// The base the draft sits on if there is a draft, else the live revision's; in a
    /// diff, the base of the other side.
    Base,
    Live,
    Draft,
    Revision(u64),
}

impl At {
    /// The query value.
    pub fn query(self) -> String {
        match self {
            At::Base => "base".to_owned(),
            At::Live => "live".to_owned(),
            At::Draft => "draft".to_owned(),
            At::Revision(n) => n.to_string(),
        }
    }
}

/// Percent-encode one path segment or query value: everything but the unreserved
/// characters (RFC 3986), so `/`, `?`, `#`, `%` and spaces stay inside it.
pub fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A theme file path for the `{*path}` route segment: each segment encoded, the
/// slashes between them kept (the route takes the rest of the path).
fn encode_file_path(path: &str) -> String {
    path.split('/')
        .map(encode_component)
        .collect::<Vec<_>>()
        .join("/")
}

pub const THEMES_PATH: &str = "/admin/api/themes";

fn theme_base(theme: &str) -> String {
    format!("{THEMES_PATH}/{}", encode_component(theme))
}

/// `GET …/files?from=`.
pub fn files_path(theme: &str, from: At) -> String {
    format!("{}/files?from={}", theme_base(theme), from.query())
}

/// `GET …/files/{*path}?from=`.
pub fn file_path(theme: &str, path: &str, from: At) -> String {
    format!(
        "{}/files/{}?from={}",
        theme_base(theme),
        encode_file_path(path),
        from.query()
    )
}

/// The admin's preview page for theme `theme` (opened in a new tab): its draft, or
/// revision `rev`. Not an API route: the server answers it with the page that frames the
/// sandboxed preview (theme-editing design, section 4.3).
pub fn preview_page_path(theme: &str, rev: Option<u64>) -> String {
    let page = format!("/admin/theme-preview/{}", encode_component(theme));
    match rev {
        Some(n) => format!("{page}?rev={n}"),
        None => page,
    }
}

/// `PUT …/draft`.
pub fn draft_path(theme: &str) -> String {
    format!("{}/draft", theme_base(theme))
}

/// `DELETE …/draft?draft_version=`.
pub fn discard_path(theme: &str, draft_version: u64) -> String {
    format!("{}/draft?draft_version={draft_version}", theme_base(theme))
}

/// `POST …/draft/reset`.
pub fn reset_path(theme: &str) -> String {
    format!("{}/draft/reset", theme_base(theme))
}

/// `POST …/draft/resolve`.
pub fn resolve_path(theme: &str) -> String {
    format!("{}/draft/resolve", theme_base(theme))
}

/// `GET …/conflicts`.
pub fn conflicts_path(theme: &str) -> String {
    format!("{}/conflicts", theme_base(theme))
}

/// `POST …/validate?from=`.
pub fn validate_path(theme: &str, from: At) -> String {
    format!("{}/validate?from={}", theme_base(theme), from.query())
}

/// `POST …/publish`.
pub fn publish_path(theme: &str) -> String {
    format!("{}/publish", theme_base(theme))
}

/// `GET …/revisions?limit=&before=&source=`.
pub fn revisions_path(
    theme: &str,
    limit: usize,
    before: Option<u64>,
    source: Option<&str>,
) -> String {
    let mut path = format!("{}/revisions?limit={limit}", theme_base(theme));
    if let Some(before) = before {
        path.push_str(&format!("&before={before}"));
    }
    if let Some(source) = source {
        path.push_str(&format!("&source={}", encode_component(source)));
    }
    path
}

/// `GET …/revisions/{n}`.
pub fn revision_path(theme: &str, number: u64) -> String {
    format!("{}/revisions/{number}", theme_base(theme))
}

/// One side of a diff: a state of the theme the diff is on, or (`theme` set) a
/// revision of another theme, `<theme>@<n>` or `<theme>@live` (P3, to compare a fork
/// with where it came from).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    pub theme: Option<String>,
    pub at: At,
}

impl Side {
    /// A revision of another theme (`at` is `Live` or a revision).
    pub fn of(theme: impl Into<String>, at: At) -> Self {
        Side {
            theme: Some(theme.into()),
            at,
        }
    }

    /// The query value.
    pub fn query(&self) -> String {
        match &self.theme {
            Some(theme) => format!("{}@{}", encode_component(theme), self.at.query()),
            None => self.at.query(),
        }
    }
}

impl From<At> for Side {
    fn from(at: At) -> Self {
        Side { theme: None, at }
    }
}

/// `GET …/diff?from=&to=`.
pub fn diff_path(theme: &str, from: At, to: At) -> String {
    diff_sides_path(theme, &from.into(), &to.into())
}

/// `GET …/diff?from=&to=`, either side possibly another theme's.
pub fn diff_sides_path(theme: &str, from: &Side, to: &Side) -> String {
    format!(
        "{}/diff?from={}&to={}",
        theme_base(theme),
        from.query(),
        to.query()
    )
}

/// `POST …/fork`.
pub fn fork_path(theme: &str) -> String {
    format!("{}/fork", theme_base(theme))
}

/// `GET …/lineage`.
pub fn lineage_path(theme: &str) -> String {
    format!("{}/lineage", theme_base(theme))
}

/// `DELETE /admin/api/themes/{id}`.
pub fn theme_path(theme: &str) -> String {
    theme_base(theme)
}

/// `POST …/restore`.
pub fn restore_path(theme: &str) -> String {
    format!("{}/restore", theme_base(theme))
}

/// `GET /admin/api/themes/deleted`.
pub const DELETED_THEMES_PATH: &str = "/admin/api/themes/deleted";

/// `POST …/revert`.
pub fn revert_path(theme: &str) -> String {
    format!("{}/revert", theme_base(theme))
}

/// `POST …/rebase`.
pub fn rebase_path(theme: &str) -> String {
    format!("{}/rebase", theme_base(theme))
}

/// `GET …/export?format=patch&from=`: the browser downloads it (the session cookie
/// authorizes it), so the admin links to it rather than fetching it. `from` is live, the
/// draft or a revision (the route refuses `base`).
pub fn export_path(theme: &str, from: At) -> String {
    format!(
        "{}/export?format=patch&from={}",
        theme_base(theme),
        from.query()
    )
}

/// What a zip export holds (surface section 8.1, P3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZipScope {
    /// The files changed against the base; the deleted ones are listed in the archive's
    /// comment.
    Changes,
    /// Every file: a whole theme folder another site can import.
    Theme,
}

impl ZipScope {
    /// The query value.
    pub fn query(self) -> &'static str {
        match self {
            ZipScope::Changes => "changes",
            ZipScope::Theme => "theme",
        }
    }
}

/// `GET …/export?format=zip&scope=&from=`: like [`export_path`], a link the browser
/// downloads.
pub fn export_zip_path(theme: &str, from: At, scope: ZipScope) -> String {
    format!(
        "{}/export?format=zip&scope={}&from={}",
        theme_base(theme),
        scope.query(),
        from.query()
    )
}

/// The largest archive the import route takes: the server's `MAX_IMPORT_ARCHIVE_BYTES`
/// (the largest archive the server's reader admits: 64 MiB of assets and the most text files a tree holds, each of
/// at most 1 MiB as any zip tool packs them, the files beside the theme it ignores, and the
/// zip records of the most entries an archive may list), so the admin refuses a larger file
/// before uploading it. The server's
/// tests pin the two together.
pub const MAX_IMPORT_ARCHIVE_BYTES: u64 = 192_579_057;

/// `POST /admin/api/themes/import?message=`: the body is the zip archive.
pub fn import_path(message: &str) -> String {
    if message.is_empty() {
        "/admin/api/themes/import".to_owned()
    } else {
        format!(
            "/admin/api/themes/import?message={}",
            encode_component(message)
        )
    }
}

/// The file name the export route gives its patch download (its `export_filename`),
/// for the button's label. Characters other than ASCII letters, digits, `.`, `_` and
/// `-` become `_`, as the route writes them.
pub fn export_filename(theme: &str, from: At, live: Option<u64>) -> String {
    format!("{}.patch", export_stem(theme, from, live))
}

/// The file name the export route gives a zip download: the patch's name with
/// `-changes` for [`ZipScope::Changes`], and `.zip`.
pub fn export_zip_filename(theme: &str, from: At, live: Option<u64>, scope: ZipScope) -> String {
    let suffix = match scope {
        ZipScope::Changes => "-changes",
        ZipScope::Theme => "",
    };
    format!("{}{suffix}.zip", export_stem(theme, from, live))
}

/// An export download's name before its suffix and extension: `<theme>-live-r<n>`,
/// `<theme>-draft` or `<theme>-r<n>`.
fn export_stem(theme: &str, from: At, live: Option<u64>) -> String {
    let theme: String = theme
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    match from {
        At::Draft => format!("{theme}-draft"),
        At::Revision(n) => format!("{theme}-r{n}"),
        At::Live | At::Base => match live {
            Some(n) => format!("{theme}-live-r{n}"),
            None => format!("{theme}-live"),
        },
    }
}
