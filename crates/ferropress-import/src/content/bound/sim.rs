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

use html5ever::LocalName;
use html5ever::tokenizer::Tag;

use super::names::{
    FORMATTING, HEADINGS, IMPLIED, TABLE_OPEN, TABLE_PARTS, breaks_out, closes_p, ignored_in_body,
    is_void, math_text_point, svg_html_point,
};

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
    /// Formatting elements that left the model while the tree builder may still
    /// have them in its list of active formatting elements (see `super`).
    ghosts: usize,
    /// The tree builder may have a marker in that list whose element is closed:
    /// a marker element may have been closed by another's end tag, or by tokens
    /// the model could not follow. Clearing the list then stops at that marker,
    /// short of the entries the model takes off.
    stale_marker: bool,
}

impl Sim {
    /// The most elements the tree builder can have open (and active formatting
    /// elements it can reopen) given this model: the entries, the table parts
    /// their tables, templates (read as tables) and sections imply, for each
    /// formatting element its clone and the reparenting the adoption agency does
    /// around it, and ghosts.
    pub(super) fn cost(&self) -> usize {
        self.open.len()
            + 2 * (self.tables + self.templates)
            + self.sections
            + 2 * self.formatting
            + 3 * self.ghosts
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
        self.unsure_formatting > 0 || self.ghosts > 0
    }

