//! Round trips and edge cases of the BlockTree ⇄ DocNode mapping.

use std::collections::BTreeMap;

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::{DocNode, JsonAttr};

use super::to_doc::{attrs1, branch, media_src, text_node};
use super::{block_tree_to_doc, doc_to_block_tree};

fn run(text: &str, marks: &[&str], href: Option<&str>) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        href: href.map(str::to_owned),
        new_window: false,
        color: None,
    }
}

fn blk(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: "orig".to_owned(),
        kind,
        children,
        style: None,
    }
}

// ── normalization: zero uids + sort marks so a freshly-uid'd, possibly
//    mark-reordered round trip compares structurally to the original. ──

fn norm_runs(runs: &[InlineRun]) -> Vec<InlineRun> {
    runs.iter()
        .map(|r| {
            let mut marks = r.marks.clone();
            marks.sort();
            InlineRun {
                text: r.text.clone(),
                marks,
                href: r.href.clone(),
                new_window: false,
                color: None,
            }
        })
        .collect()
}

fn norm_block(b: &Block) -> Block {
    let kind = match &b.kind {
        BlockKind::Paragraph { runs, .. } => BlockKind::Paragraph {
            runs: norm_runs(runs),
            align: None,
            font_size: None,
        },
        BlockKind::Heading { level, runs, .. } => BlockKind::Heading {
            level: *level,
            runs: norm_runs(runs),
            align: None,
            font_size: None,
        },
        BlockKind::Quote { runs } => BlockKind::Quote {
            runs: norm_runs(runs),
        },
        other => other.clone(),
    };
    Block {
        uid: String::new(),
        kind,
        children: b.children.iter().map(norm_block).collect(),
        style: b.style.clone(),
    }
}

fn normalize(tree: &BlockTree) -> BlockTree {
    BlockTree {
        schema_version: tree.schema_version,
        blocks: tree.blocks.iter().map(norm_block).collect(),
    }
}

/// The FULL fidelity loop: `BlockTree` → `DocNode` → (real editor)
/// `node_from_doc` → `to_doc` → `DocNode` → `BlockTree`. Proves the bridge emits
/// schema-valid DocNodes AND that content survives a real editor load + save.
fn round_trip(tree: &BlockTree) -> BlockTree {
    let schema = Schema::starter_kit();
    let doc = block_tree_to_doc(tree);
    let node = schema
        .node_from_doc(&doc)
        .expect("bridge output must be schema-valid");
    let doc2 = node.to_doc().expect("editor doc must serialize");
    doc_to_block_tree(&doc2)
}

#[test]
fn round_trips_prose_with_marks_and_link() {
    let tree = BlockTree::from_blocks(vec![
        blk(
            BlockKind::Heading {
                level: 2,
                runs: vec![run("The Sheet", &[], None)],
                align: None,
                font_size: None,
            },
            vec![],
        ),
        blk(
            BlockKind::Paragraph {
                runs: vec![
                    run("plain ", &[], None),
                    run("bold", &["bold"], None),
                    run(" and ", &[], None),
                    run("emphasis", &["italic"], None),
                    run(" then a ", &[], None),
                    run("link", &[], Some("https://example.com")),
                ],
                align: None,
                font_size: None,
            },
            vec![],
        ),
        blk(
            BlockKind::Quote {
                runs: vec![run("Keep the soul. Modernize the press.", &[], None)],
            },
            vec![],
        ),
    ]);
    assert_eq!(normalize(&round_trip(&tree)), normalize(&tree));
}

#[test]
fn round_trips_bullet_and_ordered_lists() {
    let item = |t: &str| {
        blk(
            BlockKind::Paragraph {
                runs: vec![run(t, &[], None)],
                align: None,
                font_size: None,
            },
            vec![],
        )
    };
    let tree = BlockTree::from_blocks(vec![
        blk(
            BlockKind::List { ordered: false },
            vec![item("first"), item("second")],
        ),
        blk(
            BlockKind::List { ordered: true },
            vec![item("one"), item("two")],
        ),
    ]);
    assert_eq!(normalize(&round_trip(&tree)), normalize(&tree));
}

