//! The account of which text came to wear the font size WordPress gave it.
//!
//! Nothing here guesses from the blocks a body became. Every piece of text is accounted for
//! where it goes: text collected by the walk is a [`Text`], whose words can only be taken out
//! by saying what they became ([`Converter::wear`] for a paragraph or heading,
//! [`Converter::bare`] for a quote or a caption, [`Converter::not_words`] for a URL that was
//! never words on the page), and each answer goes into a log by text node. When a document has
//! been read ([`Converter::read_html`]), [`Converter::settle`] goes over *all* the text in it,
//! finds the size each piece was under, and compares. Text the log says nothing about wears
//! nothing, so a conversion that forgets to answer reports a size too many, never one too few.
//!
//! Text that no element of its document sizes may still be under a size from outside it: of
//! the block it was saved by, or of the place its shortcode stood. What became of that text is
//! gathered in a [`Scope`], which whoever set the size reads afterwards
//! ([`Converter::under_block`], [`Converter::under_shortcode`]).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use ego_tree::{NodeId, NodeRef};
use ferropress_core::{Block, BlockKind, InlineRun};
use scraper::{ElementRef, Html, Node};

use super::super::gutenberg::GBlock;
use super::super::html::{DROPPED, Flow, is_inline};
use super::super::shortcodes::{HAS_WORDS, SHORTCODE_TAG};
use super::super::{Converter, block, bound, plain_text};
use super::{Written, plain};
use crate::report::{FONT_SIZE_DROPPED, Issue, Level};

/// A theme's size that the text in hand is under, for the block it becomes.
#[derive(Debug, Clone)]
pub(crate) struct Size {
    name: Rc<str>,
    /// Whether it is the size of a paragraph or heading block, from its attributes: a
    /// heading takes that one from around it, as its own.
    own: bool,
}

/// Words taken out of a flow, to become part of a block.
#[derive(Debug, Default)]
pub(crate) struct Text {
    runs: Vec<InlineRun>,
    /// The size a paragraph made of them wears.
    size: Option<Size>,
    /// The text nodes they came from.
    nodes: Vec<NodeId>,
    /// Whether they came from no document at all (a shortcode's attribute).
    unplaced: bool,
}

impl Text {
    /// Words that stand in no document, under `size`.
    pub(crate) fn unplaced(runs: Vec<InlineRun>, size: Option<Size>) -> Self {
        Text {
            runs,
            size,
            nodes: Vec::new(),
            unplaced: true,
        }
    }

    /// Words already accounted for in the document they were read from (it has been
    /// settled), so whatever they become logs nothing more.
    pub(crate) fn settled(runs: Vec<InlineRun>) -> Self {
        Text {
            runs,
            ..Text::default()
        }
    }

    pub(crate) fn runs(&self) -> &[InlineRun] {
        &self.runs
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// Without the runs that are only space.
    pub(crate) fn without_blank_runs(mut self) -> Self {
        self.runs.retain(|r| !r.text.trim().is_empty());
        self
    }
}

impl Flow<'_> {
    /// The words collected so far, leaving none.
    pub(crate) fn take_text(&mut self) -> Text {
        let (runs, nodes) = self.runs.take_from();
        Text {
            runs,
            size: self.size.clone(),
            nodes,
            unplaced: false,
        }
    }
}

/// Whether a text node's words are in the runs of a block that keeps them.
type InRuns = bool;

/// What became of a text node (or of a shortcode's placeholder).
#[derive(Debug, Clone)]
enum Became {
    /// Text of a paragraph or heading with this size.
    Worn(Rc<str>),
    /// Text with no size.
    Bare,
    /// It was never words on the page (an embed's URL).
    NotWords,
    /// What a shortcode stood for, under this size.
    Code(Reach, Option<Rc<str>>),
}

/// What a size came to on the text under it.
#[derive(Debug, Clone, Copy, Default)]
struct Reach {
    /// Some of the text wears it.
    worn: bool,
    /// Some of the text doesn't.
    lost: bool,
    /// Some of the text is a heading's, which takes no size from around it: a loss only
    /// when nothing else wears the size.
    heading: bool,
}

