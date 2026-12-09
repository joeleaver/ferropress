//! The old site's URLs: which ones are the site's own, and what each points at.
//!
//! Content links to the old site in many shapes — absolute or root-relative, with
//! or without `www.`, `http` or `https`, a pretty permalink, a `?p=123` GUID, an
//! uploads file or one of its size variants. [`UrlIndex::classify`] turns any of
//! them into what it points at ([`LinkTarget`]), so the importer can rewrite the
//! link to the object's new address, and the redirect planner can tell which old
//! paths need a redirect.

use std::collections::HashMap;

use percent_encoding::percent_decode_str;

use crate::media::{AttachmentFiles, strip_variant_suffix};
use crate::wxr::Export;

/// What a URL on the old site points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// A post, page or attachment page, by WordPress id.
    Item(u64),
    /// A file in the uploads folder that belongs to an attachment in the export.
    Media {
        attachment: u64,
        /// The file's path under the uploads folder (`2024/03/cat-150x150.jpg`).
        file: String,
    },
    /// A file in the uploads folder no attachment in the export claims (an export
    /// of posts only leaves attachments out).
    Upload {
        /// The file's path under the uploads folder.
        file: String,
    },
}

/// A URL on the old site, reduced to what identifies it there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalUrl {
    /// The path, percent-decoded, without a trailing `/` (the root stays `/`).
    pub path: String,
    /// The query string, without the `?`.
    pub query: Option<String>,
}

/// The hosts the old site answered on.
#[derive(Debug, Clone, Default)]
pub struct SiteUrls {
    hosts: Vec<String>,
}

impl SiteUrls {
    /// The site's hosts, from the export's base URLs and home link.
    pub fn from_export(export: &Export) -> Self {
        let mut site = SiteUrls::default();
        for url in [&export.base_site_url, &export.base_blog_url, &export.link] {
            if let Some((host, _)) = split_absolute(url) {
                site.add_host(&host);
            }
        }
        site
    }

    fn add_host(&mut self, host: &str) {
        let host = normalize_host(host);
        if !host.is_empty() && !self.hosts.contains(&host) {
            self.hosts.push(host);
        }
    }

    /// Whether `host` is one of the site's (ignoring case, port, `www.`).
    pub fn is_own_host(&self, host: &str) -> bool {
        self.hosts.contains(&normalize_host(host))
    }

    /// `url` as a path on the old site, if it is one: absolute on one of the site's
    /// hosts, protocol-relative, or root-relative. A fragment is dropped.
    pub fn local(&self, url: &str) -> Option<LocalUrl> {
        let url = url.trim();
        let rest = match split_absolute(url) {
            Some((host, rest)) => {
                if !self.is_own_host(&host) {
                    return None;
                }
                rest
            }
            None if url.starts_with('/') => url.to_owned(),
            None => return None,
        };
        Some(local_of(&rest))
    }
}

/// Split `scheme://host[:port]/rest` or `//host/rest` into the host and the rest
/// (starting at `/`, or empty).
fn split_absolute(url: &str) -> Option<(String, String)> {
    let after = if let Some(i) = url.find("://") {
        let scheme = &url[..i];
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        &url[i + 3..]
    } else {
        url.strip_prefix("//")?
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let authority = &after[..end];
    let host = authority.rsplit('@').next().unwrap_or(authority);
    Some((host.to_owned(), after[end..].to_owned()))
}

fn normalize_host(host: &str) -> String {
    let host = host.trim().to_ascii_lowercase();
    let host = match host.rsplit_once(':') {
        Some((h, port)) if port.bytes().all(|b| b.is_ascii_digit()) => h.to_owned(),
        _ => host,
    };
    let host = host.trim_end_matches('.');
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

/// `/path?query#frag` (or `?query`, or empty) → [`LocalUrl`].
fn local_of(rest: &str) -> LocalUrl {
    let rest = rest.split('#').next().unwrap_or_default();
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q.to_owned())),
        None => (rest, None),
    };
    LocalUrl {
        path: normalize_path(path),
        query: query.filter(|q| !q.is_empty()),
    }
}

/// Percent-decode a path and drop its trailing `/` (the root stays `/`). Invalid
/// UTF-8 in the decoded bytes leaves the path as written.
pub fn normalize_path(path: &str) -> String {
    let decoded = percent_decode_str(path)
        .decode_utf8()
        .map(|s| s.into_owned())
        .unwrap_or_else(|_| path.to_owned());
    let mut p = if decoded.starts_with('/') {
        decoded
    } else {
        format!("/{decoded}")
    };
    while p.len() > 1 && p.ends_with('/') {
        p.pop();
    }
    p
}

/// Whether an uploads-relative path names a file inside the folder: no empty,
/// `.` or `..` segment (after decoding, so `%2e%2e` counts), no backslash or NUL.
fn is_contained_file(file: &str) -> bool {
    !file.is_empty()
        && !file.contains(['\\', '\0'])
        && file.split('/').all(|seg| !matches!(seg, "" | "." | ".."))
}

