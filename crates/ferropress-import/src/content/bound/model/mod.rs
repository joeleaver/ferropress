//! The first pass's model of the tree builder: what it may hold, counted so
//! that it never counts less ([`super`] gives the argument, rule by rule).
//!
//! [`Model::open`] has an entry for every element the tree builder may have
//! open, in the order it opened them; [`ghosts`] keeps the formatting elements it
//! may have closed but still list. The rules for each token are those of
//! html5ever's tree builder for a fragment parsed in `<body>`, followed exactly
//! where the model is sure of what the tree builder has, and otherwise in the
//! direction that costs more: an entry that may have been closed stays, marked
//! not [`Entry::sure`]. [`body`] has the `<body>` rules, [`table`] the table
//! modes, this module the token dispatch and foreign content.

mod agency;
mod body;
mod ghosts;
mod table;

use html5ever::LocalName;
use html5ever::tokenizer::Tag;

use super::names::{FORMATTING, breaks_out, math_text_point, raw_state, svg_html_point};
use ghosts::{Ghosts, KeyId, Keys};

/// The namespace an entry's element is in, as far as the model knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ns {
    Html,
    Svg,
    Math,
    /// Any: the model could not tell how its tag was read.
    Unknown,
}

/// An element the tree builder may have open.
#[derive(Debug)]
pub(super) struct Entry {
    name: LocalName,
    ns: Ns,
    /// The tree builder certainly has this element open: it certainly pushed
    /// it, and no token since may have closed it. Its own element, not a clone
    /// (clones are never sure), so it never moves in the stack.
    sure: bool,
    /// The tree builder may have opened clones of formatting elements (of
    /// entries below) right above this one.
    clones_above: bool,
    /// A formatting element's name and attributes (the list of active
    /// formatting elements may hold it).
    key: Option<KeyId>,
    /// A formatting element the tree builder has in its list of active
    /// formatting elements whenever it has it open: it put it in the list when
    /// it opened it (or reopened it), and only drops one it keeps open when a
    /// fourth alike follows the same marker, which the model sees coming.
    paired: bool,
    /// A marker entry's: the ghosts after its marker.
    ghosts: Ghosts,
}

impl Entry {
    fn is(&self, names: &[&str]) -> bool {
        names.contains(&&*self.name)
    }

    /// May be an HTML element.
    fn may_html(&self) -> bool {
        !matches!(self.ns, Ns::Svg | Ns::Math)
    }

    /// May be an HTML element named one of `names`.
    fn html_named(&self, names: &[&str]) -> bool {
        self.may_html() && self.is(names)
    }

    /// Certainly an open HTML element.
    fn sure_html(&self) -> bool {
        self.sure && self.ns == Ns::Html
    }

    /// May put a marker in the list of active formatting elements.
    fn marker(&self) -> bool {
        self.html_named(&MARKERS)
    }

    /// May be an SVG or MathML integration point (they bound scopes, and end
    /// foreign content).
    fn may_point(&self) -> bool {
        let svg = matches!(self.ns, Ns::Svg | Ns::Unknown) && svg_html_point(&self.name);
        let math = matches!(self.ns, Ns::Math | Ns::Unknown) && math_text_point(&self.name);
        svg || math
    }

    /// Certainly an integration point.
    fn sure_point(&self) -> bool {
        self.sure && self.ns != Ns::Unknown && self.may_point()
    }
}

/// The elements that put a marker in the list of active formatting elements.
pub(super) const MARKERS: [&str; 6] = ["applet", "caption", "marquee", "object", "td", "th"];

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

/// What the tree builder reads, for [`Model::readings`].
#[derive(Clone, Copy)]
pub(super) enum Read<'t> {
    Start(&'t Tag),
    End,
    Text,
    /// Whether `<![CDATA[` starts a CDATA section: the adjusted current node is
    /// not HTML (here "html" means it is).
    Cdata,
}

/// How a token is read with `e` as the adjusted current node.
fn reading_in(e: &Entry, read: Read) -> Readings {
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

/// Whether text is all HTML whitespace.
pub(super) fn whitespace(text: &str) -> bool {
    text.chars()
        .all(|c| matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' '))
}

/// The model.
#[derive(Debug, Default)]
pub(super) struct Model {
    open: Vec<Entry>,
    /// The ghosts after no marker.
    base: Ghosts,
    /// How many entries are not certainly HTML.
    foreign: usize,
    /// A `<form>` was read: the tree builder's form element pointer may hold
    /// an element.
    form: bool,
    /// The model cannot follow the markup (see `super`): count it as over the
    /// limit.
    pub(super) over: bool,
    keys: Keys,
}

impl Model {
    /// The most the tree builder can hold: its open elements but the root
    /// (`html`, one for each entry), its active formatting elements
    /// ([`Model::listed`]), and its form element.
    pub(super) fn cost(&self) -> usize {
        self.open.len() + self.listed() + usize::from(self.form)
    }

