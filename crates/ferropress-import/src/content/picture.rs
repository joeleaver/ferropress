//! Which imported picture an `<img>` shows, when what is around it names one too.
//!
//! WordPress shows the `<img>` as saved: its `src`. What else names an attachment for it
//! (a `[caption]`'s `id`, an image or media-and-text block's `id` / `mediaId`, an old
//! gallery's `data-id`) is a record kept beside it, and an author who replaces the
//! picture often leaves that record naming the old one. So the image's own names win:
//! its `wp-image-N` class, else the attachment its `src` is a file of (the original or one
//! of its sizes), else the uploads file its `src` names. The record is used only when the
//! image names nothing; when the two disagree it is reported, as `image_id_mismatch`,
//! naming both.
//!
//! A converter before version 13 put the record first, and showed its picture; a body
//! whose picture this converter chooses differently is marked ([`Converter::image_repicked`])
//! so a re-run converts it again (`super::version::IMAGE_ID_OVERRIDDEN`).

use scraper::ElementRef;

use super::Converter;
use super::figures::attachment_id_from_classes;
use crate::report::{IMAGE_ID_MISMATCH, Issue, Level};
use crate::urls::LinkTarget;

impl Converter<'_, '_> {
    /// The media item `img` shows, of those the import holds: `target` is what its
    /// `src` is on the old site, `record` the attachment id its caption or block names
    /// for it. `None` when it shows none of them (a picture from another site, or one
    /// that was not imported).
    pub(crate) fn picture(
        &mut self,
        img: ElementRef,
        target: Option<&LinkTarget>,
        beside: Option<u64>,
    ) -> Option<String> {
        let el = img.value();
        // An old gallery writes its own record of the attachment on the image.
        let data_id = el.attr("data-id").and_then(|v| v.trim().parse().ok());
        let record = beside.or(data_id);
        let class_id = attachment_id_from_classes(img);
        let src_id = match target {
            Some(LinkTarget::Media { attachment, .. }) => Some(*attachment),
            _ => None,
        };
        // What the image itself names: an attachment, or failing that an uploads file.
        let named = class_id.or(src_id);
        let names_picture = named.is_some() || matches!(target, Some(LinkTarget::Upload { .. }));
        let imported = |id: &u64| self.ctx.attachments.contains_key(id);
        let media = |id: u64| self.ctx.resolve.media(id);
        let from_src = || match target {
            Some(LinkTarget::Media { attachment, .. }) => media(*attachment),
            Some(LinkTarget::Upload { file }) => self.ctx.resolve.upload(file),
            _ => None,
        };
        let shown = class_id
            .filter(imported)
            .and_then(media)
            .or_else(from_src)
            .or_else(|| {
                (!names_picture)
                    .then_some(record)
                    .flatten()
                    .filter(imported)
                    .and_then(media)
            });
        // What a converter before version 13 showed: the record first.
        let before = beside
            .or(class_id)
            .or(data_id)
            .filter(imported)
            .and_then(media)
            .or_else(from_src);
        if before != shown {
            self.image_repicked = true;
        }
        // What the image is, when that is not the record: another attachment, or an
        // uploads file no attachment claims.
        let own = match (named, target) {
            (Some(named), _) => (Some(named) != record).then(|| format!("attachment {named}")),
            (None, Some(LinkTarget::Upload { file })) => Some(format!("the uploads file {file}")),
            _ => None,
        };
        if let (Some(record), Some(own)) = (record, own) {
            let src = el.attr("src").unwrap_or_default().trim();
            self.issue(
                Issue::new(
                    Level::Warning,
                    IMAGE_ID_MISMATCH,
                    format!(
                        "an image's caption or block names attachment {record}, but the image \
                         itself is {own} → the image's own, as WordPress showed it"
                    ),
                )
                .with_detail(src),
            );
        }
        shown
    }
}
