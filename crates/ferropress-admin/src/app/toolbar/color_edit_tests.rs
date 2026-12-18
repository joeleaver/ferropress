//! The colour menu's reading and transactions, on [`test_doc`](super::super::test_doc),
//! whose text has no colour.

use ferropress_core::block::{BlockKind, BlockTree};
use ferropress_editor_bridge::Figures;
use rinch_editor_core::EditorState;

use super::super::test_doc::{across, caret, state};
use super::*;

/// `st` with `color` applied (`None` takes it off).
fn colored(st: &EditorState, color: Option<&str>) -> EditorState {
    st.apply(recolor(st, color).expect("a transaction"))
}

/// The colour each run of the saved block at `index` stores.
fn saved_colors(st: &EditorState, index: usize) -> Vec<Option<String>> {
    let saved =
        ferropress_editor_bridge::node_to_block_tree_json(&st.doc, &Figures::new()).expect("saves");
    let saved = BlockTree::from_json_value(saved).unwrap();
    let runs = match &saved.blocks[index].kind {
        BlockKind::Paragraph { runs, .. } | BlockKind::Heading { runs, .. } => runs,
        other => panic!("{other:?}"),
    };
    runs.iter().map(|r| r.color.clone()).collect()
}

#[test]
fn text_with_no_colour_reads_as_the_themes_own() {
    assert_eq!(current(&caret(&state(), "Plain")), Current::One(None));
    assert_eq!(
        current(&across(&state(), "Title", "Plain")),
        Current::One(None)
    );
    assert_eq!(current(&caret(&state(), "code")), Current::Nothing);
}

#[test]
fn a_theme_colour_shows_in_its_swatch_and_saves_as_its_name() {
    let st = colored(&across(&state(), "Title", "Plain"), Some("accent"));
    assert_eq!(current(&st), Current::One(Some("accent".to_owned())));
    // The editor draws it through the variable the admin defines from the swatch.
    let mut drawn = Vec::new();
    st.doc
        .nodes_between(0, st.doc.content_size(), &mut |node, _, _| {
            for m in node.marks() {
                if m.type_name() == "text_color" {
                    drawn.push(m.attrs.get_str("color").unwrap_or_default().to_owned());
                }
            }
            true
        });
    assert!(
        drawn.iter().all(|c| c == "var(--fp-color-accent)"),
        "{drawn:?}"
    );
    assert_eq!(saved_colors(&st, 0), [Some("accent".to_owned())]);
    assert_eq!(saved_colors(&st, 1), [Some("accent".to_owned())]);
}

#[test]
fn a_new_colour_replaces_the_old_and_default_takes_it_off() {
    let st = colored(&across(&state(), "Title", "Plain"), Some("accent"));
    let st = colored(&st, Some("#33cccc"));
    assert_eq!(current(&st), Current::One(Some("#33cccc".to_owned())));
    assert_eq!(saved_colors(&st, 1), [Some("#33cccc".to_owned())]);
    let st = colored(&st, None);
    assert_eq!(current(&st), Current::One(None));
    assert_eq!(saved_colors(&st, 1), [None]);
}

#[test]
fn text_of_two_colours_reads_as_mixed() {
    let st = colored(&caret_range(&state(), "Plain"), Some("accent"));
    assert_eq!(current(&across(&st, "Title", "Plain")), Current::Mixed);
}

#[test]
fn a_caret_colours_what_is_typed_next() {
    let st = colored(&caret(&state(), "Plain"), Some("rust"));
    assert_eq!(current(&st), Current::One(Some("rust".to_owned())));
    let st = colored(&st, None);
    assert_eq!(current(&st), Current::One(None));
}

#[test]
fn a_value_that_is_no_text_colour_changes_nothing() {
    let st = across(&state(), "Title", "Plain");
    for bad in ["Accent", "red;x:y", "#3cc", "var(--x)", ""] {
        assert!(recolor(&st, Some(bad)).is_none(), "{bad}");
    }
}

/// `st` with only `text`'s block selected.
fn caret_range(st: &EditorState, text: &str) -> EditorState {
    across(st, text, text)
}

#[test]
fn a_css_colour_name_pasted_into_the_editor_saves_as_its_exact_colour() {
    // Pasted HTML's `color:red` reaches the editor as a bare name; the editor writes
    // every theme colour as its variable, so this one is CSS.
    let st = across(&state(), "Plain", "Plain");
    let mark_type = st.schema().mark_type("text_color").unwrap().clone();
    let mut tr = st.tr();
    for (from, to) in st.selection.ranges(&st.doc) {
        tr.add_mark(
            from.0,
            to.0,
            Mark::new(
                mark_type.clone(),
                Attrs::from_iter([("color", AttrValue::from("red"))]),
            ),
        )
        .unwrap();
    }
    let st = st.apply(tr);
    assert_eq!(current(&st), Current::One(Some("#ff0000".to_owned())));
    assert_eq!(saved_colors(&st, 1), [Some("#ff0000".to_owned())]);
}
