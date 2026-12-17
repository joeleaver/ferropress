//! What an `<a>` says besides where it goes: the window it opens in (`target`) and how
//! it relates to the page (`rel`).
//!
//! A link in text, and a button, can open in a new window (`target="_blank"`), which
//! Ferropress renders with `rel="noopener"`. Nothing else of either attribute has a
//! place in a block, nor has a new window on an image's link. What a body loses that
//! way is collected link by link and reported once for the whole body
//! ([`Converter::link_report`]): WordPress itself wrote `noreferrer` on the links it
//! opened in a new window, so a line for each would bury the rest of the report.

use std::collections::BTreeSet;

use scraper::ElementRef;

use super::Converter;
use crate::report::{Issue, Level};

/// The code of the note for `target`s that were not kept.
pub(crate) const LINK_TARGET_DROPPED: &str = "link_target_dropped";
/// The code of the note for `rel` values that were not kept.
pub(crate) const LINK_REL_DROPPED: &str = "link_rel_dropped";

/// The links of a body that lost one attribute, and the values they lost.
#[derive(Debug, Default)]
struct Lost {
    values: BTreeSet<String>,
    /// Each link, as `address (what it lost)`.
    links: Vec<String>,
}

impl Lost {
    fn add(&mut self, href: &str, values: &[String]) {
        self.values.extend(values.iter().cloned());
        self.links.push(format!("{href} ({})", values.join(" ")));
    }

    /// The body's one note, its message made of how many links there are and the values
    /// they lost.
    fn issue(self, code: &'static str, say: impl FnOnce(&str, &str) -> String) -> Option<Issue> {
        let links = match self.links.len() {
            0 => return None,
            1 => "1 link".to_owned(),
            n => format!("{n} links"),
        };
        let values = self.values.into_iter().collect::<Vec<_>>().join(", ");
        Some(Issue::new(Level::Note, code, say(&links, &values)).with_detail(self.links.join(", ")))
    }
}

/// What a body's links have lost so far.
#[derive(Debug, Default)]
pub(crate) struct LostAttributes {
    target: Lost,
    rel: Lost,
}

impl Converter<'_, '_> {
    /// Where the link `a` around an image goes ([`Self::link`]), what else it says
    /// noted as lost ([`Self::image_link_attributes`]).
    pub(crate) fn image_link(&mut self, a: ElementRef) -> Option<String> {
        let href = a.value().attr("href").and_then(|h| self.link(h))?;
        self.image_link_attributes(a);
        Some(href)
    }

    /// Note what `a`, a link around an image that is kept, loses. An image's link has no
    /// new-window setting, so that is lost too.
    pub(crate) fn image_link_attributes(&mut self, a: ElementRef) {
        if self.opens_new_window(a) {
            self.image_window_lost(a.value().attr("href").unwrap_or_default());
        }
    }

    /// Note an image's link to `href` that opened a new window, and no longer does.
    pub(crate) fn image_window_lost(&mut self, href: &str) {
        self.lost_links
            .target
            .add(href.trim(), &["_blank on an image".to_owned()]);
    }

    /// Whether `a`, a link that is kept, opens a new window. Any other `target`, and
    /// each `rel` value that says something Ferropress doesn't, is noted as lost.
    pub(crate) fn opens_new_window(&mut self, a: ElementRef) -> bool {
        let href = a.value().attr("href").unwrap_or_default().trim();
        let target = a.value().attr("target").unwrap_or_default().trim();
        let new_window = target.eq_ignore_ascii_case("_blank");
        // No target and `_self` are the same window.
        if !new_window && !target.is_empty() && !target.eq_ignore_ascii_case("_self") {
            self.lost_links.target.add(href, &[target.to_owned()]);
        }
        let rel: Vec<String> = a
            .value()
            .attr("rel")
            .unwrap_or_default()
            .split_ascii_whitespace()
            .map(str::to_ascii_lowercase)
            .filter(|r| !is_kept_or_bookkeeping(r))
            .collect();
        if !rel.is_empty() {
            self.lost_links.rel.add(href, &rel);
        }
        new_window
    }

    /// Report what the body's links lost, once each for `target` and `rel`.
    pub(crate) fn link_report(&mut self) {
        let lost = std::mem::take(&mut self.lost_links);
        let target = lost.target.issue(LINK_TARGET_DROPPED, |links, values| {
            format!("{links} lost the window to open in ({values}): opens in the same window now")
        });
        let rel = lost.rel.issue(LINK_REL_DROPPED, |links, values| {
            format!("{links} lost `rel` values Ferropress does not keep ({values})")
        });
        self.issues.extend(target.into_iter().chain(rel));
    }
}

/// Whether losing this `rel` value loses nothing: `noopener`, which the renderer writes
/// on every link that opens a new window (and which says nothing on any other), and
/// WordPress's own `attachment wp-att-12`, its note of which attachment page a link to
/// an image went to.
fn is_kept_or_bookkeeping(rel: &str) -> bool {
    matches!(rel, "noopener" | "attachment") || rel.starts_with("wp-att-")
}
