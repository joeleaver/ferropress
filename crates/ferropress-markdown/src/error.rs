//! The parse error: what was wrong, where, and what to do instead.

use std::fmt;

/// Markdown that cannot become a [`BlockTree`](ferropress_core::BlockTree).
///
/// The message is written for the author of the Markdown (often an AI agent): it
/// names the construct, says why the block model cannot hold it, and suggests
/// the fix. [`fmt::Display`] prefixes the position: `line 3, column 1: …`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownError {
    /// 1-based line of the offending construct.
    pub line: usize,
    /// 1-based column (in characters) of the offending construct.
    pub column: usize,
    /// What is wrong and how to fix it.
    pub message: String,
}

impl MarkdownError {
    /// An error at byte `offset` of `source`.
    pub(crate) fn at(source: &str, offset: usize, message: impl Into<String>) -> Self {
        let offset = offset.min(source.len());
        // `offset` comes from the parser's event ranges, which are char
        // boundaries; fall back to the nearest earlier boundary regardless.
        let mut offset = offset;
        while !source.is_char_boundary(offset) {
            offset -= 1;
        }
        let before = &source[..offset];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let column = before[line_start..].chars().count() + 1;
        Self {
            line,
            column,
            message: message.into(),
        }
    }
}

impl fmt::Display for MarkdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

impl std::error::Error for MarkdownError {}
