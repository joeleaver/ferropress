//! BlockTree → editor `DocNode`: each Ferropress block as the starter-kit node(s)
//! the mapping table in the crate docs names.

use std::collections::BTreeMap;

use ferropress_core::block::{Block, BlockKind, InlineRun};
use rinch_editor_core::serialize::{DocMark, DocNode, JsonAttr};

use crate::color::mark_color;

use super::{
    FONT_SIZE_ATTR, SENTINEL_CUSTOM, SENTINEL_EMBED, SENTINEL_FORM, SENTINEL_MORE, TEXT_ALIGN_ATTR,
};
use crate::figures::Figures;

// ── DocNode constructors ──────────────────────────────────────────────────────────

pub(crate) fn branch(
    node_type: &str,
    attrs: BTreeMap<String, JsonAttr>,
    content: Vec<DocNode>,
) -> DocNode {
    DocNode {
        node_type: node_type.to_owned(),
        attrs,
        content,
        text: None,
        marks: Vec::new(),
    }
}

pub(crate) fn text_node(text: String, marks: Vec<DocMark>) -> DocNode {
    DocNode {
        node_type: "text".to_owned(),
        attrs: BTreeMap::new(),
        content: Vec::new(),
        text: Some(text),
        marks,
    }
}

pub(crate) fn attrs1(key: &str, value: JsonAttr) -> BTreeMap<String, JsonAttr> {
    let mut m = BTreeMap::new();
    m.insert(key.to_owned(), value);
    m
}

/// `attrs` with a paragraph's or heading's `align` as the editor's `text_align` and its
/// `font_size` as [`FONT_SIZE_ATTR`], when it has them (unset is the theme's default in
/// both).
fn with_text_look(
    mut attrs: BTreeMap<String, JsonAttr>,
    align: &Option<String>,
    font_size: &Option<String>,
) -> BTreeMap<String, JsonAttr> {
    if let Some(align) = align {
        attrs.insert(TEXT_ALIGN_ATTR.to_owned(), JsonAttr::Str(align.clone()));
    }
    if let Some(size) = font_size {
        attrs.insert(FONT_SIZE_ATTR.to_owned(), JsonAttr::Str(size.clone()));
    }
    attrs
}

// ── BlockTree → DocNode ────────────────────────────────────────────────────────────

