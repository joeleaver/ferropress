//! Images from other sites (`docs/import.md`, *Images from other sites*): when the import
//! is asked to ([`Options::fetch_external_images`](super::Options)), each image a post or
//! page shows from another site is downloaded into the media library before the entries
//! are converted, and shown from there.
//!
//! A download goes through the run's [`MediaSource::fetch_external`]: the web, under the
//! same host policy (no private or loopback addresses unless the operator allows them),
//! size limit, redirect and time bounds as an attachment's, and the bytes are stored only
//! if the media upload recognises them as an image. One that fails stays a link to where
//! it is, as without the option, and the reason is reported.
//!
//! Each media item is keyed by its source URL in the import's records (`media`,
//! `url:<URL>`), so a re-run finds it and fetches nothing again, with or without the
//! option; one deleted in Ferropress since is not fetched again unless `overwrite`. It
//! is found only through those records: the same URL's bytes are never compared.

use std::collections::HashMap;

use ferropress_core::MEDIA_TYPE;
use ferropress_import::content::{self as convert, Context, Resolve};
use ferropress_import::report::{Level, Subject};

use super::content::Entry;
use super::ledger::{Did, Hasher, Plan};
use super::media::{self, KIND, MediaRef, existing, media_ref, stamp_of};
use super::{MediaSource, Run, describe, is_fatal};
use crate::admin::AdminError;
use crate::admin::media::MAX_UPLOAD_BYTES;
use crate::admin::media::service::{self as media_service, UploadInput};

/// The code of an image from another site the import was asked to fetch and could not.
pub(super) const NOT_FETCHED: &str = "external_image_not_fetched";

/// The record id of the media item fetched from `url`.
fn record_id(url: &str) -> String {
    format!("url:{url}")
}

/// Answers only what the import has made of attachments: enough to tell which images
/// of a body are from another site.
struct Attachments<'r>(&'r HashMap<u64, MediaRef>);

impl Resolve for Attachments<'_> {
    fn media(&self, attachment: u64) -> Option<String> {
        self.0.get(&attachment).map(|m| m.token.clone())
    }

    fn upload(&self, _file: &str) -> Option<String> {
        None
    }

    fn item_path(&self, _item: u64) -> Option<String> {
        None
    }
}

/// Every image from another site the entries show, once each, in order, with the
/// subject of the first entry that shows it.
fn images(run: &Run<'_>, entries: &[Entry<'_>]) -> Vec<(String, Subject)> {
    let resolve = Attachments(&run.media);
    let mut out: Vec<(String, Subject)> = Vec::new();
    for entry in entries {
        let ctx = Context {
            urls: &run.urls,
            resolve: &resolve,
            attachments: &run.attachment_info,
            reusable: &run.reusable,
            item: entry.item.id,
            footnotes: entry.item.meta("footnotes"),
            styles: &run.styles,
        };
        for url in convert::convert(&entry.item.content, &ctx).external_images {
            if !out.iter().any(|(u, _)| *u == url) {
                out.push((url, entry.subject.clone()));
            }
        }
    }
    out
}

