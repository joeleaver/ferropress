//! Columns, rows and spacers → layouts, cells and spacers, on markup as the block
//! editor saves it.

use super::*;

/// A layout's settings: gap, row gap, justify, wrap, align, stack.
type Settings<'a> = (
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    bool,
    Option<&'a str>,
    Option<&'a str>,
);

fn layout_kind(b: &Block) -> Settings<'_> {
    let BlockKind::Layout {
        gap,
        row_gap,
        justify,
        align,
        wrap,
        stack,
        ..
    } = &b.kind
    else {
        panic!("not a layout: {b:#?}")
    };
    (
        gap.as_deref(),
        row_gap.as_deref(),
        justify.as_deref(),
        *wrap,
        align.as_deref(),
        stack.as_deref(),
    )
}

fn cell_kind(b: &Block) -> (Option<&str>, Option<&str>) {
    let BlockKind::Cell { size, align, .. } = &b.kind else {
        panic!("not a cell: {b:#?}")
    };
    (size.as_deref(), align.as_deref())
}

/// WordPress 6.x: widths, a vertical alignment on the block and on one column,
/// stacking off, a gap split into across and between rows.
const COLUMNS: &str = r#"<!-- wp:columns {"verticalAlignment":"center","isStackedOnMobile":false,"style":{"spacing":{"blockGap":{"top":"1em","left":"2em"}}}} -->
<div class="wp-block-columns are-vertically-aligned-center is-not-stacked-on-mobile"><!-- wp:column {"verticalAlignment":"center","width":"66.66%"} -->
<div class="wp-block-column is-vertically-aligned-center" style="flex-basis:66.66%"><!-- wp:heading -->
<h2 class="wp-block-heading">The road north</h2>
<!-- /wp:heading -->

<!-- wp:paragraph -->
<p>We left at dusk.</p>
<!-- /wp:paragraph --></div>
<!-- /wp:column -->

<!-- wp:column {"verticalAlignment":"bottom","width":"33.33%"} -->
<div class="wp-block-column is-vertically-aligned-bottom" style="flex-basis:33.33%"><!-- wp:image {"id":21,"sizeSlug":"large"} -->
<figure class="wp-block-image size-large"><img src="https://www.example.org/wp-content/uploads/2024/03/dog.png" alt="" class="wp-image-21"/></figure>
<!-- /wp:image --></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->"#;

#[test]
fn columns_become_a_layout_with_their_widths_alignment_and_stacking() {
    let fx = Fixture::new();
    let out = fx.convert_str(COLUMNS, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    let blocks = &out.tree.blocks;
    assert_eq!(kinds(blocks), vec!["layout"]);
    let (gap, row_gap, justify, wrap, align, stack) = layout_kind(&blocks[0]);
    assert_eq!(gap, Some("2em"));
    assert_eq!(row_gap, Some("1em"));
    assert_eq!((justify, wrap), (None, false));
    assert_eq!(align, Some("center"));
    assert_eq!(stack, Some("never"));

    let cells = &blocks[0].children;
    assert_eq!(kinds(cells), vec!["cell", "cell"]);
    assert_eq!(cell_kind(&cells[0]), (Some("66.66%"), Some("center")));
    assert_eq!(cell_kind(&cells[1]), (Some("33.33%"), Some("end")));
    assert_eq!(kinds(&cells[0].children), vec!["h", "p"]);
    assert_eq!(kinds(&cells[1].children), vec!["img"]);
}

/// The default columns block: equal shares, stacked on mobile, the theme's gap.
#[test]
fn plain_columns_keep_every_default() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:columns -->
<div class="wp-block-columns"><!-- wp:column -->
<div class="wp-block-column"><!-- wp:paragraph --><p>One</p><!-- /wp:paragraph --></div>
<!-- /wp:column -->

<!-- wp:column -->
<div class="wp-block-column"><!-- wp:paragraph --><p>Two</p><!-- /wp:paragraph --></div>
<!-- /wp:column -->

<!-- wp:column -->
<div class="wp-block-column"></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->"#;
    let out = fx.convert_str(body, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    let layout = &out.tree.blocks[0];
    let (gap, row_gap, justify, wrap, align, stack) = layout_kind(layout);
    assert_eq!(
        (gap, row_gap, justify, wrap, align, stack),
        (None, None, None, false, None, None)
    );
    let sizes: Vec<_> = layout.children.iter().map(cell_kind).collect();
    assert_eq!(sizes, vec![(None, None); 3]);
    // An empty column stays: it is space in the row.
    assert!(layout.children[2].children.is_empty());
}

/// WordPress 5.3–5.4 saved a column's width as a number (a percentage), often
/// with many decimals.
#[test]
fn older_numeric_widths_are_percentages_rounded_to_the_grammar() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:columns -->
<div class="wp-block-columns"><!-- wp:column {"width":33.333333333333336} -->
<div class="wp-block-column" style="flex-basis:33.333333333333336%"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --></div>
<!-- /wp:column -->

<!-- wp:column {"width":"240px"} -->
<div class="wp-block-column" style="flex-basis:240px"><!-- wp:paragraph --><p>b</p><!-- /wp:paragraph --></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->"#;
    let out = fx.convert_str(body, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    let cells = &out.tree.blocks[0].children;
    assert_eq!(cell_kind(&cells[0]).0, Some("33.3333%"));
    assert_eq!(cell_kind(&cells[1]).0, Some("240px"));
}

/// A width outside the grammar (`calc()`, here) drops alone; the layout stays.
/// A theme spacing preset can't be resolved, so the theme's gap is used.
#[test]
fn settings_that_cant_be_kept_drop_alone() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:columns {"style":{"spacing":{"blockGap":"var:preset|spacing|40"}}} -->
<div class="wp-block-columns"><!-- wp:column {"width":"calc(50% - 1rem)"} -->
<div class="wp-block-column" style="flex-basis:calc(50% - 1rem)"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --></div>
<!-- /wp:column -->

<!-- wp:column -->
<div class="wp-block-column"><!-- wp:paragraph --><p>b</p><!-- /wp:paragraph --></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->"#;
    let out = fx.convert_str(body, 1);
    assert_eq!(kinds(&out.tree.blocks), vec!["layout"]);
    assert_eq!(
        codes(&out),
        vec!["layout_setting_dropped", "layout_setting_dropped"]
    );
    assert!(
        out.issues[0].message.contains("var:preset|spacing|40"),
        "{:?}",
        out.issues
    );
    assert!(
        out.issues[1].message.contains("calc(50% - 1rem)"),
        "{:?}",
        out.issues
    );
    assert_eq!(layout_kind(&out.tree.blocks[0]).0, None);
    assert_eq!(cell_kind(&out.tree.blocks[0].children[0]).0, None);
}

