//! [`BlockTree`] → Markdown.
//!
//! Each block is written on its own, then joined with blank lines. Containers
//! (list items, blockquotes) prefix their content's lines. Inline content is
//! written by [`inline`], which owns all escaping.
//!
//! Lists follow the editor's convention (one child per item, a nested list is a
//! `List` child): each non-list child starts an item, and a `List` child joins
//! the item before it when that item has no nested list yet, otherwise it gets an
//! item of its own (`-` on a line by itself, the list indented below). Two lists
//! of the same kind written back to back would merge into one, so the second uses
//! the other marker (`*` for `-`, `)` for `.`).
//!
//! Lists nest at most [`MAX_LIST_DEPTH`] levels, as the parser allows; a deeper
//! list is dropped (reported). A list's blocks are written first and indented
//! afterwards, each line once and to its full depth, so writing costs the
//! output's size: at most a few bytes of indentation per level on each line.

mod inline;
mod verify;

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun, is_media_token, media_url};

use crate::parse::MAX_LIST_DEPTH;

use inline::Tok;

/// The Markdown form of a tree, and what it could not express.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// The Markdown text (CommonMark with strikethrough), ending in a newline
    /// unless the tree wrote nothing.
    pub markdown: String,
    /// True when nothing was dropped or altered: parsing `markdown` gives back the
    /// tree, up to uids and the normalization described in the crate docs.
    pub lossless: bool,
    /// One entry per thing Markdown could not express, each starting with where
    /// it is (`block 3 > item 2: …`). Empty exactly when `lossless`.
    pub dropped: Vec<String>,
}

/// Write `tree` as Markdown. Never fails: what Markdown cannot express is left
/// out (or approximated) and listed in [`Rendered::dropped`].
pub fn tree_to_markdown(tree: &BlockTree) -> Rendered {
    let mut writer = Writer {
        dropped: Vec::new(),
        list_depth: 0,
    };
    let mut chunks: Vec<String> = Vec::new();
    // The previous chunk, when it was a list: (ordered, used the other marker).
    let mut previous_list: Option<(bool, bool)> = None;
    for (i, block) in tree.blocks.iter().enumerate() {
        let at = format!("block {}", i + 1);
        let written = match &block.kind {
            BlockKind::List { ordered } => {
                let other_marker = previous_list == Some((*ordered, false));
                writer
                    .list(block, *ordered, other_marker, &at)
                    .map(|md| (md, Some((*ordered, other_marker))))
            }
            _ => writer.block(block, &at, false).map(|md| (md, None)),
        };
        if let Some((md, list)) = written {
            chunks.push(md);
            previous_list = list;
        }
    }
    let mut markdown = chunks.join("\n\n");
    if !markdown.is_empty() {
        markdown.push('\n');
    }
    if writer.dropped.is_empty() {
        writer
            .dropped
            .extend(verify::read_back_difference(tree, &markdown));
    }
    Rendered {
        markdown,
        lossless: writer.dropped.is_empty(),
        dropped: writer.dropped,
    }
}

struct Writer {
    dropped: Vec<String>,
    /// How many lists enclose the block being written.
    list_depth: usize,
}

impl Writer {
    fn drop(&mut self, message: String) {
        self.dropped.push(message);
    }

