//! A WordPress post body → a Ferropress [`BlockTree`].
//!
//! A body is either **block-editor** markup — HTML with `<!-- wp:name {attrs} -->`
//! comments around each block ([`gutenberg`]) — or **classic** HTML, which
//! WordPress shows through `wpautop` (blank lines are paragraph breaks, single
//! newlines line breaks) and shortcode expansion ([`shortcodes`]).
//!
//! A classic body built with the Divi Builder (`[et_pb_section]` shortcodes) is read
//! as the builder's sections, rows, columns and modules ([`divi`]), and so is one that
//! still holds markers of the block editor it was first written in ([`divi::page`]).
//!
//! Both end in the same HTML → blocks walker ([`html`]), so a block that is only
//! its saved HTML (a list, a quote, a plugin's block) and a classic post convert
//! alike; the block layer adds what only the block's attributes say (an image's
//! attachment id, a gallery's columns, an embed's URL), and maps what has no HTML
//! at all.
//!
//! What Ferropress has no block for is never dropped silently: each loss is an
//! [`Issue`] in [`Converted::issues`] (see `docs/import.md` for the codes and the
//! choice made in each case). Links to the old site are rewritten to the new one
//! through [`Resolve`], which the caller backs with what it has imported.

mod blocks;
mod bound;
mod buttons;
mod divi;
mod embeds;
mod figures;
mod flat;
mod font_size;
mod forms;
mod galleries;
mod gutenberg;
mod html;
mod inline;
mod layout;
mod lightbox;
mod link_address;
mod links;
mod markup;
mod media_text;
mod more;
mod parse;
mod picture;
mod shortcodes;
mod structure;
mod styles;
mod text_align;
mod text_color;
mod text_look;
pub mod version;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use ferropress_core::{Block, BlockKind, BlockTree};

use crate::report::Issue;
use crate::urls::{LinkTarget, UrlIndex};

pub use figures::MAX_EXTERNAL_URL;
pub use font_size::matching_size;
pub use gutenberg::{GBlock, Inner, parse as parse_blocks};
pub use styles::{CARD, NoStyles, Signals, Styles, container_style};
pub use text_color::matching_color;
pub(crate) use text_color::without_link_colors;
pub use version::CONVERTER_VERSION;

/// What the importer has made of the old site's objects, for rewriting links.
pub trait Resolve {
    /// The media token (a `Media.uuid`) of an imported attachment.
    fn media(&self, attachment: u64) -> Option<String>;
    /// The media token of an uploads file that no attachment in the export claims,
    /// when the importer brought it in (`file` is under the uploads folder).
    fn upload(&self, file: &str) -> Option<String>;
    /// The new path (`/hello-world`) of an imported post or page.
    fn item_path(&self, item: u64) -> Option<String>;
    /// The media token of an image from another site (`url`, as
    /// [`Converted::external_images`] lists it) that the importer fetched into the
    /// media library. `None`, the default, keeps it a link to where it is.
    fn external(&self, url: &str) -> Option<String> {
        let _ = url;
        None
    }
    /// Where the new site serves a file that is no media item (a PDF, say) for the link
    /// `href` to the old site, which names `target` as [`UrlIndex::classify`] reads it.
    /// Asked for a link with no media item, post or page to go to. `None`, the default,
    /// leaves it pointing at the old site.
    fn file(&self, target: Option<&LinkTarget>, href: &str) -> Option<String> {
        let _ = (target, href);
        None
    }
}

/// What the converter knows about an attachment besides its files: what a
/// `[gallery]` shortcode needs to build its images.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttachmentInfo {
    /// The item it is attached to (0: none).
    pub parent: u64,
    pub menu_order: i32,
    /// Its caption (the attachment's excerpt).
    pub caption: String,
    /// Its alt text (`_wp_attachment_image_alt`).
    pub alt: String,
    /// Whether it is an image (only images become media items).
    pub is_image: bool,
}

/// Everything a conversion reads besides the body.
pub struct Context<'a> {
    pub urls: &'a UrlIndex,
    pub resolve: &'a dyn Resolve,
    /// Attachments by id.
    pub attachments: &'a HashMap<u64, AttachmentInfo>,
    /// The bodies of reusable blocks (`wp_block` items) by id, for `core/block`.
    pub reusable: &'a HashMap<u64, String>,
    /// The id of the item being converted (a `[gallery]` with no ids shows the
    /// images attached to it).
    pub item: u64,
    /// The item's `footnotes` meta (a JSON list), for `core/footnotes`.
    pub footnotes: Option<&'a str>,
    /// The block styles the active theme declares, which a look maps to ([`styles`]).
    pub styles: &'a dyn Styles,
}

