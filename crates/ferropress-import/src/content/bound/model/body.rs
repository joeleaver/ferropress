//! The tree builder's rules for `<body>` (which its table modes fall back on),
//! as the model follows them.
//!
//! Most of them close an element "in scope": the tree builder looks down its
//! stack from the top for the element, and gives up at the first element of
//! the scope's boundary. [`Model::find_in`] looks for it among the entries the
//! same way, and is sure of what it finds ([`Found::Exact`]) only when the
//! topmost entry it may be is sure, and no entry above that one may be a
//! boundary. The tree builder then has that element in scope (above it there
//! can only be elements of the entries above, and clones of formatting
//! elements, which bound no scope), it is the topmost element it may close
//! (clones are formatting elements, and no entry above may be one), and it
//! closes it with every element above.

use html5ever::tokenizer::Tag;

use super::{Entry, Model, Ns};
use crate::content::bound::names::{
    BLOCK_ENDS, FORMATTING, HEADINGS, closes_p, ignored_in_body, is_special, is_void, reconstructs,
};

/// Where an element is looked for.
#[derive(Clone, Copy)]
pub(super) enum Scope {
    /// The default scope.
    Default,
    /// List item scope (`<li>`): the default one, and `ol` and `ul`.
    ListItem,
    /// Button scope (`<p>`): the default one, and `button`.
    Button,
    /// `<li>`, `<dd>` and `<dt>` look for their own element past any but
    /// special elements other than `address`, `div` and `p`.
    Items,
    /// Any other end tag closes its element past any but special elements.
    Special,
}

/// The HTML elements that bound the default scope.
const DEFAULT_BOUNDS: [&str; 10] = [
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "select", "template",
];

impl Scope {
    /// Whether `e` may bound this scope.
    pub(super) fn may_bound(self, e: &Entry) -> bool {
        let html = |names: &[&str]| e.html_named(names);
        match self {
            Scope::Default => html(&DEFAULT_BOUNDS) || e.may_point(),
            Scope::ListItem => html(&DEFAULT_BOUNDS) || e.may_point() || html(&["ol", "ul"]),
            Scope::Button => html(&DEFAULT_BOUNDS) || e.may_point() || html(&["button"]),
            Scope::Items => e.may_html() && is_special(&e.name) && !e.is(&["address", "div", "p"]),
            Scope::Special => e.may_html() && is_special(&e.name),
        }
    }

    /// Whether `e` certainly bounds it.
    fn sure_bound(self, e: &Entry) -> bool {
        e.sure
            && e.ns != Ns::Unknown
            && self.may_bound(e)
            && (e.ns == Ns::Html || !matches!(self, Scope::Items | Scope::Special))
    }
}

/// What [`Model::find_in`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// Certainly no such element in scope.
    None,
    /// The tree builder certainly has the element of this entry in scope, the
    /// topmost it may close.
    Exact(usize),
    /// It may have one, of an entry from this one up.
    May(usize),
}

impl Model {
    /// Look for an HTML element named one of `names` in `scope`.
    pub(super) fn find_in(&self, names: &[&str], scope: Scope) -> Found {
        // An element both named and a boundary is found, not a boundary.
        let start = self
            .open
            .iter()
            .rposition(|e| scope.sure_bound(e) && !(e.ns == Ns::Html && e.is(names)))
            .map_or(0, |k| k + 1);
        let mut found = (start..self.open.len()).filter(|&j| self.open[j].html_named(names));
        let Some(lowest) = found.next() else {
            return Found::None;
        };
        let topmost = found.next_back().unwrap_or(lowest);
        let exact = self.open[topmost].sure_html()
            && !self.open[topmost + 1..].iter().any(|e| scope.may_bound(e));
        if exact {
            Found::Exact(topmost)
        } else {
            Found::May(lowest)
        }
    }

    /// Close an element named one of `names` in `scope`, with every element
    /// above it.
    fn close_in(&mut self, names: &[&str], scope: Scope, clear: bool, certain: bool) {
        match self.find_in(names, scope) {
            Found::None => {}
            Found::Exact(at) => self.cut(at, clear, certain),
            Found::May(low) => self.unsure_from(low),
        }
    }

    /// The tree builder generates implied end tags where it finds an element
    /// named one of `names` in default scope: it may pop elements above it.
    fn implied_above(&mut self, names: &[&str]) -> bool {
        match self.find_in(names, Scope::Default) {
            Found::None => false,
            Found::Exact(at) | Found::May(at) => {
                self.unsure_from(at + 1);
                true
            }
        }
    }

