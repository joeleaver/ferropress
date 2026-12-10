//! The model of the tree builder's open elements that the first pass keeps
//! ([`super`] says what it bounds and why that is sound).
//!
//! [`Sim::open`] holds every element the tree builder may have open, in order:
//! an element is added for every start tag the tree builder may push, and taken
//! off only where the tree builder certainly closes it too, or certainly never
//! had it. So the real stack of open elements is always, in order, a selection
//! of these plus elements the tree builder makes without a start tag of their own
//! (reopened formatting elements, and the `tbody`, `tr` or `colgroup` a table
//! implies), which [`Sim::cost`] counts apart.
//!
//! [`close`] has the rules by which tags close entries, and [`afe`] the model of
//! the tree builder's list of active formatting elements.

mod afe;
mod close;

use html5ever::LocalName;
use html5ever::tokenizer::Tag;

use super::names::{
    FORMATTING, HEADINGS, TABLE_OPEN, breaks_out, closes_by_rule, ignored_in_body, is_special,
    is_void, math_text_point, reconstructs, svg_html_point,
};
use afe::{Ghosts, KeyId, Keys};
use close::Settled;

/// The namespace an open element is in, as far as the model knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ns {
    Html,
    Svg,
    Math,
    /// Either HTML or foreign: the model could not tell how its tag was read.
    Unknown,
}

/// An element the tree builder may have open.
#[derive(Debug)]
pub(super) struct Open {
    pub(super) name: LocalName,
    pub(super) ns: Ns,
    /// Certainly open: the tree builder certainly pushed it, and no token since
    /// could have closed it.
    pub(super) sure: bool,
    /// The tree builder may have opened elements of its own (formatting clones)
    /// right above it.
    clones_above: bool,
    /// A formatting element's name and attributes, as the list of active
    /// formatting elements compares them.
    key: Option<KeyId>,
    /// A marker element's: the formatting elements after its marker in that list
    /// that may be closed (see [`afe`]).
    ghosts: Ghosts,
    /// A formatting element the model reopened from a ghost: the tree builder
    /// may have it open, or only in its list.
    reopened: bool,
}

impl Open {
    fn is(&self, names: &[&str]) -> bool {
        names.contains(&&*self.name)
    }

    /// A formatting element (the tree builder keeps a list of those).
    fn formatting(&self) -> bool {
        self.is(&FORMATTING) && !matches!(self.ns, Ns::Svg | Ns::Math)
    }

    /// An element that puts a marker in the list of active formatting elements.
    fn marker(&self) -> bool {
        self.is(&MARKERS) && !matches!(self.ns, Ns::Svg | Ns::Math)
    }

    /// Certainly an HTML element html5ever counts special (one no adoption
    /// agency or end tag of another name closes).
    fn special(&self) -> bool {
        self.ns == Ns::Html && is_special(&self.name)
    }

    /// May be an HTML element.
    fn maybe_html(&self) -> bool {
        !matches!(self.ns, Ns::Svg | Ns::Math)
    }
}

/// How the tree builder may read a token: by the HTML rules, or as SVG or
/// MathML content. More than one when the model cannot tell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Readings {
    pub(super) html: bool,
    pub(super) svg: bool,
    pub(super) math: bool,
}

impl Readings {
    const HTML: Readings = Readings {
        html: true,
        svg: false,
        math: false,
    };

    fn add(&mut self, other: Readings) {
        self.html |= other.html;
        self.svg |= other.svg;
        self.math |= other.math;
    }

    fn foreign(self) -> bool {
        self.svg || self.math
    }

    /// The one reading, when there is one.
    pub(super) fn single(self) -> Option<Ns> {
        match (self.html, self.svg, self.math) {
            (true, false, false) => Some(Ns::Html),
            (false, true, false) => Some(Ns::Svg),
            (false, false, true) => Some(Ns::Math),
            _ => None,
        }
    }

    fn of_ns(ns: Ns) -> Readings {
        match ns {
            Ns::Html => Readings::HTML,
            Ns::Svg => Readings {
                svg: true,
                ..Readings::default()
            },
            Ns::Math => Readings {
                math: true,
                ..Readings::default()
            },
            Ns::Unknown => Readings {
                html: true,
                svg: true,
                math: true,
            },
        }
    }
}

