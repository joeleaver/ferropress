//! Attachments that are not images: a document of an inert type (PDF, text, CSV) becomes a
//! site file (`docs/site-files.md`) at its old address, and a link to any path of the old
//! site that a site file holds here stays on this site (`docs/import.md`, *Files*).
//!
//! A site file runs on the site's own origin, so an import never adds a type a browser runs
//! or styles pages with (HTML, SVG, scripts, stylesheets, …): it is reported, for a person
//! to look at and upload. A site file already at an attachment's address is taken as that
//! file, whatever its type, and never written over.

use std::collections::{BTreeMap, HashMap};

use ferropress_core::SITE_FILE_TYPE;
use ferropress_core::role::Capability;
use ferropress_core::site_files::{MAX_FILE_BYTES, kind_of, validate_path};
use ferropress_core::value::TypeName;
use ferropress_import::media::AttachmentFiles;
use ferropress_import::report::{Level, Subject};
use ferropress_import::urls::{LinkTarget, UrlIndex};

use super::ledger::{Did, Hasher, Plan};
use super::media::{Fetched, KIND, fetch};
use super::{MediaSource, Run, describe, is_fatal};
use crate::admin::site_files::service::{self as site_files, UploadSiteFile};
use crate::admin::{AdminError, AuthedUser};

/// The code of an attachment an import does not bring in, by its type.
const NOT_IMPORTED: &str = "non_image_attachment";
/// The code of a document that could not be read, fetched or stored.
const FAILED: &str = "file_failed";
/// The types an import adds as site files: documents no browser runs anything of on the
/// site's origin. (XML is left out: a browser runs a script inside one.)
const DOCUMENTS: [&str; 3] = ["pdf", "txt", "csv"];
/// Where WordPress keeps uploads under the folder it is installed in, for an attachment
/// whose own address is on another host.
const UPLOADS: &str = "/wp-content/uploads/";

/// A site file as the import knows it.
#[derive(Debug, Clone)]
struct Held {
    id: u64,
    sha256: String,
}

/// The site's files as this run finds and leaves them, and which attachment is which.
#[derive(Debug, Default)]
pub(super) struct Files {
    /// Path → the file served there. A dry run adds the ones it would create.
    at: BTreeMap<String, Held>,
    /// Attachment id → its uploads file and the path it is served at here.
    of: HashMap<u64, (String, String)>,
}

impl Files {
    /// The site's files as they stand.
    pub(super) async fn load(run: &Run<'_>) -> Result<Self, AdminError> {
        let rows = run
            .state
            .store
            .scan(&TypeName::from(SITE_FILE_TYPE))
            .await?;
        Ok(Files {
            at: rows
                .iter()
                .map(site_files::row_of)
                .map(|row| {
                    let held = Held {
                        id: row.id,
                        sha256: row.sha256,
                    };
                    (row.path, held)
                })
                .collect(),
            of: HashMap::new(),
        })
    }

    fn by_id(&self, id: u64) -> Option<(&String, &Held)> {
        self.at.iter().find(|(_, held)| held.id == id)
    }

    /// The path attachment `id` is served at here, when it is a site file.
    pub(super) fn path_of(&self, id: u64) -> Option<&str> {
        self.of.get(&id).map(|(_, path)| path.as_str())
    }

    /// Where `href`, a link to the old site naming `target` (as `urls` reads it), is served
    /// by a site file here: the file at the link's own path, else the attachment it names
    /// (its page, or its file on a host of its own). The query and fragment are kept
    /// (`#page=3`).
    pub(super) fn link(
        &self,
        urls: &UrlIndex,
        target: Option<&LinkTarget>,
        href: &str,
    ) -> Option<String> {
        let href = href.trim();
        let fragment = href.find('#').map_or("", |i| &href[i..]);
        if let Some(local) = urls.site().local(href)
            && self.at.contains_key(&local.path)
        {
            let query = local.query.map(|q| format!("?{q}")).unwrap_or_default();
            return Some(format!("{}{query}{fragment}", local.path));
        }
        let path = match target? {
            LinkTarget::Item(id) => self.path_of(*id)?,
            LinkTarget::Media { attachment, file } => {
                let (own, path) = self.of.get(attachment)?;
                // Not a preview image WordPress made of the document.
                (own == file).then_some(path.as_str())?
            }
            LinkTarget::Upload { .. } => return None,
        };
        Some(format!("{path}{fragment}"))
    }
}

