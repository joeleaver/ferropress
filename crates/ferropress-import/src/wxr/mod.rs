//! The WordPress eXtended RSS (WXR) export — the XML file WordPress writes from
//! Tools → Export — read into plain Rust values.
//!
//! The model keeps what the file says, in WordPress's own terms (ids, logins,
//! nicenames, status words, PHP-serialized meta left as text). Deciding what each
//! value becomes in Ferropress is the mapping's job ([`crate::content`],
//! [`crate::media`], [`crate::urls`]), not the parser's, so a second input adapter
//! (the REST API, a database read) can produce the same [`Export`] and reuse it all.
//!
//! WXR versions 1.0 to 1.2 differ only in their namespace URIs
//! (`http://wordpress.org/export/1.x/`, or the same over `https`), which
//! [`parse`](parse::parse) accepts alike.

mod parse;

#[cfg(test)]
mod tests;

pub use parse::{ParseError, parse};
use time::PrimitiveDateTime;

/// A whole WordPress export.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Export {
    /// The `<wp:wxr_version>` the file declares (`"1.2"`).
    pub wxr_version: String,
    /// The site's title (the channel `<title>`).
    pub title: String,
    /// The URL WordPress is installed at (`<wp:base_site_url>`).
    pub base_site_url: String,
    /// The URL the blog is served from (`<wp:base_blog_url>`); usually the same.
    pub base_blog_url: String,
    /// The channel `<link>`: the site's home page.
    pub link: String,
    pub authors: Vec<Author>,
    /// Categories, tags and other terms, in file order (`<wp:category>`, `<wp:tag>`,
    /// `<wp:term>`).
    pub terms: Vec<Term>,
    /// Every `<item>`: posts, pages, attachments, menu items and any other post type.
    pub items: Vec<Item>,
}

/// A `<wp:author>`: someone who wrote something in the export.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Author {
    pub id: Option<u64>,
    /// The login name; items name their author by it (`<dc:creator>`).
    pub login: String,
    pub email: String,
    pub display_name: String,
    pub first_name: String,
    pub last_name: String,
}

/// A taxonomy term.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Term {
    pub id: Option<u64>,
    /// The taxonomy: `category`, `post_tag`, `nav_menu`, or a custom one.
    pub taxonomy: String,
    /// The term's slug (WordPress's "nicename").
    pub slug: String,
    pub name: String,
    pub description: String,
    /// The parent term's SLUG, as WXR names it (empty: none).
    pub parent_slug: String,
}

/// One `<item>`: any WordPress post object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    pub id: u64,
    pub title: String,
    /// The item's permalink on the old site (`<link>`).
    pub link: String,
    /// The item's GUID (often `?p=ID` on the old site, never shown to readers).
    pub guid: String,
    /// The author's login (`<dc:creator>`).
    pub creator: String,
    /// The body (`<content:encoded>`): Gutenberg block markup or classic HTML.
    pub content: String,
    /// The excerpt (`<excerpt:encoded>`).
    pub excerpt: String,
    /// `post`, `page`, `attachment`, `nav_menu_item`, `wp_block`, or a custom type.
    pub post_type: String,
    /// WordPress's status word: `publish`, `draft`, `pending`, `private`, `future`,
    /// `trash`, `inherit` (attachments), `auto-draft`.
    pub status: String,
    /// The slug (`<wp:post_name>`); may be percent-encoded, and empty on a draft.
    pub slug: String,
    pub date: PostDate,
    pub modified: PostDate,
    /// The parent item's id (0: none). A page's parent page; an attachment's post.
    pub parent: u64,
    pub menu_order: i32,
    /// Non-empty when the post is password-protected.
    pub password: String,
    pub sticky: bool,
    /// `open` / `closed` (`<wp:comment_status>`); empty when the export has none. See
    /// [`Item::comments_open`].
    pub comment_status: String,
    /// The original file's URL, on an attachment.
    pub attachment_url: String,
    /// The terms the item is in (`<category domain=… nicename=…>`).
    pub terms: Vec<ItemTerm>,
    pub meta: Vec<Meta>,
    pub comments: Vec<Comment>,
}

impl Item {
    /// Whether the item takes new comments, as WordPress decides from its `comment_status`:
    /// open only for `open`, closed for any other value. `None` when the export has no
    /// status, which says nothing either way.
    pub fn comments_open(&self) -> Option<bool> {
        match self.comment_status.trim() {
            "" => None,
            status => Some(status == "open"),
        }
    }

    /// The value of the first meta row with this key.
    pub fn meta(&self, key: &str) -> Option<&str> {
        self.meta
            .iter()
            .find(|m| m.key == key)
            .map(|m| m.value.as_str())
    }

    /// Every value of the meta rows with this key, in file order.
    pub fn meta_all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.meta
            .iter()
            .filter(move |m| m.key == key)
            .map(|m| m.value.as_str())
    }
}

/// A date WordPress records twice: in the site's own time zone and in UTC.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PostDate {
    /// The wall-clock time in the old site's time zone (`post_date`).
    pub local: Option<PrimitiveDateTime>,
    /// The same instant in UTC (`post_date_gmt`). `None` when WordPress wrote
    /// `0000-00-00 00:00:00`, as it does for a draft never given a date.
    pub gmt: Option<PrimitiveDateTime>,
}

/// An item's membership in a term.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemTerm {
    /// The taxonomy (`category`, `post_tag`, `nav_menu`, …).
    pub domain: String,
    pub slug: String,
    pub name: String,
}

/// A `<wp:postmeta>` / `<wp:commentmeta>` row. The value is the raw text, which
/// for structured meta is PHP-serialized (see [`crate::phpser`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub key: String,
    pub value: String,
}

/// A `<wp:comment>`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Comment {
    pub id: u64,
    pub author: String,
    pub author_email: String,
    pub author_url: String,
    pub author_ip: String,
    pub date: PostDate,
    pub content: String,
    /// `1` (approved), `0` (pending), `spam`, `trash`, or `post-trashed`.
    pub approved: String,
    /// Empty or `comment` for a comment; `pingback`, `trackback`, or a plugin's type.
    pub comment_type: String,
    /// The parent comment's id (0: a top-level comment).
    pub parent: u64,
    /// The commenter's WordPress user id (0: a visitor).
    pub user_id: u64,
    pub meta: Vec<Meta>,
}