#[test]
fn round_trips_code_block_including_multiline_and_empty() {
    let tree = BlockTree::from_blocks(vec![
        blk(
            BlockKind::Code {
                language: Some("rust".to_owned()),
                source: "fn main() {\n    println!(\"hi\");\n}".to_owned(),
            },
            vec![],
        ),
        blk(
            BlockKind::Code {
                language: None,
                source: "plain code".to_owned(),
            },
            vec![],
        ),
    ]);
    assert_eq!(normalize(&round_trip(&tree)), normalize(&tree));
}

#[test]
fn round_trips_image_via_media_url_scheme() {
    let tree = BlockTree::from_blocks(vec![blk(
        BlockKind::image(
            "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90".to_owned(),
            "a proof on paper".to_owned(),
        ),
        vec![],
    )]);
    assert_eq!(normalize(&round_trip(&tree)), normalize(&tree));
}

#[test]
fn round_trips_embed_and_custom_via_sentinel() {
    let tree = BlockTree::from_blocks(vec![
        blk(
            BlockKind::Embed {
                provider: "youtube".to_owned(),
                url: "https://youtu.be/abc".to_owned(),
            },
            vec![],
        ),
        blk(
            BlockKind::Custom {
                plugin: "callout".to_owned(),
                name: "note".to_owned(),
                data: serde_json::json!({ "tone": "warn", "body": "careful" }),
            },
            vec![],
        ),
    ]);
    assert_eq!(normalize(&round_trip(&tree)), normalize(&tree));
}

#[test]
fn empty_tree_becomes_a_single_empty_paragraph() {
    // `doc` content is `block+`; the editor is never left block-less.
    let out = round_trip(&BlockTree::from_blocks(vec![]));
    assert_eq!(out.blocks.len(), 1);
    assert!(matches!(
        out.blocks[0].kind,
        BlockKind::Paragraph { ref runs, .. } if runs.is_empty()
    ));
}

#[test]
fn bridge_output_is_schema_valid_for_every_kind() {
    // Each kind converts to a DocNode the real schema accepts (no hard error).
    let schema = Schema::starter_kit();
    let kinds = vec![
        BlockKind::Paragraph {
            runs: vec![run("p", &["bold", "italic", "code"], None)],
            align: None,
            font_size: None,
        },
        BlockKind::Heading {
            level: 3,
            runs: vec![run("h", &[], None)],
            align: None,
            font_size: None,
        },
        BlockKind::Quote {
            runs: vec![run("q", &[], None)],
        },
        BlockKind::List { ordered: false },
        BlockKind::Code {
            language: Some("toml".to_owned()),
            source: String::new(),
        },
        BlockKind::image("1".to_owned(), String::new()),
        BlockKind::Embed {
            provider: "x".to_owned(),
            url: "https://x".to_owned(),
        },
        BlockKind::Custom {
            plugin: "p".to_owned(),
            name: "n".to_owned(),
            data: serde_json::json!({}),
        },
    ];
    for kind in kinds {
        let tree = BlockTree::from_blocks(vec![blk(kind, vec![])]);
        let doc = block_tree_to_doc(&tree);
        schema
            .node_from_doc(&doc)
            .expect("every kind must produce a schema-valid doc");
    }
}

#[test]
fn unknown_marks_are_dropped_but_text_survives() {
    // "highlight" is a real editor mark but not in Ferropress's rendered set — it
    // must be dropped (like the renderer does) while the text is preserved.
    let tree = BlockTree::from_blocks(vec![blk(
        BlockKind::Paragraph {
            runs: vec![run("keep me", &["highlight", "bold"], None)],
            align: None,
            font_size: None,
        },
        vec![],
    )]);
    let out = round_trip(&tree);
    let BlockKind::Paragraph { runs, .. } = &out.blocks[0].kind else {
        panic!("expected a paragraph");
    };
    assert_eq!(runs[0].text, "keep me");
    assert!(runs[0].marks.contains(&"bold".to_owned()));
    assert!(!runs[0].marks.iter().any(|m| m == "highlight"));
}