impl Reach {
    fn is_lost(self) -> bool {
        self.lost || (self.heading && !self.worn)
    }

    fn add(&mut self, other: Reach) {
        self.worn |= other.worn;
        self.lost |= other.lost;
        self.heading |= other.heading;
    }

    /// Count a piece of text.
    fn count(&mut self, worn: bool, in_heading: bool) {
        if worn {
            self.worn = true;
        } else if in_heading {
            self.heading = true;
        } else {
            self.lost = true;
        }
    }
}

/// A part of the body under one size from outside its documents, or under none.
#[derive(Default)]
struct Scope {
    /// That size.
    size: Option<Written>,
    /// What became of the text that no element of its own document sizes.
    reach: Reach,
}

/// The account of a conversion's font sizes.
#[derive(Default)]
pub(crate) struct Sizes {
    /// The sizes reported so far with the reasons, each once per body.
    reported: BTreeSet<(String, &'static str)>,
    /// What became of the text of the documents being read, and whether it is now in the
    /// runs of a block that keeps them (a paragraph, heading, quote or caption), so keeps
    /// its colour ([`super::super::text_color`]). A document read inside another is
    /// settled, and its part of the log gone, before the outer one goes on.
    log: Vec<(NodeId, Became, InRuns)>,
    scope: Scope,
}

/// An element that sets a size, in a document being settled.
struct Source<'d> {
    el: ElementRef<'d>,
    written: Written,
    /// The theme's name for it.
    name: Option<String>,
    reach: Reach,
}

/// Where a text stands in a document being settled.
struct Place {
    /// The [`Source`] it is under, by index; `None`: nothing in the document sizes it.
    source: Option<usize>,
    /// Whether it is a heading's, and the size is set on something around the heading.
    in_heading: bool,
    /// Whether the log said what became of it (a shortcode without words needs no answer).
    answered: bool,
}

/// An element's start tag, for a report line.
fn opener(el: ElementRef) -> String {
    let mut tag = format!("<{}", el.value().name());
    for (key, value) in el.value().attrs() {
        tag.push_str(&format!(" {key}=\"{value}\""));
    }
    tag.push('>');
    tag
}

/// An element whose own text is never shown: dropped, or what media falls back to.
fn hides_text(name: &str) -> bool {
    DROPPED.contains(&name) || ["iframe", "video", "audio", "object", "embed"].contains(&name)
}

fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// The text nodes in `el`.
fn text_nodes(el: ElementRef) -> impl Iterator<Item = NodeId> {
    el.descendants()
        .filter(|n| n.value().is_text())
        .map(|n| n.id())
}

/// Words on their way into a block: each way out says what they became.
impl Converter<'_, '_> {
    /// `text`, for a paragraph or heading, and the size it wears there.
    pub(crate) fn wear(&mut self, text: Text) -> (Vec<InlineRun>, Option<String>) {
        let name = text.size.as_ref().map(|s| s.name.clone());
        let became = name.clone().map_or(Became::Bare, Became::Worn);
        self.log_text(text.nodes, became, true);
        if text.unplaced {
            self.sizes.scope.reach.count(name.is_some(), false);
        }
        (text.runs, name.map(|n| n.to_string()))
    }

    /// `text`, as a paragraph with no alignment.
    pub(crate) fn paragraph(&mut self, text: Text) -> Block {
        let (runs, font_size) = self.wear(text);
        block(BlockKind::Paragraph {
            runs,
            align: None,
            font_size,
        })
    }

    /// `text`, for something that has no font size (a quote, a picture's caption).
    pub(crate) fn bare(&mut self, text: Text) -> Vec<InlineRun> {
        self.log_text(text.nodes, Became::Bare, true);
        if text.unplaced && !text.runs.is_empty() {
            self.shown_bare();
        }
        text.runs
    }

    /// `text`, which is a URL that was something else on the page.
    pub(crate) fn not_words(&mut self, text: Text) -> Vec<InlineRun> {
        self.log_text(text.nodes, Became::NotWords, false);
        text.runs
    }

    /// The text in `el` is a URL that was something else on the page.
    pub(crate) fn not_words_in(&mut self, el: ElementRef) {
        self.log_text(text_nodes(el), Became::NotWords, false);
    }