/// What a column holds that Ferropress can't keep is reported with the column
/// it was in.
#[test]
fn a_columns_lost_content_is_reported_with_its_column() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:columns -->
<div class="wp-block-columns"><!-- wp:column -->
<div class="wp-block-column"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --></div>
<!-- /wp:column -->

<!-- wp:column -->
<div class="wp-block-column"><!-- wp:latest-posts /--></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->"#;
    let out = fx.convert_str(body, 1);
    assert_eq!(codes(&out), vec!["block_unsupported"]);
    assert!(
        out.issues[0]
            .message
            .ends_with("(in a layout: column 2 of 2)"),
        "{:?}",
        out.issues[0].message
    );
}

/// More columns than a layout holds, and layouts nested past core's bound,
/// flatten as before, saying why.
#[test]
fn what_a_layout_cant_hold_flattens_and_says_why() {
    let fx = Fixture::new();
    let column = r#"<!-- wp:column --><div class="wp-block-column"><!-- wp:paragraph --><p>x</p><!-- /wp:paragraph --></div><!-- /wp:column -->"#;
    let wide = format!(
        r#"<!-- wp:columns --><div class="wp-block-columns">{}</div><!-- /wp:columns -->"#,
        column.repeat(13)
    );
    let out = fx.convert_str(&wide, 1);
    assert_eq!(kinds(&out.tree.blocks), vec!["p"; 13]);
    assert_eq!(codes(&out), vec!["layout_flattened"]);
    assert!(
        out.issues[0].message.contains("it has 13 columns"),
        "{:?}",
        out.issues
    );

    let mut deep = r#"<!-- wp:paragraph --><p>core</p><!-- /wp:paragraph -->"#.to_owned();
    for _ in 0..5 {
        deep = format!(
            r#"<!-- wp:columns --><div class="wp-block-columns"><!-- wp:column --><div class="wp-block-column">{deep}</div><!-- /wp:column --></div><!-- /wp:columns -->"#
        );
    }
    let out = fx.convert_str(&deep, 1);
    assert_eq!(codes(&out), vec!["layout_flattened"]);
    assert!(
        out.issues[0].message.contains("nest at most 4 deep"),
        "{:?}",
        out.issues
    );
    // Four layouts, and the fifth's paragraph straight in the innermost cell.
    let mut level = &out.tree.blocks;
    for _ in 0..4 {
        assert_eq!(kinds(level), vec!["layout"]);
        level = &level[0].children[0].children;
    }
    assert_eq!(kinds(level), vec!["p"]);
}

#[test]
fn spacers_keep_their_height() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:spacer {"height":"48px"} -->
<div style="height:48px" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer {"height":30} -->
<div style="height:30px" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer -->
<div style="height:100px" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer {"height":"var:preset|spacing|50"} -->
<div style="height:var(--wp--preset--spacing--50)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->"#;
    let out = fx.convert_str(body, 1);
    let heights: Vec<_> = out
        .tree
        .blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Spacer { height } => height.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(heights, vec!["48px", "30px", "100px"]);
    assert_eq!(codes(&out), vec!["layout_setting_dropped"]);
    assert!(out.issues[0].message.contains("var:preset|spacing|50"));
}