/// The path attachment `att` had on the old site: its own address, or for one served from
/// another host (a CDN), its place in the uploads folder of the WordPress at
/// `installed_at`. `None` when the export says neither.
fn old_path(
    urls: &UrlIndex,
    bases: &[String],
    installed_at: &str,
    att: &AttachmentFiles,
) -> Option<String> {
    if !att.url.is_empty()
        && let Some(local) = urls.site().local(&att.url)
    {
        return Some(local.path);
    }
    if att.attached_file.is_empty() {
        return None;
    }
    let base = bases.first().cloned().unwrap_or_else(|| {
        let installed = urls.site().local(installed_at).map(|l| l.path);
        let folder = installed.unwrap_or_default();
        format!("{}{UPLOADS}", folder.trim_end_matches('/'))
    });
    Some(format!("{base}{}", att.attached_file))
}

/// Whether `path` is where uploads can be: in a folder, none of them hidden. The export says
/// where a file was, and it may be made up: a file at the root or under `/.well-known/` can
/// speak for the whole site (`/ads.txt`, `/robots.txt`, a certificate authority's check of
/// who holds the domain), so a person must put it there.
fn is_an_uploads_path(path: &str) -> bool {
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    path.contains('/')
        && path
            .split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.'))
}

/// Why `who`'s import does not add the file at `path` as a site file, with the code it is
/// reported under; `None` when it may.
fn refusal(who: &AuthedUser, path: &str) -> Option<(&'static str, String)> {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if !DOCUMENTS.contains(&ext.as_str()) {
        return Some((
            NOT_IMPORTED,
            if kind_of(path).is_some() {
                format!(
                    "not imported: an import adds only images and PDF, text and CSV files, as others could run on this site's own pages; check this one, upload it under Site files at {path} and import again, and links to it stay on this site"
                )
            } else {
                "not imported: this site can't hold a file of this type; links to it keep pointing at the old site".to_owned()
            },
        ));
    }
    if !who.role.has(Capability::ManageSiteFiles) {
        return Some((
            NOT_IMPORTED,
            "not imported: only a user who may manage site files can add one".to_owned(),
        ));
    }
    if !is_an_uploads_path(path) {
        return Some((
            NOT_IMPORTED,
            format!(
                "not imported: {path} is not a place for uploads, and a file there can speak for the whole site; if it belongs there, upload it under Site files and import again"
            ),
        ));
    }
    validate_path(path).err().map(|e| {
        (
            FAILED,
            format!(
                "the file can't be served at its old address, {path}: {}",
                e.message
            ),
        )
    })
}

/// Whether `bytes` are the document `path` names: a site that is gone often answers every
/// address with a web page, which must not be kept as the file.
fn is_the_document(path: &str, bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1024)];
    if path.to_ascii_lowercase().ends_with(".pdf") {
        return head.windows(5).any(|w| w == b"%PDF-");
    }
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let text = text.trim_start_matches('\u{feff}').trim_start();
    !(text.starts_with("<!doctype html") || text.starts_with("<html"))
}

