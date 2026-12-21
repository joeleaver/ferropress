//! Editor `DocNode` → BlockTree: each starter-kit node as zero or more Ferropress
//! blocks, splitting inline images out and dropping what has no representation.

use ferropress_core::block::{Block, BlockKind, InlineRun};
use ferropress_core::{TEXT_ALIGNMENTS, is_font_size_name};
use rinch_editor_core::serialize::{DocMark, DocNode, JsonAttr};
use uuid::Uuid;

use super::{
    FONT_SIZE_ATTR, SENTINEL_CUSTOM, SENTINEL_EMBED, SENTINEL_FORM, SENTINEL_MORE, TEXT_ALIGN_ATTR,
};
use crate::color::run_color;
use crate::figures::Figures;

// ── DocNode → BlockTree ────────────────────────────────────────────────────────────

/// Convert one editor `DocNode` into zero or more Ferropress blocks, in document order.
///
/// Most node types map 1:1. A `paragraph` or `heading` whose inline content mixes text
/// with `image` atoms is SPLIT into a run of prose + `Image` blocks (see
/// [`split_inline_blocks`]) so an inline image — what the toolbar's insert-at-caret
/// produces inside a non-empty paragraph — is never silently dropped. rinch models an
/// image as an inline atom, but a Ferropress `Image` is a top-level block; the split
/// bridges that. Unmappable nodes yield an empty vec (dropped, never corrupting a
/// neighbour).
///
/// `figures` is the admin editor's figure store: an `embed` atom it holds a block
/// for is that block (see [`crate::figures`]). Without one (the Markdown path), or
/// for an embed that isn't a figure, the embed is dropped. (A figure whose key it
/// doesn't hold never gets here: `editor_doc_to_block_tree` refuses that document.)
pub(crate) fn blocks_from_node(node: &DocNode, figures: Option<&Figures>) -> Vec<Block> {
    match node.node_type.as_str() {
        "paragraph" => {
            let (align, font_size) = (text_align(node), font_size(node));
            split_inline_blocks(&node.content, move |runs| BlockKind::Paragraph {
                runs,
                align: align.clone(),
                font_size: font_size.clone(),
            })
        }

        "heading" => {
            let level = attr_int(node, "level").unwrap_or(1).clamp(1, 6) as u8;
            let (align, font_size) = (text_align(node), font_size(node));
            split_inline_blocks(&node.content, move |runs| BlockKind::Heading {
                level,
                runs,
                align: align.clone(),
                font_size: font_size.clone(),
            })
        }

        // A blockquote flattens to a `Quote` of inline runs. If an image was inserted
        // inside it, lift the image OUT into its own block (`Quote` can't nest one), just
        // as a paragraph is split; the image-free path keeps the simpler flattening.
        "blockquote" => {
            if contains_image(&node.content) {
                quote_blocks(&node.content)
            } else {
                vec![new_block(
                    BlockKind::Quote {
                        runs: collect_prose_runs(&node.content),
                    },
                    Vec::new(),
                )]
            }
        }

        "bullet_list" => vec![list_block(false, node, figures)],
        "ordered_list" => vec![list_block(true, node, figures)],
        // A task list has no Ferropress equivalent; degrade to a plain list (the
        // per-item checkbox state is lost, documented). The toolbar can't create one.
        "task_list" => vec![list_block(false, node, figures)],

        "code_block" => vec![code_or_revived(node)],

        "horizontal_rule" => vec![new_block(BlockKind::Separator {}, Vec::new())],

        "embed" => figures
            .and_then(|f| f.block_for(node))
            .into_iter()
            .collect(),

        // table / hard_break-as-block / anything unknown: no Ferropress
        // representation. Drop rather than corrupt surrounding prose.
        _ => Vec::new(),
    }
}

/// Split a block's inline `content` into a sequence of Ferropress blocks, breaking at
/// every inline `image` atom: consecutive non-image inline nodes become one prose block
/// (built by `wrap` — e.g. `Paragraph`/`Heading`), and each image becomes its own
/// top-level `Image` block, in document order.
///
/// With NO image this is exactly `[wrap(inline_to_runs(content))]` — a single block,
/// even when empty (so a blank paragraph is preserved). With an image, whitespace-only
/// prose segments around it are discarded (they were just spacing), matching how a
/// lone-image paragraph tolerated surrounding whitespace — so the split never manufactures
/// blank paragraphs. Because [`block_to_doc`] re-wraps each `Image` in its own paragraph,
/// the split is stable: it converges after one load rather than churning on every save.
pub(crate) fn split_inline_blocks(
    content: &[DocNode],
    wrap: impl Fn(Vec<InlineRun>) -> BlockKind,
) -> Vec<Block> {
    if !content.iter().any(|n| n.node_type == "image") {
        return vec![new_block(wrap(inline_to_runs(content)), Vec::new())];
    }
    let mut out = Vec::new();
    let mut runs: Vec<InlineRun> = Vec::new();
    for n in content {
        if n.node_type == "image" {
            flush_prose(&mut runs, &wrap, &mut out);
            out.push(image_block(n));
        } else if let Some(r) = inline_node_to_run(n) {
            runs.push(r);
        }
    }
    flush_prose(&mut runs, &wrap, &mut out);
    out
}