#[test]
fn markup_in_text_is_preserved_verbatim_never_interpreted() {
    // The bridge moves DATA, never HTML — a script-looking string stays literal
    // text on both sides (escaping is the renderer's job, proven in that crate).
    let payload = "<script>alert('x')</script> & <b>not bold</b>";
    let tree = BlockTree::from_blocks(vec![blk(
        BlockKind::Paragraph {
            runs: vec![run(payload, &[], None)],
            align: None,
            font_size: None,
        },
        vec![],
    )]);
    let out = round_trip(&tree);
    let BlockKind::Paragraph { runs, .. } = &out.blocks[0].kind else {
        panic!("expected a paragraph");
    };
    assert_eq!(runs[0].text, payload);
    assert!(runs[0].marks.is_empty());
}

#[test]
fn hard_break_degrades_to_a_separator_not_a_word_merge() {
    // Shift+Enter yields a `hard_break` inline atom between two text runs. Dropping
    // it silently would merge the words ("Hello"+"World" → "HelloWorld"); it must
    // degrade to a newline run so the words stay separated.
    let hard_break = DocNode {
        node_type: "hard_break".to_owned(),
        attrs: BTreeMap::new(),
        content: Vec::new(),
        text: None,
        marks: Vec::new(),
    };
    let para = branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            text_node("Hello".to_owned(), Vec::new()),
            hard_break,
            text_node("World".to_owned(), Vec::new()),
        ],
    );
    let doc = branch("doc", BTreeMap::new(), vec![para]);
    let tree = doc_to_block_tree(&doc);
    let BlockKind::Paragraph { runs, .. } = &tree.blocks[0].kind else {
        panic!("expected a paragraph");
    };
    let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(joined, "Hello\nWorld");
    assert!(!joined.contains("HelloWorld"), "the words must not merge");
}

// ── inline-image splitting: a rinch `image` is an inline atom, but a Ferropress
//    `Image` is a top-level block. The toolbar's insert-at-caret drops an image
//    inline; on save the paragraph must SPLIT so no image is lost. Tokens are
//    hex/uuid so `is_media_token` accepts them (else `parse_media_ref` blanks). ──

/// An inline `image` DocNode carrying `media_url(token)` as its `src` (exactly what
/// `block_to_doc` emits and the editor round-trips) plus `alt`.
fn image_node(token: &str, alt: &str) -> DocNode {
    let mut attrs = BTreeMap::new();
    attrs.insert("src".to_owned(), JsonAttr::Str(media_src(token)));
    attrs.insert("alt".to_owned(), JsonAttr::Str(alt.to_owned()));
    DocNode {
        node_type: "image".to_owned(),
        attrs,
        content: Vec::new(),
        text: None,
        marks: Vec::new(),
    }
}

fn doc_of(nodes: Vec<DocNode>) -> DocNode {
    branch("doc", BTreeMap::new(), nodes)
}

#[test]
fn inline_image_mixed_with_text_splits_into_blocks() {
    // Writing a paragraph then inserting an image yields `paragraph > [text, image,
    // text]`. The OLD bridge only recognised a LONE-image paragraph, so this dropped
    // the image; now it splits into prose / Image / prose and nothing is lost.
    let para = branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            text_node("Before ".to_owned(), Vec::new()),
            image_node("018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90", "a proof on paper"),
            text_node(" after".to_owned(), Vec::new()),
        ],
    );
    let tree = doc_to_block_tree(&doc_of(vec![para]));
    assert_eq!(tree.blocks.len(), 3);
    assert!(matches!(
        &tree.blocks[0].kind,
        BlockKind::Paragraph { runs, .. } if runs.len() == 1 && runs[0].text == "Before "
    ));
    let BlockKind::Image { media, alt, .. } = &tree.blocks[1].kind else {
        panic!(
            "middle block must be an Image, got {:?}",
            tree.blocks[1].kind
        );
    };
    assert_eq!(media, "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90");
    assert_eq!(alt, "a proof on paper");
    assert!(matches!(
        &tree.blocks[2].kind,
        BlockKind::Paragraph { runs, .. } if runs.len() == 1 && runs[0].text == " after"
    ));
}

