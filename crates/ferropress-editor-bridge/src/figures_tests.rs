//! The admin editor's path: figures (images, galleries) as `embed` atoms held in a
//! [`Figures`] store, separators as rules, and line breaks — each through rinch's
//! real schema (`node_from_doc` → `to_doc`), as the admin loads and saves a post.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use std::collections::BTreeMap;

use rinch_editor_core::Schema;
use rinch_editor_core::serialize::{DocNode, JsonAttr};

use crate::figures::{FIGURE_KIND_ATTR, FIGURE_REF_ATTR, Figures};
use crate::to_doc::branch;
use crate::{
    BridgeError, block_tree_json_to_node, block_tree_to_editor_doc, editor_doc_to_block_tree,
    node_to_block_tree_json,
};

const MEDIA: &str = "0f8c1c9a-1111-4222-8333-444455556666";

fn run(text: &str, marks: &[&str], href: Option<&str>) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: marks.iter().map(|m| (*m).to_owned()).collect(),
        href: href.map(str::to_owned),
    }
}

fn blk(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: String::new(),
        kind,
        children,
    }
}

fn figure() -> BlockKind {
    BlockKind::Image {
        media: MEDIA.to_owned(),
        alt: "A view".to_owned(),
        caption: vec![
            run("Taken ", &[], None),
            run("here", &["italic"], Some("https://example.com/")),
            run("\nsecond line", &[], None),
        ],
        align: Some("wide".to_owned()),
        href: Some("https://example.com/full.jpg".to_owned()),
        width: Some(640),
    }
}

fn gallery() -> Block {
    let mut second = BlockKind::image(MEDIA, "two");
    if let BlockKind::Image { caption, href, .. } = &mut second {
        *caption = vec![run("The second", &[], None)];
        *href = Some("/about/".to_owned());
    }
    blk(
        BlockKind::Gallery { columns: Some(3) },
        vec![
            blk(BlockKind::image(MEDIA, "one"), vec![]),
            blk(second, vec![]),
        ],
    )
}

/// Runs as they show: each line break a run of its own with no marks (the editor's
/// `hard_break` carries none, and a mark on a break shows nothing), neighbours with
/// the same marks and link joined.
fn shown(runs: &[InlineRun]) -> Vec<InlineRun> {
    let mut out: Vec<InlineRun> = Vec::new();
    for r in runs {
        for (i, piece) in r.text.split('\n').enumerate() {
            let pieces = if i > 0 {
                vec![
                    ("\n", Vec::new(), None),
                    (piece, r.marks.clone(), r.href.clone()),
                ]
            } else {
                vec![(piece, r.marks.clone(), r.href.clone())]
            };
            for (text, marks, href) in pieces {
                if text.is_empty() {
                    continue;
                }
                match out.last_mut() {
                    Some(last) if last.marks == marks && last.href == href => {
                        last.text.push_str(text);
                    }
                    _ => out.push(InlineRun {
                        text: text.to_owned(),
                        marks,
                        href,
                    }),
                }
            }
        }
    }
    out
}

/// Uids blanked and runs as they show, so a saved tree (fresh uids) compares with
/// the original.
fn no_uids(blocks: &[Block]) -> Vec<Block> {
    blocks
        .iter()
        .map(|b| Block {
            uid: String::new(),
            kind: match &b.kind {
                BlockKind::Paragraph { runs } => BlockKind::Paragraph { runs: shown(runs) },
                BlockKind::Heading { level, runs } => BlockKind::Heading {
                    level: *level,
                    runs: shown(runs),
                },
                BlockKind::Quote { runs } => BlockKind::Quote { runs: shown(runs) },
                other => other.clone(),
            },
            children: no_uids(&b.children),
        })
        .collect()
}

/// Load `tree` into rinch's schema the way the admin does, and save it back.
fn through_the_editor(tree: &BlockTree) -> BlockTree {
    let mut figures = Figures::new();
    let node = block_tree_json_to_node(
        &Schema::starter_kit(),
        &tree.to_json_value().unwrap(),
        &mut figures,
    )
    .expect("the editor takes the document");
    let saved = node_to_block_tree_json(&node, &figures).expect("saves");
    BlockTree::from_json_value(saved).unwrap()
}

