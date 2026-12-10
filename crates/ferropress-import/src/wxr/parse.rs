//! WXR XML → [`Export`].

use roxmltree::{Document, Node, ParsingOptions};
use time::PrimitiveDateTime;
use time::macros::format_description;

use super::{Author, Comment, Export, Item, ItemTerm, Meta, PostDate, Term};

/// The namespaces WXR uses besides WordPress's own (`http(s)://wordpress.org/export/1.x/`).
const NS_CONTENT: &str = "http://purl.org/rss/1.0/modules/content/";
const NS_DC: &str = "http://purl.org/dc/elements/1.1/";

/// Why a file could not be read as a WordPress export.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("not well-formed XML: {0}")]
    Xml(#[from] roxmltree::Error),
    #[error("not a WordPress export: {0}")]
    NotWxr(&'static str),
    #[error("{what} has a malformed {field}: {value:?}")]
    Field {
        what: String,
        field: &'static str,
        value: String,
    },
}

/// Read a WordPress export (WXR 1.0–1.2) from its XML text.
pub fn parse(xml: &str) -> Result<Export, ParseError> {
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            // A WXR file has no DTD; refusing one shuts out entity-expansion bombs.
            allow_dtd: false,
            ..ParsingOptions::default()
        },
    )?;
    let rss = doc.root_element();
    if rss.tag_name().name() != "rss" {
        return Err(ParseError::NotWxr("the root element is not <rss>"));
    }
    let channel = rss
        .children()
        .find(|n| n.has_tag_name("channel"))
        .ok_or(ParseError::NotWxr("there is no <channel>"))?;
    let wxr_version = wp_text(channel, "wxr_version");
    if wxr_version.is_empty() {
        return Err(ParseError::NotWxr(
            "the channel has no <wp:wxr_version> (is this a WordPress export?)",
        ));
    }

    let mut export = Export {
        wxr_version,
        title: plain_text(channel, "title"),
        base_site_url: wp_text(channel, "base_site_url"),
        base_blog_url: wp_text(channel, "base_blog_url"),
        link: plain_text(channel, "link"),
        ..Export::default()
    };
    for node in channel.children().filter(Node::is_element) {
        if !is_wp(node) {
            if node.has_tag_name("item") {
                export.items.push(item(node)?);
            }
            continue;
        }
        match node.tag_name().name() {
            "author" => export.authors.push(author(node)?),
            "category" => export.terms.push(Term {
                id: opt_u64(node, "term_id", "category")?,
                taxonomy: "category".to_owned(),
                slug: wp_text(node, "category_nicename"),
                name: wp_text(node, "cat_name"),
                description: wp_text(node, "category_description"),
                parent_slug: wp_text(node, "category_parent"),
            }),
            "tag" => export.terms.push(Term {
                id: opt_u64(node, "term_id", "tag")?,
                taxonomy: "post_tag".to_owned(),
                slug: wp_text(node, "tag_slug"),
                name: wp_text(node, "tag_name"),
                description: wp_text(node, "tag_description"),
                parent_slug: String::new(),
            }),
            "term" => export.terms.push(Term {
                id: opt_u64(node, "term_id", "term")?,
                taxonomy: wp_text(node, "term_taxonomy"),
                slug: wp_text(node, "term_slug"),
                name: wp_text(node, "term_name"),
                description: wp_text(node, "term_description"),
                parent_slug: wp_text(node, "term_parent"),
            }),
            _ => {}
        }
    }
    Ok(export)
}

fn author(node: Node) -> Result<Author, ParseError> {
    Ok(Author {
        id: opt_u64(node, "author_id", "author")?,
        login: wp_text(node, "author_login"),
        email: wp_text(node, "author_email"),
        display_name: wp_text(node, "author_display_name"),
        first_name: wp_text(node, "author_first_name"),
        last_name: wp_text(node, "author_last_name"),
    })
}

fn item(node: Node) -> Result<Item, ParseError> {
    let id = opt_u64(node, "post_id", "item")?
        .ok_or(ParseError::NotWxr("an <item> has no <wp:post_id>"))?;
    let what = format!("item {id}");
    let mut item = Item {
        id,
        title: plain_text(node, "title"),
        link: plain_text(node, "link"),
        guid: plain_text(node, "guid"),
        creator: ns_text(node, NS_DC, "creator"),
        content: ns_text(node, NS_CONTENT, "encoded"),
        excerpt: child(node, |n| is_excerpt(n) && n.tag_name().name() == "encoded")
            .map(text)
            .unwrap_or_default(),
        post_type: wp_text(node, "post_type"),
        status: wp_text(node, "status"),
        slug: wp_text(node, "post_name"),
        date: PostDate {
            local: date(node, "post_date", &what)?,
            gmt: date(node, "post_date_gmt", &what)?,
        },
        modified: PostDate {
            local: date(node, "post_modified", &what)?,
            gmt: date(node, "post_modified_gmt", &what)?,
        },
        parent: opt_u64(node, "post_parent", &what)?.unwrap_or(0),
        menu_order: opt_i32(node, "menu_order", &what)?.unwrap_or(0),
        password: wp_text(node, "post_password"),
        sticky: wp_text(node, "is_sticky") == "1",
        comment_status: wp_text(node, "comment_status"),
        attachment_url: wp_text(node, "attachment_url"),
        ..Item::default()
    };
    for n in node.children().filter(Node::is_element) {
        if n.has_tag_name("category") && !is_wp(n) {
            item.terms.push(ItemTerm {
                domain: n.attribute("domain").unwrap_or("category").to_owned(),
                slug: n.attribute("nicename").unwrap_or_default().to_owned(),
                name: text(n),
            });
        } else if is_wp(n) && n.tag_name().name() == "postmeta" {
            item.meta.push(meta(n));
        } else if is_wp(n) && n.tag_name().name() == "comment" {
            item.comments.push(comment(n, &what)?);
        }
    }
    Ok(item)
}