    /// The text in `link`, a button's, became a paragraph of `f`: the size that wears.
    pub(crate) fn wear_label(&mut self, link: ElementRef, f: &Flow) -> Option<String> {
        let size = match Written::of_element(link) {
            Some(own) => self.theme_size(&own),
            None => f.size.as_ref().map(|s| s.name.to_string()),
        }?;
        // A button's label is a string: its words keep no colour.
        self.log_text(text_nodes(link), Became::Worn(size.as_str().into()), false);
        Some(size)
    }

    /// Some text from outside any document is shown, with no font size.
    pub(crate) fn shown_bare(&mut self) {
        self.sizes.scope.reach.lost = true;
    }

    fn log_text(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        became: Became,
        in_runs: InRuns,
    ) {
        self.sizes
            .log
            .extend(nodes.into_iter().map(|n| (n, became.clone(), in_runs)));
    }

    /// The text nodes logged from `from` on whose words are in a block's runs.
    pub(crate) fn in_runs_since(&self, from: usize) -> HashSet<NodeId> {
        self.sizes.log[from..]
            .iter()
            .filter(|(_, _, in_runs)| *in_runs)
            .map(|(n, _, _)| *n)
            .collect()
    }

    /// Where the log is, for [`Self::discarded_since`].
    pub(crate) fn logged(&self) -> usize {
        self.sizes.log.len()
    }

    /// The blocks made since the log was at `at` are not used: nothing in them wears
    /// anything.
    pub(crate) fn discarded_since(&mut self, at: usize) {
        for (_, became, in_runs) in self.sizes.log.iter_mut().skip(at) {
            *in_runs = false;
            match became {
                Became::Worn(_) => *became = Became::Bare,
                Became::Code(reach, _) => reach.lost |= std::mem::take(&mut reach.worn),
                Became::Bare | Became::NotWords => {}
            }
        }
    }
}

/// The size text is under.
impl Converter<'_, '_> {
    /// The theme's name for `size`, if the theme declares it.
    fn theme_size(&self, size: &Written) -> Option<String> {
        match size {
            Written::Named(slug) => self.ctx.styles.font_size(slug),
            Written::Custom(_) => None,
        }
    }

    /// The theme's size a block gives its text.
    pub(crate) fn block_size(&self, b: &GBlock) -> Option<Size> {
        let name = self.theme_size(&Written::of_block(b)?)?;
        Some(Size {
            name: name.into(),
            own: matches!(b.name.as_str(), "core/paragraph" | "core/heading"),
        })
    }

    /// Entering `node` at block level: if it sets a size, or is a heading (which takes
    /// only its own), end the text so far and take the new size. Answers the size
    /// [`Self::size_out`] goes back to. An element that doesn't end the text around it (an
    /// inline one, a picture that may be removed) changes nothing: the paragraph is not
    /// its own. Kept out of line, and its answer boxed, so the recursive walk's frame stays
    /// small.
    #[inline(never)]
    pub(crate) fn size_in(
        &mut self,
        node: NodeRef<Node>,
        f: &mut Flow,
    ) -> Option<Box<Option<Size>>> {
        let el = ElementRef::wrap(node)?;
        let name = el.value().name();
        if is_inline(name) || DROPPED.contains(&name) || matches!(name, "br" | "img") {
            return None;
        }
        let size = match Written::of_element(el) {
            Some(written) => self.theme_size(&written).map(|name| Size {
                name: name.into(),
                own: false,
            }),
            None if is_heading(name) && f.size.as_ref().is_some_and(|s| !s.own) => None,
            None => return None,
        };
        self.flush(f);
        Some(Box::new(std::mem::replace(&mut f.size, size)))
    }

    /// Leaving the element [`Self::size_in`] entered: its text ends with it, and the flow
    /// takes back the size it had.
    #[inline(never)]
    pub(crate) fn size_out(&mut self, outer: Option<Box<Option<Size>>>, f: &mut Flow) {
        if let Some(outer) = outer {
            self.flush(f);
            f.size = *outer;
        }
    }
}