/// What the tree builder reads, for [`Sim::readings`].
#[derive(Clone, Copy)]
pub(super) enum Read<'t> {
    Start(&'t Tag),
    End,
    Text,
    /// Whether `<![CDATA[` starts a CDATA section: the adjusted current node is
    /// not HTML (here "html" means it is).
    Cdata,
}

/// How a token read in an element is read.
fn reading_in(e: &Open, read: Read) -> Readings {
    let name = &*e.name;
    let html = match (e.ns, read) {
        (Ns::Unknown, _) => return Readings::of_ns(Ns::Unknown),
        (Ns::Html, _) => true,
        (_, Read::Cdata | Read::End) => false,
        (Ns::Svg, Read::Start(_) | Read::Text) => svg_html_point(name),
        (Ns::Math, Read::Text) => math_text_point(name),
        (Ns::Math, Read::Start(tag)) => {
            (math_text_point(name) && !matches!(&*tag.name, "mglyph" | "malignmark"))
                || (name == "annotation-xml" && &*tag.name == "svg")
        }
    };
    if html {
        Readings::HTML
    } else {
        Readings::of_ns(e.ns)
    }
}

/// The model.
#[derive(Debug, Default)]
pub(super) struct Sim {
    pub(super) open: Vec<Open>,
    /// How many open entries are not certainly HTML.
    foreign: usize,
    /// How many are tables, table sections and formatting elements, and how
    /// many formatting elements are not [`Open::sure`].
    tables: usize,
    sections: usize,
    formatting: usize,
    unsure_formatting: usize,
    templates: usize,
    /// A `<col>` was read while a template may be open: its content may be read
    /// as a column group, where most start tags are ignored.
    col_in_template: bool,
    /// The tree builder's form element pointer may be set: a `<form>` read as
    /// HTML may have set it, and only a `</form>` read by the `<body>` rules
    /// outside a template certainly clears it. While it may be set, a `<form>`
    /// may be ignored, closing no `p`.
    form_may_be_set: bool,
    /// Formatting elements that left the model while the tree builder may still
    /// have them in its list of active formatting elements, once a marker may be
    /// stale (see `super`): counted for good.
    ghosts: usize,
    /// Those by name and attributes.
    stale_ghosts: Ghosts,
    /// The tree builder may have a marker in that list whose element is closed:
    /// a marker element may have been closed by another's end tag, or by tokens
    /// the model could not follow. Clearing the list then stops at that marker,
    /// short of the entries the model takes off.
    stale_marker: bool,
    /// Before that: the formatting elements closed while the tree builder kept
    /// them in its list, by the marker they follow ([`Open::ghosts`], or these
    /// for none), at most three alike after one marker ([`afe`]).
    base_ghosts: Ghosts,
    /// How many those are, in all.
    loose: usize,
    /// The formatting elements' names and attributes seen.
    keys: Keys,
}

impl Sim {
    /// The most elements the tree builder can have open (and active formatting
    /// elements it can reopen) given this model: the entries, the table parts
    /// their tables, templates (read as tables) and sections imply, for each
    /// formatting element its clone and the reparenting the adoption agency does
    /// around it, and ghosts (each an entry in that list, its clone and the
    /// adoption agency's).
    pub(super) fn cost(&self) -> usize {
        self.open.len()
            + 2 * (self.tables + self.templates)
            + self.sections
            + 2 * self.formatting
            + 3 * (self.ghosts + self.loose)
    }

    /// How the tree builder may read `read`: by the rules of its adjusted
    /// current node, which is one of the open entries down to the first sure one,
    /// or an element it made itself right above one of them (always HTML).
    pub(super) fn readings(&self, read: Read) -> Readings {
        if self.foreign == 0 {
            return Readings::HTML;
        }
        let mut readings = Readings::default();
        for e in self.open.iter().rev() {
            readings.add(reading_in(e, read));
            if e.clones_above || e.is(&["table", "tbody", "thead", "tfoot"]) {
                readings.add(Readings::HTML);
            }
            if e.sure {
                return readings;
            }
        }
        // The fragment's context, `<body>`.
        readings.add(Readings::HTML);
        readings
    }