#[test]
fn image_at_paragraph_edges_splits_cleanly() {
    // Leading image: `[image, text]` → Image, Paragraph.
    let lead = doc_of(vec![branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            image_node("cafe", ""),
            text_node("caption".to_owned(), Vec::new()),
        ],
    )]);
    let t = doc_to_block_tree(&lead);
    assert_eq!(t.blocks.len(), 2);
    assert!(matches!(t.blocks[0].kind, BlockKind::Image { .. }));
    assert!(matches!(
        &t.blocks[1].kind,
        BlockKind::Paragraph { runs, .. } if runs[0].text == "caption"
    ));

    // Trailing image: `[text, image]` → Paragraph, Image.
    let trail = doc_of(vec![branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            text_node("caption".to_owned(), Vec::new()),
            image_node("cafe", ""),
        ],
    )]);
    let t = doc_to_block_tree(&trail);
    assert_eq!(t.blocks.len(), 2);
    assert!(matches!(
        &t.blocks[0].kind,
        BlockKind::Paragraph { runs, .. } if runs[0].text == "caption"
    ));
    assert!(matches!(t.blocks[1].kind, BlockKind::Image { .. }));
}

#[test]
fn two_inline_images_each_become_their_own_block() {
    let para = branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            text_node("a".to_owned(), Vec::new()),
            image_node("cafe", "one"),
            text_node("b".to_owned(), Vec::new()),
            image_node("beef", "two"),
        ],
    );
    let tree = doc_to_block_tree(&doc_of(vec![para]));
    assert_eq!(tree.blocks.len(), 4);
    let tokens: Vec<&str> = tree
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Image { media, .. } => Some(media.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(tokens, vec!["cafe", "beef"]);
    assert!(matches!(tree.blocks[0].kind, BlockKind::Paragraph { .. }));
    assert!(matches!(tree.blocks[2].kind, BlockKind::Paragraph { .. }));
}

#[test]
fn lone_image_paragraph_still_maps_to_a_single_image_block() {
    // The pre-existing lone-image path (an image alone in a paragraph, as
    // `block_to_doc` emits) must keep mapping 1:1 after the split refactor.
    let para = branch(
        "paragraph",
        BTreeMap::new(),
        vec![image_node("cafe", "solo")],
    );
    let tree = doc_to_block_tree(&doc_of(vec![para]));
    assert_eq!(tree.blocks.len(), 1);
    let BlockKind::Image { media, alt, .. } = &tree.blocks[0].kind else {
        panic!("expected a single Image block");
    };
    assert_eq!(media, "cafe");
    assert_eq!(alt, "solo");
}

#[test]
fn whitespace_only_prose_around_an_image_is_dropped() {
    // A lone image formerly tolerated surrounding whitespace (dropping it); the split
    // keeps that — whitespace-only segments must not become blank paragraphs.
    let para = branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            text_node("  ".to_owned(), Vec::new()),
            image_node("cafe", ""),
            text_node("   ".to_owned(), Vec::new()),
        ],
    );
    let tree = doc_to_block_tree(&doc_of(vec![para]));
    assert_eq!(
        tree.blocks.len(),
        1,
        "only the Image survives; no blank paragraphs"
    );
    assert!(matches!(tree.blocks[0].kind, BlockKind::Image { .. }));
}

#[test]
fn inline_image_in_a_heading_splits_out_too() {
    // The caret can sit in a heading when the image button is clicked; the same split
    // applies so the image survives as its own block after the heading text.
    let heading = branch(
        "heading",
        attrs1("level", JsonAttr::Int(2)),
        vec![
            text_node("Title".to_owned(), Vec::new()),
            image_node("cafe", ""),
        ],
    );
    let tree = doc_to_block_tree(&doc_of(vec![heading]));
    assert_eq!(tree.blocks.len(), 2);
    let BlockKind::Heading { level, runs, .. } = &tree.blocks[0].kind else {
        panic!("expected a heading");
    };
    assert_eq!(*level, 2);
    assert_eq!(runs[0].text, "Title");
    assert!(matches!(tree.blocks[1].kind, BlockKind::Image { .. }));
}