/// The editor's Row (a group with a flex layout): its blocks side by side, each
/// as wide as its content unless it fills or has a fixed size; a spacer in it is
/// space along the row.
#[test]
fn a_row_becomes_a_wrapping_layout_of_its_blocks() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:group {"layout":{"type":"flex","flexWrap":"nowrap","justifyContent":"space-between"}} -->
<div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"selfStretch":"fill","flexSize":null}}} -->
<p>Fills</p>
<!-- /wp:paragraph -->

<!-- wp:spacer {"width":"24px","style":{"layout":{"flexSize":"24px","selfStretch":"fixed"}}} -->
<div style="height:100px;width:24px" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:paragraph {"style":{"layout":{"selfStretch":"fixed","flexSize":"12rem"}}} -->
<p>Fixed</p>
<!-- /wp:paragraph -->

<!-- wp:paragraph -->
<p>Content</p>
<!-- /wp:paragraph --></div>
<!-- /wp:group -->"#;
    let out = fx.convert_str(body, 1);
    assert!(out.issues.is_empty(), "{:#?}", out.issues);
    let layout = &out.tree.blocks[0];
    let (gap, _, justify, wrap, align, stack) = layout_kind(layout);
    assert_eq!(gap, None);
    assert_eq!(justify, Some("space-between"));
    assert!(!wrap);
    assert_eq!(align, Some("center"));
    assert_eq!(stack, Some("never"));
    let sizes: Vec<_> = layout.children.iter().map(|c| cell_kind(c).0).collect();
    assert_eq!(
        sizes,
        vec![Some("1fr"), Some("24px"), Some("12rem"), Some("auto")]
    );
    assert!(layout.children[1].children.is_empty());
}

/// A spacer in a row: filling, then a fixed `flexSize`, then its `width` (a
/// `fixed` one with no `flexSize` included); with none it is removed with a
/// note rather than quietly.
#[test]
fn a_rows_spacer_takes_its_flex_size_then_its_width_or_is_reported() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:group {"layout":{"type":"flex"}} -->
<div class="wp-block-group"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->

<!-- wp:spacer {"width":"24px","style":{"layout":{"selfStretch":"fill","flexSize":null}}} -->
<div style="height:100px;width:24px" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer {"width":40} -->
<div style="height:100px;width:40px" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer {"width":"3rem","style":{"layout":{"selfStretch":"fixed"}}} -->
<div style="height:100px;width:3rem" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer {"width":"1.5rem","style":{"layout":{"selfStretch":"fixed","flexSize":"calc(1rem + 2px)"}}} -->
<div style="height:100px;width:1.5rem" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer {"width":"2rem","style":{"layout":{"selfStretch":"fixed","flexSize":"5rem"}}} -->
<div style="height:100px;width:2rem;flex-basis:5rem" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:spacer {"height":"20px"} -->
<div style="height:20px" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->

<!-- wp:paragraph --><p>b</p><!-- /wp:paragraph --></div>
<!-- /wp:group -->"#;
    let out = fx.convert_str(body, 1);
    let layout = &out.tree.blocks[0];
    let sizes: Vec<_> = layout.children.iter().map(|c| cell_kind(c).0).collect();
    assert_eq!(
        sizes,
        vec![
            Some("auto"),
            Some("1fr"),
            Some("40px"),
            Some("3rem"),
            Some("1.5rem"),
            Some("5rem"),
            Some("auto")
        ]
    );
    assert_eq!(
        codes(&out),
        vec!["layout_setting_dropped", "layout_setting_dropped"]
    );
    assert!(out.issues[0].message.contains("calc("), "{:#?}", out.issues);
    assert!(
        out.issues[1].message.contains("no width"),
        "{:#?}",
        out.issues
    );
}

/// A group that isn't a row (the default flow, or a vertical stack) keeps its
/// content in order, as before.
#[test]
fn other_groups_still_flatten() {
    let fx = Fixture::new();
    let body = r#"<!-- wp:group {"layout":{"type":"flex","orientation":"vertical"}} -->
<div class="wp-block-group"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->
<!-- wp:paragraph --><p>b</p><!-- /wp:paragraph --></div>
<!-- /wp:group -->

<!-- wp:group {"layout":{"type":"constrained"}} -->
<div class="wp-block-group"><!-- wp:paragraph --><p>c</p><!-- /wp:paragraph --></div>
<!-- /wp:group -->"#;
    let out = fx.convert_str(body, 1);
    assert_eq!(kinds(&out.tree.blocks), vec!["p", "p", "p"]);
    assert_eq!(codes(&out), vec!["layout_flattened", "layout_flattened"]);
}
