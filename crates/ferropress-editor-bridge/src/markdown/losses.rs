//! What a tree's Markdown doesn't carry: the tree compared, block by block, with
//! the tree its Markdown reads back as, and each difference named.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};

use crate::to_doc::simple_mark;
use crate::{SENTINEL_CUSTOM, SENTINEL_EMBED, SENTINEL_FORM, SENTINEL_MORE};

/// One entry per block of `tree` that `read` (what its Markdown reads back as)
/// doesn't match, up to uids and the spelling of marks.
pub(super) fn between(tree: &BlockTree, read: &BlockTree) -> Vec<String> {
    let mut out = Vec::new();
    blocks(&tree.blocks, &read.blocks, "block", "", &mut out);
    out
}

/// How far ahead [`blocks`] looks for where two lists line up again.
const REALIGN: usize = 8;

/// Compare two block lists in order. Blocks are paired by what they are (kind and
/// words, [`alike`]), so a block that left no trace in the Markdown (an empty
/// paragraph) or one that read back as more than one is skipped on its own side,
/// and the blocks after it still line up; a pair that is alike but not the same is
/// a block the Markdown changed.
fn blocks(want: &[Block], got: &[Block], noun: &str, prefix: &str, out: &mut Vec<String>) {
    let (mut i, mut j) = (0, 0);
    while i < want.len() {
        let at = format!("{prefix}{noun} {}", i + 1);
        let Some(other) = got.get(j) else {
            out.push(format!("{at}: {}", describe(&want[i], None)));
            i += 1;
            continue;
        };
        if let BlockKind::Gallery { .. } = want[i].kind {
            // A gallery is written as its images, one by one (`to_doc::block_to_doc`),
            // so it reads back as up to that many image blocks: report it, and step
            // over them on the read side.
            out.push(format!("{at}: {}", describe(&want[i], Some(other))));
            let images = want[i]
                .children
                .iter()
                .filter(|c| matches!(c.kind, BlockKind::Image { .. }))
                .count();
            let read = got[j..]
                .iter()
                .take(images)
                .take_while(|g| matches!(g.kind, BlockKind::Image { .. }))
                .count();
            (i, j) = (i + 1, j + read);
            continue;
        }
        if let BlockKind::Button { .. } = want[i].kind {
            // A button is written as its link alone in a paragraph
            // (`to_doc::block_to_doc`): report it, and step over that paragraph.
            out.push(format!("{at}: {}", describe(&want[i], Some(other))));
            let read = usize::from(matches!(other.kind, BlockKind::Paragraph { .. }));
            (i, j) = (i + 1, j + read);
            continue;
        }
        if let BlockKind::Layout { .. } | BlockKind::Cell { .. } = want[i].kind {
            // A layout is written as its cells' blocks one after another
            // (`to_doc::block_to_doc`): report it, and step over what they read
            // back as.
            out.push(format!("{at}: {}", describe(&want[i], Some(other))));
            let read = written_len(&want[i]).min(got.len() - j);
            (i, j) = (i + 1, j + read);
            continue;
        }
        if same(&want[i], other) {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        if !alike(&want[i], other) {
            // Blocks of `want` with nothing in the Markdown: up to the next one
            // that is alike what was read here.
            if let Some(k) =
                (1..=REALIGN).find(|k| want.get(i + k).is_some_and(|w| alike(w, other)))
            {
                for (n, gone) in want[i..i + k].iter().enumerate() {
                    out.push(format!(
                        "{prefix}{noun} {}: {}",
                        i + n + 1,
                        describe(gone, None)
                    ));
                }
                i += k;
                continue;
            }
            // Blocks read that `want` doesn't have: this block read back as more
            // than one.
            if let Some(k) =
                (1..=REALIGN).find(|k| got.get(j + k).is_some_and(|g| alike(&want[i], g)))
            {
                out.push(format!("{at}: {}", describe(&want[i], None)));
                (i, j) = (i + 1, j + k + 1);
                continue;
            }
        }
        if let (BlockKind::List { .. }, BlockKind::List { .. }) = (&want[i].kind, &other.kind)
            && want[i].kind == other.kind
            && !want[i].children.is_empty()
        {
            // Look inside: name the item, not the whole list.
            blocks(
                &want[i].children,
                &other.children,
                "item",
                &format!("{at} > "),
                out,
            );
        } else {
            out.push(format!("{at}: {}", describe(&want[i], Some(other))));
        }
        (i, j) = (i + 1, j + 1);
    }
    // Blocks read after the last block of `want`: the last block read back as more
    // than one (or, for an empty list, blocks came from nothing).
    if j < got.len() {
        let at = match want.len() {
            0 if prefix.is_empty() => "the whole body".to_owned(),
            0 => prefix.trim_end_matches(" > ").to_owned(),
            n => format!("{prefix}{noun} {n}"),
        };
        if !out.last().is_some_and(|o| o.starts_with(&format!("{at}:"))) {
            out.push(format!(
                "{at}: it reads back from Markdown as more blocks than it is; edit it through \
                 the block JSON"
            ));
        }
    }
}

/// How many top-level blocks `block` is written as on the Markdown path
/// (`to_doc::block_to_doc` without a figure store): a layout or cell the blocks of
/// its cells, a gallery its images, a spacer none, anything else one.
fn written_len(block: &Block) -> usize {
    match block.kind {
        BlockKind::Layout { .. } | BlockKind::Cell { .. } => block
            .children
            .iter()
            .map(|child| match child.kind {
                BlockKind::Cell { .. } => child.children.iter().map(written_len).sum(),
                _ => written_len(child),
            })
            .sum(),
        BlockKind::Gallery { .. } => block
            .children
            .iter()
            .filter(|c| matches!(c.kind, BlockKind::Image { .. }))
            .count(),
        BlockKind::Spacer { .. } => 0,
        _ => 1,
    }
}

/// Whether `b` is plausibly what `a` read back as: the same kind of block (a list
/// the same kind of list) and, for text, the same words.
fn alike(a: &Block, b: &Block) -> bool {
    if kind_name(&a.kind) != kind_name(&b.kind) {
        return false;
    }
    match (&a.kind, &b.kind) {
        (BlockKind::List { ordered: x }, BlockKind::List { ordered: y }) => x == y,
        _ => match (runs_of(&a.kind), runs_of(&b.kind)) {
            (Some(x), Some(y)) => words(x) == words(y),
            _ => true,
        },
    }
}

/// The words of some runs, whatever their marks and spacing.
fn words(runs: &[InlineRun]) -> Vec<&str> {
    runs.iter()
        .flat_map(|r| r.text.split_whitespace())
        .collect()
}

/// What about `want` the Markdown doesn't carry (`got` is what it read back as).
fn describe(want: &Block, got: Option<&Block>) -> String {
    let what = if opens_window(&want.kind) {
        // Named by itself when it is all that is lost, or else after what else is.
        let window =
            "the new-window setting of a link (Markdown links have none: the link is kept)";
        let plain = without_windows(want);
        if got.is_some_and(|g| same(&plain, g)) {
            window.to_owned()
        } else {
            format!("{}, and {window}", lost(&plain, got))
        }
    } else {
        lost(want, got)
    };
    format!("{what}; edit it through the block JSON")
}

/// Whether a link in the block's text opens a new window.
fn opens_window(kind: &BlockKind) -> bool {
    runs_of(kind).is_some_and(|runs| runs.iter().any(|r| r.new_window && r.href.is_some()))
}

/// `block` with every link in its text opening in the same window.
fn without_windows(block: &Block) -> Block {
    let mut block = block.clone();
    if let BlockKind::Paragraph { runs, .. }
    | BlockKind::Heading { runs, .. }
    | BlockKind::Quote { runs } = &mut block.kind
    {
        for run in runs {
            run.new_window = false;
        }
    }
    block
}

/// What else than a link's new window [`describe`] names, without how to edit it.
fn lost(want: &Block, got: Option<&Block>) -> String {
    if !want.children.is_empty()
        && !matches!(
            want.kind,
            BlockKind::List { .. }
                | BlockKind::Gallery { .. }
                | BlockKind::Layout { .. }
                | BlockKind::Cell { .. }
        )
    {
        format!(
            "{} block(s) under a {} (only lists hold blocks)",
            want.children.len(),
            kind_name(&want.kind)
        )
    } else if let Some(mark) = foreign_mark(&want.kind) {
        format!("the `{mark}` formatting (the text is kept)")
    } else if let Some(color) = runs_of(&want.kind)
        .and_then(|runs| runs.iter().find_map(|r| r.color.as_deref()))
        .filter(|c| !ferropress_core::is_text_color(c))
    {
        format!("the colour {color:?}, which is no text colour (the text is kept)")
    } else {
        match (&want.kind, got.map(|b| &b.kind)) {
            (BlockKind::Heading { level, .. }, _) if !(1..=6).contains(level) => {
                format!("heading level {level} (Markdown has levels 1 to 6)")
            }
            (BlockKind::Image { media, .. }, _) if !ferropress_core::is_media_token(media) => {
                format!("an image without a valid media reference (`{media}`)")
            }
            (BlockKind::Image { .. }, _) if !image_extras(want).is_empty() => format!(
                "the image's {} (Markdown has a plain image only)",
                image_extras(want).join(", ")
            ),
            (BlockKind::Gallery { .. }, _) => {
                "a gallery (Markdown has plain images only: its images are written one by \
                 one, without their captions, alignments and links)"
                    .to_owned()
            }
            (BlockKind::Layout { .. } | BlockKind::Cell { .. }, _) => {
                "a layout (Markdown has no columns: its cells' blocks are written one after \
                 another, without the layout)"
                    .to_owned()
            }
            (BlockKind::Spacer { .. }, _) => "a spacer (Markdown has no empty space)".to_owned(),
            (BlockKind::Button { .. }, _) => {
                "a button (Markdown has no buttons: it is written as its link, alone in a \
                 paragraph, without its alignment, new-window setting or style)"
                    .to_owned()
            }
            (BlockKind::List { .. }, _) if want.children.is_empty() => "an empty list".to_owned(),
            (
                BlockKind::Code {
                    language: Some(l), ..
                },
                _,
            ) if l == SENTINEL_EMBED
                || l == SENTINEL_CUSTOM
                || l == SENTINEL_FORM
                || l == SENTINEL_MORE =>
            {
                format!(
                    "a code block in the `{l}` language, which Markdown keeps for embeds, \
                     plugin blocks, forms and the read-more break"
                )
            }
            (BlockKind::Paragraph { runs, .. }, _) if runs.iter().all(|r| r.text.is_empty()) => {
                "an empty paragraph".to_owned()
            }
            (
                BlockKind::Paragraph {
                    align, font_size, ..
                }
                | BlockKind::Heading {
                    align, font_size, ..
                },
                Some(other),
            ) if kind_name(&want.kind) == kind_name(other)
                && (align.is_some() || font_size.is_some()) =>
            {
                let kind = kind_name(&want.kind);
                match (align, font_size) {
                    (Some(align), None) => format!(
                        "the {kind} alignment `{align}` (Markdown has no alignment: the text is \
                         kept)"
                    ),
                    (Some(align), Some(size)) => format!(
                        "the {kind} alignment `{align}` and font size `{size}` (Markdown has \
                         neither: the text is kept)"
                    ),
                    (None, size) => format!(
                        "the {kind} font size `{}` (Markdown has no sizes: the text is kept)",
                        size.as_deref().unwrap_or_default()
                    ),
                }
            }
            (
                BlockKind::Paragraph { .. } | BlockKind::Heading { .. } | BlockKind::Quote { .. },
                Some(other),
            ) if kind_name(&want.kind) == kind_name(other) => {
                "text Markdown can't keep exactly as it is (spaces at the start or end of a \
                 line, for example)"
                    .to_owned()
            }
            _ => "it reads back from Markdown as something else".to_owned(),
        }
    }
}

/// What an image block has that a Markdown image can't say, by name.
fn image_extras(block: &Block) -> Vec<&'static str> {
    let BlockKind::Image {
        caption,
        align,
        href,
        width,
        enlarge,
        ..
    } = &block.kind
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if block.style.is_some() {
        out.push("style");
    }
    if !caption.is_empty() {
        out.push("caption");
    }
    if align.is_some() {
        out.push("alignment");
    }
    if href.is_some() {
        out.push("link");
    }
    if width.is_some() {
        out.push("width");
    }
    if *enlarge {
        out.push("enlarge on click");
    }
    out
}

