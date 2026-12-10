//! Media: each image attachment becomes a media item, its file read from the uploads
//! folder or fetched from its URL, its old upload URLs (the original and every size
//! WordPress made) its aliases. A re-run never fetches a file again: only the alt text
//! and the aliases are updated.

use ferropress_core::media_aliases::{MAX_ALIASES_PER_MEDIA, validate_alias};
use ferropress_core::role::Capability;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{MEDIA_TYPE, MEDIA_URL_PREFIX};
use ferropress_import::media::{AttachmentFiles, strip_variant_suffix};
use ferropress_import::report::{Level, Subject};

use super::ledger::{Did, Hasher, Plan};
use super::{MediaSource, Run, describe, is_fatal, subject};
use crate::admin::AdminError;
use crate::admin::media::service::{self as media, UploadInput};
use crate::admin::media::{MAX_UPLOAD_BYTES, MediaDetail};
use crate::fields::str_field;

const KIND: &str = "media";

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

pub(super) async fn run<M: MediaSource>(run: &mut Run<'_>, source: &M) -> Result<(), AdminError> {
    let bases: Vec<String> = run.urls.own_upload_paths().map(str::to_owned).collect();
    let attachments = std::mem::take(&mut run.attachments);
    for att in &attachments {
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
    let file = if att.attached_file.is_empty() {
        att.url.as_str()
    } else {
        att.attached_file.as_str()
    };
    if !is_image_name(file) {
        run.push(
            Level::Warning,
            "non_image_attachment",
            &subject,
            "not an image (Ferropress media holds images only); links to it keep pointing at the old site",
        );
        run.ledger.count(KIND, Did::Skipped);
        return Ok(());
    }
    let alt = item
        .meta("_wp_attachment_image_alt")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let aliases = alias_paths(run, &subject, bases, att);
    let fingerprint = fingerprint_of(att, &alt, &aliases);
    let id_key = att.id.to_string();
    let current = match run.ledger.record(KIND, &id_key) {
        Some(r) => existing(run, r.target_id).await?,
        None => None,
    };
    // Another user's image, which the importing user may not manage, is taken as the
    // import left it: changing it is refused below anyway.
    let recorded = run.ledger.recorded_stamp(KIND, &id_key);
    let current_stamp = current
        .as_ref()
        .map(|e| e.stamp.clone().unwrap_or_else(|| recorded.clone()));
    let plan = run.ledger.plan(
        &mut run.report,
        &subject,
        KIND,
        &id_key,
        &fingerprint,
        current_stamp.as_deref(),
    );
    if !run.may_write(
        &plan,
        Capability::UploadMedia,
        KIND,
        &subject,
        "importing an image",
    ) {
        run.ledger.count(KIND, Did::Skipped);
        // An earlier run's image stays in the posts that use it.
        if let (Plan::Update { .. }, Some(e)) = (&plan, &current) {
            run.media.insert(att.id, e.made.clone());
        }
        return Ok(());
    }
    if let (Plan::Update { .. }, Some(e)) = (&plan, &current)
        && e.stamp.is_none()
    {
        run.permitted(
            Capability::EditOthersContent,
            KIND,
            &subject,
            "updating an image another user uploaded",
        );
        run.ledger.count(KIND, Did::Skipped);
        run.media.insert(att.id, e.made.clone());
        return Ok(());
    }
    // Old upload paths are public redirects (`ManageRedirects`): without it the image
    // is imported without them, and recorded so, so that a run by someone who may
    // adds them.
    let (plan, aliases, fingerprint) = if matches!(plan, Plan::Create | Plan::Update { .. })
        && !aliases.is_empty()
        && !run.permitted(
            Capability::ManageRedirects,
            KIND,
            &subject,
            "keeping its old upload paths as aliases",
        ) {
        let without = fingerprint_of(att, &alt, &[]);
        let plan = match plan {
            Plan::Update { target }
                if run
                    .ledger
                    .record(KIND, &id_key)
                    .is_some_and(|r| r.fingerprint == without) =>
            {
                Plan::Keep {
                    target,
                    adopted: false,
                }
            }
            other => other,
        };
        (plan, Vec::new(), without)
    } else {
        (plan, aliases, fingerprint)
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
            let id = run.placeholder();
            let made = MediaRef {
                id,
                token: format!("dry-run-{}", att.id),
            };
            (made, Did::Created, String::new())
        }
        Plan::Create => {
            let bytes = match source.fetch(file, &att.url, MAX_UPLOAD_BYTES).await {
                Ok(bytes) => bytes,
                Err(why) => {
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
struct Existing {
    made: MediaRef,
    /// Its stamp; `None` when it is another user's, which the importing user may not
    /// manage (nor read through the media service).
    stamp: Option<String>,
}

/// The media item `id` as it stands, `None` when it is gone.
async fn existing(run: &Run<'_>, id: u64) -> Result<Option<Existing>, AdminError> {
    match media::get(run.state, run.who, id).await {
        Ok(d) => Ok(Some(Existing {
            made: media_ref(&d),
            stamp: Some(stamp_of(&d)),
        })),
        Err(AdminError::NotFound) => Ok(None),
        Err(AdminError::Forbidden) => {
            // Read for its URL token only, which every page showing it carries.
            let ty = TypeName::from(MEDIA_TYPE);
            match run.state.store.get(&ty, ObjectId(id)).await {
                Ok(obj) => Ok(Some(Existing {
                    made: MediaRef {
                        id,
                        token: str_field(&obj, "uuid").unwrap_or_default(),
                    },
                    stamp: None,
                })),
                Err(ferropress_core::error::CoreError::NotFound { .. }) => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
        Err(e) => Err(e),
    }
}

/// The media item `id` as it stands, `None` when it is gone.
async fn detail(run: &Run<'_>, id: u64) -> Result<Option<MediaDetail>, AdminError> {
    match media::get(run.state, run.who, id).await {
        Ok(d) => Ok(Some(d)),
        Err(AdminError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

fn media_ref(d: &MediaDetail) -> MediaRef {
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
fn stamp_of(d: &MediaDetail) -> String {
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