fn comment(node: Node, item: &str) -> Result<Comment, ParseError> {
    let id = opt_u64(node, "comment_id", item)?.unwrap_or(0);
    let what = format!("{item}'s comment {id}");
    Ok(Comment {
        id,
        author: wp_text(node, "comment_author"),
        author_email: wp_text(node, "comment_author_email"),
        author_url: wp_text(node, "comment_author_url"),
        author_ip: wp_text(node, "comment_author_IP"),
        date: PostDate {
            local: date(node, "comment_date", &what)?,
            gmt: date(node, "comment_date_gmt", &what)?,
        },
        content: wp_text(node, "comment_content"),
        approved: wp_text(node, "comment_approved"),
        comment_type: wp_text(node, "comment_type"),
        parent: opt_u64(node, "comment_parent", &what)?.unwrap_or(0),
        user_id: opt_u64(node, "comment_user_id", &what)?.unwrap_or(0),
        meta: node
            .children()
            .filter(|n| is_wp(*n) && n.tag_name().name() == "commentmeta")
            .map(meta)
            .collect(),
    })
}

fn meta(node: Node) -> Meta {
    Meta {
        key: wp_text(node, "meta_key"),
        value: wp_text(node, "meta_value"),
    }
}

/// Whether `ns` is a WordPress export namespace: `http://wordpress.org/export/1.x/`,
/// or the same over `https` (WordPress's own theme test data declares that one,
/// and its importer reads whatever URI the file binds to `wp:`).
fn is_export_ns(ns: &str) -> bool {
    ns.strip_prefix("http://")
        .or_else(|| ns.strip_prefix("https://"))
        .is_some_and(|rest| rest.starts_with("wordpress.org/export/"))
}

/// Whether `node` is in a WordPress export namespace, not counting the excerpt
/// namespace nested under it.
fn is_wp(node: Node) -> bool {
    node.tag_name()
        .namespace()
        .is_some_and(|ns| is_export_ns(ns) && !ns.ends_with("/excerpt/"))
}

fn is_excerpt(node: Node) -> bool {
    node.tag_name()
        .namespace()
        .is_some_and(|ns| is_export_ns(ns) && ns.ends_with("/excerpt/"))
}

fn child<'a, 'i>(node: Node<'a, 'i>, pred: impl Fn(Node) -> bool) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.is_element() && pred(*n))
}

/// All the text inside `node` (its text and CDATA children, joined).
fn text(node: Node) -> String {
    node.children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

fn wp_text(node: Node, name: &str) -> String {
    child(node, |n| is_wp(n) && n.tag_name().name() == name)
        .map(text)
        .unwrap_or_default()
}

fn ns_text(node: Node, ns: &str, name: &str) -> String {
    child(node, |n| {
        n.tag_name().namespace() == Some(ns) && n.tag_name().name() == name
    })
    .map(text)
    .unwrap_or_default()
}

/// A child element with no namespace (RSS's own `<title>`, `<link>`, `<guid>`).
fn plain_text(node: Node, name: &str) -> String {
    child(node, |n| {
        n.tag_name().namespace().is_none() && n.tag_name().name() == name
    })
    .map(text)
    .unwrap_or_default()
}

fn opt_u64(node: Node, field: &'static str, what: &str) -> Result<Option<u64>, ParseError> {
    let raw = wp_text(node, field);
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    raw.parse().map(Some).map_err(|_| ParseError::Field {
        what: what.to_owned(),
        field,
        value: raw.to_owned(),
    })
}

fn opt_i32(node: Node, field: &'static str, what: &str) -> Result<Option<i32>, ParseError> {
    let raw = wp_text(node, field);
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    raw.parse().map(Some).map_err(|_| ParseError::Field {
        what: what.to_owned(),
        field,
        value: raw.to_owned(),
    })
}

/// A MySQL `DATETIME` (`2024-03-05 14:07:00`). Empty and the zero date WordPress
/// writes for "no date" (`0000-00-00 00:00:00`) are `None`.
fn date(
    node: Node,
    field: &'static str,
    what: &str,
) -> Result<Option<PrimitiveDateTime>, ParseError> {
    let raw = wp_text(node, field);
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with("0000-00-00") {
        return Ok(None);
    }
    parse_mysql_datetime(raw)
        .map(Some)
        .ok_or_else(|| ParseError::Field {
            what: what.to_owned(),
            field,
            value: raw.to_owned(),
        })
}

/// Parse `YYYY-MM-DD HH:MM:SS`.
pub(crate) fn parse_mysql_datetime(raw: &str) -> Option<PrimitiveDateTime> {
    let format = format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
    PrimitiveDateTime::parse(raw, format).ok()
}