/// An uploads folder: the URL prefix its files are served under.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UploadBase {
    /// `None` when the files are served from the site's own hosts.
    foreign_host: Option<String>,
    /// The folder's path, decoded, ending in `/` (`/wp-content/uploads/`).
    path: String,
}

/// Every URL on the old site the importer knows the meaning of.
#[derive(Debug, Clone, Default)]
pub struct UrlIndex {
    site: SiteUrls,
    uploads: Vec<UploadBase>,
    /// Uploads file path (`2024/03/cat-150x150.jpg`) → attachment id.
    files: HashMap<String, u64>,
    /// Old permalink path → item id.
    permalinks: HashMap<String, u64>,
    /// Item ids that `?p=` / `?page_id=` / `?attachment_id=` may name.
    ids: std::collections::HashSet<u64>,
}

impl UrlIndex {
    /// Index an export: its hosts, its uploads folders (from where each attachment's
    /// file is served), every file of every attachment, and every item's permalink.
    pub fn build(export: &Export, attachments: &[AttachmentFiles]) -> Self {
        let mut index = UrlIndex {
            site: SiteUrls::from_export(export),
            ..UrlIndex::default()
        };
        for att in attachments {
            if let Some(base) = att.uploads_base_url()
                && let Some((host, rest)) = split_absolute(&base)
            {
                let foreign_host = (!index.site.is_own_host(&host)).then(|| normalize_host(&host));
                let mut path = normalize_path(&rest);
                if !path.ends_with('/') {
                    path.push('/');
                }
                let upload = UploadBase { foreign_host, path };
                if !index.uploads.contains(&upload) {
                    index.uploads.push(upload);
                }
            }
            for file in att.files() {
                index.files.entry(file.to_owned()).or_insert(att.id);
            }
        }
        // Then the names the files were made from, where no attachment has that file
        // itself: `cat-scaled.jpg`'s attachment owns `cat-300x200.jpg` even when its
        // metadata never recorded `cat.jpg`.
        for att in attachments {
            for file in att.files() {
                if let Some(original) = strip_variant_suffix(file) {
                    index.files.entry(original).or_insert(att.id);
                }
            }
        }
        // WordPress's default folder under the install path, for an export whose
        // attachments say nothing (an export of posts only).
        if index.uploads.is_empty() {
            let install = split_absolute(&export.base_site_url)
                .map(|(_, rest)| local_of(&rest).path)
                .unwrap_or_else(|| "/".to_owned());
            index.uploads.push(UploadBase {
                foreign_host: None,
                path: format!("{}/wp-content/uploads/", install.trim_end_matches('/')),
            });
        }
        for item in &export.items {
            index.ids.insert(item.id);
            if let Some(local) = index.site.local(&item.link)
                && local.query.is_none()
                && local.path != "/"
            {
                index.permalinks.entry(local.path).or_insert(item.id);
            }
        }
        index
    }

    pub fn site(&self) -> &SiteUrls {
        &self.site
    }

    /// The uploads folder paths on the site's own hosts (`/wp-content/uploads/`):
    /// where an alias for each file is served from.
    pub fn own_upload_paths(&self) -> impl Iterator<Item = &str> {
        self.uploads
            .iter()
            .filter(|u| u.foreign_host.is_none())
            .map(|u| u.path.as_str())
    }