/// Comparing the two.
impl Converter<'_, '_> {
    /// Convert the block `b` with `convert`, and report the size it gives its text if some
    /// of that text (what has no size of its own) does not wear it.
    pub(crate) fn under_block<T>(&mut self, b: &GBlock, convert: impl FnOnce(&mut Self) -> T) -> T {
        let Some(size) = Written::of_block(b) else {
            return convert(self);
        };
        let inner = Scope {
            size: Some(size.clone()),
            reach: Reach::default(),
        };
        let outer = std::mem::replace(&mut self.sizes.scope, inner);
        let out = convert(self);
        let reach = std::mem::replace(&mut self.sizes.scope, outer).reach;
        if reach.is_lost() {
            self.size_lost(&size, b.opener());
        }
        out
    }

    /// Convert the shortcode whose placeholder is `el` with `convert`, its text under
    /// `f`'s size, and log what became of the text it stood for.
    pub(crate) fn under_shortcode<'s>(
        &mut self,
        el: ElementRef,
        f: &mut Flow<'s>,
        convert: impl FnOnce(&mut Self, &mut Flow<'s>),
    ) {
        let around = el.ancestors().filter_map(ElementRef::wrap);
        let inner = Scope {
            size: around
                .filter_map(Written::of_element)
                .next()
                .or_else(|| self.sizes.scope.size.clone()),
            reach: Reach::default(),
        };
        let outer = std::mem::replace(&mut self.sizes.scope, inner);
        convert(self, f);
        let reach = std::mem::replace(&mut self.sizes.scope, outer).reach;
        let size = f.size.as_ref().map(|s| s.name.clone());
        self.sizes
            .log
            .push((el.id(), Became::Code(reach, size), false));
    }

    /// `doc` was read, its text logged from `from` on: report each size set in it that
    /// some text under it does not wear, and count the text under none of them in the
    /// scope's.
    #[inline(never)]
    pub(crate) fn settle(&mut self, doc: &Html, from: usize) {
        let (mut sources, mut places) = self.sized_text(doc);
        let mut outside = Reach::default();
        for (node, became, _) in self.sizes.log.split_off(from) {
            let Some(place) = places.get_mut(&node) else {
                continue;
            };
            place.answered = true;
            let source = place.source.map(|i| &mut sources[i]);
            let fits = |name: &str| {
                source
                    .as_ref()
                    .is_none_or(|s| s.name.as_deref() == Some(name))
            };
            let mut reach = Reach::default();
            match became {
                Became::Worn(name) => reach.count(fits(&name), place.in_heading),
                Became::Bare => reach.count(false, place.in_heading),
                Became::NotWords => {}
                Became::Code(of, size) => {
                    reach.heading = of.heading;
                    if of.lost {
                        reach.count(false, place.in_heading);
                    }
                    if of.worn {
                        reach.count(size.is_some_and(|n| fits(&n)), place.in_heading);
                    }
                }
            }
            source.map_or(&mut outside, |s| &mut s.reach).add(reach);
        }
        for place in places.values().filter(|p| !p.answered) {
            place
                .source
                .map_or(&mut outside, |i| &mut sources[i].reach)
                .count(false, place.in_heading);
        }
        self.sizes.scope.reach.add(outside);
        for source in sources.iter().filter(|s| s.reach.is_lost()) {
            self.size_lost(&source.written, &opener(source.el));
        }
    }