/// A converted body.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    pub tree: BlockTree,
    /// What could not be carried over exactly.
    pub issues: Vec<Issue>,
    /// Every uploads file the body points at (images and links), in order, once
    /// each: the files whose old URLs need aliases, and any the export has no
    /// attachment for.
    pub uploads: Vec<LinkTarget>,
    /// The `http(s)` URL of every image the body shows from another site (a tracking
    /// pixel aside), in order, once each: what an import that fetches them fetches.
    /// Each is listed whether or not [`Resolve::external`] knew it.
    pub external_images: Vec<String>,
    /// Whether the body was (or held) Divi Builder content.
    pub divi: bool,
    /// Whether it was a Divi page with block markers left in it, which a converter before
    /// version 12 read as blocks.
    pub divi_markers: bool,
    /// Whether a media-and-text block became a layout.
    pub media_text: bool,
    /// Whether an image shows another picture than a converter before version 13 showed:
    /// the one the image names, where that converter took its caption's or block's id.
    pub image_repicked: bool,
    /// Whether it held a Lightbox Block gallery (`lbb/lightbox`), which a converter
    /// before version 17 left out.
    pub lightbox: bool,
    /// Whether some words, a link's as a rule, are in another colour than converters 15 to 18
    /// gave them, or in none ([`text_color`]).
    pub link_color_moved: bool,
}

/// How deep reusable blocks may nest in one another (one showing itself, directly
/// or through others, is refused before this, as WordPress refuses it).
const MAX_REUSABLE_DEPTH: usize = 8;

/// How deep content may nest: elements in the HTML parser ([`bound`]) and the
/// walker, shortcodes in the expander. Real content stays far below this; past it,
/// markup is kept as plain text ([`flat`]) and shortcodes as written, and the
/// report says so, so that hostile input can neither exhaust the stack nor take
/// time that grows faster than its length.
pub(crate) const MAX_NESTING: usize = 256;

/// Convert a post body.
pub fn convert(content: &str, ctx: &Context) -> Converted {
    let mut conv = Converter::new(ctx);
    let blocks = conv.body(content);
    conv.finish(blocks)
}

/// Convert HTML the way WordPress shows a comment: classic, with line breaks.
///
/// A form plugin's shortcode in a comment is not a form (a visitor's comment shows
/// shortcodes as written), so it is treated as any other shortcode, not reported as
/// `form_found` and removed; nor are a page builder's shortcodes its layout.
pub fn convert_classic(content: &str, ctx: &Context) -> Converted {
    let mut conv = Converter::new(ctx);
    conv.form_shortcodes = false;
    conv.builder_shortcodes = false;
    conv.breaks = false;
    let blocks = conv.classic(content);
    conv.finish(blocks)
}

/// The text of an HTML fragment, tags removed, entities decoded, whitespace
/// collapsed: for excerpts, which Ferropress keeps as plain text.
pub fn plain_text(html: &str) -> String {
    parse::plain_text(html)
}

/// The conversion in progress: where issues and upload references collect.
pub(crate) struct Converter<'c, 'a> {
    pub(crate) ctx: &'c Context<'a>,
    pub(crate) issues: Vec<Issue>,
    pub(crate) uploads: Vec<LinkTarget>,
    pub(crate) external_images: Vec<String>,
    /// The reusable blocks being shown, outermost first.
    reusable_active: Vec<u64>,
    /// How deep the walk is in nested elements or shortcodes.
    pub(crate) depth: usize,
    /// Where in [`Self::issues`] nesting past [`MAX_NESTING`] was reported (once
    /// per body is enough).
    too_deep_reported: Option<usize>,
    /// How many layouts (`core/columns`, rows) the walk is inside, against
    /// [`ferropress_core::LAYOUT_DEPTH_MAX`].
    pub(crate) layouts: usize,
    /// Whether the body keeps a read-more break (`super::more`): a post's or page's does,
    /// a comment's does not.
    pub(crate) breaks: bool,
    /// How many forms the body has shown so far (each is reported, numbered).
    pub(crate) forms: usize,
    /// Whether a form plugin's shortcode is a form (in a post body; not in a comment).
    pub(crate) form_shortcodes: bool,
    /// Whether a page builder's shortcodes are its layout (in a post body; not in a
    /// comment).
    pub(crate) builder_shortcodes: bool,
    /// What the body held of Divi content.
    pub(crate) divi: divi::State,
    /// What the body's links lost of their `target` and `rel`.
    lost_links: links::LostAttributes,
    /// Whether a media-and-text block became a layout.
    pub(crate) media_text: bool,
    /// Whether an image shows another picture than a converter before version 13 showed
    /// ([`picture`]).
    pub(crate) image_repicked: bool,
    /// Whether the body holds a Lightbox Block gallery ([`lightbox`]).
    pub(crate) lightbox: bool,
    /// Whether some words took another colour than converters 15 to 18 gave them
    /// ([`text_color`]).
    pub(crate) link_color_moved: bool,
    /// Which text came to wear its font size.
    sizes: font_size::worn::Sizes,
    /// The colours and fonts set on text that it lost ([`text_look`]).
    lost_looks: text_look::LostLooks,
    /// The colour each text node of the document being read keeps.
    pub(crate) colors: text_color::Colors,
    /// The *Link* colour around the documents being read.
    pub(crate) outside: text_color::Outside,
    /// Whether the walk is in a `core/button` block, whose own colours are reported with it.
    pub(crate) in_button_block: bool,
}