#[test]
fn figures_galleries_separators_and_line_breaks_survive_the_editor_exactly() {
    let tree = BlockTree::from_blocks(vec![
        blk(
            BlockKind::Paragraph {
                runs: vec![run("one\ntwo", &["bold"], None)],
            },
            vec![],
        ),
        blk(figure(), vec![]),
        blk(BlockKind::Separator {}, vec![]),
        gallery(),
        blk(
            BlockKind::Heading {
                level: 2,
                runs: vec![run("a\nb", &[], None)],
            },
            vec![],
        ),
        blk(
            BlockKind::Quote {
                runs: vec![run("q\nr", &[], None)],
            },
            vec![],
        ),
        blk(
            BlockKind::List { ordered: false },
            vec![blk(figure(), vec![])],
        ),
    ]);
    let saved = through_the_editor(&tree);
    assert_eq!(no_uids(&saved.blocks), no_uids(&tree.blocks));
}

#[test]
fn a_figure_is_one_embed_atom_naming_its_kind_and_key() {
    let mut figures = Figures::new();
    let tree = BlockTree::from_blocks(vec![blk(figure(), vec![]), gallery()]);
    let doc = block_tree_to_editor_doc(&tree, &mut figures);
    let kinds: Vec<_> = doc
        .content
        .iter()
        .map(|n| (n.node_type.as_str(), n.attrs.get(FIGURE_KIND_ATTR).cloned()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("embed", Some(JsonAttr::Str("image".to_owned()))),
            ("embed", Some(JsonAttr::Str("gallery".to_owned()))),
        ]
    );
    assert_eq!(figures.len(), 2);
}

