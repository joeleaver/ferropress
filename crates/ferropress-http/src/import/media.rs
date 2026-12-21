//! Media: each image attachment becomes a media item, its file read from the uploads
//! folder or fetched from its URL, its old upload URLs (the original and every size
//! WordPress made) its aliases. A re-run never fetches a file again: only the alt text
//! and the aliases are updated. An attachment that is not an image is [`super::files`]'s.

use ferropress_core::media_aliases::{MAX_ALIASES_PER_MEDIA, validate_alias};
use ferropress_core::{MEDIA_TYPE, MEDIA_URL_PREFIX};
use ferropress_import::media::{AttachmentFiles, strip_variant_suffix};
use ferropress_import::report::{Level, Subject};

use super::files::{self, Files};
use super::ledger::{Did, Hasher, Plan};
use super::{MediaSource, Run, describe, is_fatal, subject};
use crate::admin::AdminError;
use crate::admin::media::service::{self as media, UploadInput};
use crate::admin::media::{MAX_UPLOAD_BYTES, MediaDetail};

pub(super) const KIND: &str = "media";

/// What an attachment became: the media item's id and its URL token (`Media.uuid`).
#[derive(Debug, Clone)]
pub(super) struct MediaRef {
    pub id: u64,
    pub token: String,
}

/// Whether a file name is an image's, by its extension: the attachments that become
/// media items (Ferropress media holds images only). The upload still sniffs the bytes.
pub(super) fn is_image_name(file: &str) -> bool {
    let name = file.split(['?', '#']).next().unwrap_or_default();
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some(
            "jpg"
                | "jpeg"
                | "jpe"
                | "png"
                | "gif"
                | "webp"
                | "bmp"
                | "tif"
                | "tiff"
                | "avif"
                | "heic"
                | "heif"
                | "svg"
                | "ico"
        )
    )
}

/// Whether a file name is an SVG's.
fn is_svg_name(file: &str) -> bool {
    let name = file.split(['?', '#']).next().unwrap_or_default();
    name.to_ascii_lowercase().ends_with(".svg")
}

pub(super) async fn run<M: MediaSource>(run: &mut Run<'_>, source: &M) -> Result<(), AdminError> {
    let bases: Vec<String> = run.urls.own_upload_paths().map(str::to_owned).collect();
    run.files = Files::load(run).await?;
    let attachments = std::mem::take(&mut run.attachments);
    for att in &attachments {
        if run.stopped() {
            break;
        }
        import_one(run, source, att, &bases).await?;
    }
    run.attachments = attachments;
    Ok(())
}