/// `block` as the editor node(s) that stand for it.
///
/// With `figures` (the admin editor), an `Image`, `Gallery`, `Layout`, `Spacer`, `Button`
/// or `More` becomes a figure `embed` whose block `figures` holds (see [`crate::figures`]).
/// Without (the Markdown path), an image is the inline `image` atom in a paragraph
/// of its own, keeping its width, a gallery is its images, one such paragraph each,
/// a layout is its cells' blocks one after another, a spacer is nothing, a
/// button is its link alone in a paragraph, and a read-more break a code block in the
/// `fp:more` language holding its link text; what that can't carry (a caption, an
/// alignment, a link, the gallery or layout itself, the space, the button) is left out,
/// and the Markdown reports it (`markdown_omits`).
pub(crate) fn block_to_doc(block: &Block, mut figures: Option<&mut Figures>) -> Vec<DocNode> {
    let editor = figures.is_some();
    if let Some(figures) = figures.as_deref_mut()
        && let Some(embed) = figures.embed_for(block)
    {
        return vec![embed];
    }
    let node = match &block.kind {
        BlockKind::Paragraph {
            runs,
            align,
            font_size,
        } => branch(
            "paragraph",
            with_text_look(BTreeMap::new(), align, font_size),
            runs_to_inline(runs, editor),
        ),

        BlockKind::Heading {
            level,
            runs,
            align,
            font_size,
        } => {
            let level = i64::from((*level).clamp(1, 6));
            branch(
                "heading",
                with_text_look(attrs1("level", JsonAttr::Int(level)), align, font_size),
                runs_to_inline(runs, editor),
            )
        }

        // A blockquote holds BLOCK content (`block+`), not inline — wrap the runs in a
        // paragraph so it is schema-valid.
        BlockKind::Quote { runs } => branch(
            "blockquote",
            BTreeMap::new(),
            vec![branch(
                "paragraph",
                BTreeMap::new(),
                runs_to_inline(runs, editor),
            )],
        ),

        BlockKind::List { ordered } => {
            let items = list_items(&block.children, figures);
            let ty = if *ordered {
                "ordered_list"
            } else {
                "bullet_list"
            };
            branch(ty, BTreeMap::new(), items)
        }

        BlockKind::Code { language, source } => {
            let content = if source.is_empty() {
                Vec::new()
            } else {
                vec![text_node(source.clone(), Vec::new())]
            };
            // No language is no `language` attribute, as the editor's ``` shortcut
            // and its Markdown reader make one: rinch's document keeps an attribute
            // set to its default ("") apart from an unset one, so writing "" would
            // make the same code block two different documents.
            let attrs = match language.as_deref() {
                Some(l) if !l.is_empty() => attrs1("language", JsonAttr::Str(l.to_owned())),
                _ => BTreeMap::new(),
            };
            branch("code_block", attrs, content)
        }

        // `image` is an INLINE atom; wrap it in a paragraph to be a valid `doc` child.
        BlockKind::Image {
            media, alt, width, ..
        } => image_paragraph(media, alt, *width),

        BlockKind::Gallery { .. } => {
            return block
                .children
                .iter()
                .filter_map(|child| match &child.kind {
                    BlockKind::Image {
                        media, alt, width, ..
                    } => Some(image_paragraph(media, alt, *width)),
                    _ => None,
                })
                .collect();
        }

        BlockKind::Separator {} => branch("horizontal_rule", BTreeMap::new(), Vec::new()),

        // The Markdown path (a figure store took it above): a fence in its own language,
        // holding the link text.
        BlockKind::More { text } => {
            let content = text
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| vec![text_node(t.to_owned(), Vec::new())])
                .unwrap_or_default();
            branch(
                "code_block",
                attrs1("language", JsonAttr::Str(SENTINEL_MORE.to_owned())),
                content,
            )
        }

        // The Markdown path (a figure store took them above): a layout is its cells'
        // blocks in order, a cell its blocks (a stray block straight in a layout is
        // itself), and a spacer leaves nothing.
        BlockKind::Layout { .. } | BlockKind::Cell { .. } => {
            let mut out = Vec::new();
            for child in &block.children {
                let blocks: &[Block] = match child.kind {
                    BlockKind::Cell { .. } if matches!(block.kind, BlockKind::Layout { .. }) => {
                        &child.children
                    }
                    _ => std::slice::from_ref(child),
                };
                for b in blocks {
                    out.extend(block_to_doc(b, figures.as_deref_mut()));
                }
            }
            return out;
        }

        BlockKind::Spacer { .. } => return Vec::new(),

        // The Markdown path (a figure store took it above): its link, alone in a
        // paragraph.
        BlockKind::Button { label, href, .. } => branch(
            "paragraph",
            BTreeMap::new(),
            runs_to_inline(
                &[InlineRun {
                    text: label.clone(),
                    marks: Vec::new(),
                    href: Some(href.clone()),
                    new_window: false,
                    color: None,
                }],
                editor,
            ),
        ),

        BlockKind::Embed { provider, url } => sentinel(
            SENTINEL_EMBED,
            &serde_json::json!({ "provider": provider, "url": url }),
        ),

        BlockKind::Custom { plugin, name, data } => sentinel(
            SENTINEL_CUSTOM,
            &serde_json::json!({ "plugin": plugin, "name": name, "data": data }),
        ),

        // Parked whole, so a post's form embed survives the editor; a form body's own
        // fields have no editor node here (the form editor maps them itself).
        BlockKind::FormEmbed { .. }
        | BlockKind::FormField { .. }
        | BlockKind::FormSubmit { .. } => sentinel(
            SENTINEL_FORM,
            &serde_json::to_value(&block.kind).unwrap_or(serde_json::Value::Null),
        ),
    };
    vec![node]
}

/// An inline `image` atom for a media token, in a paragraph of its own. Its
/// `width` (rinch's own attribute: the width it is shown at) when it has one.
fn image_paragraph(media: &str, alt: &str, width: Option<u32>) -> DocNode {
    let mut a = BTreeMap::new();
    a.insert("src".to_owned(), JsonAttr::Str(media_src(media)));
    a.insert("alt".to_owned(), JsonAttr::Str(alt.to_owned()));
    if let Some(width) = width {
        a.insert("width".to_owned(), JsonAttr::Int(i64::from(width)));
    }
    let image = DocNode {
        node_type: "image".to_owned(),
        attrs: a,
        content: Vec::new(),
        text: None,
        marks: Vec::new(),
    };
    branch("paragraph", BTreeMap::new(), vec![image])
}