    /// One block's Markdown, or `None` when it has no Markdown form (reported).
    /// `in_list` allows an empty paragraph (an empty item) and turns a heading
    /// into a plain item.
    fn block(&mut self, block: &Block, at: &str, in_list: bool) -> Option<String> {
        if !block.children.is_empty() && !matches!(block.kind, BlockKind::List { .. }) {
            self.drop(format!(
                "{at}: {} child block(s) of a {} block (only lists have children)",
                block.children.len(),
                kind_name(&block.kind)
            ));
        }
        match &block.kind {
            BlockKind::Paragraph { runs } => {
                let md = self.runs(runs, at, false);
                if md.is_empty() && !in_list {
                    self.drop(format!("{at}: an empty paragraph"));
                    return None;
                }
                Some(md)
            }
            BlockKind::Heading { level, runs } => {
                if in_list {
                    self.drop(format!(
                        "{at}: a heading inside a list (written as a plain list item)"
                    ));
                    return Some(self.runs(runs, at, false));
                }
                let written = (*level).clamp(1, 6);
                if written != *level {
                    self.drop(format!(
                        "{at}: heading level {level} (written as level {written})"
                    ));
                }
                let md = self.runs(runs, at, true);
                let hashes = "#".repeat(usize::from(written));
                Some(if md.is_empty() {
                    hashes
                } else {
                    format!("{hashes} {md}")
                })
            }
            BlockKind::Quote { runs } => {
                let md = self.runs(runs, at, false);
                if md.is_empty() {
                    return Some(">".to_owned());
                }
                Some(prefix_lines(&md, "> ", "> "))
            }
            BlockKind::Code { language, source } => Some(self.code(language, source, at)),
            BlockKind::Image { media, alt } => {
                if !is_media_token(media) {
                    self.drop(format!(
                        "{at}: an image without a valid media reference (`{media}`)"
                    ));
                    return None;
                }
                let mut toks = vec![Tok::Raw("![".to_owned())];
                if !alt.is_empty() {
                    toks.push(Tok::Text(alt.chars().collect()));
                }
                toks.push(Tok::Raw(format!("]({})", media_url(media))));
                Some(inline::write(&toks, false))
            }
            BlockKind::List { ordered } => self.list(block, *ordered, false, at),
            BlockKind::Embed { provider, url } => {
                self.drop(format!(
                    "{at}: an embed block ({provider}: {url}) has no Markdown form"
                ));
                None
            }
            BlockKind::Custom { plugin, name, .. } => {
                self.drop(format!(
                    "{at}: a custom block (`{plugin}` / `{name}`) has no Markdown form"
                ));
                None
            }
        }
    }

    /// Inline runs as Markdown (empty for no visible content).
    fn runs(&mut self, runs: &[InlineRun], at: &str, heading: bool) -> String {
        let segs = inline::segments(runs, at, &mut self.dropped);
        let (md, definition) = inline::write_runs(&segs, heading);
        if definition {
            self.drop(format!(
                "{at}: it starts with a link whose inline code contains `]:`, which Markdown \
                 reads as a link reference definition"
            ));
        }
        md
    }

    /// A fenced code block. The fence is longer than any run of its character in
    /// the source; a language containing a backtick takes a tilde fence.
    fn code(&mut self, language: &Option<String>, source: &str, at: &str) -> String {
        let language = language.as_deref().unwrap_or("");
        let word = language.split_whitespace().next().unwrap_or("");
        if word != language {
            self.drop(format!(
                "{at}: the code language `{language}` (written as `{word}`; a language is one \
                 word)"
            ));
        }
        if source.contains('\0') {
            self.drop(format!(
                "{at}: a NUL character in code (CommonMark reads it as U+FFFD)"
            ));
        }
        if source.contains('\r') {
            self.drop(format!(
                "{at}: a carriage return in code (CommonMark reads it as a line break)"
            ));
        }
        let fence_char = if word.contains('`') { '~' } else { '`' };
        let fence_len = (inline::longest_run(source, fence_char) + 1).max(3);
        let fence: String = std::iter::repeat_n(fence_char, fence_len).collect();
        let mut info = String::new();
        for c in word.chars() {
            match c {
                '\\' | '&' => {
                    info.push('\\');
                    info.push(c);
                }
                c if c.is_control() => inline::push_reference(&mut info, c),
                c => info.push(c),
            }
        }
        if source.is_empty() {
            format!("{fence}{info}\n{fence}")
        } else {
            format!("{fence}{info}\n{source}\n{fence}")
        }
    }

    /// A list's Markdown, or `None` when it has no items left to write
    /// (reported). `other_marker` picks `*`/`)` instead of `-`/`.`.
    fn list(
        &mut self,
        block: &Block,
        ordered: bool,
        other_marker: bool,
        at: &str,
    ) -> Option<String> {
        let list = self.list_items(block, ordered, other_marker, at)?;
        let mut out = String::new();
        write_list(&mut out, &list, 0);
        Some(out)
    }