#[test]
fn an_edit_is_a_new_key_and_the_old_key_still_reads_the_old_figure() {
    // What undo relies on: the node view holds the edited block under a new key and
    // points the atom at it; undo puts the old key back, which must still resolve.
    let mut figures = Figures::new();
    let doc = block_tree_to_editor_doc(
        &BlockTree::from_blocks(vec![blk(figure(), vec![])]),
        &mut figures,
    );
    let JsonAttr::Str(old_key) = doc.content[0].attrs[FIGURE_REF_ATTR].clone() else {
        panic!("no key");
    };
    let mut edited = figures.get(&old_key).unwrap().clone();
    if let BlockKind::Image { align, .. } = &mut edited.kind {
        *align = Some("left".to_owned());
    }
    let new_key = figures.hold(edited).unwrap();
    assert_ne!(new_key, old_key);

    let with = |key: &str| {
        let mut d = doc.clone();
        d.content[0]
            .attrs
            .insert(FIGURE_REF_ATTR.to_owned(), JsonAttr::Str(key.to_owned()));
        editor_doc_to_block_tree(&d, &figures).unwrap()
    };
    let align = |t: BlockTree| match &t.blocks[0].kind {
        BlockKind::Image { align, .. } => align.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(align(with(&new_key)).as_deref(), Some("left"));
    assert_eq!(align(with(&old_key)).as_deref(), Some("wide"));
}

#[test]
fn the_same_figure_twice_saves_two_blocks_with_their_own_uids() {
    let mut figures = Figures::new();
    let mut doc = block_tree_to_editor_doc(&BlockTree::from_blocks(vec![gallery()]), &mut figures);
    let copy: DocNode = doc.content[0].clone();
    doc.content.push(copy);
    let tree = editor_doc_to_block_tree(&doc, &figures).unwrap();
    assert_eq!(tree.blocks.len(), 2);
    let mut uids: Vec<&str> = tree
        .blocks
        .iter()
        .flat_map(|b| std::iter::once(b).chain(&b.children))
        .map(|b| b.uid.as_str())
        .collect();
    let n = uids.len();
    uids.sort_unstable();
    uids.dedup();
    assert_eq!(uids.len(), n, "uids repeat");
}

#[test]
fn a_figure_the_store_doesnt_hold_refuses_the_save_rather_than_dropping_it() {
    let mut figures = Figures::new();
    let mut doc = block_tree_to_editor_doc(
        &BlockTree::from_blocks(vec![
            blk(figure(), vec![]),
            blk(
                BlockKind::Paragraph {
                    runs: vec![run("kept", &[], None)],
                },
                vec![],
            ),
        ]),
        &mut figures,
    );
    doc.content[0].attrs.insert(
        FIGURE_REF_ATTR.to_owned(),
        JsonAttr::Str("from-another-tab".to_owned()),
    );
    let err = editor_doc_to_block_tree(&doc, &figures).unwrap_err();
    assert!(matches!(err, BridgeError::MissingFigures(1)), "{err:?}");
    assert!(err.to_string().contains("saving would lose it"), "{err}");
    // Through the admin's save helper too, never a tree without the figure.
    let node = Schema::starter_kit().node_from_doc(&doc).unwrap();
    assert!(node_to_block_tree_json(&node, &figures).is_err());
}

#[test]
fn only_figures_are_held() {
    let mut figures = Figures::new();
    assert!(figures.hold(blk(BlockKind::Separator {}, vec![])).is_none());
    assert!(figures.is_empty());
}

#[test]
fn an_inline_image_keeps_its_width_and_a_rule_is_a_separator() {
    // What a pasted `<img width>` or a typed `---` gives: the inline atom and the
    // rule, read on save as an image with its width and a separator.
    let mut image = branch("image", BTreeMap::new(), Vec::new());
    image
        .attrs
        .insert("src".to_owned(), JsonAttr::Str(format!("/media/{MEDIA}")));
    image
        .attrs
        .insert("alt".to_owned(), JsonAttr::Str("a".to_owned()));
    image.attrs.insert("width".to_owned(), JsonAttr::Int(240));
    let doc = branch(
        "doc",
        BTreeMap::new(),
        vec![
            branch("paragraph", BTreeMap::new(), vec![image]),
            branch("horizontal_rule", BTreeMap::new(), Vec::new()),
        ],
    );
    // Through rinch's schema, so the attributes are ones it keeps.
    let node = Schema::starter_kit().node_from_doc(&doc).unwrap();
    let tree = editor_doc_to_block_tree(&node.to_doc().unwrap(), &Figures::new()).unwrap();
    assert_eq!(
        tree.blocks[0].kind,
        BlockKind::Image {
            media: MEDIA.to_owned(),
            alt: "a".to_owned(),
            caption: Vec::new(),
            align: None,
            href: None,
            width: Some(240),
        }
    );
    assert_eq!(tree.blocks[1].kind, BlockKind::Separator {});
}

fn form_blocks() -> Vec<Block> {
    use ferropress_core::block::{ChoiceDisplay, ChoiceOption, FieldControl};
    vec![
        blk(
            BlockKind::FormField {
                name: "topic".to_owned(),
                label: "Topic".to_owned(),
                label_hidden: false,
                help: "Pick one".to_owned(),
                required: true,
                control: FieldControl::Choice {
                    options: vec![ChoiceOption {
                        value: "sales".to_owned(),
                        label: "Sales".to_owned(),
                    }],
                    display: ChoiceDisplay::Radios,
                    multiple: false,
                    min_choices: None,
                    max_choices: None,
                },
            },
            vec![],
        ),
        blk(
            BlockKind::FormSubmit {
                label: "Send".to_owned(),
            },
            vec![],
        ),
        blk(
            BlockKind::FormEmbed {
                form: "0190c0de-0000-7000-8000-000000000001".to_owned(),
            },
            vec![],
        ),
    ]
}

#[test]
fn form_blocks_are_figures_that_survive_the_editor_exactly() {
    let tree = BlockTree::from_blocks(form_blocks());
    let mut figures = Figures::new();
    let doc = block_tree_to_editor_doc(&tree, &mut figures);
    let kinds: Vec<_> = doc
        .content
        .iter()
        .map(|n| (n.node_type.as_str(), n.attrs.get(FIGURE_KIND_ATTR).cloned()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("embed", Some(JsonAttr::Str("form_field".to_owned()))),
            ("embed", Some(JsonAttr::Str("form_submit".to_owned()))),
            ("embed", Some(JsonAttr::Str("form_embed".to_owned()))),
        ]
    );
    assert_eq!(
        no_uids(&through_the_editor(&tree).blocks),
        no_uids(&tree.blocks)
    );
}

#[test]
fn form_blocks_without_a_figure_store_are_parked_whole() {
    // The Markdown path has no store: each form block is its parked sentinel, read back
    // as the same block.
    let tree = BlockTree::from_blocks(form_blocks());
    let doc = crate::block_tree_to_doc(&tree);
    assert!(doc.content.iter().all(|n| n.node_type == "code_block"));
    assert_eq!(
        no_uids(&crate::doc_to_block_tree(&doc).blocks),
        no_uids(&tree.blocks)
    );
}