/// A mark on the block's text that a post can't keep through Markdown.
fn foreign_mark(kind: &BlockKind) -> Option<&str> {
    runs_of(kind)?
        .iter()
        .flat_map(|r| &r.marks)
        .map(String::as_str)
        .find(|m| simple_mark(m).is_none())
}

fn runs_of(kind: &BlockKind) -> Option<&[InlineRun]> {
    match kind {
        BlockKind::Paragraph { runs, .. }
        | BlockKind::Heading { runs, .. }
        | BlockKind::Quote { runs } => Some(runs),
        _ => None,
    }
}

fn kind_name(kind: &BlockKind) -> &'static str {
    match kind {
        BlockKind::Paragraph { .. } => "paragraph",
        BlockKind::Heading { .. } => "heading",
        BlockKind::Image { .. } => "image",
        BlockKind::Gallery { .. } => "gallery",
        BlockKind::Separator {} => "separator",
        BlockKind::More { .. } => "read-more break",
        BlockKind::Layout { .. } => "layout",
        BlockKind::Cell { .. } => "cell",
        BlockKind::Spacer { .. } => "spacer",
        BlockKind::Button { .. } => "button",
        BlockKind::Quote { .. } => "quote",
        BlockKind::List { .. } => "list",
        BlockKind::Code { .. } => "code block",
        BlockKind::Embed { .. } => "embed",
        BlockKind::Custom { .. } => "custom block",
        BlockKind::FormField { .. } => "form field",
        BlockKind::FormSubmit { .. } => "submit button",
        BlockKind::FormEmbed { .. } => "form",
    }
}

