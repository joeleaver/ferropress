//! Where a link to the old site points now: an imported post, page or file at its new
//! address, or (when it was not imported) the old address, reported.

use ferropress_core::media_url;

use super::Converter;
use crate::report::{Issue, Level};
use crate::urls::LinkTarget;

impl Converter<'_, '_> {
    /// Rewrite a link to the old site to the new one. `None`: no usable link
    /// (empty, or a scheme that is never a link).
    pub(crate) fn link(&mut self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() {
            return None;
        }
        let fragment = href.find('#').map(|i| &href[i..]).unwrap_or("");
        let rewritten = match self.ctx.urls.classify(href) {
            None => self
                .ctx
                .resolve
                .file(None, href)
                .unwrap_or_else(|| href.to_owned()),
            Some(target) => {
                self.used(&target);
                match self.target_url(&target) {
                    Some(url) if matches!(target, LinkTarget::Item(_)) => {
                        format!("{url}{fragment}")
                    }
                    Some(url) => url,
                    None => match self.ctx.resolve.file(Some(&target), href) {
                        Some(url) => url,
                        None => {
                            self.unresolved(&target, href);
                            href.to_owned()
                        }
                    },
                }
            }
        };
        if ferropress_core::is_safe_href(&rewritten) {
            Some(rewritten)
        } else {
            self.issue(
                Issue::new(
                    Level::Warning,
                    "unsafe_link_dropped",
                    "a link with a scheme Ferropress never links to was removed (its text is kept)",
                )
                .with_detail(href),
            );
            None
        }
    }

    /// Where an old-site target lives now.
    pub(crate) fn target_url(&self, target: &LinkTarget) -> Option<String> {
        let resolve = self.ctx.resolve;
        match target {
            LinkTarget::Item(id) if self.ctx.attachments.contains_key(id) => {
                resolve.media(*id).map(|t| media_url(&t))
            }
            LinkTarget::Item(id) => resolve.item_path(*id),
            LinkTarget::Media { attachment, .. } => {
                resolve.media(*attachment).map(|t| media_url(&t))
            }
            LinkTarget::Upload { file } => resolve.upload(file).map(|t| media_url(&t)),
        }
    }

    /// Report a link to the old site that has no new address.
    pub(crate) fn unresolved(&mut self, target: &LinkTarget, href: &str) {
        let (level, code, message) = match target {
            LinkTarget::Item(_) => (
                Level::Note,
                "link_not_rewritten",
                "a link to something on the old site that is not imported was left pointing there",
            ),
            _ => (
                Level::Warning,
                "media_unresolved",
                "a link to an uploaded file that was not imported was left pointing at the old site",
            ),
        };
        self.issue(Issue::new(level, code, message).with_detail(href));
    }
}