async fn import_one<M: MediaSource>(
    run: &mut Run<'_>,
    source: &M,
    att: &AttachmentFiles,
    bases: &[String],
) -> Result<(), AdminError> {
    let Some(item) = run.export.items.iter().find(|i| i.id == att.id) else {
        return Ok(());
    };
    let subject = subject(item);
    let file = file_of(att);
    // Media holds no SVG: a script can hide in one, so it is a file to be looked at.
    if !is_image_name(file) || is_svg_name(file) {
        return files::import_one(run, source, att, &subject, bases).await;
    }
    let alt = item
        .meta("_wp_attachment_image_alt")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let aliases = alias_paths(run, &subject, bases, att);
    let fingerprint = fingerprint_of(att, &alt, &aliases);
    let id_key = att.id.to_string();
    // A record of a site file is of what this attachment was before its file was replaced
    // with an image: nothing has been made of the image yet.
    let recorded = run
        .ledger
        .record(KIND, &id_key)
        .filter(|r| r.target_type == MEDIA_TYPE)
        .map(|r| r.target_id);
    let current = match recorded {
        Some(id) => existing(run, id).await?,
        None => None,
    };
    let plan = if recorded.is_none() {
        Plan::Create
    } else {
        run.ledger.plan(
            &mut run.report,
            &subject,
            KIND,
            &id_key,
            &fingerprint,
            current.as_ref().map(|e| e.stamp.as_str()),
        )
    };
    let (made, did, stamp) = match plan {
        Plan::Conflict => {
            if let Some(e) = &current {
                run.media.insert(att.id, e.made.clone());
            }
            return Ok(());
        }
        Plan::Keep { adopted, .. } => {
            let e = current.expect("a kept media item exists");
            let did = if adopted {
                Did::Adopted
            } else {
                Did::Unchanged
            };
            // The recorded stamp, not the current one: an edit made in Ferropress since
            // stays an edit (a later change in the export is then a conflict).
            (e.made, did, run.ledger.recorded_stamp(KIND, &id_key))
        }
        Plan::Create if run.ledger.dry_run() => {
            report_missing(run, source, att, &subject);
            let id = run.placeholder();
            let made = MediaRef {
                id,
                token: format!("dry-run-{}", att.id),
            };
            (made, Did::Created, String::new())
        }
        Plan::Create => {
            let bytes = match fetch(run, source, att, MAX_UPLOAD_BYTES).await {
                Fetched::Bytes(bytes) => bytes,
                Fetched::Stopped => return Ok(()),
                Fetched::Failed(why) => {
                    run.push(
                        Level::Error,
                        "media_failed",
                        &subject,
                        format!("the file could not be read: {why}"),
                    );
                    run.ledger.count(KIND, Did::Failed);
                    return Ok(());
                }
            };
            match upload(run, &subject, file, bytes, &alt, aliases).await? {
                Some(d) => (media_ref(&d), Did::Created, stamp_of(&d)),
                None => {
                    run.ledger.count(KIND, Did::Failed);
                    return Ok(());
                }
            }
        }
        Plan::Update { .. } if run.ledger.dry_run() => {
            let e = current.expect("an updated media item exists");
            (e.made, Did::Updated, String::new())
        }
        Plan::Update { target } => {
            let d = match media::set_alt(run.state, run.who, target, &alt).await {
                Ok(d) => d,
                Err(e) if is_fatal(&e) => return Err(e),
                Err(e) => {
                    run.push(
                        Level::Error,
                        "media_failed",
                        &subject,
                        format!("the alt text could not be set: {}", describe(&e)),
                    );
                    run.ledger.count(KIND, Did::Failed);
                    // Still mapped as it stands, so posts keep using it.
                    if let Some(e) = &current {
                        run.media.insert(att.id, e.made.clone());
                    }
                    return Ok(());
                }
            };
            let d = match media::set_aliases(run.state, run.who, target, &aliases).await {
                Ok(d) => d,
                Err(e) if is_fatal(&e) => return Err(e),
                Err(e) => {
                    run.push(
                        Level::Warning,
                        "aliases_refused",
                        &subject,
                        format!("its old upload paths were not updated: {}", describe(&e)),
                    );
                    d
                }
            };
            // `set_aliases` answers the detail it read before the write: read it again.
            let d = detail(run, d.summary.id).await?.unwrap_or(d);
            (media_ref(&d), Did::Updated, stamp_of(&d))
        }
    };
    run.ledger.count(KIND, did);
    run.ledger
        .save(
            run.state,
            KIND,
            &id_key,
            MEDIA_TYPE,
            made.id,
            &fingerprint,
            &stamp,
            false,
        )
        .await?;
    run.media.insert(att.id, made);
    Ok(())
}

/// The file of `att` a source is asked for: its path under the uploads folder, else its URL.
fn file_of(att: &AttachmentFiles) -> &str {
    if att.attached_file.is_empty() {
        &att.url
    } else {
        &att.attached_file
    }
}

/// What came of reading an attachment's file.
pub(super) enum Fetched {
    Bytes(Vec<u8>),
    /// Why it could not be read, for the report.
    Failed(String),
    /// A cancel came first: the attachment counts as not reached.
    Stopped,
}

/// Read the file of `att` from `source`, at most `limit` bytes. A download can take
/// minutes: a cancel drops it at once, before any of it is written.
pub(super) async fn fetch<M: MediaSource>(
    run: &Run<'_>,
    source: &M,
    att: &AttachmentFiles,
    limit: usize,
) -> Fetched {
    let reading = source.fetch(file_of(att), &att.url, limit);
    let read = match run.opts.stop.clone() {
        Some(stop) => tokio::select! {
            read = reading => read,
            () = stop.wait() => {
                run.halted.store(true, std::sync::atomic::Ordering::Relaxed);
                return Fetched::Stopped;
            }
        },
        None => reading.await,
    };
    match read {
        Ok(bytes) => Fetched::Bytes(bytes),
        Err(why) => Fetched::Failed(why),
    }
}

/// In a dry run, say that the uploads archive lacks the file of `att`, if it does.
pub(super) fn report_missing<M: MediaSource>(
    run: &mut Run<'_>,
    source: &M,
    att: &AttachmentFiles,
    subject: &Subject,
) {
    let file = file_of(att);
    if source.holds(file) == Some(false) {
        run.push(
            Level::Warning,
            "media_not_in_archive",
            subject,
            format!(
                "{file} is not in the uploads archive; the import will try to fetch it from {}",
                att.url
            ),
        );
    }
}

