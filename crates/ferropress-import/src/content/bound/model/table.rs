//! The tree builder's insertion modes, as far as the model follows them: the
//! `<body>` rules, and the table modes.
//!
//! The tree builder's mode is that of the topmost table element it has open
//! (a table, section, row, cell, caption or column group; it resets it so when
//! it pops one, and sets it so when it pushes one). Those are never clones, and
//! have no element of their own but an entry's (the parts a table implies are
//! entries too), so when the topmost entry that may be one is sure, with the
//! entries of its table below it, sure, in order and with no entry between
//! them, the model knows the mode ([`Mode::Known`]). Otherwise
//! ([`Mode::Unknown`]) a table tag may close anything from the lowest table
//! element up, and any other token may close a column group, which takes no
//! other content.

use html5ever::tokenizer::Tag;

use super::{Model, Ns};

/// The elements that set a table mode.
const MODES: [&str; 9] = [
    "caption", "colgroup", "table", "tbody", "td", "tfoot", "th", "thead", "tr",
];

const SECTIONS: [&str; 3] = ["tbody", "tfoot", "thead"];

/// The tags with rules of their own in the table modes.
const TABLE_TAGS: [&str; 10] = [
    "caption", "col", "colgroup", "table", "tbody", "td", "tfoot", "th", "thead", "tr",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Table,
    Section,
    Row,
    Cell,
    Caption,
    ColumnGroup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// In `<body>`: no table element open.
    Body,
    /// In a table mode, set by the entry at this index.
    Known(Kind, usize),
    Unknown,
}

impl Model {
    pub(super) fn mode(&self) -> Mode {
        let Some(m) = self.open.iter().rposition(|e| e.html_named(&MODES)) else {
            return Mode::Body;
        };
        let e = &self.open[m];
        if !e.sure_html() {
            return Mode::Unknown;
        }
        let (kind, below): (Kind, &[&[&str]]) = match &*e.name {
            "table" => (Kind::Table, &[]),
            "tbody" | "thead" | "tfoot" => (Kind::Section, &[&["table"]]),
            "tr" => (Kind::Row, &[&SECTIONS, &["table"]]),
            "td" | "th" => (Kind::Cell, &[&["tr"], &SECTIONS, &["table"]]),
            "caption" => (Kind::Caption, &[&["table"]]),
            _ => (Kind::ColumnGroup, &[&["table"]]),
        };
        for (k, names) in below.iter().enumerate() {
            let part = m.checked_sub(k + 1).map(|j| &self.open[j]);
            if !part.is_some_and(|p| p.sure_html() && p.is(names)) {
                return Mode::Unknown;
            }
        }
        // A column group is the current node while it sets the mode: nothing
        // else opens in it.
        if kind == Kind::ColumnGroup && (m + 1 != self.open.len() || e.clones_above) {
            return Mode::Unknown;
        }
        Mode::Known(kind, m)
    }

    /// A start tag read as HTML (`certain`: the model is sure it is). Returns
    /// the element it pushes, if any, and whether certainly.
    pub(super) fn html_start(&mut self, tag: &Tag, certain: bool) -> Option<(Ns, bool)> {
        let name = &*tag.name;
        if self.over {
            // Past what the model follows (a cut may then have left the
            // entries as they were).
            return None;
        }
        if name == "template" {
            // Templates are not followed: their content is read in modes of
            // its own.
            self.over = true;
            return None;
        }
        let table_tag = TABLE_TAGS.contains(&name);
        let (kind, m) = match self.mode() {
            Mode::Body => return self.body_start(tag, certain),
            Mode::Known(kind, m) => (kind, m),
            Mode::Unknown => {
                if !table_tag {
                    // In a table mode, `<input type=hidden>` and `<form>` push
                    // nothing and close nothing: by the `<body>` rules, read
                    // as uncertain, they close only what may be closed.
                    let certain = certain && !matches!(name, "input" | "form");
                    if let Some(low) = self.lowest(&["colgroup"]) {
                        self.unsure_from(low);
                    }
                    return self.body_start(tag, certain);
                }
                if let Some(low) = self.lowest(&MODES) {
                    self.unsure_from(low);
                }
                // It may close any table element, then push what it would
                // in any table mode, and its implied parts.
                return match name {
                    // Pushed in every mode (closing a `p` in some).
                    "table" => self.body_start(tag, certain),
                    "td" | "th" | "caption" => {
                        self.over = true;
                        None
                    }
                    "col" => {
                        self.push("colgroup".into(), Ns::Html, false, None);
                        None
                    }
                    "tr" => {
                        self.push("tbody".into(), Ns::Html, false, None);
                        Some((Ns::Html, false))
                    }
                    _ => Some((Ns::Html, false)),
                };
            }
        };
        let pushed = Some((Ns::Html, certain));
        match (kind, name) {
            (Kind::Table, "caption" | "colgroup" | "tbody" | "thead" | "tfoot") => {
                self.cut(m + 1, false, certain);
                pushed
            }
            (Kind::Table, "col") => {
                self.cut(m + 1, false, certain);
                self.push("colgroup".into(), Ns::Html, certain, None);
                None
            }
            (Kind::Table, "td" | "th" | "tr") => {
                self.cut(m + 1, false, certain);
                self.push("tbody".into(), Ns::Html, certain, None);
                self.html_start(tag, certain)
            }
            (Kind::Section, "tr") => {
                self.cut(m + 1, false, certain);
                pushed
            }
            (Kind::Section, "td" | "th") => {
                self.cut(m + 1, false, certain);
                self.push("tr".into(), Ns::Html, certain, None);
                self.html_start(tag, certain)
            }
            (Kind::Section, "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead") => {
                self.cut(m, false, certain);
                self.html_start(tag, certain)
            }
            (Kind::Row, "td" | "th") => {
                self.cut(m + 1, false, certain);
                pushed
            }
            (Kind::Row, "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr") => {
                self.cut(m, false, certain);
                self.html_start(tag, certain)
            }
            // In a section or row, `<table>` is read as in the table.
            (Kind::Table | Kind::Section | Kind::Row, "table") => {
                let table = self.open[..=m]
                    .iter()
                    .rposition(|e| e.is(&["table"]))
                    .expect("a table below a known mode");
                self.cut(table, false, certain);
                self.html_start(tag, certain)
            }
            (Kind::Cell, n) if table_tag && n != "table" => {
                self.cut(m, true, certain);
                self.html_start(tag, certain)
            }
            (Kind::Caption, n) if table_tag && n != "table" => {
                self.cut(m, true, certain);
                self.html_start(tag, certain)
            }
            // The table rules put these in the table, and pop them.
            (Kind::Table | Kind::Section | Kind::Row, "input") if hidden(tag) => None,
            (Kind::Table | Kind::Section | Kind::Row, "form") => {
                self.form = true;
                None
            }
            (Kind::ColumnGroup, "col" | "html") => None,
            (Kind::ColumnGroup, _) => {
                self.cut(m, false, certain);
                self.html_start(tag, certain)
            }
            // Anything else, by the `<body>` rules (in a table, the element
            // goes before it in the tree, but on the stack all the same).
            _ => self.body_start(tag, certain),
        }
    }