    /// The most active formatting elements (markers aside) the tree builder
    /// can list. By invariant 1 each one is the element of a different
    /// formatting entry or a ghost alike; and after each marker it lists at
    /// most three alike (Noah's Ark, comparing names and attributes in any
    /// order, as [`ghosts::Keys`] does), where by invariant 4 its markers are
    /// those of the marker entries. So of each name and attributes it lists no
    /// more than there are entries and ghosts alike, nor more than three for
    /// each marker entry and three before the first. Linear: the stack is never
    /// longer than the limit allows.
    fn listed(&self) -> usize {
        let mut alike: Vec<(ghosts::KeyId, usize)> = Vec::new();
        let mut tally =
            |key: ghosts::KeyId, n: usize| match alike.iter_mut().find(|(k, _)| *k == key) {
                Some((_, m)) => *m += n,
                None => alike.push((key, n)),
            };
        let mut segments = 1;
        for &(key, n) in &self.base {
            tally(key, n);
        }
        for e in &self.open {
            segments += usize::from(e.marker());
            if let Some(key) = e.key {
                tally(key, 1);
            }
            for &(key, n) in &e.ghosts {
                tally(key, n);
            }
        }
        let cap = ghosts::ARK * segments;
        alike.iter().map(|&(_, n)| n.min(cap)).sum()
    }

    /// How the tree builder may read `read`: by the rules of its adjusted
    /// current node, which is one of the entries down to the first sure one,
    /// or a clone right above one of them (always HTML), or, below every entry,
    /// the fragment's context, `<body>`.
    pub(super) fn readings(&self, read: Read) -> Readings {
        if self.foreign == 0 {
            return Readings::HTML;
        }
        let mut readings = Readings::default();
        for e in self.open.iter().rev() {
            readings.add(reading_in(e, read));
            if e.clones_above {
                readings.add(Readings::HTML);
            }
            if e.sure {
                return readings;
            }
        }
        readings.add(Readings::HTML);
        readings
    }

    /// A start tag. Returns how the tree builder reads it (`None`: the model
    /// cannot tell, and it matters).
    pub(super) fn start(&mut self, tag: &Tag) -> Option<Ns> {
        let name = &*tag.name;
        let as_read = self.readings(Read::Start(tag));
        let breakout = breaks_out(tag);
        if breakout && as_read.foreign() {
            self.break_out(as_read.html);
        }
        let readings = if breakout { Readings::HTML } else { as_read };
        let single = readings.single();
        if single.is_none() && (raw_state(name).is_some() || name == "template") {
            // The tag may start raw text, or a template.
            self.over = true;
            return None;
        }
        let pushed = match single {
            Some(Ns::Html) => self.html_start(tag, true),
            Some(ns) => (!tag.self_closing).then_some((ns, true)),
            None => {
                let html = self.html_start(tag, false);
                (html.is_some() || !tag.self_closing).then_some((Ns::Unknown, false))
            }
        };
        if let Some((ns, sure)) = pushed {
            let key = (FORMATTING.contains(&name) && !matches!(ns, Ns::Svg | Ns::Math))
                .then(|| self.keys.id(tag));
            if let Some(key) = key {
                self.ark(key);
            }
            self.push(tag.name.clone(), ns, sure, key);
        }
        Some(single.unwrap_or(Ns::Unknown))
    }

    /// An end tag.
    pub(super) fn end(&mut self, tag: &Tag) {
        let name = &*tag.name;
        let readings = self.readings(Read::End);
        if matches!(name, "br" | "p") && readings.foreign() {
            // Read in foreign content, these two break out of it too.
            self.break_out(readings.html);
            self.html_end(name, true);
            return;
        }
        match readings.single() {
            Some(Ns::Html) => self.html_end(name, true),
            Some(_) => self.foreign_end(name),
            None => {
                self.html_end(name, false);
                if let Some(low) = self.open.iter().position(|e| &*e.name == name) {
                    self.unsure_from(low);
                }
            }
        }
    }

    /// Text, all whitespace or not.
    pub(super) fn text(&mut self, ws: bool) {
        let readings = self.readings(Read::Text);
        if !readings.html {
            return;
        }
        // In a raw text element the tree builder only appends the text (but
        // `<plaintext>` is read as text by the tokenizer alone: the tree
        // builder reads what follows by the `<body>` rules).
        if let Some(top) = self.open.last()
            && top.sure_html()
            && !top.clones_above
            && raw_state(&top.name).is_some()
            && &*top.name != "plaintext"
        {
            return;
        }
        self.table_text(ws, readings.single() == Some(Ns::Html));
    }