/// Upload the file with its aliases; when the aliases are refused (one is another
/// item's, or a page's), report it and upload it without them. `None` when the image
/// itself was refused (reported).
async fn upload(
    run: &mut Run<'_>,
    subject: &Subject,
    file: &str,
    bytes: Vec<u8>,
    alt: &str,
    aliases: Vec<String>,
) -> Result<Option<MediaDetail>, AdminError> {
    let filename = file.rsplit('/').next().unwrap_or(file).to_owned();
    let input = |aliases: Vec<String>, bytes: Vec<u8>| UploadInput {
        bytes,
        filename: filename.clone(),
        alt: alt.to_owned(),
        aliases,
    };
    let had_aliases = !aliases.is_empty();
    let first = media::upload(run.state, run.who, input(aliases, bytes.clone())).await;
    let uploaded = match first {
        Err(e) if had_aliases && refers_to_aliases(&e) => {
            run.push(
                Level::Warning,
                "aliases_refused",
                subject,
                format!("imported without its old upload paths: {}", describe(&e)),
            );
            media::upload(run.state, run.who, input(Vec::new(), bytes)).await
        }
        other => other,
    };
    match uploaded {
        Ok(made) => detail(run, made.id).await,
        Err(e) if is_fatal(&e) => Err(e),
        Err(e) => {
            run.push(
                Level::Error,
                "media_failed",
                subject,
                format!("the image could not be stored: {}", describe(&e)),
            );
            Ok(None)
        }
    }
}

/// Whether the upload was refused for its aliases (a clash), not for the image.
fn refers_to_aliases(e: &AdminError) -> bool {
    match e {
        AdminError::Field { field, .. } => field == "aliases",
        AdminError::Conflict(_) => true,
        _ => false,
    }
}

/// The old upload paths of `att`: each of its files (and the names its size variants
/// were made from) under each uploads folder the old site served from its own hosts.
/// Paths the alias rules refuse are left out; past the per-item limit the rest are
/// reported.
fn alias_paths(
    run: &mut Run<'_>,
    subject: &Subject,
    bases: &[String],
    att: &AttachmentFiles,
) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for f in att.files() {
        for name in std::iter::once(f.to_owned()).chain(strip_variant_suffix(f)) {
            if !files.contains(&name) {
                files.push(name);
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for base in bases {
        for f in &files {
            if let Ok(path) = validate_alias(&format!("{base}{f}"))
                && !out.contains(&path)
            {
                out.push(path);
            }
        }
    }
    if out.len() > MAX_ALIASES_PER_MEDIA {
        let dropped = out.split_off(MAX_ALIASES_PER_MEDIA);
        run.push(
            Level::Warning,
            "aliases_truncated",
            subject,
            format!(
                "{} old upload paths; a media item keeps at most {MAX_ALIASES_PER_MEDIA}, the rest do not redirect",
                MAX_ALIASES_PER_MEDIA + dropped.len()
            ),
        );
    }
    out.sort();
    out
}

/// The fingerprint of an attachment: its file, alt text and the aliases written.
fn fingerprint_of(att: &AttachmentFiles, alt: &str, aliases: &[String]) -> String {
    Hasher::new(KIND)
        .str(&att.url)
        .str(&att.attached_file)
        .str(alt)
        .strs(aliases)
        .finish()
}

/// A media item an earlier run made, as the import sees it.
pub(super) struct Existing {
    pub made: MediaRef,
    pub stamp: String,
}

/// The media item `id` as it stands, `None` when it is gone.
pub(super) async fn existing(run: &Run<'_>, id: u64) -> Result<Option<Existing>, AdminError> {
    Ok(detail(run, id).await?.map(|d| Existing {
        made: media_ref(&d),
        stamp: stamp_of(&d),
    }))
}

/// The media item `id` as it stands, `None` when it is gone.
pub(super) async fn detail(run: &Run<'_>, id: u64) -> Result<Option<MediaDetail>, AdminError> {
    match media::get(run.state, run.who, id).await {
        Ok(d) => Ok(Some(d)),
        Err(AdminError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn media_ref(d: &MediaDetail) -> MediaRef {
    MediaRef {
        id: d.summary.id,
        token: d
            .summary
            .url
            .strip_prefix(MEDIA_URL_PREFIX)
            .unwrap_or(&d.summary.url)
            .to_owned(),
    }
}

/// The stamp of a media item: what an import sets and an editor can change.
pub(super) fn stamp_of(d: &MediaDetail) -> String {
    let mut aliases = d.aliases.clone();
    aliases.sort();
    Hasher::new(KIND)
        .str(&d.summary.alt)
        .strs(&aliases)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_told_by_their_extension() {
        assert!(is_image_name("2024/03/cat.JPG"));
        assert!(is_image_name("https://x/a.webp?ver=2"));
        assert!(!is_image_name("2024/03/report.pdf"));
        assert!(!is_image_name("noextension"));
    }
}