    /// The elements of `doc` that set a size, in order, and where each text the page shows
    /// (and each shortcode) stands among them. An element that repeats the size around it
    /// sets none.
    fn sized_text<'d>(&self, doc: &'d Html) -> (Vec<Source<'d>>, HashMap<NodeId, Place>) {
        let mut sources: Vec<Source> = Vec::new();
        let mut places = HashMap::new();
        let mut left: Vec<(_, Option<usize>, _)> = vec![(*doc.root_element(), None, false)];
        while let Some((node, mut source, mut in_heading)) = left.pop() {
            let answered = match node.value() {
                Node::Text(t) if t.trim().is_empty() => continue,
                Node::Text(_) => false,
                Node::Element(e) if hides_text(e.name()) => continue,
                Node::Element(e) if e.name() == SHORTCODE_TAG => e.attr(HAS_WORDS).is_none(),
                _ => {
                    if let Some(el) = ElementRef::wrap(node) {
                        if let Some(written) = Written::of_element(el) {
                            in_heading = false;
                            let around = match source {
                                Some(i) => Some(&sources[i].written),
                                None => self.sizes.scope.size.as_ref(),
                            };
                            if !around.is_some_and(|a| a.same(&written)) {
                                source = Some(sources.len());
                                sources.push(Source {
                                    el,
                                    name: self.theme_size(&written),
                                    written,
                                    reach: Reach::default(),
                                });
                            }
                        } else if is_heading(el.value().name()) {
                            in_heading = true;
                        }
                    }
                    left.extend(node.children().rev().map(|c| (c, source, in_heading)));
                    continue;
                }
            };
            let place = Place {
                source,
                in_heading,
                answered,
            };
            places.insert(node.id(), place);
        }
        (sources, places)
    }

    /// The text of an HTML fragment that is kept as plain text ([`plain_text`]), each size
    /// set in it reported, and each colour and font ([`Self::text_looks`]).
    pub(crate) fn text_of(&mut self, html: &str) -> String {
        if html.contains('<') && bound::within_limit(html) {
            let doc = Html::parse_fragment(html);
            let outer = std::mem::take(&mut self.sizes.scope);
            self.settle(&doc, self.sizes.log.len());
            self.sizes.scope = outer;
            // Kept as plain text: no colour is kept.
            let colors = self.text_colors(&doc);
            self.text_looks(&doc, &colors, &HashSet::new());
        }
        plain_text(html)
    }

    /// `b` is converted from the HTML it saved ([`GBlock::html`]), not block by block:
    /// report each size that the attributes of a block inside it, at any depth, give text
    /// which that HTML does not show at that size. (A size the HTML does show is accounted
    /// for where it is read.)
    pub(crate) fn sizes_inside(&mut self, b: &GBlock) {
        for inner in b.blocks() {
            if let Some(size) = Written::of_attributes(inner)
                && !self.html_says(&size, &inner.html())
            {
                let why = "only the settings of a block inside another one give it, and that \
                           one was converted from its saved HTML, which doesn't";
                self.size_lost_for(&size, why, inner.opener());
            }
            self.sizes_inside(inner);
        }
    }

    /// Whether all the text `html` shows (it may show none) stands right under `size`, by
    /// its own markup. Any doubt is a no, which costs a report too many at most: text under
    /// another size, even one nearer to it, and markup too deep to read.
    fn html_says(&mut self, size: &Written, html: &str) -> bool {
        if !bound::within_limit(html) {
            return plain_text(html).is_empty();
        }
        // What is around `html` doesn't count.
        let outer = std::mem::take(&mut self.sizes.scope);
        let doc = Html::parse_fragment(html);
        let (sources, places) = self.sized_text(&doc);
        self.sizes.scope = outer;
        places
            .values()
            .all(|p| p.source.is_some_and(|i| sources[i].written.same(size)))
    }

    /// Report that some text does not wear `size`, which its markup gives it.
    fn size_lost(&mut self, size: &Written, detail: &str) {
        let why = "only a whole paragraph or heading has a size, and this one was on other text";
        self.size_lost_for(size, why, detail);
    }

    /// Report that some text does not wear `size`, once per body for each size and reason:
    /// `why`, if the size is one the theme declares.
    fn size_lost_for(&mut self, size: &Written, why: &'static str, detail: &str) {
        let why = match size {
            Written::Custom(_) => {
                "it is a custom size, and Ferropress keeps only the sizes a theme names"
            }
            Written::Named(_) if self.theme_size(size).is_none() => {
                "the active theme declares no size of that name"
            }
            Written::Named(_) => why,
        };
        let (key, shown) = match size {
            Written::Named(slug) => (plain(slug), format!("{slug:?}")),
            Written::Custom(css) => (css.clone(), css.clone()),
        };
        if self.sizes.reported.insert((key, why)) {
            let message = format!("the font size {shown} was not kept: {why}");
            self.issue(Issue::new(Level::Note, FONT_SIZE_DROPPED, message).with_detail(detail));
        }
    }
}