    /// A start tag that breaks out of foreign content, read in it when not
    /// `html_too`: the tree builder pops the current node until it is HTML or an
    /// integration point.
    fn break_out(&mut self, html_too: bool) {
        if !html_too {
            while let Some(top) = self.open.last() {
                if matches!(top.ns, Ns::Svg | Ns::Math) && !top.may_point() && !top.clones_above {
                    // Open or not, it is no longer.
                    self.truncate(self.open.len() - 1, false);
                } else if top.sure_html() || top.sure_point() {
                    return;
                } else {
                    break;
                }
            }
            if self.open.is_empty() {
                return;
            }
        }
        // It may pop any entry down to the topmost that certainly stops it.
        let low = self
            .open
            .iter()
            .rposition(|e| e.sure_html() || e.sure_point())
            .map_or(0, |k| k + 1);
        self.unsure_from(low);
    }

    /// An end tag read in foreign content: the tree builder pops the current
    /// node, if it has the tag's name, or else the topmost element below that
    /// has, unless an HTML element comes first, from which it reads the tag by
    /// the HTML rules.
    fn foreign_end(&mut self, name: &str) {
        let top = self.open.len() - 1;
        let mut j = top;
        loop {
            let e = &self.open[j];
            if j < top && e.sure_html() {
                // Reached past clones or not, an HTML element.
                self.html_end(name, true);
                return;
            }
            if j < top && (e.may_html() || e.clones_above) {
                break;
            }
            if e.name.as_ref().eq_ignore_ascii_case(name) {
                if e.sure {
                    self.truncate(j, false);
                    return;
                }
                break;
            }
            if j == 0 {
                // Down to the root, which ends the walk.
                return;
            }
            j -= 1;
        }
        // The model cannot follow it: it may pop an entry of that name, or be
        // read by the HTML rules.
        self.html_end(name, false);
        if let Some(low) = self
            .open
            .iter()
            .position(|e| e.name.as_ref().eq_ignore_ascii_case(name))
        {
            self.unsure_from(low);
        }
    }

    fn push(&mut self, name: LocalName, ns: Ns, sure: bool, key: Option<KeyId>) {
        let e = Entry {
            name,
            ns,
            sure,
            clones_above: false,
            key,
            paired: key.is_some() && ns == Ns::Html,
            ghosts: Ghosts::new(),
        };
        if e.marker() && !e.sure_html() {
            // A marker that may not be there: the model would lose track of
            // which ghosts follow which marker.
            self.over = true;
        }
        self.foreign += usize::from(e.ns != Ns::Html);
        self.open.push(e);
    }

    /// Take the entries from `low` up off: the tree builder pops their
    /// elements, and every element above them. Formatting elements stay in its
    /// list (ghosts), unless it clears the list back to the marker of the entry
    /// at `low` (`clear`). An entry that puts a marker in the list may come off
    /// only so; otherwise the list would keep a marker with no element, which
    /// the model does not follow.
    fn truncate(&mut self, low: usize, clear: bool) {
        let mut markers = (low..self.open.len()).filter(|&j| self.open[j].marker());
        let first = markers.next();
        let follows = if clear {
            first == Some(low) && markers.next().is_none()
        } else {
            first.is_none()
        };
        if !follows {
            self.over = true;
            return;
        }
        while self.open.len() > low {
            let e = self.open.pop().expect("longer than low");
            self.foreign -= usize::from(e.ns != Ns::Html);
            if let (Some(key), false) = (e.key, clear) {
                self.add_ghost(key);
            }
        }
    }

    /// The tree builder may have closed the elements of the entries from `low`
    /// up (or moved them, or never opened them).
    fn unsure_from(&mut self, low: usize) {
        for j in low..self.open.len() {
            self.unsure_from_one(j);
        }
    }

    /// The same, for the entry at `j` alone.
    fn unsure_from_one(&mut self, j: usize) {
        let e = &mut self.open[j];
        if e.marker() {
            self.over = true;
        }
        e.sure = false;
    }

    /// Before the tree builder lists a new formatting element, it drops the
    /// earliest of three alike after the last marker: one of those entries
    /// may then be open but not listed.
    fn ark(&mut self, key: KeyId) {
        let from = self.above_floor();
        let alike = self.open[from..]
            .iter()
            .filter(|e| e.key == Some(key))
            .count()
            + self.ghosts_of(key);
        if alike >= 3 {
            for e in &mut self.open[from..] {
                if e.key == Some(key) {
                    e.paired = false;
                }
            }
        }
    }

    /// Either take the entries from `low` up off (`certain`) or mark them as
    /// maybe closed.
    fn cut(&mut self, low: usize, clear: bool, certain: bool) {
        if certain {
            self.truncate(low, clear);
        } else {
            self.unsure_from(low);
        }
    }

    /// The lowest entry that may be an HTML element named one of `names`.
    fn lowest(&self, names: &[&str]) -> Option<usize> {
        self.open.iter().position(|e| e.html_named(names))
    }
}
