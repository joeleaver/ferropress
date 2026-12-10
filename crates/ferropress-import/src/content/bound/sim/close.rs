//! How tags close the model's entries: what the tree builder certainly closes
//! (the entries come off), and what it only may (they stay, no longer sure).
//!
//! A tag that closes an element in scope with everything above it (`</p>`,
//! `</div>`, `<p>`, `<li>`, `<td>`, …) takes the entries off when the topmost
//! entry it may close is sure and HTML and no entry above it may end the scope:
//! the tree builder then certainly has that element open and in scope, the
//! topmost of its name (every element it has of that name is an entry, so none
//! is above), and closes it with everything above. The formatting elements among
//! those stay in its list of active formatting elements, unless the tag clears
//! that list back to the element's own marker ([`super::afe`]).

use super::super::names::{
    BLOCK_ENDS, HEADINGS, IMPLIED, TABLE_OPEN, closes_by_rule, closes_p, is_special,
};
use super::{MARKERS, Ns, Open, SCOPE_POINTS, Sim, min};

/// What a start tag closed for certain (so only the rest may still close).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Settled {
    /// Whether it closes a `p` (in button scope).
    pub(super) p: bool,
    /// What its own rule closes (`<li>` an item, a heading a current heading,
    /// `<a>` an earlier `a`).
    pub(super) own: bool,
}

/// What ends a scope the tree builder looks for an element in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Default,
    Button,
    ListItem,
    /// Table scope, for a cell a tag closes in a row: every element that sets
    /// a table mode ends it too here (none can be open in a cell).
    Cell,
    /// The same, cells included, for a row.
    Row,
}

impl Scope {
    /// Whether `e` may end the scope (or, for a column group, a template's
    /// column group and a select, set a mode that reads the tag otherwise).
    fn may_end(self, e: &Open) -> bool {
        let html = e.maybe_html()
            && (e.is(&["colgroup", "html", "table", "template"])
                || match self {
                    Scope::Default | Scope::Button | Scope::ListItem => {
                        e.is(&[
                            "applet", "caption", "marquee", "object", "select", "td", "th",
                        ]) || (self == Scope::Button && e.is(&["button"]))
                            || (self == Scope::ListItem && e.is(&["ol", "ul"]))
                    }
                    Scope::Cell | Scope::Row => {
                        e.is(&["caption", "select", "tbody", "tfoot", "thead", "tr"])
                            || (self == Scope::Row && e.is(&["td", "th"]))
                    }
                });
        let foreign = e.ns != Ns::Html
            && matches!(self, Scope::Default | Scope::Button | Scope::ListItem)
            && e.is(&SCOPE_POINTS);
        html || foreign
    }
}

/// How the tree builder treats its list of active formatting elements as it
/// closes an element: as an adoption agency (which takes the formatting
/// element off), clearing it back to the element's marker, or not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ends {
    Adoption,
    Clears,
    Pops,
}

impl Ends {
    /// How an end tag `name` closes its element.
    fn of(name: &str) -> Ends {
        if MARKERS.contains(&name) {
            Ends::Clears
        } else if super::FORMATTING.contains(&name) {
            Ends::Adoption
        } else {
            Ends::Pops
        }
    }
}

/// What a closing found.
#[derive(Debug, PartialEq, Eq)]
enum Closing {
    /// Closed, for certain.
    Closed,
    /// No entry to close: the tree builder has no such element open.
    None,
    /// The tree builder may close the topmost entry, or one below it, or none.
    Unsure,
}