/// Emit the buffered prose `runs` as one block via `wrap`, then clear the buffer —
/// unless the segment is empty or entirely whitespace (spacing around an image, not real
/// content), in which case nothing is emitted.
pub(crate) fn flush_prose(
    runs: &mut Vec<InlineRun>,
    wrap: &impl Fn(Vec<InlineRun>) -> BlockKind,
    out: &mut Vec<Block>,
) {
    if runs.iter().all(|r| r.text.trim().is_empty()) {
        runs.clear();
        return;
    }
    out.push(new_block(wrap(std::mem::take(runs)), Vec::new()));
}

/// An editor inline `image` atom → a top-level Ferropress `Image` block. The `src` is a
/// [`media_url`]; its token is recovered via [`parse_media_ref`] (a non-media `src`
/// collapses to an empty token, as documented there). rinch's `width` (the width it
/// is shown at; absent or not positive is its natural width) is the image's `width`
/// when it is one the block can hold.
pub(crate) fn image_block(node: &DocNode) -> Block {
    let width = attr_int(node, "width")
        .and_then(|w| u32::try_from(w).ok())
        .filter(|w| ferropress_core::IMAGE_WIDTH_RANGE.contains(w));
    new_block(
        BlockKind::Image {
            media: parse_media_ref(&attr_str(node, "src")),
            alt: attr_str(node, "alt"),
            caption: Vec::new(),
            align: None,
            href: None,
            width,
            enlarge: false,
        },
        Vec::new(),
    )
}

/// A `code_block` node → a `Code` block, or the `Embed`/`Custom`/form/`More` block it parks when its
/// `language` is a reserved sentinel (the reverse of [`sentinel`]).
pub(crate) fn code_or_revived(node: &DocNode) -> Block {
    let lang = attr_str(node, "language");
    let source = code_text(&node.content);
    if lang == SENTINEL_EMBED
        && let Some(block) = revive_embed(&source)
    {
        return block;
    }
    if lang == SENTINEL_CUSTOM
        && let Some(block) = revive_custom(&source)
    {
        return block;
    }
    if lang == SENTINEL_FORM
        && let Some(block) = revive_form(&source)
    {
        return block;
    }
    if lang == SENTINEL_MORE {
        return revive_more(&source);
    }
    new_block(
        BlockKind::Code {
            language: if lang.is_empty() { None } else { Some(lang) },
            source,
        },
        Vec::new(),
    )
}

/// Map an editor list node to a Ferropress `List` block: each `list_item`'s block
/// child(ren) become the list's children (each rendered inside an `<li>` by the
/// renderer). The common case (one paragraph per item) is 1:1.
pub(crate) fn list_block(ordered: bool, list: &DocNode, figures: Option<&Figures>) -> Block {
    let mut children = Vec::new();
    for item in &list.content {
        if item.node_type != "list_item" && item.node_type != "task_item" {
            continue;
        }
        // An empty item (Markdown's bare marker) is an empty paragraph, as
        // `to_doc` writes one.
        if item.content.is_empty() {
            children.push(new_block(
                BlockKind::Paragraph {
                    runs: Vec::new(),
                    align: None,
                    font_size: None,
                },
                Vec::new(),
            ));
        }
        for block_child in &item.content {
            children.extend(blocks_from_node(block_child, figures));
        }
    }
    new_block(BlockKind::List { ordered }, children)
}

/// Flatten a blockquote's block content to a single run list — Ferropress's `Quote`
/// holds flat inline runs (the renderer puts them directly inside `<blockquote>`).
/// A single-paragraph quote (the common case) round-trips exactly; multiple
/// paragraphs are concatenated (documented). Used only when the quote has NO image;
/// otherwise [`quote_blocks`] takes over so the image isn't flattened away.
pub(crate) fn collect_prose_runs(content: &[DocNode]) -> Vec<InlineRun> {
    let mut runs = Vec::new();
    for child in content {
        match child.node_type.as_str() {
            "paragraph" | "heading" => runs.extend(inline_to_runs(&child.content)),
            "text" => {
                if let Some(r) = text_to_run(child) {
                    runs.push(r);
                }
            }
            _ => runs.extend(collect_prose_runs(&child.content)),
        }
    }
    runs
}