    /// Whether the tree builder may reopen formatting elements (it does so for
    /// text and most start tags read as HTML): one it has in its list but not
    /// open. Its list holds only elements still in the model and ghosts (see
    /// `super`), so only an entry that is not sure, or a ghost, can be one.
    fn may_reopen(&self) -> bool {
        self.unsure_formatting > 0 || self.ghosts > 0 || self.loose > 0
    }

    /// Text (or a NUL) read.
    pub(super) fn text(&mut self) {
        if self.readings(Read::Text).html {
            self.reconstruct();
        }
    }

    fn clones_on_top(&mut self) {
        if let Some(top) = self.open.last_mut() {
            top.clones_above = true;
        }
    }

    /// The index of the lowest entry `pred` holds for.
    fn lowest(&self, pred: impl Fn(&Open) -> bool) -> Option<usize> {
        self.open.iter().position(pred)
    }

    /// The lowest entry the HTML rules may take for an element named in `names`
    /// (they look for HTML elements only).
    fn lowest_named(&self, names: &[&str]) -> Option<usize> {
        self.lowest(|e| e.is(names) && !matches!(e.ns, Ns::Svg | Ns::Math))
    }

    /// A start tag. Returns how the tree builder reads it ([`Ns::Unknown`]: the
    /// model cannot tell; `None`: it cannot, and it matters, as the tag may start
    /// raw text).
    pub(super) fn start(&mut self, tag: &Tag) -> Option<Ns> {
        let name = &*tag.name;
        let as_read = self.readings(Read::Start(tag));
        // A tag that breaks out of foreign content is read as HTML after the
        // foreign elements are closed.
        let breakout = breaks_out(tag);
        let readings = if breakout { Readings::HTML } else { as_read };
        let single = readings.single();
        if super::names::raw_state(name).is_some()
            && (single.is_none() || (single == Some(Ns::Html) && self.col_in_template))
        {
            return None;
        }
        // What the tag certainly closes, then what it may.
        let settled = if single == Some(Ns::Html) {
            self.close_by_start(name)
        } else {
            Settled::default()
        };
        if readings.html && name == "form" {
            self.form_may_be_set = true;
        }
        let mut low = None;
        if readings.html {
            low = self.html_start_closes(name, settled);
        }
        if breakout && as_read.foreign() {
            low = min(low, self.lowest(|e| e.ns != Ns::Html));
        }
        if let Some(low) = low {
            self.mark_unsure(low);
        }
        // `<a>` and `<nobr>` may run the adoption agency.
        if readings.html
            && matches!(name, "a" | "nobr")
            && !settled.own
            && let Some(at) = self.lowest_named(&[name])
        {
            self.adopted_above(at, single == Some(Ns::Html), name);
        }
        if readings.html && name == "col" && self.templates > 0 {
            self.col_in_template = true;
        }
        if readings.html {
            if reconstructs(name) {
                self.reconstruct();
            } else if self.may_reopen() {
                self.clones_on_top();
            }
        }
        let pushed = match single {
            Some(Ns::Html) => {
                let ns = match name {
                    "svg" => Ns::Svg,
                    "math" => Ns::Math,
                    _ => Ns::Html,
                };
                let opens = !(is_void(name)
                    || ignored_in_body(name)
                    || (ns != Ns::Html && tag.self_closing)
                    || self.ignored_table_part(name));
                opens.then(|| (ns, self.html_push_is_sure(name)))
            }
            Some(ns) => (!tag.self_closing).then_some((ns, true)),
            None => {
                let html_opens = !(is_void(name) || ignored_in_body(name));
                (html_opens || !tag.self_closing).then_some((Ns::Unknown, false))
            }
        };
        if let Some((ns, sure)) = pushed {
            let key = (FORMATTING.contains(&name) && !matches!(ns, Ns::Svg | Ns::Math))
                .then(|| self.keys.id(tag));
            self.push(tag.name.clone(), ns, sure, key);
        }
        Some(single.unwrap_or(Ns::Unknown))
    }

