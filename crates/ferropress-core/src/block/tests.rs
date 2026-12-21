use super::*;

fn run(text: &str) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: Vec::new(),
        href: None,
        new_window: false,
        color: None,
    }
}
/// A block with a uid of its own (validation refuses two blocks sharing one).
fn block(kind: BlockKind, children: Vec<Block>) -> Block {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    Block {
        uid: format!("u{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        kind,
        children,
        style: None,
    }
}

#[test]
fn plaintext_flattens_prose_and_recurses_children() {
    let tree = BlockTree::from_blocks(vec![
        block(
            BlockKind::Heading {
                level: 1,
                runs: vec![run("Title")],
                align: None,
                font_size: None,
            },
            vec![],
        ),
        block(
            BlockKind::Paragraph {
                runs: vec![run("Hello "), run("world")],
                align: None,
                font_size: None,
            },
            vec![],
        ),
        block(
            BlockKind::Quote {
                runs: vec![run("A quote")],
            },
            vec![],
        ),
        // A list's items ride on children; the wrapper itself has no prose.
        block(
            BlockKind::List { ordered: false },
            vec![
                block(
                    BlockKind::Paragraph {
                        runs: vec![run("first")],
                        align: None,
                        font_size: None,
                    },
                    vec![],
                ),
                block(
                    BlockKind::Paragraph {
                        runs: vec![run("second")],
                        align: None,
                        font_size: None,
                    },
                    vec![],
                ),
            ],
        ),
        block(
            BlockKind::Code {
                language: None,
                source: "let x = 1;".to_owned(),
            },
            vec![],
        ),
        block(
            BlockKind::Image {
                media: "a-cat-uuid".to_owned(),
                alt: "a cat".to_owned(),
                caption: vec![run("Our "), run("cat")],
                align: None,
                href: None,
                width: None,
                enlarge: false,
            },
            vec![],
        ),
        // No prose to index.
        block(
            BlockKind::Embed {
                provider: "y".to_owned(),
                url: "http://x".to_owned(),
            },
            vec![],
        ),
        block(
            BlockKind::Custom {
                plugin: "p".to_owned(),
                name: "n".to_owned(),
                data: serde_json::json!({}),
            },
            vec![],
        ),
    ]);

    let text = tree.plaintext();
    assert_eq!(
        text,
        "Title\nHello world\nA quote\nfirst\nsecond\nlet x = 1;\na cat\nOur cat"
    );
}

#[test]
fn plaintext_of_empty_tree_is_empty() {
    assert_eq!(BlockTree::from_blocks(vec![]).plaintext(), "");
}

fn custom(plugin: &str, name: &str, children: Vec<Block>) -> Block {
    block(
        BlockKind::Custom {
            plugin: plugin.to_owned(),
            name: name.to_owned(),
            data: serde_json::json!({}),
        },
        children,
    )
}

#[test]
fn referenced_plugin_ids_recurses_children_including_nested_custom() {
    // The load-bearing case: a plugin-B `Custom` block nested inside a plugin-A
    // `Custom` block's OWN children, plus a plugin-C `Custom` buried under a
    // List -> Quote child chain, plus a duplicate plugin-A to prove dedup. A
    // walk that stopped recursing at a `Custom` block would miss `beta`.
    let tree = BlockTree::from_blocks(vec![
        custom("alpha", "a", vec![custom("beta", "b", vec![])]),
        block(
            BlockKind::List { ordered: false },
            vec![block(
                BlockKind::Quote {
                    runs: vec![run("q")],
                },
                vec![custom("gamma", "c", vec![])],
            )],
        ),
        custom("alpha", "a-again", vec![]),
    ]);

    // BTreeSet -> sorted + deduped.
    assert_eq!(
        tree.referenced_plugin_ids().into_iter().collect::<Vec<_>>(),
        vec!["alpha".to_owned(), "beta".to_owned(), "gamma".to_owned()],
    );
}

#[test]
fn referenced_plugin_ids_empty_without_custom_blocks() {
    let tree = BlockTree::from_blocks(vec![block(
        BlockKind::Paragraph {
            runs: vec![run("no plugins here")],
            align: None,
            font_size: None,
        },
        vec![],
    )]);
    assert!(tree.referenced_plugin_ids().is_empty());
    assert!(
        BlockTree::from_blocks(vec![])
            .referenced_plugin_ids()
            .is_empty()
    );
}

fn image(media: &str) -> BlockKind {
    BlockKind::Image {
        media: media.to_owned(),
        alt: String::new(),
        caption: Vec::new(),
        align: None,
        href: None,
        width: None,
        enlarge: false,
    }
}

#[test]
fn plaintext_reads_gallery_captions_and_line_breaks_and_skips_separators() {
    let mut captioned = image("m1");
    if let BlockKind::Image { alt, caption, .. } = &mut captioned {
        *alt = "first".to_owned();
        *caption = vec![run("one\ntwo")];
    }
    let tree = BlockTree::from_blocks(vec![
        block(
            BlockKind::Paragraph {
                runs: vec![run("line\nbreak")],
                align: None,
                font_size: None,
            },
            vec![],
        ),
        block(BlockKind::Separator {}, vec![]),
        block(
            BlockKind::Gallery {
                columns: Some(3),
                enlarge: false,
            },
            vec![block(captioned, vec![]), block(image("m2"), vec![])],
        ),
    ]);
    assert_eq!(tree.plaintext(), "line\nbreak\nfirst\none\ntwo");
}

#[test]
fn a_run_written_before_links_could_open_a_new_window_is_unchanged() {
    let old = serde_json::json!({ "text": "a", "marks": [], "href": "/a" });
    let run: InlineRun = serde_json::from_value(old.clone()).unwrap();
    assert!(!run.new_window);
    assert_eq!(serde_json::to_value(&run).unwrap(), old);

    let new = serde_json::json!({ "text": "a", "marks": [], "href": "/a", "new_window": true });
    let run: InlineRun = serde_json::from_value(new.clone()).unwrap();
    assert!(run.new_window);
    assert_eq!(serde_json::to_value(&run).unwrap(), new);
}

/// The shape a consumer's WordPress import already stores (0.5.0 kept the fields it
/// didn't know verbatim): it must parse into the new fields as they are, with no
/// re-seed, and write back byte-for-byte the same.
#[test]
fn a_tree_stored_in_the_import_shape_parses_and_round_trips() {
    let stored = serde_json::json!({
        "schema_version": 1,
        "blocks": [
            {"uid": "a", "kind": {"type": "image", "media": "m1", "alt": "A view",
                "caption": [{"text": "Taken ", "marks": []},
                            {"text": "here", "marks": ["italic"], "href": "https://example.com/"}],
                "align": "right", "href": "https://example.com/full.jpg", "width": 300},
             "children": []},
            {"uid": "b", "kind": {"type": "separator"}, "children": []},
            {"uid": "c", "kind": {"type": "gallery", "columns": 3}, "children": [
                {"uid": "d", "kind": {"type": "image", "media": "m2", "alt": ""}, "children": []}
            ]},
            {"uid": "e", "kind": {"type": "paragraph",
                "runs": [{"text": "one\ntwo", "marks": []}]}, "children": []}
        ]
    });
    let tree = BlockTree::from_json_value(stored.clone()).unwrap();
    let BlockKind::Image {
        caption,
        align,
        href,
        width,
        ..
    } = &tree.blocks[0].kind
    else {
        panic!("not an image: {:?}", tree.blocks[0].kind);
    };
    assert_eq!(caption.len(), 2);
    assert_eq!(caption[1].href.as_deref(), Some("https://example.com/"));
    assert_eq!(align.as_deref(), Some("right"));
    assert_eq!(href.as_deref(), Some("https://example.com/full.jpg"));
    assert_eq!(*width, Some(300));
    assert_eq!(tree.blocks[1].kind, BlockKind::Separator {});
    assert_eq!(
        tree.blocks[2].kind,
        BlockKind::Gallery {
            columns: Some(3),
            enlarge: false
        }
    );
    tree.validate().unwrap();
    assert_eq!(tree.to_json_value().unwrap(), stored);
}

#[test]
fn an_image_without_the_new_fields_writes_back_without_them() {
    let json = serde_json::to_value(block(image("m"), vec![])).unwrap();
    assert_eq!(
        json["kind"],
        serde_json::json!({"type": "image", "media": "m", "alt": ""})
    );
}

#[test]
fn type_name_is_the_wire_tag() {
    for kind in [
        BlockKind::Paragraph {
            runs: vec![],
            align: None,
            font_size: None,
        },
        BlockKind::Heading {
            level: 2,
            runs: vec![],
            align: None,
            font_size: None,
        },
        image("m"),
        BlockKind::Gallery {
            columns: None,
            enlarge: false,
        },
        BlockKind::Separator {},
        BlockKind::layout(),
        BlockKind::cell(),
        BlockKind::Spacer {
            height: "2rem".to_owned(),
        },
        BlockKind::button("Go", "/x"),
        BlockKind::Quote { runs: vec![] },
        BlockKind::List { ordered: true },
        BlockKind::Code {
            language: None,
            source: String::new(),
        },
        BlockKind::Embed {
            provider: "p".to_owned(),
            url: "u".to_owned(),
        },
        BlockKind::Custom {
            plugin: "p".to_owned(),
            name: "n".to_owned(),
            data: serde_json::json!({}),
        },
    ] {
        let tag = serde_json::to_value(&kind).unwrap()["type"].clone();
        assert_eq!(tag, kind.type_name(), "{kind:?}");
    }
}

fn validate_one(kind: BlockKind, children: Vec<Block>) -> Result<(), String> {
    BlockTree::from_blocks(vec![block(kind, children)])
        .validate()
        .map_err(|e| e.to_string())
}

fn image_with(
    f: impl FnOnce(&mut Option<String>, &mut Option<String>, &mut Option<u32>),
) -> BlockKind {
    let mut kind = image("m");
    if let BlockKind::Image {
        align, href, width, ..
    } = &mut kind
    {
        f(align, href, width);
    }
    kind
}

#[test]
fn validate_accepts_every_alignment_and_the_width_bounds() {
    for a in IMAGE_ALIGNMENTS {
        validate_one(image_with(|al, _, _| *al = Some(a.to_owned())), vec![]).unwrap();
    }
    for w in [*IMAGE_WIDTH_RANGE.start(), *IMAGE_WIDTH_RANGE.end()] {
        validate_one(image_with(|_, _, wd| *wd = Some(w)), vec![]).unwrap();
    }
    validate_one(
        image_with(|_, h, _| *h = Some("/about/".to_owned())),
        vec![],
    )
    .unwrap();
}

#[test]
fn validate_refuses_bad_image_values_and_names_the_block() {
    let err =
        validate_one(image_with(|a, _, _| *a = Some("middle".to_owned())), vec![]).unwrap_err();
    assert!(
        err.contains("blocks[0] (image)") && err.contains("\"middle\""),
        "{err}"
    );
    let err = validate_one(
        image_with(|_, h, _| *h = Some("javascript:alert(1)".to_owned())),
        vec![],
    )
    .unwrap_err();
    assert!(err.contains("not a safe link"), "{err}");
    let err = validate_one(image_with(|_, h, _| *h = Some(String::new())), vec![]).unwrap_err();
    assert!(err.contains("not a safe link"), "{err}");
    for w in [0, IMAGE_WIDTH_RANGE.end() + 1] {
        let err = validate_one(image_with(|_, _, wd| *wd = Some(w)), vec![]).unwrap_err();
        assert!(err.contains("width"), "{err}");
    }
}

#[test]
fn validate_holds_a_gallery_to_images_and_its_column_range() {
    validate_one(
        BlockKind::Gallery {
            columns: Some(8),
            enlarge: false,
        },
        vec![block(image("a"), vec![]), block(image("b"), vec![])],
    )
    .unwrap();
    for c in [0, 9] {
        let err = validate_one(
            BlockKind::Gallery {
                columns: Some(c),
                enlarge: false,
            },
            vec![block(image("a"), vec![])],
        )
        .unwrap_err();
        assert!(err.contains("columns"), "{err}");
    }
    let err = validate_one(
        BlockKind::Gallery {
            columns: None,
            enlarge: false,
        },
        vec![
            block(image("a"), vec![]),
            block(
                BlockKind::Paragraph {
                    runs: vec![],
                    align: None,
                    font_size: None,
                },
                vec![],
            ),
        ],
    )
    .unwrap_err();
    assert!(
        err.contains("blocks[0] (gallery)") && err.contains("children[1] is a paragraph"),
        "{err}"
    );
}

#[test]
fn validate_walks_children_and_refuses_a_separator_with_children() {
    let err = validate_one(
        BlockKind::List { ordered: false },
        vec![block(
            BlockKind::Separator {},
            vec![block(
                BlockKind::Paragraph {
                    runs: vec![],
                    align: None,
                    font_size: None,
                },
                vec![],
            )],
        )],
    )
    .unwrap_err();
    assert!(err.contains("blocks[0].children[0] (separator)"), "{err}");
}

#[test]
fn validate_refuses_an_image_with_children() {
    // A child of an image is never shown, but search would index its text.
    let err = validate_one(
        image("m"),
        vec![block(
            BlockKind::Paragraph {
                runs: vec![run("hidden")],
                align: None,
                font_size: None,
            },
            vec![],
        )],
    )
    .unwrap_err();
    assert!(
        err.contains("blocks[0] (image)") && err.contains("holds no children"),
        "{err}"
    );
}

#[test]
fn validate_refuses_an_empty_gallery() {
    let err = validate_one(
        BlockKind::Gallery {
            columns: None,
            enlarge: false,
        },
        vec![],
    )
    .unwrap_err();
    assert!(
        err.contains("blocks[0] (gallery)") && err.contains("at least one image"),
        "{err}"
    );
}

fn with_uid(uid: &str, kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: uid.to_owned(),
        kind,
        children,
        style: None,
    }
}