/// Find, or fetch, the media item of each image from another site the entries show, into
/// [`Run::external`]. Without the option, only those an earlier run fetched are found.
pub(super) async fn prepare<M: MediaSource>(
    run: &mut Run<'_>,
    source: &M,
    entries: &[Entry<'_>],
) -> Result<(), AdminError> {
    // Without the option, and with nothing fetched before, there is nothing to find:
    // the bodies need not be read twice.
    if !run.opts.fetch_external_images && run.ledger.ids(KIND).all(|id| !id.starts_with("url:")) {
        return Ok(());
    }
    for (url, subject) in images(run, entries) {
        if run.stopped() {
            break;
        }
        one(run, source, &url, &subject).await?;
    }
    Ok(())
}

async fn one<M: MediaSource>(
    run: &mut Run<'_>,
    source: &M,
    url: &str,
    subject: &Subject,
) -> Result<(), AdminError> {
    let id = record_id(url);
    let recorded = run.ledger.record(KIND, &id).map(|r| r.target_id);
    if recorded.is_none() && !run.opts.fetch_external_images {
        return Ok(());
    }
    let current = match recorded {
        Some(target) => existing(run, target).await?,
        None => None,
    };
    if recorded.is_some() && current.is_none() {
        // Fetched by an earlier run and deleted here since: a link, as without the
        // option. Only the option fetches it again (with overwrite, whatever else
        // overwrite brings back); a run with the option and without overwrite says why
        // it does not.
        if !run.opts.fetch_external_images {
            return Ok(());
        }
        if !run.ledger.overwrite() {
            run.push(
                Level::Warning,
                "deleted_locally",
                subject,
                format!(
                    "the image at {url} was fetched by an earlier import and deleted in Ferropress since, so it stays a link to it (--overwrite to fetch it again)"
                ),
            );
            run.ledger.count(KIND, Did::Conflict);
            return Ok(());
        }
    }
    let fingerprint = Hasher::new("external_media").str(url).finish();
    let plan = run.ledger.plan(
        &mut run.report,
        subject,
        KIND,
        &id,
        &fingerprint,
        current.as_ref().map(|e| e.stamp.as_str()),
    );
    let (made, did, stamp) = match plan {
        Plan::Conflict => return Ok(()),
        // The fingerprint is the URL, the record's key: an item found is kept as it is.
        Plan::Keep { .. } | Plan::Update { .. } => {
            let Some(e) = current else {
                return Ok(());
            };
            let did = match plan {
                Plan::Keep { adopted: true, .. } => Did::Adopted,
                _ => Did::Unchanged,
            };
            (e.made, did, run.ledger.recorded_stamp(KIND, &id))
        }
        Plan::Create if run.ledger.dry_run() => {
            let made = MediaRef {
                id: run.placeholder(),
                token: format!("dry-run-url-{}", run.external.len() + 1),
            };
            (made, Did::Created, String::new())
        }
        Plan::Create => match fetch(run, source, url, subject).await? {
            Some(made) => made,
            None => return Ok(()),
        },
    };
    run.ledger.count(KIND, did);
    run.ledger
        .save(
            run.state,
            KIND,
            &id,
            MEDIA_TYPE,
            made.id,
            &fingerprint,
            &stamp,
            false,
        )
        .await?;
    run.external.insert(url.to_owned(), made);
    Ok(())
}

/// Download `url` and store it as a media item: what it made, `None` when it could not
/// (reported, counted), or when a cancel came during the download (nothing written).
async fn fetch<M: MediaSource>(
    run: &mut Run<'_>,
    source: &M,
    url: &str,
    subject: &Subject,
) -> Result<Option<(MediaRef, Did, String)>, AdminError> {
    let fetched = match run.opts.stop.clone() {
        Some(stop) => tokio::select! {
            fetched = source.fetch_external(url, MAX_UPLOAD_BYTES) => fetched,
            () = stop.wait() => {
                run.halted.store(true, std::sync::atomic::Ordering::Relaxed);
                return Ok(None);
            }
        },
        None => source.fetch_external(url, MAX_UPLOAD_BYTES).await,
    };
    let refused = |run: &mut Run<'_>, why: String| {
        run.push(
            Level::Warning,
            NOT_FETCHED,
            subject,
            format!("the image at {url} was not fetched, so it stays a link to it: {why}"),
        );
        run.ledger.count(KIND, Did::Failed);
    };
    let bytes = match fetched {
        Ok(bytes) => bytes,
        Err(why) => {
            refused(run, why);
            return Ok(None);
        }
    };
    let input = UploadInput {
        bytes,
        filename: file_name(url),
        alt: String::new(),
        aliases: Vec::new(),
    };
    let made = match media_service::upload(run.state, run.who, input).await {
        Ok(made) => made,
        Err(e) if is_fatal(&e) => return Err(e),
        Err(e) => {
            refused(run, describe(&e));
            return Ok(None);
        }
    };
    let Some(d) = media::detail(run, made.id).await? else {
        refused(run, "the stored image could not be read back".to_owned());
        return Ok(None);
    };
    Ok(Some((media_ref(&d), Did::Created, stamp_of(&d))))
}

/// The file name a media item fetched from `url` is shown with: the last part of its
/// path, decoded, else `image`.
fn file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    let last = path
        .split_once('/')
        .map(|(_, p)| p.rsplit('/').next().unwrap_or_default())
        .unwrap_or_default();
    let name = percent_encoding::percent_decode_str(last)
        .decode_utf8_lossy()
        .trim()
        .to_owned();
    if name.is_empty() {
        "image".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetched_image_is_named_by_its_path() {
        assert_eq!(
            file_name("https://cdn.example.net/covers/My%20Book.jpg?w=300"),
            "My Book.jpg"
        );
        assert_eq!(file_name("https://cdn.example.net/"), "image");
        assert_eq!(file_name("https://cdn.example.net"), "image");
        assert_eq!(file_name("https://cdn.example.net/p?x=1"), "p");
    }
}