    /// Text (or a NUL) read.
    pub(super) fn text(&mut self) {
        if self.readings(Read::Text).html && self.may_reopen() {
            self.clones_on_top();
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
        let mut low = None;
        if readings.html {
            low = min(low, self.html_start_closes(name));
        }
        if breakout && as_read.foreign() {
            low = min(low, self.lowest(|e| e.ns != Ns::Html));
        }
        if single == Some(Ns::Html) {
            self.close_by_start(name);
        }
        if let Some(low) = low {
            self.mark_unsure(low);
        }
        if readings.html && name == "col" && self.templates > 0 {
            self.col_in_template = true;
        }
        let reopen = readings.html && self.may_reopen();
        let pushed = match single {
            Some(Ns::Html) => {
                let ns = match name {
                    "svg" => Ns::Svg,
                    "math" => Ns::Math,
                    _ => Ns::Html,
                };
                let opens = !(is_void(name)
                    || ignored_in_body(name)
                    || (ns != Ns::Html && tag.self_closing));
                opens.then(|| (ns, self.html_push_is_sure(name)))
            }
            Some(ns) => (!tag.self_closing).then_some((ns, true)),
            None => {
                let html_opens = !(is_void(name) || ignored_in_body(name));
                (html_opens || !tag.self_closing).then_some((Ns::Unknown, false))
            }
        };
        if reopen {
            self.clones_on_top();
        }
        if let Some((ns, sure)) = pushed {
            self.push(tag.name.clone(), ns, sure);
        }
        Some(single.unwrap_or(Ns::Unknown))
    }

    /// The lowest entry the HTML rules for a start tag `name` may close.
    fn html_start_closes(&self, name: &str) -> Option<usize> {
        let mut low = self.lowest_named(&["colgroup"]);
        if closes_p(name) {
            low = min(low, self.lowest_named(&["p"]));
        }
        let names: &[&str] = match name {
            n if HEADINGS.contains(&n) => &HEADINGS,
            "li" => &["li"],
            "dd" | "dt" => &["dd", "dt"],
            "a" => &["a"],
            "nobr" => &["nobr"],
            "button" => &["button"],
            "select" | "input" => &["select"],
            "hr" | "option" | "optgroup" | "rb" | "rtc" | "rp" | "rt" => &IMPLIED,
            n if TABLE_PARTS.contains(&n) || matches!(n, "tr" | "table") => &["table", "template"],
            _ => &[],
        };
        min(low, self.lowest_named(names))
    }

    /// The closing a start tag read as HTML certainly does to the top entries.
    fn close_by_start(&mut self, name: &str) {
        match name {
            "li" => self.pop_chain(&[&["p"], &["li"]]),
            "dd" | "dt" => self.pop_chain(&[&["p"], &["dd", "dt"]]),
            "td" | "th" => self.pop_chain(&[&["td", "th"]]),
            "tr" => {
                self.pop_chain(&[&["td", "th"]]);
                self.pop_chain(&[&["tr"]]);
            }
            "tbody" | "thead" | "tfoot" => {
                self.pop_chain(&[&["td", "th"]]);
                self.pop_chain(&[&["tr"]]);
                self.pop_chain(&[&["tbody", "thead", "tfoot"]]);
            }
            _ => {}
        }
        // A table closes a `p` only outside quirks mode, so it is not counted.
        if closes_p(name) && name != "table" {
            self.pop_chain(&[&["p"]]);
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
        self.truncate(at);
    }

    /// Whether the HTML rules certainly push an element for start tag `name`
    /// (not a void one): in every insertion mode a fragment for `<body>` can be
    /// in, except a template's column group, where they ignore it.
    fn html_push_is_sure(&self, name: &str) -> bool {
        if self.col_in_template && name != "template" {
            return false;
        }
        match name {
            // Ignored outside a table (or a template), or with a form open.
            "caption" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" | "form" => {
                false
            }
            // A `<select>` in a select closes it instead.
            "select" => self.lowest_named(&["select"]).is_none(),
            _ => true,
        }
    }

    /// An end tag (which switches no tokenizer state, so how it is read only
    /// changes what it may close).
    pub(super) fn end(&mut self, tag: &Tag) {
        let name = &*tag.name;
        let readings = self.readings(Read::End);
        let mut low = None;
        if readings.html || readings.foreign() {
            // Foreign content's end tags close the matching element, or are read
            // as HTML from the first HTML element down. (`html` is never opened
            // by the HTML rules.)
            let names: &[&str] = match name {
                n if HEADINGS.contains(&n) => &HEADINGS,
                "td" | "th" => &["td", "th"],
                n if TABLE_OPEN.contains(&n) => &TABLE_OPEN,
                "body" | "html" | "br" => &[],
                _ => std::slice::from_ref(&name),
            };
            low = min(self.lowest_named(names), self.lowest_named(&["colgroup"]));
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
        // `</br>` is read as `<br>`, which reopens formatting elements.
        if name == "br" && self.may_reopen() {
            self.clones_on_top();
        }
    }

    /// The closing an end tag certainly does: the top entry when it is the one
    /// named, or one that is sure with only entries above it that the tree
    /// builder closes with it.
    fn close_by_end(&mut self, name: &str) {
        if self.open.last().is_some_and(|e| &*e.name == name) {
            // A formatting element's end tag runs the adoption agency, which takes
            // it off the list too.
            self.close(self.open.len() - 1, false);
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
            self.close(at, false);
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
            self.close(at, true);
        }
    }

    /// Take the entries from `at` up off, as an end tag for the one at `at`
    /// closes them; `clears` when it also clears the list of active formatting
    /// elements back to the last marker, which is its own unless a marker
    /// element above it is closed with it, or a stale marker is in the way.
    /// (Otherwise it is a formatting element's, the adoption agency's.)
    fn close(&mut self, at: usize, clears: bool) {
        let markers_above = self.open[at + 1..].iter().any(Open::marker);
        let lost = self.stale_marker || (clears && markers_above);
        if lost {
            self.ghosts += self.open[at..].iter().filter(|e| e.formatting()).count();
        }
        if markers_above {
            self.stale_marker = true;
        }
        self.truncate(at);
    }

    fn push(&mut self, name: LocalName, ns: Ns, sure: bool) {
        let e = Open {
            name,
            ns,
            sure,
            clones_above: false,
        };
        // A marker element the tree builder may or may not have opened (cells
        // and captions are certain whenever they are certainly read as HTML:
        // the tree builder opens them in a table, and ignores them elsewhere).
        if e.marker() && !sure && (ns == Ns::Unknown || !e.is(&["td", "th", "caption"])) {
            self.stale_marker = true;
        }
        self.count(&e, 1);
        self.open.push(e);
    }

    fn truncate(&mut self, len: usize) {
        while self.open.len() > len {
            let e = self.open.pop().expect("longer than len");
            self.count(&e, -1);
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
        for e in &mut self.open[low..] {
            if e.sure {
                e.sure = false;
                if e.formatting() {
                    self.unsure_formatting += 1;
                }
                if e.marker() {
                    self.stale_marker = true;
                }
            }
        }
    }
}

/// For an end tag the tree builder handles by closing everything above its
/// element (when that is open and in scope): which entries above it it
/// certainly closes. Formatting elements only where the end tag also clears the
/// list of active formatting elements back to its element (see `super`).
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
        "address" | "article" | "aside" | "blockquote" | "button" | "center" | "details"
        | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer"
        | "header" | "hgroup" | "listing" | "main" | "menu" | "nav" | "ol" | "pre" | "search"
        | "section" | "select" | "summary" | "ul" | "li" | "dd" | "dt" | "h1" | "h2" | "h3"
        | "h4" | "h5" | "h6" => implied,
        "td" | "th" | "caption" => in_cell,
        "tr" => in_row,
        "tbody" | "thead" | "tfoot" => in_section,
        "table" => in_table,
        "applet" | "marquee" | "object" => in_marker,
        "template" => anything,
        _ => return None,
    })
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