    /// Whether the HTML rules certainly push an element for start tag `name`
    /// (not a void one): in every insertion mode a fragment for `<body>` can be
    /// in, except a template's column group, where they ignore it.
    fn html_push_is_sure(&self, name: &str) -> bool {
        if self.col_in_template && name != "template" {
            return false;
        }
        match name {
            // Ignored outside a table (or a template), and in one inserted.
            "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" => self.in_table_mode(),
            // Ignored outside a table (or a template), or with a form open.
            "caption" | "colgroup" | "form" => false,
            // A `<select>` in a select closes it instead.
            "select" => self.lowest_named(&["select"]).is_none(),
            _ => true,
        }
    }

    /// Whether the tree builder certainly ignores table part `name`: no entry
    /// may set a table, template, column group or select mode, so it reads the
    /// tag by the `<body>` rules, which ignore it.
    fn ignored_table_part(&self, name: &str) -> bool {
        matches!(
            name,
            "caption" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
        ) && !self.col_in_template
            && !self.open.iter().any(|e| {
                e.maybe_html()
                    && e.is(&[
                        "caption", "colgroup", "select", "table", "tbody", "td", "template",
                        "tfoot", "th", "thead", "tr",
                    ])
            })
    }

    /// Whether the tree builder certainly reads a table part's start tag in one
    /// of its table modes, which insert it: the entry it would read it by, the
    /// topmost that sets the mode, is a sure table, section, row or cell. (Not a
    /// template, whose mode turns to the `<body>` rules, which ignore table
    /// parts, at the first start tag of any other kind; nor a column group or
    /// caption, which ignore or close on them.)
    fn in_table_mode(&self) -> bool {
        let mode = self.open.iter().rev().find(|e| {
            e.maybe_html()
                && e.is(&[
                    "caption", "colgroup", "select", "table", "tbody", "td", "template", "tfoot",
                    "th", "thead", "tr",
                ])
        });
        !self.col_in_template
            && mode.is_some_and(|e| {
                e.sure && e.ns == Ns::Html && !e.is(&["caption", "colgroup", "select", "template"])
            })
    }

    /// An end tag (which switches no tokenizer state, so how it is read only
    /// changes what it may close).
    pub(super) fn end(&mut self, tag: &Tag) {
        let name = &*tag.name;
        let readings = self.readings(Read::End);
        let html_only = readings.single() == Some(Ns::Html);
        if html_only
            && name == "form"
            && !self.col_in_template
            && self
                .lowest(|e| e.maybe_html() && e.is(&["select", "template"]))
                .is_none()
        {
            self.form_may_be_set = false;
        }
        if html_only && matches!(name, "tr" | "tbody" | "thead" | "tfoot" | "table") {
            self.close_cell_for(name);
        }
        if html_only
            && ((name == "table" && self.close_table())
                || self.close_by_rule(name)
                || self.close_by_name(name)
                || self.adopt(name))
        {
            // Closed what it closes; any end tag may close a column group too.
            if let Some(low) = self.lowest_named(&["colgroup"]) {
                self.mark_unsure(low);
            }
        } else {
            let mut low = None;
            let mut adopted = None;
            if readings.html || readings.foreign() {
                // Foreign content's end tags close the matching element, or are
                // read as HTML from the first HTML element down. (`html` is never
                // opened by the HTML rules.)
                // A row's, section's or table's end tag read in a cell closes the
                // cell first.
                let names: &[&str] = match name {
                    n if HEADINGS.contains(&n) => &HEADINGS,
                    "tr" => &["td", "th", "tr"],
                    "tbody" | "thead" | "tfoot" => &["td", "th", "tr", "tbody", "thead", "tfoot"],
                    "table" => &TABLE_OPEN,
                    "body" | "html" | "br" => &[],
                    _ => std::slice::from_ref(&name),
                };
                // Read as HTML, the adoption agency (or closing by name) closes
                // no special element.
                if html_only && !closes_by_rule(name) {
                    adopted = self.lowest_named(names);
                } else if html_only && TABLE_OPEN.contains(&name) {
                    // Table parts close only in table scope: none below a sure
                    // table or template but that table.
                    let floor = self
                        .open
                        .iter()
                        .rposition(|e| e.ns == Ns::Html && e.sure && e.is(&["table", "template"]))
                        .unwrap_or(0);
                    low = (floor..self.open.len())
                        .find(|&i| self.open[i].is(names) && self.open[i].maybe_html());
                } else {
                    low = self.lowest_named(names);
                }
                low = min(low, self.lowest_named(&["colgroup"]));
            }
            if readings.foreign() {
                // The walk through foreign elements closes one of the same name,
                // whatever its namespace.
                low = min(low, self.lowest(|e| &*e.name == name));
            }
            if matches!(name, "br" | "p") && readings.foreign() {
                low = min(low, self.lowest(|e| e.ns != Ns::Html));
            }
            self.close_by_end(name);
            if let Some(low) = low {
                self.mark_unsure(low);
            }
            if let Some(at) = adopted {
                self.adopted_above(at, true, name);
            }
        }
        // `</br>` is read as `<br>`, which reopens formatting elements.
        if name == "br" {
            self.reconstruct();
        }
    }

