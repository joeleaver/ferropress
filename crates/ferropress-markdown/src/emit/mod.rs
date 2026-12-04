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
//! list is dropped (reported). Each level indents every line under it, so
//! without the bound a 2 MiB tree of nested lists (JSON allows some sixty
//! levels) wrote hundreds of megabytes of indentation.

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

    /// A list, or `None` when it has no items left to write (reported).
    /// `other_marker` picks `*`/`)` instead of `-`/`.`.
    fn list(
        &mut self,
        block: &Block,
        ordered: bool,
        other_marker: bool,
        at: &str,
    ) -> Option<String> {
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
        let written = self.list_items(block, ordered, other_marker, at);
        self.list_depth -= 1;
        written
    }

    /// The items of a list whose depth [`Self::list`] has already counted.
    fn list_items(
        &mut self,
        block: &Block,
        ordered: bool,
        other_marker: bool,
        at: &str,
    ) -> Option<String> {
        // Each item: its leading block, and its nested list.
        let mut items: Vec<(Option<String>, Option<String>)> = Vec::new();
        for (k, child) in block.children.iter().enumerate() {
            let child_at = format!("{at} > item {}", k + 1);
            match &child.kind {
                BlockKind::List { ordered } => {
                    let Some(md) = self.list(child, *ordered, false, &child_at) else {
                        continue;
                    };
                    // An empty item cannot carry a nested list (`-` with a list
                    // under it reads as a list-only item), so after one the list
                    // takes an item of its own, which parses back the same.
                    match items.last_mut() {
                        Some((Some(lead), nested @ None)) if !lead.is_empty() => {
                            *nested = Some(md);
                        }
                        _ => items.push((None, Some(md))),
                    }
                }
                _ => {
                    if let Some(md) = self.block(child, &child_at, true) {
                        items.push((Some(md), None));
                    }
                }
            }
        }
        if items.is_empty() {
            return None;
        }
        let written: Vec<String> = items
            .into_iter()
            .enumerate()
            .map(|(k, (lead, nested))| {
                let marker = match (ordered, other_marker) {
                    (false, false) => "-".to_owned(),
                    (false, true) => "*".to_owned(),
                    (true, false) => format!("{}.", k + 1),
                    (true, true) => format!("{})", k + 1),
                };
                item(&marker, lead.as_deref(), nested.as_deref())
            })
            .collect();
        Some(written.join("\n"))
    }
}

/// One list item: `marker` then its content, continuation lines indented to the
/// content column.
fn item(marker: &str, lead: Option<&str>, nested: Option<&str>) -> String {
    let indent = " ".repeat(marker.len() + 1);
    let mut body = String::new();
    if let Some(lead) = lead {
        body.push_str(lead);
    }
    if let Some(nested) = nested {
        if lead.is_some() {
            body.push('\n');
            // An empty item (a bare marker) cannot interrupt a paragraph, and a
            // bare `-` under one would read as a setext underline.
            if nested
                .lines()
                .next()
                .is_some_and(|line| !line.contains(' '))
            {
                body.push('\n');
            }
        } else {
            // A nested list on the marker's own line would read `- - -` as a
            // thematic break; start it on the next line instead.
            body.push('\n');
        }
        body.push_str(nested);
    }
    if body.is_empty() {
        return marker.to_owned();
    }
    let mut out = String::new();
    for (i, line) in body.split('\n').enumerate() {
        if i == 0 {
            out.push_str(marker);
            if !line.is_empty() {
                out.push(' ');
                out.push_str(line);
            }
        } else {
            out.push('\n');
            if !line.is_empty() {
                out.push_str(&indent);
                out.push_str(line);
            }
        }
    }
    out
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