/// A list's children as `list_item`s. A Ferropress list holds one block per item,
/// and a nested list is a `List` child: it nests under the item before it when that
/// item holds a single non-list block with content (`list_item > paragraph,
/// bullet_list`, which [`crate::from_doc`] reads back as those same two children), and
/// otherwise takes an item of its own. (Under an empty paragraph it would not: Markdown
/// reads a bare marker with a list below it as an item holding only the list.)
fn list_items(children: &[Block], mut figures: Option<&mut Figures>) -> Vec<DocNode> {
    let mut items: Vec<DocNode> = Vec::new();
    for child in children {
        for node in block_to_doc(child, figures.as_deref_mut()) {
            if matches!(child.kind, BlockKind::List { .. })
                && let Some(previous) = items.last_mut()
                && let [only] = previous.content.as_slice()
                && !matches!(only.node_type.as_str(), "bullet_list" | "ordered_list")
                && !(only.node_type == "paragraph" && only.content.is_empty())
            {
                previous.content.push(node);
                continue;
            }
            items.push(branch("list_item", BTreeMap::new(), vec![node]));
        }
    }
    if items.is_empty() {
        // `list_item+` requires at least one item.
        items.push(branch(
            "list_item",
            BTreeMap::new(),
            vec![branch("paragraph", BTreeMap::new(), Vec::new())],
        ));
    }
    items
}

/// Inline runs as the editor's inline content. A newline in a run is a line break
/// (`hard_break`), which is what [`crate::from_doc`] reads a `hard_break` back as.
pub(crate) fn runs_to_inline(runs: &[InlineRun], editor: bool) -> Vec<DocNode> {
    let mut out = Vec::new();
    for run in runs {
        for (i, piece) in run.text.split('\n').enumerate() {
            if i > 0 {
                out.push(branch("hard_break", BTreeMap::new(), Vec::new()));
            }
            out.extend(run_to_text(run, piece, editor));
        }
    }
    out
}

/// `text` (a piece of `run` with no newline) as a `text` node carrying the run's
/// marks and colour (in the admin editor's form when `editor`: [`crate::color`]), or
/// `None` when it's empty (an empty text node is invalid in the editor model).
fn run_to_text(run: &InlineRun, text: &str, editor: bool) -> Option<DocNode> {
    if text.is_empty() {
        return None;
    }
    let mut marks = Vec::new();
    for m in &run.marks {
        if let Some(canonical) = simple_mark(m) {
            marks.push(DocMark {
                mark_type: canonical.to_owned(),
                attrs: BTreeMap::new(),
            });
        }
    }
    if let Some(href) = &run.href {
        let mut attrs = attrs1("href", JsonAttr::Str(href.clone()));
        if run.new_window {
            attrs.insert("target".to_owned(), JsonAttr::Str("_blank".to_owned()));
        }
        marks.push(DocMark {
            mark_type: "link".to_owned(),
            attrs,
        });
    }
    if let Some(color) = run.color.as_deref().and_then(|c| mark_color(c, editor)) {
        marks.push(DocMark {
            mark_type: "text_color".to_owned(),
            attrs: attrs1("color", JsonAttr::Str(color)),
        });
    }
    Some(text_node(text.to_owned(), marks))
}

/// A Ferropress mark string → the editor's canonical mark-type name, for the marks
/// BOTH the editor and the public renderer support. Aliases the renderer accepts are
/// folded in; everything else returns `None` (dropped, exactly as `render_runs` drops
/// unknown marks).
pub(crate) fn simple_mark(name: &str) -> Option<&'static str> {
    match name {
        "bold" | "strong" => Some("bold"),
        "italic" | "em" => Some("italic"),
        "underline" => Some("underline"),
        "strike" | "strikethrough" => Some("strike"),
        "code" => Some("code"),
        _ => None,
    }
}

pub(crate) fn media_src(media: &str) -> String {
    ferropress_core::media_url(media)
}

/// Park a non-prose block's JSON in a `code_block` under a reserved `language`
/// sentinel, to be revived verbatim by [`code_or_revived`].
pub(crate) fn sentinel(tag: &str, payload: &serde_json::Value) -> DocNode {
    let text = serde_json::to_string(payload).unwrap_or_default();
    let content = if text.is_empty() {
        Vec::new()
    } else {
        vec![text_node(text, Vec::new())]
    };
    branch(
        "code_block",
        attrs1("language", JsonAttr::Str(tag.to_owned())),
        content,
    )
}