/// Import one attachment that is not an image.
pub(super) async fn import_one<M: MediaSource>(
    run: &mut Run<'_>,
    source: &M,
    att: &AttachmentFiles,
    subject: &Subject,
    bases: &[String],
) -> Result<(), AdminError> {
    let Some(path) = old_path(&run.urls, bases, &run.export.base_site_url, att) else {
        skip(
            run,
            subject,
            NOT_IMPORTED,
            "not imported: the export does not say where the file was",
        );
        return Ok(());
    };
    let id_key = att.id.to_string();
    let fingerprint = Hasher::new("file").str(&path).finish();
    // A record of an image is of what this attachment was before its file was replaced with a
    // document: nothing has been made of the document yet.
    let record = run
        .ledger
        .record(KIND, &id_key)
        .filter(|r| r.target_type == SITE_FILE_TYPE);
    let is_new = record.is_none();
    let current = record
        .and_then(|r| run.files.by_id(r.target_id))
        .map(|(path, held)| (path.clone(), held.clone()));

    // A file already at the address that no import put there is the owner's: used as it is.
    if current.as_ref().is_none_or(|(at, _)| *at != path)
        && let Some(held) = run.files.at.get(&path).cloned()
    {
        return done(run, att, path, held, &fingerprint, Did::Adopted).await;
    }
    if is_new && let Some((code, why)) = refusal(run.who, &path) {
        skip(run, subject, code, why);
        return Ok(());
    }
    let plan = if is_new {
        Plan::Create
    } else {
        run.ledger.plan(
            &mut run.report,
            subject,
            KIND,
            &id_key,
            &fingerprint,
            current.as_ref().map(|(_, held)| held.sha256.as_str()),
        )
    };
    match (plan, current) {
        (Plan::Conflict, current) => {
            if let Some((path, _)) = current {
                run.files
                    .of
                    .insert(att.id, (att.attached_file.clone(), path));
            }
            Ok(())
        }
        (Plan::Keep { adopted, .. }, Some((path, _))) => {
            run.files
                .of
                .insert(att.id, (att.attached_file.clone(), path));
            let did = if adopted {
                Did::Adopted
            } else {
                Did::Unchanged
            };
            run.ledger.count(KIND, did);
            Ok(())
        }
        // An attachment whose address changed in the export is brought in at the new one;
        // the file at the old one stays, as links to it may.
        (Plan::Keep { .. } | Plan::Create | Plan::Update { .. }, _) => {
            create(run, source, att, subject, path, &fingerprint).await
        }
    }
}

/// Fetch the document and publish it at `path`, which no site file holds.
async fn create<M: MediaSource>(
    run: &mut Run<'_>,
    source: &M,
    att: &AttachmentFiles,
    subject: &Subject,
    path: String,
    fingerprint: &str,
) -> Result<(), AdminError> {
    if let Some((code, why)) = refusal(run.who, &path) {
        skip(run, subject, code, why);
        return Ok(());
    }
    // Asked before the file is fetched, so one that has no place is not downloaded (and a
    // dry run says so).
    match site_files::check_new(run.state, run.who, &path, run.files.at.len()).await {
        Ok(()) => {}
        Err(e) if is_fatal(&e) => return Err(e),
        Err(e) => return fail(run, subject, &path, &describe(&e)),
    }
    if run.ledger.dry_run() {
        super::media::report_missing(run, source, att, subject);
        let held = Held {
            id: run.placeholder(),
            sha256: String::new(),
        };
        return done(run, att, path, held, fingerprint, Did::Created).await;
    }
    let bytes = match fetch(run, source, att, MAX_FILE_BYTES).await {
        Fetched::Stopped => return Ok(()),
        Fetched::Failed(why) => return fail(run, subject, &path, &why),
        Fetched::Bytes(bytes) => bytes,
    };
    if !is_the_document(&path, &bytes) {
        return fail(
            run,
            subject,
            &path,
            "what was read is not the document (a web page, perhaps, from a site that no longer has it)",
        );
    }
    let input = UploadSiteFile {
        path: path.clone(),
        bytes,
        replace: false,
    };
    match site_files::upload(run.state, run.who, input).await {
        Ok((_, row)) => {
            let held = Held {
                id: row.id,
                sha256: row.sha256,
            };
            done(run, att, row.path, held, fingerprint, Did::Created).await
        }
        Err(e) if is_fatal(&e) => Err(e),
        Err(e) => fail(run, subject, &path, &describe(&e)),
    }
}