/// Whether two blocks hold the same content: uids aside, runs compared as text
/// under marks ([`normal_runs`]), a code block's empty language as none.
fn same(a: &Block, b: &Block) -> bool {
    let kinds = match (&a.kind, &b.kind) {
        (
            BlockKind::Paragraph {
                runs: x,
                align: p,
                font_size: s,
            },
            BlockKind::Paragraph {
                runs: y,
                align: q,
                font_size: t,
            },
        ) => p == q && s == t && normal_runs(x) == normal_runs(y),
        (BlockKind::Quote { runs: x }, BlockKind::Quote { runs: y }) => {
            normal_runs(x) == normal_runs(y)
        }
        (
            BlockKind::Heading {
                level: l,
                runs: x,
                align: p,
                font_size: s,
            },
            BlockKind::Heading {
                level: m,
                runs: y,
                align: q,
                font_size: t,
            },
        ) => l == m && p == q && s == t && normal_runs(x) == normal_runs(y),
        (
            BlockKind::Code {
                language: l,
                source: x,
            },
            BlockKind::Code {
                language: m,
                source: y,
            },
        ) => {
            // A code block in a sentinel language reads back as an embed, or is
            // refused on the way in, whatever it reads back as here.
            x == y
                && l.as_deref().filter(|l| !l.is_empty()) == m.as_deref().filter(|m| !m.is_empty())
                && !matches!(
                    l.as_deref(),
                    Some(SENTINEL_EMBED | SENTINEL_CUSTOM | SENTINEL_FORM | SENTINEL_MORE)
                )
        }
        (x, y) => x == y,
    };
    kinds
        && a.style == b.style
        && a.children.len() == b.children.len()
        && a.children.iter().zip(&b.children).all(|(x, y)| same(x, y))
}

