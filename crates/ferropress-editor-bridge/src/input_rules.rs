//! The editor's markdown shortcuts, limited to what a `BlockTree` can hold.
//!
//! rinch's own set (`MarkdownInputRulesPlugin`) also turns `[ ] ` into a task list,
//! `==text==` into a highlight, and `3. ` into an ordered list starting at 3.
//! Ferropress has none of those: on save the checkboxes and the highlight are lost
//! and the list renumbers from 1, so the author would see one thing in the editor
//! and publish another. This plugin
//! keeps every shortcut whose result survives the save unchanged and leaves the rest
//! as the literal text that was typed.

use rinch_editor_core::input_rules::{
    horizontal_rule_input_rule, mark_input_rule, textblock_type_input_rule, wrapping_input_rule,
};
use rinch_editor_core::{AttrValue, Attrs, InputRule, Plugin, PluginKey};

/// The markdown shortcuts as an editor plugin. Install it in place of rinch's
/// (`EditorHandle::add_plugin`, with the editor's own markdown shortcuts left off).
#[derive(Debug, Default)]
pub struct MarkdownShortcuts;

impl Plugin for MarkdownShortcuts {
    fn key(&self) -> PluginKey {
        PluginKey("ferropress-markdown-shortcuts")
    }

    fn input_rules(&self) -> Vec<InputRule> {
        markdown_shortcuts()
    }
}

/// The rules themselves, in rinch's order and with its patterns:
///
/// - `# ` … `###### ` → heading 1–6
/// - ```` ``` ```` → code block
/// - `---` / `***` → separator
/// - `> ` → quote
/// - `- `, `* `, `+ ` → bulleted list
/// - `1. ` (any number) → numbered list, numbered from 1 as the page renders it
/// - `**bold**` / `__bold__`, `*italic*` / `_italic_`, `~~strike~~`, `` `code` ``
pub fn markdown_shortcuts() -> Vec<InputRule> {
    vec![
        textblock_type_input_rule(r"^(#{1,6})\s$", "heading", |caps| {
            let level = caps.get(1).map_or(1, |m| m.as_str().len()) as i64;
            Attrs::from_iter([("level", AttrValue::Int(level))])
        }),
        textblock_type_input_rule(r"^```$", "code_block", |_| Attrs::new()),
        horizontal_rule_input_rule(),
        wrapping_input_rule(r"^\s*>\s$", "blockquote", |_| Attrs::new()),
        wrapping_input_rule(r"^\s*([-+*])\s$", "bullet_list", |_| Attrs::new()),
        // No `start`: a `List` has none, so the page numbers from 1 whatever was typed.
        wrapping_input_rule(r"^(\d+)\.\s$", "ordered_list", |_| Attrs::new()),
        mark_input_rule(r"(?:^|\s)(\*\*([^\s*](?:[^*]*[^\s*])?)\*\*)$", "bold"),
        mark_input_rule(r"(?:^|\s)(__([^\s_](?:[^_]*[^\s_])?)__)$", "bold"),
        mark_input_rule(r"(?:^|\s)(\*([^\s*](?:[^*]*[^\s*])?)\*)$", "italic"),
        mark_input_rule(r"(?:^|\s)(_([^\s_](?:[^_]*[^\s_])?)_)$", "italic"),
        mark_input_rule(r"(?:^|\s)(~~([^\s~](?:[^~]*[^\s~])?)~~)$", "strike"),
        mark_input_rule(r"(?:^|\s)(`([^\s`](?:[^`]*[^\s`])?)`)$", "code"),
    ]
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use ferropress_core::block::{BlockKind, InlineRun};
    use rinch_editor_core::{EditorState, Fragment, Schema, apply_input_rules};

    use super::MarkdownShortcuts;
    use crate::doc_to_block_tree;

    /// A document of one paragraph holding `text`, with the shortcuts installed.
    fn state_with(text: &str) -> EditorState {
        let s = Rc::new(Schema::starter_kit());
        let para = s
            .branch("paragraph", Fragment::from_node(s.text(text).unwrap()))
            .unwrap();
        let doc = s.branch("doc", Fragment::from_node(para)).unwrap();
        EditorState::create(s, doc, vec![Rc::new(MarkdownShortcuts)])
    }

    /// Type `typed` at the end of a paragraph holding `before`: the saved block, or
    /// `None` when no shortcut fired.
    fn typed(before: &str, typed: &str) -> Option<BlockKind> {
        let state = state_with(before);
        // Position 1 opens the paragraph; its text follows.
        let pos = 1 + before.chars().count();
        let tr = apply_input_rules(&state, state.input_rules(), pos, typed)?;
        let next = state.apply(tr);
        let tree = doc_to_block_tree(&next.doc.to_doc().unwrap());
        Some(tree.blocks[0].kind.clone())
    }

    fn runs(kind: &BlockKind) -> &[InlineRun] {
        match kind {
            BlockKind::Paragraph { runs, .. } => runs,
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    #[test]
    fn block_shortcuts_make_blocks_the_save_keeps() {
        assert_eq!(
            typed("##", " "),
            Some(BlockKind::Heading {
                level: 2,
                runs: Vec::new(),
                align: None,
                font_size: None
            })
        );
        assert_eq!(
            typed("``", "`").map(|k| matches!(k, BlockKind::Code { .. })),
            Some(true)
        );
        assert_eq!(typed(">", " "), Some(BlockKind::Quote { runs: Vec::new() }));
        assert_eq!(typed("-", " "), Some(BlockKind::List { ordered: false }));
        assert_eq!(typed("1.", " "), Some(BlockKind::List { ordered: true }));
    }

    #[test]
    fn a_numbered_list_starts_at_one_whatever_was_typed() {
        let state = state_with("3.");
        let tr = apply_input_rules(&state, state.input_rules(), 3, " ").unwrap();
        let next = state.apply(tr);
        let list = next.doc.child(0);
        assert_eq!(list.type_name(), "ordered_list");
        // Unset: the schema default, 1.
        assert_eq!(list.attrs().get_int("start"), None);
    }

    #[test]
    fn mark_shortcuts_make_marks_the_save_keeps() {
        for (before, last, mark) in [
            ("**hi*", "*", "bold"),
            ("_hi", "_", "italic"),
            ("~~hi~", "~", "strike"),
            ("`hi", "`", "code"),
        ] {
            let kind =
                typed(before, last).unwrap_or_else(|| panic!("{before}{last} fired nothing"));
            let runs = runs(&kind);
            assert_eq!(runs.len(), 1, "{before}{last}");
            assert_eq!(runs[0].text, "hi");
            assert_eq!(runs[0].marks, [mark]);
        }
    }

    #[test]
    fn shortcuts_the_save_would_lose_stay_literal_text() {
        // Task list, highlight.
        assert_eq!(typed("[ ]", " "), None);
        assert_eq!(typed("==hi=", "="), None);
    }
}
