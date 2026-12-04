//! Conversion between Ferropress's canonical content model
//! ([`BlockTree`](ferropress_core::BlockTree)) and
//! [CommonMark](https://spec.commonmark.org/) Markdown.
//!
//! Markdown is the format AI agents read and write posts in (through the MCP
//! server), and the format articles are imported from. The block tree stays the
//! canonical form: Markdown is a *view* of it, so both directions are explicit
//! about what does not survive.
//!
//! - [`markdown_to_tree`] parses Markdown into a tree. It is **strict**: any
//!   construct the block model cannot hold is an error naming the construct and
//!   its line, never a silent drop, so an agent can fix its input.
//! - [`tree_to_markdown`] writes a tree as Markdown. It never fails: anything
//!   Markdown cannot express is left out and listed in [`Rendered::dropped`], so
//!   the caller can tell the agent to edit those parts through the raw block JSON.
//!
//! # Mapping
//!
//! | Markdown | Block |
//! |---|---|
//! | paragraph | `Paragraph { runs }` |
//! | ATX (`## x`) or setext heading | `Heading { level, runs }` |
//! | blockquote | one `Quote { runs }` per paragraph inside it; an empty blockquote (`>`) is one empty `Quote` |
//! | `-`/`*`/`+` list, `1.`/`1)` list | `List { ordered }`, see *Lists* below |
//! | fenced or indented code block | `Code { language, source }`: the first word of the info string; the final newline is not part of `source` |
//! | `![alt](/media/<uuid>)` alone in a paragraph | `Image { media: <uuid>, alt }` |
//!
//! Inline: `*em*`/`_em_` → mark `"italic"`, `**strong**`/`__strong__` →
//! `"bold"`, `~~strike~~` → `"strike"`, `` `code` `` → `"code"`, a link →
//! `href` on its runs (email autolinks get `mailto:`), a hard break → `"\n"` in
//! the run text, a soft break → a space. Adjacent runs with the same marks and
//! href are merged; marks are listed in the order bold, italic, strike, code.
//! Link destinations are taken as written: the renderer gates unsafe schemes.
//!
//! ## Lists
//!
//! A `List` block's children are its items, one block per item, and the
//! renderer wraps each child in its own `<li>` (the editor's convention). A
//! nested list is a `List` child. In Markdown, a list item therefore holds one
//! block (paragraph, image, code block or single-paragraph blockquote), one
//! nested list, or one block followed by one nested list; the nested list
//! becomes the next child. Anything else in an item is an error, because the
//! renderer would split it into separate items. An empty item (`-`) is an empty
//! `Paragraph`. Ordered lists must start at 1: the model has no start number.
//!
//! ## Rejected Markdown
//!
//! Raw HTML (block or inline), tables, footnotes, task-list checkboxes,
//! thematic breaks (`---`), headings inside list items or blockquotes, anything
//! but paragraphs inside a blockquote (lists, code, nested blockquotes), list
//! items holding more than the shapes above, images that are not alone in their
//! paragraph, images whose URL is not `/media/<uuid>` (upload the image as media
//! first), images inside headings, blockquotes, links or emphasis, link and image
//! titles, ordered lists not starting at 1, lists nested more than
//! [`MAX_LIST_DEPTH`] levels, and links whose targets the tree would repeat too
//! often (a run keeps its link's target, so a link whose text changes formatting
//! many times stores its target many times; past eight bytes of targets per input
//! byte, and at least 8 MiB, the parse fails). Extensions that are not enabled
//! (math, definition lists, metadata blocks, heading attributes,
//! sub/superscript, wikilinks) are plain text, as in CommonMark.
//!
//! ## What Markdown cannot express
//!
//! [`tree_to_markdown`] leaves out, and reports in [`Rendered::dropped`]:
//! `Embed` and `Custom` blocks; the `"underline"` mark and any mark outside the
//! vocabulary above (the text is kept); top-level empty paragraphs; empty lists;
//! lists nested more than [`MAX_LIST_DEPTH`] levels; images without a valid media
//! token; children of any block other than `List`
//! (the renderer ignores them too). It also reports, while still writing the
//! content: headings inside lists (written as plain items), heading levels outside
//! 1–6 (clamped, as the renderer does), code languages containing whitespace (only
//! the first word survives a parse), line breaks inside inline code (written as a
//! line break outside the code span), NUL characters (which CommonMark replaces
//! with U+FFFD), carriage returns in code blocks, and a paragraph that opens with
//! an unmarked link whose inline code contains `]:` (Markdown reads that as a
//! link reference definition; with a mark on the link the writer reorders it).
//!
//! Before calling a write lossless, [`tree_to_markdown`] parses its Markdown back
//! and compares; if anything the rules above missed differs, that block is
//! reported too. `lossless` is therefore checked, not assumed.
//!
//! # Round trip
//!
//! When [`Rendered::lossless`] is true, `markdown_to_tree(&rendered.markdown)`
//! gives back the same tree up to block uids (parsing mints fresh ones) and this
//! normalization: runs with empty text are dropped, mark aliases are renamed
//! (`"strong"` → `"bold"`, `"em"` → `"italic"`, `"strikethrough"` → `"strike"`),
//! duplicate marks are removed and marks are sorted, adjacent runs with the same
//! marks and href are merged, and a code language of `Some("")` becomes `None`.
//!
//! The writer escapes text so that this holds for any text: Markdown punctuation
//! is backslash-escaped, and characters CommonMark would otherwise strip or
//! reinterpret (leading and trailing spaces, line breaks at the edges of a block or
//! of an emphasis span, control characters, characters next to an emphasis
//! delimiter that would stop it from opening or closing) are written as numeric
//! character references such as `&#32;`.
//!
//! # Cost
//!
//! Both directions take time and memory linear in their input: the Markdown, or
//! the tree. Their input can come from anyone holding an API token, so no step
//! does work that scales with anything but the part of the input it handles. In
//! particular a link's target is copied once per run that keeps it, never per
//! text event or line break, and the read-back check behind
//! [`Rendered::lossless`] is one more parse of the written Markdown.

mod emit;
mod error;
mod marks;
mod parse;

pub use emit::{Rendered, tree_to_markdown};
pub use error::MarkdownError;
pub use parse::{MAX_LIST_DEPTH, markdown_to_tree};