#[test]
fn inline_image_in_a_blockquote_splits_out_too() {
    // A blockquote is block-content in the editor; inserting an image inside yields
    // `blockquote > paragraph > [text, image, text]`. `Quote` holds only flat runs, so
    // the image is lifted OUT into its own Image block (splitting the quote around it)
    // rather than being flattened away — the case the review caught.
    let quote = branch(
        "blockquote",
        BTreeMap::new(),
        vec![branch(
            "paragraph",
            BTreeMap::new(),
            vec![
                text_node("look ".to_owned(), Vec::new()),
                image_node("cafe", "q"),
                text_node(" here".to_owned(), Vec::new()),
            ],
        )],
    );
    let tree = doc_to_block_tree(&doc_of(vec![quote]));
    assert_eq!(tree.blocks.len(), 3);
    assert!(matches!(
        &tree.blocks[0].kind,
        BlockKind::Quote { runs } if runs[0].text == "look "
    ));
    let BlockKind::Image { media, alt, .. } = &tree.blocks[1].kind else {
        panic!("expected an Image block between the quote fragments");
    };
    assert_eq!(media, "cafe");
    assert_eq!(alt, "q");
    assert!(matches!(
        &tree.blocks[2].kind,
        BlockKind::Quote { runs } if runs[0].text == " here"
    ));
}

#[test]
fn inline_image_in_a_blockquote_survives_the_real_editor_round_trip() {
    // Same fidelity gate as the paragraph case, through the REAL schema: the editor
    // accepts an inline image in a blockquote and the split recovers it on save.
    let schema = Schema::starter_kit();
    let doc = doc_of(vec![branch(
        "blockquote",
        BTreeMap::new(),
        vec![branch(
            "paragraph",
            BTreeMap::new(),
            vec![
                text_node("look ".to_owned(), Vec::new()),
                image_node("018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90", "a proof"),
                text_node(" here".to_owned(), Vec::new()),
            ],
        )],
    )]);
    let node = schema
        .node_from_doc(&doc)
        .expect("editor must accept an inline image inside a blockquote");
    let doc2 = node.to_doc().expect("editor doc must serialize");
    let tree = doc_to_block_tree(&doc2);
    let img_count = tree
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Image { .. }))
        .count();
    assert_eq!(
        img_count, 1,
        "the blockquote image must survive as one Image block"
    );
}

#[test]
fn inline_image_survives_the_real_editor_round_trip() {
    // Against the REAL schema: (a) the editor accepts an inline image mixed with text
    // and (b) our split recovers it from the serialized `DocNode`. Same fidelity gate
    // as `round_trip`, but starting from the mixed shape the toolbar produces.
    let schema = Schema::starter_kit();
    let doc = doc_of(vec![branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            text_node("look ".to_owned(), Vec::new()),
            image_node("018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90", "a proof"),
            text_node(" here".to_owned(), Vec::new()),
        ],
    )]);
    let node = schema
        .node_from_doc(&doc)
        .expect("editor must accept an inline image inside a paragraph");
    let doc2 = node.to_doc().expect("editor doc must serialize");
    let tree = doc_to_block_tree(&doc2);
    let imgs: Vec<(String, String)> = tree
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Image { media, alt, .. } => Some((media.clone(), alt.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        imgs,
        vec![(
            "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90".to_owned(),
            "a proof".to_owned()
        )]
    );
    // The surrounding words are preserved on both sides (order via the block run).
    let prose: String = tree
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Paragraph { runs, .. } => {
                Some(runs.iter().map(|r| r.text.clone()).collect::<String>())
            }
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|");
    assert_eq!(prose, "look | here");
}

#[test]
fn split_is_stable_image_gets_its_own_paragraph_on_reload() {
    // After save #1 the mixed paragraph becomes [Para, Image, Para]. Loading that back
    // (`block_to_doc` wraps each Image in its own paragraph) and saving again must
    // yield the IDENTICAL tree — the split converges, it doesn't churn every save.
    let mixed = doc_of(vec![branch(
        "paragraph",
        BTreeMap::new(),
        vec![
            text_node("Before ".to_owned(), Vec::new()),
            image_node("cafe", "x"),
            text_node(" after".to_owned(), Vec::new()),
        ],
    )]);
    let first = doc_to_block_tree(&mixed);
    // Loading + re-saving through the REAL editor is stable (structurally identical).
    assert_eq!(normalize(&round_trip(&first)), normalize(&first));
    // And on load the image is its own lone-image paragraph, not inline any more.
    let reloaded = block_tree_to_doc(&first);
    assert_eq!(reloaded.content.len(), 3);
    assert!(reloaded.content.iter().any(|n| {
        n.node_type == "paragraph" && n.content.len() == 1 && n.content[0].node_type == "image"
    }));
}