    fn push(&mut self, name: LocalName, ns: Ns, sure: bool, key: Option<KeyId>) {
        let e = Open {
            name,
            ns,
            sure,
            clones_above: false,
            key,
            ghosts: Ghosts::new(),
            reopened: false,
        };
        // A marker element the tree builder may or may not have opened (cells
        // and captions are certain whenever they are certainly read as HTML:
        // the tree builder opens them in a table, and ignores them elsewhere).
        if e.marker() && !sure && (ns == Ns::Unknown || !e.is(&["td", "th", "caption"])) {
            self.go_stale();
        }
        self.count(&e, 1);
        self.open.push(e);
    }

    /// Take the entries from `len` up off. Formatting elements closed after a
    /// marker element's marker may still be in the list: they now follow the
    /// marker below.
    fn truncate(&mut self, len: usize) {
        while self.open.len() > len {
            let e = self.open.pop().expect("longer than len");
            self.count(&e, -1);
            self.merge_ghosts(e.ghosts);
        }
    }

    fn count(&mut self, e: &Open, by: isize) {
        let add = |n: &mut usize, yes: bool| {
            if yes {
                *n = n.wrapping_add_signed(by);
            }
        };
        add(&mut self.foreign, e.ns != Ns::Html);
        add(&mut self.tables, &*e.name == "table");
        add(&mut self.sections, e.is(&["tbody", "thead", "tfoot"]));
        add(&mut self.formatting, e.formatting());
        add(&mut self.unsure_formatting, e.formatting() && !e.sure);
        add(&mut self.templates, &*e.name == "template");
        if self.templates == 0 {
            self.col_in_template = false;
        }
    }

    /// Entries from `low` up may have been closed.
    fn mark_unsure(&mut self, low: usize) {
        for i in low..self.open.len() {
            self.unsure(i);
        }
    }

    fn unsure(&mut self, i: usize) {
        let e = &mut self.open[i];
        if e.sure {
            e.sure = false;
            let (formatting, marker) = (e.formatting(), e.marker());
            if formatting {
                self.unsure_formatting += 1;
            }
            if marker {
                self.go_stale();
            }
        }
    }

    /// Entries from `low` up may have been closed or moved by an adoption
    /// agency, or an end tag closing by name (`name`), read as HTML (`html`):
    /// neither closes a special element but the one named, though the adoption
    /// agency may put an element right above one. (Column groups are left out:
    /// in a column group any tag may close one.)
    fn adopted_above(&mut self, low: usize, html: bool, name: &str) {
        for i in low..self.open.len() {
            let e = &mut self.open[i];
            if html && e.special() && &*e.name != name && &*e.name != "colgroup" {
                e.clones_above = true;
            } else {
                self.unsure(i);
            }
        }
    }
}

/// The elements that put a marker in the list of active formatting elements.
const MARKERS: [&str; 7] = [
    "applet", "caption", "marquee", "object", "td", "template", "th",
];

/// The SVG and MathML elements that bound the default scope (the integration
/// points and `annotation-xml`), all special.
const SCOPE_POINTS: [&str; 9] = [
    "mi",
    "mo",
    "mn",
    "ms",
    "mtext",
    "annotation-xml",
    "foreignobject",
    "desc",
    "title",
];

fn min(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}