    /// Pop the current node if it is an HTML element named one of `names`.
    fn pop_current(&mut self, names: &[&str], certain: bool) {
        let Some(top) = self.open.len().checked_sub(1) else {
            return;
        };
        let e = &self.open[top];
        if certain && e.sure && !e.clones_above {
            if e.ns == Ns::Html && e.is(names) {
                self.truncate(top, false);
            }
            return;
        }
        // The current node is one of the entries down to the first sure one,
        // or a clone.
        let first = self.open.iter().rposition(|e| e.sure).unwrap_or(0);
        if let Some(low) = (first..=top).find(|&j| self.open[j].html_named(names)) {
            self.unsure_from(low);
        }
    }

    /// A start tag read by the `<body>` rules. Returns the element it pushes,
    /// if any: in which namespace, and whether certainly.
    pub(super) fn body_start(&mut self, tag: &Tag, certain: bool) -> Option<(Ns, bool)> {
        let name = &*tag.name;
        if ignored_in_body(name)
            || matches!(
                name,
                "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
            )
        {
            return None;
        }
        if matches!(name, "li" | "dd" | "dt") {
            let own: &[&str] = if name == "li" { &["li"] } else { &["dd", "dt"] };
            self.close_in(own, Scope::Items, false, certain);
        }
        if closes_p(name) {
            // The tree builder may ignore a `<form>` (see below), closing none.
            self.close_in(&["p"], Scope::Button, false, certain && name != "form");
        }
        if HEADINGS.contains(&name) {
            self.pop_current(&HEADINGS, certain);
        }
        let mut sure = true;
        match name {
            "button" => self.close_in(&["button"], Scope::Default, false, certain),
            "a" => self.misnested_a(certain),
            "nobr" => {
                self.reconstruct();
                if self.adopt("nobr") {
                    self.reconstruct();
                }
            }
            "select" => match self.find_in(&["select"], Scope::Default) {
                Found::None => {}
                Found::Exact(at) if certain => {
                    // A select in a select closes it instead.
                    self.truncate(at, false);
                    return None;
                }
                Found::Exact(low) | Found::May(low) => {
                    self.unsure_from(low);
                    sure = false;
                }
            },
            "input" => self.close_in(&["select"], Scope::Default, false, certain),
            "hr" => {
                self.implied_above(&["select"]);
            }
            "option" | "optgroup" => match self.find_in(&["select"], Scope::Default) {
                // Outside a select, an option closes the current option.
                Found::None => self.pop_current(&["option"], certain),
                found => {
                    self.implied_above(&["select"]);
                    if !(certain && matches!(found, Found::Exact(_))) {
                        self.pop_current(&["option"], false);
                    }
                }
            },
            "rb" | "rtc" | "rp" | "rt" => {
                self.implied_above(&["ruby"]);
            }
            "form" => {
                // The form element pointer may make the tree builder ignore it.
                self.form = true;
                sure = false;
            }
            _ => {}
        }
        if reconstructs(name) && name != "nobr" {
            self.reconstruct();
        }
        if is_void(name) || (matches!(name, "svg" | "math") && tag.self_closing) {
            return None;
        }
        let ns = match name {
            "svg" => Ns::Svg,
            "math" => Ns::Math,
            _ => Ns::Html,
        };
        Some((ns, sure && certain))
    }

    /// An end tag read by the `<body>` rules.
    pub(super) fn body_end(&mut self, name: &str, certain: bool) {
        match name {
            // With none in scope, `</p>` opens one and closes it.
            "p" => self.close_in(&["p"], Scope::Button, false, certain),
            "li" => self.close_in(&["li"], Scope::ListItem, false, certain),
            "dd" | "dt" => self.close_in(&[name], Scope::Default, false, certain),
            n if HEADINGS.contains(&n) => self.close_in(&HEADINGS, Scope::Default, false, certain),
            n if BLOCK_ENDS.contains(&n) => self.close_in(&[n], Scope::Default, false, certain),
            "applet" | "marquee" | "object" => {
                self.close_in(&[name], Scope::Default, true, certain);
            }
            // The form element pointer's element comes out of the stack,
            // wherever it is.
            "form" => {
                if let Some(low) = self.lowest(&["form"]) {
                    self.unsure_from(low);
                }
            }
            // Read as `<br>`.
            "br" => self.reconstruct(),
            "body" | "html" | "template" => {}
            n if FORMATTING.contains(&n) => self.formatting_end(n, certain),
            _ => self.close_in(&[name], Scope::Special, false, certain),
        }
    }
}
