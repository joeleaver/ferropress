//! The layout blocks: their wire shape, what validation holds them to, and that the
//! search text reaches into their cells.

use super::*;

fn block(kind: BlockKind, children: Vec<Block>) -> Block {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    Block {
        uid: format!("l{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        kind,
        children,
        style: None,
    }
}

fn para(text: &str) -> Block {
    block(
        BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        vec![],
    )
}

fn cell(size: Option<&str>, content: Vec<Block>) -> Block {
    block(
        BlockKind::Cell {
            size: size.map(str::to_owned),
            size_medium: None,
            size_narrow: None,
            align: None,
        },
        content,
    )
}

fn layout(cells: Vec<Block>) -> Block {
    block(BlockKind::layout(), cells)
}

fn check(blocks: Vec<Block>) -> Result<(), String> {
    BlockTree::from_blocks(blocks)
        .validate()
        .map_err(|e| e.to_string())
}

#[test]
fn a_layout_reads_and_writes_in_its_documented_shape() {
    let json = serde_json::json!({
        "schema_version": 1,
        "blocks": [{
            "uid": "a",
            "kind": {"type": "layout", "gap": "2rem", "justify": "center",
                     "align": "center", "wrap": true, "stack": "never"},
            "children": [
                {"uid": "b",
                 "kind": {"type": "cell", "size": "33.33%", "size_narrow": "50%", "align": "end"},
                 "children": [
                    {"uid": "c", "kind": {"type": "paragraph", "runs": [{"text": "left"}]}}
                 ]},
                {"uid": "d", "kind": {"type": "cell"}, "children": []}
            ]
        }, {"uid": "e", "kind": {"type": "spacer", "height": "40px"}}]
    });
    let tree = BlockTree::from_json_value(json).unwrap();
    tree.validate().unwrap();
    let BlockKind::Layout { wrap, stack, .. } = &tree.blocks[0].kind else {
        panic!("not a layout: {:?}", tree.blocks[0].kind)
    };
    assert!(*wrap);
    assert_eq!(stack.as_deref(), Some("never"));
    // Defaults are left out when written back.
    let back = tree.to_json_value().unwrap();
    assert_eq!(
        back["blocks"][0]["children"][1],
        serde_json::json!({"uid": "d", "kind": {"type": "cell"}, "children": []})
    );
    let plain = serde_json::to_value(BlockKind::layout()).unwrap();
    assert_eq!(plain, serde_json::json!({"type": "layout"}));
}

#[test]
fn plaintext_reaches_into_cells() {
    let tree = BlockTree::from_blocks(vec![layout(vec![
        cell(None, vec![para("left")]),
        cell(None, vec![layout(vec![cell(None, vec![para("inner")])])]),
    ])]);
    assert_eq!(tree.plaintext(), "left\ninner");
}

#[test]
fn a_layout_holds_one_to_twelve_cells_and_nothing_else() {
    check(vec![layout(vec![cell(None, vec![])])]).unwrap();
    check(vec![layout((0..12).map(|_| cell(None, vec![])).collect())]).unwrap();
    let err = check(vec![layout(vec![])]).unwrap_err();
    assert!(
        err.contains("blocks[0] (layout)") && err.contains("not 0"),
        "{err}"
    );
    let err = check(vec![layout((0..13).map(|_| cell(None, vec![])).collect())]).unwrap_err();
    assert!(err.contains("not 13"), "{err}");
    let err = check(vec![layout(vec![para("loose")])]).unwrap_err();
    assert!(
        err.contains("blocks[0].children[0] (paragraph)") && err.contains("only cells"),
        "{err}"
    );
}

#[test]
fn a_cell_belongs_only_in_a_layout() {
    let err = check(vec![cell(None, vec![])]).unwrap_err();
    assert!(
        err.contains("blocks[0] (cell): a cell belongs only in a layout"),
        "{err}"
    );
    // Nor directly inside another cell's content.
    let err = check(vec![layout(vec![cell(None, vec![cell(None, vec![])])])]).unwrap_err();
    assert!(
        err.contains("blocks[0].children[0].children[0] (cell)"),
        "{err}"
    );
    // Nor in a list.
    let err = check(vec![block(
        BlockKind::List { ordered: false },
        vec![cell(None, vec![])],
    )])
    .unwrap_err();
    assert!(err.contains("belongs only in a layout"), "{err}");
}

#[test]
fn layouts_nest_at_most_four_deep() {
    fn nested(depth: usize) -> Block {
        let mut inner = layout(vec![cell(None, vec![para("deep")])]);
        for _ in 1..depth {
            inner = layout(vec![cell(None, vec![inner])]);
        }
        inner
    }
    check(vec![nested(LAYOUT_DEPTH_MAX)]).unwrap();
    let err = check(vec![nested(LAYOUT_DEPTH_MAX + 1)]).unwrap_err();
    assert!(err.contains("nest at most 4 deep"), "{err}");
    // Other blocks between layouts don't reset the count.
    let mut inner = layout(vec![cell(None, vec![])]);
    for _ in 0..LAYOUT_DEPTH_MAX {
        let quote_like = block(BlockKind::List { ordered: false }, vec![inner]);
        inner = layout(vec![cell(None, vec![quote_like])]);
    }
    assert!(check(vec![inner]).unwrap_err().contains("nest at most"));
}

#[test]
fn layout_options_are_checked_against_their_lists_and_grammar() {
    let with = |f: &dyn Fn(&mut BlockKind)| {
        let mut kind = BlockKind::layout();
        f(&mut kind);
        check(vec![block(kind, vec![cell(None, vec![])])])
    };
    with(&|k| {
        if let BlockKind::Layout {
            gap,
            row_gap,
            justify,
            align,
            stack,
            width,
            ..
        } = k
        {
            *gap = Some("0".into());
            *row_gap = Some("1.5rem".into());
            *justify = Some("space-between".into());
            *align = Some("stretch".into());
            *stack = Some("medium".into());
            *width = Some("full".into());
        }
    })
    .unwrap();
    for (field, value, why) in [
        ("gap", "1fr", "gap: the unit fr is not allowed"),
        ("row_gap", "red", "row_gap: \"red\" is not a size"),
        ("justify", "left", "justify \"left\" is not one of"),
        ("align", "baseline", "align \"baseline\" is not one of"),
        ("stack", "always", "stack \"always\" is not one of"),
        ("width", "900px", "width \"900px\" is not one of"),
    ] {
        let err = with(&|k| {
            if let BlockKind::Layout {
                gap,
                row_gap,
                justify,
                align,
                stack,
                width,
                ..
            } = k
            {
                let slot = match field {
                    "gap" => gap,
                    "row_gap" => row_gap,
                    "justify" => justify,
                    "align" => align,
                    "width" => width,
                    _ => stack,
                };
                *slot = Some(value.into());
            }
        })
        .unwrap_err();
        assert!(err.contains(why), "{field}: {err}");
    }
}

#[test]
fn cell_sizes_and_alignment_are_checked() {
    for good in ["auto", "1fr", "33.33%", "240px", "15rem"] {
        check(vec![layout(vec![cell(Some(good), vec![])])]).unwrap();
    }
    let err = check(vec![layout(vec![cell(Some("50%;color:red"), vec![])])]).unwrap_err();
    assert!(err.contains("blocks[0].children[0] (cell): size:"), "{err}");
    let mut c = cell(None, vec![]);
    if let BlockKind::Cell {
        size_medium, align, ..
    } = &mut c.kind
    {
        *size_medium = Some("0%".into());
        *align = Some("middle".into());
    }
    let err = check(vec![layout(vec![c.clone()])]).unwrap_err();
    assert!(err.contains("size_medium:"), "{err}");
    if let BlockKind::Cell {
        size_medium,
        size_narrow,
        ..
    } = &mut c.kind
    {
        *size_medium = None;
        *size_narrow = Some("100vh".into());
    }
    let err = check(vec![layout(vec![c.clone()])]).unwrap_err();
    assert!(err.contains("size_narrow:"), "{err}");
    if let BlockKind::Cell { size_narrow, .. } = &mut c.kind {
        *size_narrow = None;
    }
    let err = check(vec![layout(vec![c])]).unwrap_err();
    assert!(err.contains("align \"middle\""), "{err}");
}

#[test]
fn a_spacer_has_a_valid_height_and_no_children() {
    let spacer = |h: &str, children| {
        block(
            BlockKind::Spacer {
                height: h.to_owned(),
            },
            children,
        )
    };
    check(vec![spacer("100px", vec![])]).unwrap();
    check(vec![layout(vec![cell(None, vec![spacer("2rem", vec![])])])]).unwrap();
    let err = check(vec![spacer("", vec![])]).unwrap_err();
    assert!(err.contains("blocks[0] (spacer): height:"), "{err}");
    let err = check(vec![spacer("10%", vec![])]).unwrap_err();
    assert!(err.contains("not allowed"), "{err}");
    let err = check(vec![spacer("1px", vec![para("x")])]).unwrap_err();
    assert!(err.contains("a spacer holds no children"), "{err}");
}

#[test]
fn uids_inside_cells_must_be_unique_too() {
    let p = para("x");
    let twin = p.clone();
    let err = check(vec![layout(vec![
        cell(None, vec![p]),
        cell(None, vec![twin]),
    ])])
    .unwrap_err();
    assert!(
        err.contains("is already blocks[0].children[0].children[0]'s"),
        "{err}"
    );
}