impl Sim {
    /// The closing a start tag read as HTML certainly does.
    pub(super) fn close_by_start(&mut self, name: &str) -> Settled {
        let mut settled = Settled::default();
        match name {
            "li" => settled.own = self.close_item(&["li"]),
            "dd" | "dt" => settled.own = self.close_item(&["dd", "dt"]),
            "td" | "th" => self.close_cell(),
            "tr" => {
                self.close_cell();
                if self.close_in_scope(&["tr"], Scope::Row, Ends::Pops) != Closing::Closed {
                    self.pop_chain(&[&["tr"]]);
                }
            }
            "tbody" | "thead" | "tfoot" => {
                self.pop_chain(&[&["td", "th"]]);
                self.pop_chain(&[&["tr"]]);
                self.pop_chain(&[&["tbody", "thead", "tfoot"]]);
            }
            "a" => settled.own = self.misnested_a(),
            _ => {}
        }
        // (A table closes a `p` too: a fragment is parsed in no-quirks mode,
        // which only a DOCTYPE read before any content could change.)
        // A `<form>` with the form element pointer set is ignored.
        if closes_p(name) && !(name == "form" && self.form_may_be_set) {
            settled.p = match self.close_in_scope(&["p"], Scope::Button, Ends::Pops) {
                Closing::Closed | Closing::None => true,
                Closing::Unsure => {
                    self.pop_chain(&[&["p"]]);
                    false
                }
            };
        }
        if HEADINGS.contains(&name) {
            settled.own = settled.p && self.close_current_heading();
        }
        settled
    }

    /// The lowest entry the HTML rules for a start tag `name` may close, past
    /// what [`Self::close_by_start`] settled.
    pub(super) fn html_start_closes(&self, name: &str, settled: Settled) -> Option<usize> {
        let mut low = self.lowest_named(&["colgroup"]);
        if closes_p(name) && !settled.p {
            low = min(low, self.lowest_named(&["p"]));
        }
        let names: &[&str] = match name {
            _ if settled.own => &[],
            n if HEADINGS.contains(&n) => &HEADINGS,
            "li" => &["li"],
            "dd" | "dt" => &["dd", "dt"],
            "button" => &["button"],
            "select" | "input" => &["select"],
            "hr" | "option" | "optgroup" | "rb" | "rtc" | "rp" | "rt" => &IMPLIED,
            n if super::super::names::TABLE_PARTS.contains(&n) || n == "tr" => {
                return min(low, self.table_part_closes(name));
            }
            _ => &[],
        };
        min(low, self.lowest_named(names))
    }

    /// The lowest entry a table part's start tag may close: in a table mode,
    /// only what is above the table, section or row it is read in (a table's
    /// start tag closes that table).
    fn table_part_closes(&self, name: &str) -> Option<usize> {
        let context: &[&str] = match name {
            "table" => return self.lowest_named(&["table", "template"]),
            "td" | "th" => &["table", "template", "tbody", "tfoot", "thead", "tr"],
            "tr" => &["table", "template", "tbody", "tfoot", "thead"],
            _ => &["table", "template"],
        };
        match self
            .open
            .iter()
            .rposition(|e| e.sure && e.ns == Ns::Html && e.is(context))
        {
            Some(at) => Some(at + 1),
            None => self.lowest_named(&["table", "template"]),
        }
    }

    /// Close the topmost entry named in `names`, with all above it, where the
    /// tree builder certainly does (see the module documentation).
    fn close_in_scope(&mut self, names: &[&str], scope: Scope, ends: Ends) -> Closing {
        let Some(at) = self
            .open
            .iter()
            .rposition(|e| e.is(names) && e.maybe_html())
        else {
            return Closing::None;
        };
        let e = &self.open[at];
        if e.ns == Ns::Html
            && e.sure
            && !self.col_in_template
            && !self.open[at + 1..].iter().any(|e| scope.may_end(e))
        {
            self.close(at, ends);
            Closing::Closed
        } else {
            Closing::Unsure
        }
    }

    /// `<td>`, `<th>` and `<tr>` close the cell they are read in.
    fn close_cell(&mut self) {
        if self.close_in_scope(&["td", "th"], Scope::Cell, Ends::Clears) != Closing::Closed {
            self.pop_chain(&[&["td", "th"]]);
        }
    }

    /// `</table>` read as HTML where the entry the tree builder takes its mode
    /// from is a sure table: it is in the table mode, with only elements it put
    /// in the table's place above the table (none of them a template, which
    /// would set the mode), so it closes the table with all above. True if so.
    pub(super) fn close_table(&mut self) -> bool {
        let mode = self.open.iter().rposition(|e| {
            e.maybe_html()
                && e.is(&[
                    "caption", "colgroup", "select", "table", "tbody", "td", "template", "tfoot",
                    "th", "thead", "tr",
                ])
        });
        let Some(at) = mode else { return false };
        let e = &self.open[at];
        if self.col_in_template || !(e.sure && e.ns == Ns::Html && e.is(&["table"])) {
            return false;
        }
        self.close(at, Ends::Pops);
        true
    }

