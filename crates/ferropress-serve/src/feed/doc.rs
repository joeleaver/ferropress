//! The RSS 2.0 and Atom 1.0 documents, from a composed [`Channel`] and its [`Entry`]s — the
//! one serializer every feed shares (the site feed, a term archive's feed, the comments feed),
//! so they agree on structure, escaping and the RFC rules below.
//!
//! Every interpolation point goes through [`xml_escape`]; bodies are entity-escaped text inside
//! `<content:encoded>` / `<content type="html">`, never CDATA (see the module docs of
//! [`crate::feed`]).

use crate::site_url::xml_escape;

use super::xml::{rfc2822, rfc3339};

/// A feed's channel-level metadata, composed live.
pub(super) struct Channel {
    pub title: String,
    /// RSS `<description>` / Atom `<subtitle>`.
    pub description: String,
    /// The absolute (or, with no base, root-relative) page the feed belongs to.
    pub link: String,
    /// This document's own URL (`rel="self"`).
    pub self_link: String,
    /// The Atom `<id>`: a stable absolute IRI.
    pub id: String,
    /// The Atom feed-level `<author>` (RFC 4287 §4.1.1, so an author-less entry stays valid).
    pub author: String,
    /// The feed-level modified instant (epoch millis): RSS `lastBuildDate`, Atom `<updated>`.
    pub updated: i64,
}

/// One item / entry, composed live.
pub(super) struct Entry<'a> {
    pub title: String,
    pub link: String,
    pub id: String,
    /// Whether `id` is itself the permalink (RSS `guid isPermaLink`).
    pub id_is_permalink: bool,
    pub published: Option<i64>,
    pub updated: Option<i64>,
    pub author: Option<String>,
    /// A plain-text summary; omitted when blank.
    pub summary: &'a str,
    /// The HTML body, its URLs already absolute.
    pub content: String,
}

/// The RSS 2.0 document.
pub(super) fn rss(channel: &Channel, entries: &[Entry<'_>]) -> String {
    let mut s = String::with_capacity(1024 + entries.len() * 512);
    s.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    s.push_str(
        "<rss version=\"2.0\" \
xmlns:content=\"http://purl.org/rss/1.0/modules/content/\" \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
xmlns:atom=\"http://www.w3.org/2005/Atom\">\n",
    );
    s.push_str("<channel>\n");
    s.push_str(&format!("<title>{}</title>\n", xml_escape(&channel.title)));
    s.push_str(&format!("<link>{}</link>\n", xml_escape(&channel.link)));
    s.push_str(&format!(
        "<description>{}</description>\n",
        xml_escape(&channel.description)
    ));
    s.push_str("<language>en</language>\n");
    s.push_str("<generator>Ferropress</generator>\n");
    s.push_str(&format!(
        "<atom:link href=\"{}\" rel=\"self\" type=\"application/rss+xml\"/>\n",
        xml_escape(&channel.self_link)
    ));
    if let Some(built) = rfc2822(channel.updated) {
        s.push_str(&format!(
            "<lastBuildDate>{}</lastBuildDate>\n",
            xml_escape(&built)
        ));
    }

    for entry in entries {
        s.push_str("<item>\n");
        s.push_str(&format!("<title>{}</title>\n", xml_escape(&entry.title)));
        s.push_str(&format!("<link>{}</link>\n", xml_escape(&entry.link)));
        s.push_str(&format!(
            "<guid isPermaLink=\"{}\">{}</guid>\n",
            entry.id_is_permalink,
            xml_escape(&entry.id)
        ));
        if let Some(date) = entry.published.or(entry.updated).and_then(rfc2822) {
            s.push_str(&format!("<pubDate>{}</pubDate>\n", xml_escape(&date)));
        }
        if let Some(name) = &entry.author {
            s.push_str(&format!("<dc:creator>{}</dc:creator>\n", xml_escape(name)));
        }
        if !entry.summary.trim().is_empty() {
            s.push_str(&format!(
                "<description>{}</description>\n",
                xml_escape(entry.summary)
            ));
        }
        s.push_str(&format!(
            "<content:encoded>{}</content:encoded>\n",
            xml_escape(&entry.content)
        ));
        s.push_str("</item>\n");
    }

    s.push_str("</channel>\n</rss>\n");
    s
}

/// The Atom 1.0 (RFC 4287) document.
pub(super) fn atom(channel: &Channel, entries: &[Entry<'_>]) -> String {
    // Feed-level <updated> is REQUIRED; the channel's instant is never absent (epoch fallback).
    let updated = rfc3339(channel.updated).unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned());

    let mut s = String::with_capacity(1024 + entries.len() * 512);
    s.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    s.push_str("<feed xmlns=\"http://www.w3.org/2005/Atom\" xml:lang=\"en\">\n");
    s.push_str(&format!("<title>{}</title>\n", xml_escape(&channel.title)));
    s.push_str(&format!(
        "<subtitle>{}</subtitle>\n",
        xml_escape(&channel.description)
    ));
    s.push_str(&format!("<id>{}</id>\n", xml_escape(&channel.id)));
    s.push_str(&format!("<updated>{}</updated>\n", xml_escape(&updated)));
    s.push_str(&format!(
        "<link rel=\"self\" type=\"application/atom+xml\" href=\"{}\"/>\n",
        xml_escape(&channel.self_link)
    ));
    s.push_str(&format!(
        "<link rel=\"alternate\" href=\"{}\"/>\n",
        xml_escape(&channel.link)
    ));
    s.push_str("<generator>Ferropress</generator>\n");
    s.push_str(&format!(
        "<author><name>{}</name></author>\n",
        xml_escape(&channel.author)
    ));

    for entry in entries {
        // <updated> is a REQUIRED entry child: coalesce to the publish instant, then the epoch.
        let entry_updated = rfc3339(entry.updated.or(entry.published).unwrap_or(0))
            .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned());

        s.push_str("<entry>\n");
        s.push_str(&format!("<title>{}</title>\n", xml_escape(&entry.title)));
        s.push_str(&format!("<id>{}</id>\n", xml_escape(&entry.id)));
        s.push_str(&format!(
            "<updated>{}</updated>\n",
            xml_escape(&entry_updated)
        ));
        if let Some(date) = entry.published.and_then(rfc3339) {
            s.push_str(&format!("<published>{}</published>\n", xml_escape(&date)));
        }
        s.push_str(&format!(
            "<link rel=\"alternate\" href=\"{}\"/>\n",
            xml_escape(&entry.link)
        ));
        if let Some(name) = &entry.author {
            s.push_str(&format!(
                "<author><name>{}</name></author>\n",
                xml_escape(name)
            ));
        }
        if !entry.summary.trim().is_empty() {
            s.push_str(&format!(
                "<summary>{}</summary>\n",
                xml_escape(entry.summary)
            ));
        }
        s.push_str(&format!(
            "<content type=\"html\">{}</content>\n",
            xml_escape(&entry.content)
        ));
        s.push_str("</entry>\n");
    }

    s.push_str("</feed>\n");
    s
}
