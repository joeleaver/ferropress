//! Building inline runs (text with marks, links and colours) from HTML text, the way a
//! browser lays it out: runs of whitespace are one space, a `<br>` is a line
//! break (`\n` in a run), and the space around a line break or at either end of a
//! block is not shown.

use std::rc::Rc;

use ego_tree::NodeId;
use ferropress_core::InlineRun;

/// The marks Ferropress renders, in the order a run lists them.
pub(crate) const MARKS: [&str; 5] = ["bold", "italic", "underline", "strikethrough", "code"];

/// The marks, link and colour in effect at a point in the HTML.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Style {
    marks: Vec<&'static str>,
    pub(crate) href: Option<String>,
    /// Whether the link opens a new window.
    new_window: bool,
    /// The text colour its words keep ([`super::text_color`]).
    color: Option<Rc<str>>,
}

impl Style {
    /// This style with `mark` added (kept in [`MARKS`] order).
    pub(crate) fn with_mark(&self, mark: &'static str) -> Style {
        let mut next = self.clone();
        if !next.marks.contains(&mark) {
            next.marks.push(mark);
            next.marks
                .sort_by_key(|m| MARKS.iter().position(|k| k == m).unwrap_or(usize::MAX));
        }
        next
    }

    /// This style, linking to `href` (`None`: not a link), in a new window or not.
    pub(crate) fn with_link(&self, href: Option<String>, new_window: bool) -> Style {
        Style {
            marks: self.marks.clone(),
            new_window: new_window && href.is_some(),
            href,
            color: self.color.clone(),
        }
    }

    /// This style, in the text colour `color` (`None`: the theme's).
    pub(crate) fn with_color(&self, color: Option<Rc<str>>) -> Style {
        Style {
            color,
            ..self.clone()
        }
    }
}

/// Inline runs being collected for one block.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    runs: Vec<(Style, String)>,
    /// The text nodes the words came from, for the account of their font size
    /// ([`super::font_size::worn`]).
    nodes: Vec<NodeId>,
}

/// Whitespace as HTML collapses it (not the no-break space).
fn is_html_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

impl Runs {
    fn ends_in_space_or_break(&self) -> bool {
        match self.runs.last() {
            None => true,
            Some((_, t)) => t.ends_with(' ') || t.ends_with('\n') || t.is_empty(),
        }
    }

    fn push_raw(&mut self, style: &Style, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.runs.last_mut() {
            Some((s, t)) if s == style => t.push_str(text),
            _ => self.runs.push((style.clone(), text.to_owned())),
        }
    }

    /// The words that follow are from the text node `node`.
    pub(crate) fn at_node(&mut self, node: NodeId) {
        if self.nodes.last() != Some(&node) {
            self.nodes.push(node);
        }
    }

    /// [`Self::take`], with the text nodes the runs came from.
    pub(crate) fn take_from(&mut self) -> (Vec<InlineRun>, Vec<NodeId>) {
        let nodes = std::mem::take(&mut self.nodes);
        (self.take(), nodes)
    }

    /// Text whose whitespace collapses.
    pub(crate) fn text(&mut self, style: &Style, text: &str) {
        let mut out = String::with_capacity(text.len());
        let mut pending_space = false;
        for c in text.chars() {
            if is_html_space(c) {
                pending_space = true;
                continue;
            }
            if pending_space && !(out.is_empty() && self.ends_in_space_or_break()) {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
        if pending_space && !(out.is_empty() && self.ends_in_space_or_break()) {
            out.push(' ');
        }
        self.push_raw(style, &out);
    }

    /// Text shown as written (inside `<pre>`): only `\r` is dropped.
    pub(crate) fn preformatted(&mut self, style: &Style, text: &str) {
        self.push_raw(style, &text.replace('\r', ""));
    }

    /// A line break. The space before it is not shown.
    pub(crate) fn line_break(&mut self, style: &Style) {
        if let Some((_, t)) = self.runs.last_mut() {
            while t.ends_with(' ') {
                t.pop();
            }
        }
        self.push_raw(style, "\n");
    }

    /// Start a new line unless the runs are empty or already at one (between two
    /// blocks folded into one run of text, such as a quote's paragraphs).
    pub(crate) fn separate(&mut self, style: &Style) {
        if self.has_text() && !self.runs.last().is_some_and(|(_, t)| t.ends_with('\n')) {
            self.line_break(style);
        }
    }

    /// Whether anything but whitespace has been collected (a no-break space counts:
    /// `<p>&nbsp;</p>` is WordPress's spacer paragraph).
    pub(crate) fn has_text(&self) -> bool {
        self.runs
            .iter()
            .any(|(_, t)| t.chars().any(|c| !is_html_space(c)))
    }

    /// The collected runs, trimmed of the whitespace and line breaks at either end
    /// and of runs left empty; the collector is left empty.
    pub(crate) fn take(&mut self) -> Vec<InlineRun> {
        let mut runs = std::mem::take(&mut self.runs);
        while let Some((_, t)) = runs.first_mut() {
            let trimmed = t.trim_start_matches(is_html_space).to_owned();
            if trimmed.is_empty() {
                runs.remove(0);
            } else {
                *t = trimmed;
                break;
            }
        }
        while let Some((_, t)) = runs.last_mut() {
            let trimmed = t.trim_end_matches(is_html_space).to_owned();
            if trimmed.is_empty() {
                runs.pop();
            } else {
                *t = trimmed;
                break;
            }
        }
        runs.into_iter()
            .filter(|(_, t)| !t.is_empty())
            .map(|(style, text)| InlineRun {
                text,
                marks: style.marks.iter().map(|m| (*m).to_owned()).collect(),
                href: style.href,
                new_window: style.new_window,
                color: style.color.map(|c| c.to_string()),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(runs: &[InlineRun]) -> Vec<&str> {
        runs.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn collapses_whitespace_across_runs_and_trims_the_ends() {
        let plain = Style::default();
        let bold = plain.with_mark("bold");
        let mut r = Runs::default();
        r.text(&plain, "\n  Hello   ");
        r.text(&bold, "  big ");
        r.text(&plain, " world \n");
        let runs = r.take();
        assert_eq!(texts(&runs), ["Hello ", "big ", "world"]);
        assert_eq!(runs[1].marks, ["bold"]);
    }

    #[test]
    fn line_breaks_eat_the_space_before_them() {
        let s = Style::default();
        let mut r = Runs::default();
        r.text(&s, "one ");
        r.line_break(&s);
        r.text(&s, " two");
        r.line_break(&s);
        assert_eq!(texts(&r.take()), ["one\ntwo"]);
    }

    #[test]
    fn nbsp_is_text_and_marks_keep_their_order() {
        let mut r = Runs::default();
        r.text(&Style::default(), "\u{a0}");
        assert!(r.has_text());
        assert_eq!(texts(&r.take()), ["\u{a0}"]);
        let s = Style::default().with_mark("code").with_mark("bold");
        let mut r = Runs::default();
        r.text(&s, "x");
        assert_eq!(r.take()[0].marks, ["bold", "code"]);
    }

    #[test]
    fn same_style_merges_and_links_split() {
        let a = Style::default().with_link(Some("/a".into()), false);
        let mut r = Runs::default();
        r.text(&a, "x");
        r.text(&a, "y");
        r.text(&Style::default().with_link(Some("/a".into()), true), "w");
        r.text(&Style::default(), "z");
        let runs = r.take();
        assert_eq!(texts(&runs), ["xy", "w", "z"]);
        assert_eq!(runs[0].href.as_deref(), Some("/a"));
        assert!(!runs[0].new_window);
        assert!(runs[1].new_window);
    }
}