    /// A row's, section's or table's end tag read in a cell: when the cell is
    /// certainly the element whose mode the tree builder is in, and the element
    /// named is certainly in table scope, it closes the cell (clearing the list
    /// of active formatting elements to its marker) before the rest.
    pub(super) fn close_cell_for(&mut self, name: &str) {
        let Some(cell) = self.open.iter().rposition(|e| {
            e.maybe_html()
                && e.is(&[
                    "caption", "colgroup", "select", "table", "tbody", "td", "template", "tfoot",
                    "th", "thead", "tr",
                ])
        }) else {
            return;
        };
        let e = &self.open[cell];
        if !(e.ns == Ns::Html && e.sure && e.is(&["td", "th"])) || self.col_in_template {
            return;
        }
        // What the cell is in, below it: its row (or the section or table that
        // implies one), the row's section (or the table that implies a `tbody`),
        // the table. A template between makes the rest uncertain.
        let sure = |e: &Open, names: &[&str]| e.ns == Ns::Html && e.sure && e.is(names);
        let mut below = self.open[..cell].iter().rev().filter(|e| {
            e.maybe_html() && e.is(&["table", "tbody", "template", "tfoot", "thead", "tr"])
        });
        let certain = match name {
            "tr" => below
                .next()
                .is_some_and(|e| sure(e, &["table", "tbody", "tfoot", "thead", "tr"])),
            "table" => below
                .find(|e| e.is(&["table", "template"]))
                .is_some_and(|e| sure(e, &["table"])),
            _ => below.find(|e| !e.is(&["tr"])).is_some_and(|e| {
                sure(e, std::slice::from_ref(&name)) || (name == "tbody" && sure(e, &["table"]))
            }),
        };
        if certain {
            self.close(cell, Ends::Clears);
        }
    }

    /// `<li>` (`names`: `li`) or `<dd>` and `<dt>`: the tree builder looks down
    /// its stack for one, past no special element but `address`, `div` and `p`,
    /// and closes it with all above. Whether that is settled.
    fn close_item(&mut self, names: &[&str]) -> bool {
        for at in (0..self.open.len()).rev() {
            let e = &self.open[at];
            if !e.maybe_html() {
                // html5ever counts no SVG or MathML element special.
                continue;
            }
            if e.is(names) {
                if e.ns == Ns::Html && e.sure {
                    self.close(at, Ends::Pops);
                    return true;
                }
                break;
            }
            if is_special(&e.name) && !e.is(&["address", "div", "p"]) {
                // The walk stops here if the tree builder has it open.
                if e.special() && e.sure {
                    return true;
                }
                break;
            }
        }
        if self.open.iter().all(|e| !e.is(names)) {
            return true;
        }
        self.pop_chain(&[&["p"], names]);
        false
    }

    /// A heading's start tag closes a current heading (after a `p`): settled
    /// when the top entry is certainly the tree builder's current node, or when
    /// no entry that may be (those down to the first sure one; elements the
    /// tree builder made itself are formatting elements) may be a heading.
    fn close_current_heading(&mut self) -> bool {
        let Some(top) = self.open.last() else {
            return true;
        };
        if top.ns == Ns::Html && top.sure && !top.clones_above && top.is(&HEADINGS) {
            self.close(self.open.len() - 1, Ends::Pops);
            return true;
        }
        for e in self.open.iter().rev() {
            if e.maybe_html() && e.is(&HEADINGS) {
                return false;
            }
            if e.sure {
                return true;
            }
        }
        true
    }

    /// An end tag read as HTML that closes an element in scope with all above
    /// it: whether that is settled.
    pub(super) fn close_by_rule(&mut self, name: &str) -> bool {
        let (names, scope): (&[&str], Scope) = match name {
            "p" => (&["p"], Scope::Button),
            "li" => (&["li"], Scope::ListItem),
            "dd" | "dt" => (std::slice::from_ref(&name), Scope::Default),
            n if HEADINGS.contains(&n) => (&HEADINGS, Scope::Default),
            n if BLOCK_ENDS.contains(&n) => (std::slice::from_ref(&name), Scope::Default),
            _ => return false,
        };
        self.close_in_scope(names, scope, Ends::Pops) != Closing::Unsure
    }