    /// An end tag read as HTML.
    pub(super) fn html_end(&mut self, name: &str, certain: bool) {
        if self.over {
            return;
        }
        let table_tag = TABLE_TAGS.contains(&name);
        let (kind, m) = match self.mode() {
            Mode::Body => return self.body_end(name, certain),
            Mode::Known(kind, m) => (kind, m),
            Mode::Unknown => {
                let low = if table_tag {
                    self.lowest(&MODES)
                } else {
                    self.lowest(&["colgroup"])
                };
                if let Some(low) = low {
                    self.unsure_from(low);
                }
                if !table_tag {
                    self.body_end(name, certain);
                }
                return;
            }
        };
        // Whether the entry `back` below the mode's is named `n`.
        let named = |model: &Model, back: usize, n: &str| &*model.open[m - back].name == n;
        match (kind, name) {
            (Kind::Table, "table") => self.cut(m, false, certain),
            (Kind::Section, n) if SECTIONS.contains(&n) => {
                if named(self, 0, n) {
                    self.cut(m, false, certain);
                }
            }
            (Kind::Section, "table") => {
                self.cut(m, false, certain);
                self.html_end(name, certain);
            }
            (Kind::Row, "tr") => self.cut(m, false, certain),
            (Kind::Row, "table") => {
                self.cut(m, false, certain);
                self.html_end(name, certain);
            }
            (Kind::Row, n) if SECTIONS.contains(&n) => {
                if named(self, 1, n) {
                    self.cut(m, false, certain);
                    self.html_end(name, certain);
                }
            }
            (Kind::Cell, "td" | "th") => {
                if named(self, 0, name) {
                    self.cut(m, true, certain);
                }
            }
            (Kind::Cell, "table" | "tr") => {
                self.cut(m, true, certain);
                self.html_end(name, certain);
            }
            (Kind::Cell, n) if SECTIONS.contains(&n) => {
                if named(self, 2, n) {
                    self.cut(m, true, certain);
                    self.html_end(name, certain);
                }
            }
            (Kind::Caption, "caption") => self.cut(m, true, certain),
            (Kind::Caption, "table") => {
                self.cut(m, true, certain);
                self.html_end(name, certain);
            }
            (Kind::ColumnGroup, "colgroup") => self.cut(m, false, certain),
            // `</col>` is ignored here: the colgroup stays open.
            (Kind::ColumnGroup, "col" | "template") => {}
            (Kind::ColumnGroup, _) => {
                self.cut(m, false, certain);
                self.html_end(name, certain);
            }
            // The table modes ignore the rest of the table's end tags (and
            // `</body>`, `</html>`), and read others by the `<body>` rules.
            (_, n) if table_tag || matches!(n, "body" | "html") => {}
            _ => self.body_end(name, certain),
        }
    }

    /// Text read as HTML (`certain`: certainly).
    pub(super) fn table_text(&mut self, ws: bool, certain: bool) {
        match self.mode() {
            Mode::Known(Kind::Table | Kind::Section | Kind::Row, m)
                if ws && m + 1 == self.open.len() && !self.open[m].clones_above =>
            {
                // Whitespace in a table goes into it as it is.
            }
            Mode::Known(Kind::ColumnGroup, m) => {
                if !ws {
                    // Anything but whitespace closes the column group, then is
                    // read in the table.
                    self.cut(m, false, certain);
                    self.reconstruct();
                }
            }
            Mode::Unknown => {
                if let Some(low) = self.lowest(&["colgroup"]) {
                    self.unsure_from(low);
                }
                self.reconstruct();
            }
            _ => self.reconstruct(),
        }
    }
}

/// Whether an `<input>` is of type `hidden`, which the table rules keep in the
/// table.
fn hidden(tag: &Tag) -> bool {
    tag.attrs
        .iter()
        .any(|a| &*a.name.local == "type" && a.value.eq_ignore_ascii_case("hidden"))
}
