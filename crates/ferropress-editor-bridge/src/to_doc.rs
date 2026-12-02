//! BlockTree → editor `DocNode`: each Ferropress block as the starter-kit node(s)
//! the mapping table in the crate docs names.

use std::collections::BTreeMap;

use ferropress_core::block::{Block, BlockKind, InlineRun};
use rinch_editor_core::serialize::{DocMark, DocNode, JsonAttr};

use super::{SENTINEL_CUSTOM, SENTINEL_EMBED};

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

// ── BlockTree → DocNode ────────────────────────────────────────────────────────────

pub(crate) fn block_to_doc(block: &Block) -> DocNode {
    match &block.kind {
        BlockKind::Paragraph { runs } => branch("paragraph", BTreeMap::new(), runs_to_inline(runs)),

        BlockKind::Heading { level, runs } => {
            let level = i64::from((*level).clamp(1, 6));
            branch(
                "heading",
                attrs1("level", JsonAttr::Int(level)),
                runs_to_inline(runs),
            )
        }

        // A blockquote holds BLOCK content (`block+`), not inline — wrap the runs in a
        // paragraph so it is schema-valid.
        BlockKind::Quote { runs } => branch(
            "blockquote",
            BTreeMap::new(),
            vec![branch("paragraph", BTreeMap::new(), runs_to_inline(runs))],
        ),

        BlockKind::List { ordered } => {
            let mut items: Vec<DocNode> = block
                .children
                .iter()
                .map(|child| branch("list_item", BTreeMap::new(), vec![block_to_doc(child)]))
                .collect();
            if items.is_empty() {
                // `list_item+` requires at least one item.
                items.push(branch(
                    "list_item",
                    BTreeMap::new(),
                    vec![branch("paragraph", BTreeMap::new(), Vec::new())],
                ));
            }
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
            branch(
                "code_block",
                attrs1(
                    "language",
                    JsonAttr::Str(language.clone().unwrap_or_default()),
                ),
                content,
            )
        }

        // `image` is an INLINE atom; wrap it in a paragraph to be a valid `doc` child.
        BlockKind::Image { media, alt } => {
            let mut a = BTreeMap::new();
            a.insert("src".to_owned(), JsonAttr::Str(media_src(media)));
            a.insert("alt".to_owned(), JsonAttr::Str(alt.clone()));
            let image = DocNode {
                node_type: "image".to_owned(),
                attrs: a,
                content: Vec::new(),
                text: None,
                marks: Vec::new(),
            };
            branch("paragraph", BTreeMap::new(), vec![image])
        }

        BlockKind::Embed { provider, url } => sentinel(
            SENTINEL_EMBED,
            &serde_json::json!({ "provider": provider, "url": url }),
        ),

        BlockKind::Custom { plugin, name, data } => sentinel(
            SENTINEL_CUSTOM,
            &serde_json::json!({ "plugin": plugin, "name": name, "data": data }),
        ),
    }
}

pub(crate) fn runs_to_inline(runs: &[InlineRun]) -> Vec<DocNode> {
    runs.iter().filter_map(run_to_text).collect()
}

/// One inline run → a `text` node carrying its marks, or `None` for an empty run (an
/// empty text node is invalid in the editor model).
pub(crate) fn run_to_text(run: &InlineRun) -> Option<DocNode> {
    if run.text.is_empty() {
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
        marks.push(DocMark {
            mark_type: "link".to_owned(),
            attrs: attrs1("href", JsonAttr::Str(href.clone())),
        });
    }
    Some(text_node(run.text.clone(), marks))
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