/// Attachment `att` is the site file `held` at `path`: remember it, for this run's links
/// and the next run.
async fn done(
    run: &mut Run<'_>,
    att: &AttachmentFiles,
    path: String,
    held: Held,
    fingerprint: &str,
    did: Did,
) -> Result<(), AdminError> {
    run.ledger.count(KIND, did);
    run.ledger
        .save(
            run.state,
            KIND,
            &att.id.to_string(),
            SITE_FILE_TYPE,
            held.id,
            fingerprint,
            &held.sha256,
            did == Did::Adopted,
        )
        .await?;
    run.files
        .of
        .insert(att.id, (att.attached_file.clone(), path.clone()));
    run.files.at.insert(path, held);
    Ok(())
}

fn skip(run: &mut Run<'_>, subject: &Subject, code: &'static str, why: impl Into<String>) {
    let (level, did) = if code == FAILED {
        (Level::Error, Did::Failed)
    } else {
        (Level::Warning, Did::Skipped)
    };
    run.push(level, code, subject, why);
    run.ledger.count(KIND, did);
}

fn fail(run: &mut Run<'_>, subject: &Subject, path: &str, why: &str) -> Result<(), AdminError> {
    skip(
        run,
        subject,
        FAILED,
        format!("the file could not be brought to {path}: {why}"),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_core::actor::Credential;
    use ferropress_core::role::Role;
    use ferropress_core::value::ObjectId;

    fn user(role: Role) -> AuthedUser {
        AuthedUser {
            id: ObjectId(1),
            role,
            username: "ada".to_owned(),
            display_name: "Ada".to_owned(),
            credential: Credential::Cli,
        }
    }

    #[test]
    fn only_inert_documents_are_added_and_only_by_who_may_manage_site_files() {
        let admin = user(Role::Administrator);
        for file in ["/a/report.pdf", "/a/REPORT.PDF", "/a/notes.txt", "/a/t.csv"] {
            assert_eq!(refusal(&admin, file), None, "{file}");
            let (code, _) = refusal(&user(Role::Editor), file).expect("an Editor may not");
            assert_eq!(code, NOT_IMPORTED);
        }
        for file in [
            "/ads.txt",
            "/report.pdf",
            "//ads.txt",
            "/.well-known/security.txt",
            "/.well-known/pki-validation/fileauth.txt",
            "/a/.hidden/b.txt",
            "/a/../ads.txt",
            ".well-known/pki-validation/fileauth.txt",
        ] {
            let (code, why) = refusal(&admin, file).expect("not a place for uploads");
            assert_eq!(code, NOT_IMPORTED);
            assert!(why.contains("speak for the whole site"), "{file}: {why}");
        }
        for (ext, kind) in ferropress_core::site_files::KINDS {
            let refused = refusal(&admin, &format!("/a/file.{ext}"));
            assert_eq!(
                refused.is_none(),
                DOCUMENTS.contains(ext),
                "{ext} ({})",
                kind.content_type
            );
        }
        for file in ["/a/page.html", "/a/app.js", "/a/pic.svg", "/a/feed.xml"] {
            let (code, why) = refusal(&admin, file).expect("refused");
            assert_eq!(code, NOT_IMPORTED);
            assert!(why.contains(&format!("Site files at {file}")), "{why}");
        }
        let (code, why) = refusal(&admin, "/a/film.mp4").expect("refused");
        assert_eq!(code, NOT_IMPORTED);
        assert!(!why.contains("Site files"), "{why}");
        assert_eq!(
            refusal(&admin, "/a/caf\u{e9}.pdf").expect("refused").0,
            FAILED
        );
    }

    #[test]
    fn a_web_page_is_not_taken_for_the_document() {
        assert!(is_the_document("/a.pdf", b"%PDF-1.7\n..."));
        assert!(is_the_document("/a.PDF", b"\n\n%PDF-1.4"));
        assert!(!is_the_document(
            "/a.pdf",
            b"<!doctype html><title>Gone</title>"
        ));
        assert!(!is_the_document("/a.pdf", b""));
        assert!(is_the_document("/a.txt", b"Tea, then toast"));
        assert!(is_the_document("/a.csv", b""));
        assert!(!is_the_document("/a.txt", b"\xef\xbb\xbf\n<!DOCTYPE HTML>"));
        assert!(!is_the_document("/a.csv", b"  <html lang=en>"));
    }
}
