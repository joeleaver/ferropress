//! The inline-mark vocabulary shared by both directions.
//!
//! The editor writes `"bold"`, `"italic"`, `"strike"`, `"code"` and
//! `"underline"`; the renderer also accepts the aliases `"strong"`, `"em"` and
//! `"strikethrough"`. Markdown can express all of them but underline.

/// A mark Markdown can express. The derived order is the canonical order marks
/// are listed in on a parsed run (and the nesting order the writer opens them in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Mark {
    /// The editor's name for the mark, as stored on an `InlineRun`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Mark::Bold => "bold",
            Mark::Italic => "italic",
            Mark::Strike => "strike",
            Mark::Code => "code",
        }
    }

    /// Read a stored mark name, accepting the renderer's aliases. `None` for a
    /// mark Markdown cannot express (`"underline"`, or a name the renderer does
    /// not know and drops).
    pub(crate) fn from_name(name: &str) -> Option<Mark> {
        match name {
            "bold" | "strong" => Some(Mark::Bold),
            "italic" | "em" => Some(Mark::Italic),
            "strike" | "strikethrough" => Some(Mark::Strike),
            "code" => Some(Mark::Code),
            _ => None,
        }
    }
}

/// The stored form of a mark set: editor names, deduplicated, canonical order.
pub(crate) fn names(marks: &[Mark]) -> Vec<String> {
    let mut sorted = marks.to_vec();
    sorted.sort();
    sorted.dedup();
    sorted.into_iter().map(|m| m.name().to_owned()).collect()
}