/// Whether any inline `image` atom is nested anywhere in `content` — the guard that
/// decides between the flattening path ([`collect_prose_runs`]) and the splitting path
/// ([`quote_blocks`]) for a blockquote.
pub(crate) fn contains_image(content: &[DocNode]) -> bool {
    content
        .iter()
        .any(|n| n.node_type == "image" || contains_image(&n.content))
}

/// Split a blockquote's block content into a sequence of blocks, lifting each inline
/// `image` atom nested inside it OUT into its own top-level `Image` block and splitting
/// the quote around it. Ferropress's `Quote` holds flat inline runs — it cannot nest an
/// image — so, exactly as [`split_inline_blocks`] does for a paragraph, an image inserted
/// into a quote is preserved as a sibling `Image` block rather than silently dropped. A
/// quote fragment with no prose (e.g. a quote holding only an image) emits no empty
/// `Quote`, mirroring how a lone-image paragraph yields just the `Image`.
pub(crate) fn quote_blocks(content: &[DocNode]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut runs: Vec<InlineRun> = Vec::new();
    collect_quote(content, &mut runs, &mut out);
    flush_quote(&mut runs, &mut out);
    out
}

/// Walk a blockquote's (block-level) content in document order: accumulate its prose into
/// `runs`, and at each nested inline `image` atom flush the buffered prose as a `Quote`
/// block then emit the image as its own `Image` block.
pub(crate) fn collect_quote(content: &[DocNode], runs: &mut Vec<InlineRun>, out: &mut Vec<Block>) {
    for child in content {
        match child.node_type.as_str() {
            "image" => {
                flush_quote(runs, out);
                out.push(image_block(child));
            }
            "paragraph" | "heading" => {
                for n in &child.content {
                    if n.node_type == "image" {
                        flush_quote(runs, out);
                        out.push(image_block(n));
                    } else if let Some(r) = inline_node_to_run(n) {
                        runs.push(r);
                    }
                }
            }
            "text" => {
                if let Some(r) = text_to_run(child) {
                    runs.push(r);
                }
            }
            _ => collect_quote(&child.content, runs, out),
        }
    }
}

/// Flush buffered quote prose as one `Quote` block (dropping an empty/whitespace-only
/// segment), reusing [`flush_prose`]'s emit-unless-blank rule.
pub(crate) fn flush_quote(runs: &mut Vec<InlineRun>, out: &mut Vec<Block>) {
    flush_prose(runs, &|runs| BlockKind::Quote { runs }, out);
}

pub(crate) fn inline_to_runs(content: &[DocNode]) -> Vec<InlineRun> {
    content.iter().filter_map(inline_node_to_run).collect()
}

/// One inline editor node → a Ferropress run. A `hard_break` (Shift+Enter) is a
/// line break, which Ferropress keeps as a `\n` in the run's text (see
/// [`InlineRun`]); [`crate::to_doc::runs_to_inline`] turns it back into a
/// `hard_break`, and the renderer into `<br>`. Other non-text inline nodes (a lone
/// image is handled at the block level) yield `None`.
pub(crate) fn inline_node_to_run(node: &DocNode) -> Option<InlineRun> {
    if node.node_type == "hard_break" {
        return Some(InlineRun {
            text: "\n".to_owned(),
            marks: Vec::new(),
            href: None,
            new_window: false,
            color: None,
        });
    }
    text_to_run(node)
}

/// A `text` node → one inline run. Non-text nodes (inline image, hard break) yield
/// `None` (dropped from mixed prose; a lone image is handled at the block level).
pub(crate) fn text_to_run(node: &DocNode) -> Option<InlineRun> {
    let text = node.text.clone()?;
    if text.is_empty() {
        return None;
    }
    let mut marks = Vec::new();
    let mut href = None;
    let mut new_window = false;
    let mut color = None;
    for m in &node.marks {
        match m.mark_type.as_str() {
            "bold" => marks.push("bold".to_owned()),
            "italic" => marks.push("italic".to_owned()),
            "underline" => marks.push("underline".to_owned()),
            "strike" => marks.push("strike".to_owned()),
            "code" => marks.push("code".to_owned()),
            "link" if href.is_none() => {
                href = mark_attr_str(m, "href");
                // The editor keeps any `target` a pasted link had; only a new window is
                // a setting of ours.
                new_window = href.is_some()
                    && mark_attr_str(m, "target")
                        .is_some_and(|t| t.trim().eq_ignore_ascii_case("_blank"));
            }
            "text_color" if color.is_none() => {
                color = mark_attr_str(m, "color").as_deref().and_then(run_color);
            }
            // subscript / superscript / highlight: not in Ferropress's rendered
            // vocabulary — drop the mark, keep the text.
            _ => {}
        }
    }
    Some(InlineRun {
        text,
        marks,
        href,
        new_window,
        color,
    })
}