    /// A list's items, each block written, or `None` when it has none left to
    /// write (reported). Nothing is indented yet: [`write_list`] indents each
    /// line once, to its full depth.
    fn list_items(
        &mut self,
        block: &Block,
        ordered: bool,
        other_marker: bool,
        at: &str,
    ) -> Option<ListOut> {
        if block.children.is_empty() {
            self.drop(format!("{at}: an empty list"));
            return None;
        }
        if self.list_depth >= MAX_LIST_DEPTH {
            self.drop(format!(
                "{at}: a list nested more than {MAX_LIST_DEPTH} levels deep (Markdown lists \
                 nest at most {MAX_LIST_DEPTH} levels)"
            ));
            return None;
        }
        self.list_depth += 1;
        let mut items: Vec<ItemOut> = Vec::new();
        for (k, child) in block.children.iter().enumerate() {
            let child_at = format!("{at} > item {}", k + 1);
            match &child.kind {
                BlockKind::List { ordered } => {
                    let Some(list) = self.list_items(child, *ordered, false, &child_at) else {
                        continue;
                    };
                    // An empty item cannot carry a nested list (`-` with a list
                    // under it reads as a list-only item), so after one the list
                    // takes an item of its own, which parses back the same.
                    match items.last_mut() {
                        Some(ItemOut {
                            lead: Some(lead),
                            nested: nested @ None,
                        }) if !lead.is_empty() => *nested = Some(list),
                        _ => items.push(ItemOut {
                            lead: None,
                            nested: Some(list),
                        }),
                    }
                }
                _ => {
                    if let Some(md) = self.block(child, &child_at, true) {
                        items.push(ItemOut {
                            lead: Some(md),
                            nested: None,
                        });
                    }
                }
            }
        }
        self.list_depth -= 1;
        (!items.is_empty()).then_some(ListOut {
            ordered,
            other_marker,
            items,
        })
    }
}

/// A list ready to write: its items' blocks are Markdown, not yet indented.
struct ListOut {
    ordered: bool,
    other_marker: bool,
    items: Vec<ItemOut>,
}

/// One item: its leading block, and its nested list.
struct ItemOut {
    lead: Option<String>,
    nested: Option<ListOut>,
}

impl ListOut {
    /// The marker of item `k` (from 0).
    fn marker(&self, k: usize) -> String {
        match (self.ordered, self.other_marker) {
            (false, false) => "-".to_owned(),
            (false, true) => "*".to_owned(),
            (true, false) => format!("{}.", k + 1),
            (true, true) => format!("{})", k + 1),
        }
    }

    /// True when the first line is a bare marker (the first item has no text on
    /// its marker's line).
    fn starts_bare(&self) -> bool {
        self.items[0]
            .lead
            .as_deref()
            .is_none_or(|lead| lead.split('\n').next() == Some(""))
    }
}

/// Append `list` to `out`, its first marker where `out` ends and each later line
/// indented by `indent` spaces plus its own items' content columns. Every line is
/// written once, with its whole indentation, so the cost is the output's size
/// whatever the depth (re-indenting each level's text at the level above cost
/// the output's size once per level).
fn write_list(out: &mut String, list: &ListOut, indent: usize) {
    for (k, item) in list.items.iter().enumerate() {
        if k > 0 {
            out.push('\n');
            push_spaces(out, indent);
        }
        let marker = list.marker(k);
        out.push_str(&marker);
        // Continuation lines go to the item's content column.
        let content = indent + marker.len() + 1;
        if let Some(lead) = &item.lead {
            for (i, line) in lead.split('\n').enumerate() {
                if i > 0 {
                    out.push('\n');
                    if !line.is_empty() {
                        push_spaces(out, content);
                    }
                } else if !line.is_empty() {
                    out.push(' ');
                }
                out.push_str(line);
            }
        }
        if let Some(nested) = &item.nested {
            // After a lead, a bare marker cannot interrupt its paragraph, and a
            // bare `-` would read as a setext underline: a blank line first.
            // Without a lead, the list starts on the next line, since `- - -` on
            // the marker's own line would read as a thematic break.
            if item.lead.is_some() && nested.starts_bare() {
                out.push('\n');
            }
            out.push('\n');
            push_spaces(out, content);
            write_list(out, nested, content);
        }
    }
}

fn push_spaces(out: &mut String, n: usize) {
    out.extend(std::iter::repeat_n(' ', n));
}

/// Prefix the first line of `text` with `first` and the others with `rest`.
fn prefix_lines(text: &str, first: &str, rest: &str) -> String {
    text.split('\n')
        .enumerate()
        .map(|(i, line)| format!("{}{line}", if i == 0 { first } else { rest }))
        .collect::<Vec<_>>()
        .join("\n")
}

fn kind_name(kind: &BlockKind) -> &'static str {
    match kind {
        BlockKind::Paragraph { .. } => "paragraph",
        BlockKind::Heading { .. } => "heading",
        BlockKind::Image { .. } => "image",
        BlockKind::Quote { .. } => "quote",
        BlockKind::List { .. } => "list",
        BlockKind::Code { .. } => "code",
        BlockKind::Embed { .. } => "embed",
        BlockKind::Custom { .. } => "custom",
    }
}