    /// What `url` points at on the old site, if the importer knows.
    pub fn classify(&self, url: &str) -> Option<LinkTarget> {
        if let Some(file) = self.upload_file(url) {
            return Some(self.media_target(file));
        }
        let local = self.site.local(url)?;
        if let Some(query) = &local.query
            && (local.path == "/" || local.path.ends_with("/index.php"))
        {
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=')
                    && matches!(k, "p" | "page_id" | "attachment_id")
                    && let Ok(id) = v.parse::<u64>()
                    && self.ids.contains(&id)
                {
                    return Some(LinkTarget::Item(id));
                }
            }
            return None;
        }
        self.permalinks
            .get(&local.path)
            .copied()
            .map(LinkTarget::Item)
    }

    /// The uploads-relative path of `url` when it is a file in an uploads folder.
    pub fn upload_file(&self, url: &str) -> Option<String> {
        let url = url.trim();
        let (host, rest) = match split_absolute(url) {
            Some((host, rest)) => (Some(host), rest),
            None if url.starts_with('/') => (None, url.to_owned()),
            None => return None,
        };
        let local = local_of(&rest);
        self.uploads.iter().find_map(|base| {
            let host_ok = match (&host, &base.foreign_host) {
                (None, None) => true,
                (Some(h), None) => self.site.is_own_host(h),
                (Some(h), Some(f)) => normalize_host(h) == *f,
                (None, Some(_)) => false,
            };
            let file = local.path.strip_prefix(base.path.as_str())?;
            (host_ok && is_contained_file(file)).then(|| file.to_owned())
        })
    }

    /// The attachment an uploads file belongs to: the file itself, else the file it
    /// is a size variant of (`cat-150x150.jpg`, `cat-scaled.jpg` → `cat.jpg`).
    fn media_target(&self, file: String) -> LinkTarget {
        let found = self.files.get(&file).copied().or_else(|| {
            let original = strip_variant_suffix(&file)?;
            self.files.get(&original).copied()
        });
        match found {
            Some(attachment) => LinkTarget::Media { attachment, file },
            None => LinkTarget::Upload { file },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wxr::{Export, Item};

    fn export() -> Export {
        Export {
            base_site_url: "https://www.example.org".into(),
            base_blog_url: "https://www.example.org".into(),
            link: "https://www.example.org".into(),
            items: vec![
                Item {
                    id: 10,
                    link: "https://www.example.org/2024/03/05/hello-world/".into(),
                    post_type: "post".into(),
                    ..Item::default()
                },
                Item {
                    id: 11,
                    link: "https://www.example.org/caf%C3%A9/".into(),
                    post_type: "page".into(),
                    ..Item::default()
                },
            ],
            ..Export::default()
        }
    }

    fn cat() -> AttachmentFiles {
        AttachmentFiles {
            id: 20,
            url: "https://example.org/wp-content/uploads/2024/03/cat-scaled.jpg".into(),
            attached_file: "2024/03/cat-scaled.jpg".into(),
            variants: vec!["2024/03/cat-150x150.jpg".into(), "2024/03/cat.jpg".into()],
        }
    }

    #[test]
    fn site_hosts_ignore_scheme_case_port_and_www() {
        let site = SiteUrls::from_export(&export());
        for url in [
            "http://EXAMPLE.org:8080/a/",
            "https://www.example.org./a",
            "//example.org/a",
            "/a/",
        ] {
            assert_eq!(
                site.local(url).map(|l| l.path),
                Some("/a".to_owned()),
                "{url}"
            );
        }
        assert_eq!(site.local("https://other.org/a"), None);
        assert_eq!(site.local("mailto:me@example.org"), None);
        assert_eq!(site.local("relative/link"), None);
    }

    #[test]
    fn classifies_permalinks_guids_and_uploads() {
        let index = UrlIndex::build(&export(), &[cat()]);
        assert_eq!(
            index.classify("http://example.org/2024/03/05/hello-world"),
            Some(LinkTarget::Item(10))
        );
        assert_eq!(
            index.classify("https://example.org/café/#top"),
            Some(LinkTarget::Item(11))
        );
        assert_eq!(
            index.classify("https://example.org/?p=10"),
            Some(LinkTarget::Item(10))
        );
        assert_eq!(
            index.classify("/index.php?page_id=11"),
            Some(LinkTarget::Item(11))
        );
        assert_eq!(index.classify("/?p=999"), None);
        assert_eq!(
            index.classify("https://example.org/wp-content/uploads/2024/03/cat-300x200.jpg"),
            Some(LinkTarget::Media {
                attachment: 20,
                file: "2024/03/cat-300x200.jpg".into()
            })
        );
        assert_eq!(
            index.classify("/wp-content/uploads/2023/01/orphan-1024x768.png"),
            Some(LinkTarget::Upload {
                file: "2023/01/orphan-1024x768.png".into()
            })
        );
        assert_eq!(
            index.classify("https://elsewhere.net/wp-content/uploads/x.jpg"),
            None
        );
    }

    #[test]
    fn upload_paths_never_leave_the_uploads_folder() {
        let index = UrlIndex::build(&export(), &[cat()]);
        for url in [
            "/wp-content/uploads/%2e%2e/%2e%2e/wp-config.php",
            "/wp-content/uploads/2024/../../wp-config.php",
            "/wp-content/uploads/2024/./cat.jpg",
            "/wp-content/uploads/2024//cat.jpg",
            "/wp-content/uploads/2024%5c..%5ccat.jpg",
        ] {
            assert_eq!(index.upload_file(url), None, "{url}");
            assert!(
                !matches!(
                    index.classify(url),
                    Some(LinkTarget::Upload { .. } | LinkTarget::Media { .. })
                ),
                "{url}"
            );
        }
    }

    #[test]
    fn uploads_on_a_cdn_are_recognised_but_not_aliased() {
        let mut att = cat();
        att.url = "https://cdn.example.net/uploads/2024/03/cat-scaled.jpg".into();
        let index = UrlIndex::build(&export(), &[att]);
        assert_eq!(
            index.upload_file("https://CDN.example.net/uploads/2024/03/cat.jpg"),
            Some("2024/03/cat.jpg".into())
        );
        assert_eq!(index.own_upload_paths().count(), 0);
    }
}