impl<'c, 'a> Converter<'c, 'a> {
    fn new(ctx: &'c Context<'a>) -> Self {
        Self {
            ctx,
            issues: Vec::new(),
            uploads: Vec::new(),
            external_images: Vec::new(),
            reusable_active: Vec::new(),
            depth: 0,
            too_deep_reported: None,
            layouts: 0,
            breaks: true,
            forms: 0,
            form_shortcodes: true,
            builder_shortcodes: true,
            divi: divi::State::default(),
            lost_links: links::LostAttributes::default(),
            media_text: false,
            image_repicked: false,
            lightbox: false,
            link_color_moved: false,
            sizes: font_size::worn::Sizes::default(),
            lost_looks: text_look::LostLooks::default(),
            colors: text_color::Colors::default(),
            outside: text_color::Outside::default(),
            in_button_block: false,
        }
    }

    fn finish(mut self, mut blocks: Vec<Block>) -> Converted {
        self.settle_more(&mut blocks);
        self.divi_report();
        self.link_report();
        self.text_look_report();
        Converted {
            divi: self.divi.seen,
            divi_markers: self.divi.markers_misread,
            media_text: self.media_text,
            image_repicked: self.image_repicked,
            lightbox: self.lightbox,
            link_color_moved: self.link_color_moved,
            tree: BlockTree::from_blocks(blocks),
            issues: self.issues,
            uploads: self.uploads,
            external_images: self.external_images,
        }
    }

    pub(crate) fn issue(&mut self, issue: Issue) {
        self.issues.push(issue);
    }

    /// A body in either format.
    fn body(&mut self, content: &str) -> Vec<Block> {
        if self.builder_shortcodes
            && let Some(page) = divi::page(content)
        {
            self.divi_page(&page)
        } else if gutenberg::has_blocks(content) {
            let mut out = Vec::new();
            self.blocks_into(content, &mut out);
            out
        } else {
            self.classic(content)
        }
    }

    /// Classic HTML: a Divi Builder body ([`divi`]), or shortcodes, then WordPress's
    /// paragraph rules.
    pub(crate) fn classic(&mut self, content: &str) -> Vec<Block> {
        if self.builder_shortcodes && divi::is_divi(content) {
            return self.divi_body(content);
        }
        self.plain_classic(content)
    }

    /// Classic HTML that is not a page builder's: shortcodes, then WordPress's
    /// paragraph rules.
    pub(crate) fn plain_classic(&mut self, content: &str) -> Vec<Block> {
        let (html, codes) = self.expand_shortcodes(content);
        self.html_blocks(&html, html::Mode::Autop, &codes)
    }

    /// Follow a reusable block into its own body, unless that nests too deep.
    pub(crate) fn reusable(&mut self, id: u64, out: &mut Vec<Block>) -> bool {
        let Some(body) = self.ctx.reusable.get(&id) else {
            return false;
        };
        if self.reusable_active.contains(&id) || self.reusable_active.len() >= MAX_REUSABLE_DEPTH {
            return false;
        }
        self.reusable_active.push(id);
        out.extend(self.body(body));
        self.reusable_active.pop();
        true
    }

    /// Step one level deeper; `false` (and a report line, once) when that is past
    /// [`MAX_NESTING`]. Each `true` must be matched by [`Self::leave`].
    pub(crate) fn enter(&mut self) -> bool {
        if self.depth >= MAX_NESTING {
            self.report_too_deep(None);
            return false;
        }
        self.depth += 1;
        true
    }

    /// Report (once per body) that content nested past [`MAX_NESTING`] was kept
    /// as plain text; `html` is markup that was, kept in the report.
    pub(crate) fn report_too_deep(&mut self, html: Option<&str>) {
        let at = match self.too_deep_reported {
            Some(at) => at,
            None => {
                self.too_deep_reported = Some(self.issues.len());
                self.issue(crate::report::Issue::new(
                    crate::report::Level::Warning,
                    "nesting_too_deep",
                    format!(
                        "content nested more than {MAX_NESTING} levels deep (or too tangled to \
                         bound) was kept as plain text: its text is kept, in order, its \
                         formatting and structure are not"
                    ),
                ));
                self.issues.len() - 1
            }
        };
        if let Some(html) = html
            && self.issues[at].detail.is_none()
        {
            let issue = self.issues[at].clone();
            self.issues[at] = issue.with_detail(html);
        }
    }

    pub(crate) fn leave(&mut self) {
        self.depth -= 1;
    }

    /// Note an uploads file the body points at.
    pub(crate) fn used(&mut self, target: &LinkTarget) {
        if matches!(target, LinkTarget::Media { .. } | LinkTarget::Upload { .. })
            && !self.uploads.contains(target)
        {
            self.uploads.push(target.clone());
        }
    }
}

/// A block with a fresh uid.
pub(crate) fn block(kind: BlockKind) -> Block {
    block_with(kind, Vec::new())
}

pub(crate) fn block_with(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: uuid::Uuid::now_v7().to_string(),
        kind,
        children,
        style: None,
    }
}