#[test]
fn validate_refuses_two_images_of_a_gallery_sharing_a_uid() {
    let tree = BlockTree::from_blocks(vec![with_uid(
        "g",
        BlockKind::Gallery {
            columns: None,
            enlarge: false,
        },
        vec![
            with_uid("same", image("a"), vec![]),
            with_uid("same", image("b"), vec![]),
        ],
    )]);
    let err = tree.validate().unwrap_err().to_string();
    assert!(
        err.contains("blocks[0].children[1] (image)")
            && err.contains("\"same\" is already blocks[0].children[0]'s"),
        "{err}"
    );
}

#[test]
fn validate_refuses_a_uid_shared_anywhere_in_the_tree() {
    let para = || BlockKind::Paragraph {
        runs: vec![run("x")],
        align: None,
        font_size: None,
    };
    // Two top-level blocks, and a list item sharing its list's uid.
    for tree in [
        BlockTree::from_blocks(vec![
            with_uid("one", para(), vec![]),
            with_uid("one", image("a"), vec![]),
        ]),
        BlockTree::from_blocks(vec![with_uid(
            "one",
            BlockKind::List { ordered: false },
            vec![with_uid("one", para(), vec![])],
        )]),
    ] {
        let err = tree.validate().unwrap_err().to_string();
        assert!(err.contains("\"one\" is already blocks[0]'s"), "{err}");
    }
    // Distinct uids pass.
    BlockTree::from_blocks(vec![
        with_uid("one", para(), vec![]),
        with_uid("two", para(), vec![]),
    ])
    .validate()
    .unwrap();
}