/// A run as what it shows: its text, its marks, its link with whether that opens a
/// new window, and its colour.
type NormalRun = (String, Vec<String>, Option<(String, bool)>, Option<String>);

/// Runs as what they show: each line break a run of its own with no marks (a mark
/// on a line break shows nothing), marks spelled one way and in one order, empty
/// runs gone, and neighbours with the same marks, link and colour joined.
fn normal_runs(runs: &[InlineRun]) -> Vec<NormalRun> {
    let mut out: Vec<NormalRun> = Vec::new();
    for run in runs {
        let mut marks: Vec<String> = run
            .marks
            .iter()
            .map(|m| simple_mark(m).map_or_else(|| m.clone(), str::to_owned))
            .collect();
        marks.sort();
        marks.dedup();
        for (i, piece) in run.text.split('\n').enumerate() {
            if i > 0 {
                push_run(&mut out, "\n", Vec::new(), None, None);
            }
            if !piece.is_empty() {
                push_run(
                    &mut out,
                    piece,
                    marks.clone(),
                    run.href.clone().map(|href| (href, run.new_window)),
                    run.color.clone(),
                );
            }
        }
    }
    out
}

fn push_run(
    out: &mut Vec<NormalRun>,
    text: &str,
    marks: Vec<String>,
    link: Option<(String, bool)>,
    color: Option<String>,
) {
    if let Some(last) = out.last_mut()
        && last.1 == marks
        && last.2 == link
        && last.3 == color
    {
        last.0.push_str(text);
    } else {
        out.push((text.to_owned(), marks, link, color));
    }
}