    /// Any other end tag read as HTML, but a formatting element's: the tree
    /// builder walks down from its current node to the first element of that
    /// name, past no special element, and closes it with all above. Settled when
    /// the topmost entry of that name is sure and no entry above it may be
    /// special.
    pub(super) fn close_by_name(&mut self, name: &str) -> bool {
        if closes_by_rule(name) || super::FORMATTING.contains(&name) || self.col_in_template {
            return false;
        }
        let Some(at) = self
            .open
            .iter()
            .rposition(|e| &*e.name == name && e.maybe_html())
        else {
            // No element of that name to close: the walk stops at a special
            // element or the fragment's root.
            return true;
        };
        let e = &self.open[at];
        if e.ns == Ns::Html
            && e.sure
            && !self.open[at + 1..]
                .iter()
                .any(|e| e.maybe_html() && is_special(&e.name))
        {
            self.close(at, Ends::Pops);
            true
        } else {
            false
        }
    }

    /// A formatting element's end tag read as HTML: the adoption agency for the
    /// topmost entry of that name, when it is sure (so the last of that name in
    /// the list of active formatting elements, there being no ghost of that
    /// name), in scope, and has no special element above it (no furthest block),
    /// closes the element with all above. Whether it did.
    pub(super) fn adopt(&mut self, name: &str) -> bool {
        if !super::FORMATTING.contains(&name) || self.col_in_template || self.ghost_named(name) {
            return false;
        }
        let Some(at) = self
            .open
            .iter()
            .rposition(|e| &*e.name == name && e.maybe_html())
        else {
            return false;
        };
        if self.open[at].ns == Ns::Html && self.open[at].sure && self.clear_above(at) {
            self.close(at, Ends::Adoption);
            true
        } else {
            false
        }
    }

    /// No entry above `at` may end the default scope.
    pub(super) fn in_scope_above(&self, at: usize) -> bool {
        !self.open[at + 1..]
            .iter()
            .any(|e| Scope::Default.may_end(e))
    }

    /// No entry above `at` may end the default scope or be special.
    pub(super) fn clear_above(&self, at: usize) -> bool {
        !self.open[at + 1..]
            .iter()
            .any(|e| Scope::Default.may_end(e) || (e.maybe_html() && is_special(&e.name)))
    }

    /// The closing an end tag certainly does otherwise: the top entry when it is
    /// the one named, or one that is sure with only entries above it that the
    /// tree builder closes with it.
    pub(super) fn close_by_end(&mut self, name: &str) {
        let ends = Ends::of(name);
        // The adoption agency closes the last element of that name in the list
        // of active formatting elements: when that may be a ghost, it may close
        // nothing.
        if ends == Ends::Adoption && self.ghost_named(name) {
            self.forget_ghost(name);
            return;
        }
        if self.open.last().is_some_and(|e| &*e.name == name) {
            self.close(self.open.len() - 1, ends);
            return;
        }
        // A sure HTML element under only SVG or MathML elements, none of which
        // bounds a scope or has the tree builder's elements above it: its end tag
        // passes them (their names differ) to the HTML rules, which close it,
        // with them (none is special), as if it were current. Not a form, whose
        // end tag takes it out of the stack alone, nor a column group, whose end
        // tag is ignored unless it is current.
        let plain_foreign = |e: &Open| {
            matches!(e.ns, Ns::Svg | Ns::Math)
                && !e.clones_above
                && &*e.name != name
                && !e.is(&SCOPE_POINTS)
        };
        if let Some(at) = self.open.iter().rposition(|e| !plain_foreign(e))
            && at + 1 < self.open.len()
            && &*self.open[at].name == name
            && self.open[at].ns == Ns::Html
            && self.open[at].sure
            && !matches!(name, "form" | "colgroup")
        {
            self.close(at, ends);
            return;
        }
        let Some(above) = closed_with(name) else {
            return;
        };
        let Some(at) = self.open.iter().rposition(|e| &*e.name == name) else {
            return;
        };
        let target = &self.open[at];
        if target.sure && target.ns == Ns::Html && self.open[at + 1..].iter().all(above) {
            self.close(at, ends);
        }
    }