pub(crate) fn code_text(content: &[DocNode]) -> String {
    let mut s = String::new();
    for n in content {
        if let Some(t) = &n.text {
            s.push_str(t);
        }
    }
    s
}

pub(crate) fn revive_embed(source: &str) -> Option<Block> {
    let v: serde_json::Value = serde_json::from_str(source).ok()?;
    let provider = v.get("provider")?.as_str()?.to_owned();
    let url = v.get("url")?.as_str()?.to_owned();
    Some(new_block(BlockKind::Embed { provider, url }, Vec::new()))
}

pub(crate) fn revive_custom(source: &str) -> Option<Block> {
    let v: serde_json::Value = serde_json::from_str(source).ok()?;
    let plugin = v.get("plugin")?.as_str()?.to_owned();
    let name = v.get("name")?.as_str()?.to_owned();
    let data = v.get("data").cloned().unwrap_or(serde_json::Value::Null);
    Some(new_block(
        BlockKind::Custom { plugin, name, data },
        Vec::new(),
    ))
}

/// Revive a parked read-more break: its fence holds its link text, or nothing for the
/// theme's. Space around the words is not part of them.
pub(crate) fn revive_more(source: &str) -> Block {
    let text = source.trim();
    new_block(
        BlockKind::More {
            text: (!text.is_empty()).then(|| text.to_owned()),
        },
        Vec::new(),
    )
}

/// Revive a parked form block: its kind's JSON, which must be one of the form kinds.
pub(crate) fn revive_form(source: &str) -> Option<Block> {
    let kind: BlockKind = serde_json::from_str(source).ok()?;
    matches!(
        kind,
        BlockKind::FormEmbed { .. } | BlockKind::FormField { .. } | BlockKind::FormSubmit { .. }
    )
    .then(|| new_block(kind, Vec::new()))
}

/// Recover a media reference token from an image node's `src`. A `src` that isn't a
/// media URL (e.g. an externally-pasted image the model can't represent) yields an
/// empty string — "no media" — so an unmappable image collapses to a blank ref rather
/// than corrupting a neighbour.
pub(crate) fn parse_media_ref(src: &str) -> String {
    ferropress_core::media_token_from_url(src)
        .unwrap_or_default()
        .to_owned()
}

pub(crate) fn new_block(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: Uuid::new_v4().to_string(),
        kind,
        children,
        style: None,
    }
}

// ── attr readers ────────────────────────────────────────────────────────────────────

pub(crate) fn attr_str(node: &DocNode, key: &str) -> String {
    match node.attrs.get(key) {
        Some(JsonAttr::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

/// A paragraph's or heading's `text_align`, when it is one Ferropress keeps
/// ([`TEXT_ALIGNMENTS`]); anything else is the theme's default.
fn text_align(node: &DocNode) -> Option<String> {
    match node.attrs.get(TEXT_ALIGN_ATTR) {
        Some(JsonAttr::Str(a)) if TEXT_ALIGNMENTS.contains(&a.as_str()) => Some(a.clone()),
        _ => None,
    }
}

/// A paragraph's or heading's font size, when it is a size's name; anything else (pasted
/// markup may hold anything) is the theme's own size.
fn font_size(node: &DocNode) -> Option<String> {
    match node.attrs.get(FONT_SIZE_ATTR) {
        Some(JsonAttr::Str(s)) if is_font_size_name(s) => Some(s.clone()),
        _ => None,
    }
}

pub(crate) fn attr_int(node: &DocNode, key: &str) -> Option<i64> {
    match node.attrs.get(key) {
        Some(JsonAttr::Int(i)) => Some(*i),
        _ => None,
    }
}

pub(crate) fn mark_attr_str(mark: &DocMark, key: &str) -> Option<String> {
    match mark.attrs.get(key) {
        Some(JsonAttr::Str(s)) => Some(s.clone()),
        _ => None,
    }
}
