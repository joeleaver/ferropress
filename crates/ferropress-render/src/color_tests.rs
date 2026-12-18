//! A run's text colour: a theme colour is the class `fp-color-<name>`, an exact one an
//! inline `color`, inside a link so it beats the theme's link colour; and a value the
//! renderer can't trust is no colour at all.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use crate::{RenderMode, render};

fn run(text: &str, color: Option<&str>, href: Option<&str>) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: vec!["bold".to_owned()],
        href: href.map(str::to_owned),
        new_window: false,
        color: color.map(str::to_owned),
    }
}

fn html(runs: Vec<InlineRun>) -> String {
    let block = Block {
        uid: String::new(),
        kind: BlockKind::Paragraph {
            runs,
            align: None,
            font_size: None,
        },
        style: None,
        children: Vec::new(),
    };
    render(&BlockTree::from_blocks(vec![block]), RenderMode::Publish).into_string()
}

#[test]
fn a_theme_colour_is_a_class_and_an_exact_one_a_style() {
    let out = html(vec![
        run("themed", Some("accent"), None),
        run("exact", Some("#33cccc"), None),
        run("faded", Some("#33cccc80"), None),
    ]);
    assert!(
        out.contains("<span class=\"fp-color-accent\"><strong>themed</strong></span>"),
        "{out}"
    );
    assert!(
        out.contains("<span style=\"color:#33cccc\"><strong>exact</strong></span>"),
        "{out}"
    );
    assert!(out.contains("<span style=\"color:#33cccc80\">"), "{out}");
}

#[test]
fn the_colour_is_inside_the_link() {
    let out = html(vec![run("go", Some("rust"), Some("/x"))]);
    assert!(
        out.contains("<a href=\"/x\"><span class=\"fp-color-rust\"><strong>go</strong></span></a>"),
        "{out}"
    );
}

#[test]
fn a_hostile_colour_renders_as_plain_text() {
    for hostile in [
        "red;background:url(x)",
        "#000000;position:fixed",
        "#000000\" onmouseover=\"alert(1)",
        "accent\"><script>alert(1)</script>",
        "var(--x)",
        "expression(alert(1))",
        "Accent",
        "#33CCCC",
        "",
    ] {
        let out = html(vec![run("x", Some(hostile), None)]);
        assert!(!out.contains("fp-color"), "{hostile}: {out}");
        assert!(!out.contains("style="), "{hostile}: {out}");
        assert!(!out.contains("<script"), "{hostile}: {out}");
        assert!(out.contains("<strong>x</strong>"), "{hostile}: {out}");
    }
}