    /// Pop the top entries when they are, from the top down, one named in each
    /// group (the first groups may be missing, the last may not).
    fn pop_chain(&mut self, groups: &[&[&str]]) {
        let mut at = self.open.len();
        for (i, names) in groups.iter().enumerate() {
            let last = i + 1 == groups.len();
            match at.checked_sub(1).map(|t| &self.open[t]) {
                Some(e) if e.ns == Ns::Html && e.is(names) => at -= 1,
                _ if last => return,
                _ => {}
            }
        }
        let ends = if groups.last() == Some(&&["td", "th"][..]) {
            Ends::Clears
        } else {
            Ends::Pops
        };
        self.close(at, ends);
    }

    /// Take the entries from `at` up off, as the tree builder closes the
    /// element at `at` with all above it, treating its list of active
    /// formatting elements as `ends` says. The formatting elements it keeps in
    /// that list become ghosts ([`super::afe`]).
    pub(super) fn close(&mut self, at: usize, ends: Ends) {
        if self.open[at + 1..].iter().any(Open::marker) {
            // Clearing the list stops at the last of these markers, and the
            // others stay in it.
            self.go_stale();
        }
        // Cleared back to the element's own marker (when it has one: only a
        // marker element's end tag clears the list).
        let cleared = ends == Ends::Clears && !self.stale_marker;
        let target = &self.open[at];
        // The adoption agency takes the formatting element off, unless the one it
        // finds is another of that name that may be closed.
        let adopted = ends == Ends::Adoption && !self.stale_marker && !target.reopened;
        let mut kept = Vec::new();
        for (i, e) in self.open[at..].iter().enumerate() {
            let forgotten = if i == 0 { adopted || cleared } else { cleared };
            if let (true, false, Some(key)) = (e.formatting(), forgotten, e.key) {
                kept.push(key);
            }
        }
        if cleared && target.sure && target.marker() {
            let ghosts = std::mem::take(&mut self.open[at].ghosts);
            self.loose -= ghosts.iter().map(|&(_, n)| n).sum::<usize>();
        }
        self.truncate(at);
        for key in kept {
            self.add_ghost(key);
        }
    }
}

/// For an end tag the tree builder handles by closing everything above its
/// element (when that is open and in scope), read in a way the general rule
/// ([`Sim::close_by_rule`]) does not follow: which entries above it it certainly
/// closes. Formatting elements only where the end tag also clears the list of
/// active formatting elements back to its element (see `super`).
fn closed_with(name: &str) -> Option<fn(&Open) -> bool> {
    fn implied(e: &Open) -> bool {
        e.ns == Ns::Html && e.is(&IMPLIED)
    }
    fn in_row(e: &Open) -> bool {
        implied(e) || (e.ns == Ns::Html && e.is(&["td", "th"]))
    }
    fn in_section(e: &Open) -> bool {
        in_row(e) || (e.ns == Ns::Html && e.is(&["tr"]))
    }
    fn in_table(e: &Open) -> bool {
        in_section(e)
            || (e.ns == Ns::Html && e.is(&["tbody", "thead", "tfoot", "caption", "colgroup"]))
    }
    /// In a cell or caption: anything but table structure (table scope ends at a
    /// table or template).
    fn in_cell(e: &Open) -> bool {
        !e.is(&TABLE_OPEN) && !e.is(&["template", "tr"])
    }
    /// In an applet, marquee or object: anything that does not end the default
    /// scope.
    fn in_marker(e: &Open) -> bool {
        !e.is(&[
            "applet", "caption", "html", "table", "td", "th", "marquee", "object", "select",
            "template",
        ]) && !e.is(&SCOPE_POINTS)
    }
    fn anything(_: &Open) -> bool {
        true
    }
    Some(match name {
        n if BLOCK_ENDS.contains(&n) => implied,
        "li" | "dd" | "dt" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => implied,
        "td" | "th" | "caption" => in_cell,
        "tr" => in_row,
        "tbody" | "thead" | "tfoot" => in_section,
        "table" => in_table,
        "applet" | "marquee" | "object" => in_marker,
        "template" => anything,
        _ => return None,
    })
}
