//! Whether an HTML fragment is simple enough to parse into a tree: a linear first
//! pass over its tokens.
//!
//! The HTML parser's tree builder checks its stack of open elements and its list
//! of active formatting elements as it handles each tag, so markup that keeps
//! hundreds of thousands of elements open costs time that grows with the square
//! of its length, and its tree is as deep as that. No real post comes near
//! [`LIMIT`]. So before a fragment is parsed, html5ever's own tokenizer reads it
//! once, with a model of the tree builder ([`sim`]) in place of the tree builder,
//! and the fragment is parsed only when the model shows the tree builder can
//! never hold more than [`LIMIT`] elements; otherwise its text is kept as plain
//! paragraphs ([`super::flat`]). The model costs a bounded amount per token (it
//! stops at the limit), so the pass is linear, and so is the parse after it.
//!
//! # Why the model's count bounds the tree builder's
//!
//! The model keeps a stack of every element the tree builder *may* have open:
//! an entry for every start tag it may push (not for void elements, nor for tags
//! it ignores in a `<body>` fragment), taken off only when the tree builder
//! certainly closes that element or certainly never opened it. The tree
//! builder's own stack is then, in order, some of these entries plus elements it
//! makes without a start tag: formatting elements it reopens (clones), the
//! `tbody` and `tr` a table or template implies (or its `colgroup`), the `tr` a
//! table section implies. Entries come off:
//!
//! * when an end tag names the top entry: the tree builder closes that element
//!   if it has it open, since above it there can only be elements it made
//!   itself, none of which ends a scope or is special;
//! * when an end tag names a sure HTML entry (below) under only SVG and MathML
//!   entries that neither bound a scope nor share its name: the tree builder
//!   passes them to its HTML rules, which close the element with them;
//! * when a start tag closes what the HTML rules always close when it is current
//!   (a `<p>` closes a `p`, `<li>` an `li`, `<td>` a cell, `<tr>` a cell and a
//!   row), read as HTML;
//! * when an end tag closes everything above its element and that element is
//!   [`sim::Open::sure`]: the tree builder certainly pushed it and no token since
//!   could have closed it (every token that may close elements marks the entries
//!   from the lowest it may close upward). Only entries the tree builder closes
//!   with it may lie above: those whose end tags it generates (`p`, `li`…), cells
//!   and rows in a table, anything in a template; formatting elements only where
//!   the end tag also clears the list of active formatting elements (cells,
//!   captions, templates, objects).
//!
//! The list of active formatting elements must stay bounded too. A formatting
//! element leaves the model when its end tag closes it, where the adoption
//! agency drops it from the list (no later entry of that name is left there, as
//! every later start tag has left the model by then), or when an end tag that
//! clears the list back to the last marker closes it. Either can miss: a marker
//! closed without its own end tag (an `<object>` closed by `</template>`) stays
//! in the list, and stops later clearing and adoption short of the entries
//! before it. So once a marker element may have been closed that way (or opened
//! when the model could not tell), every formatting element that leaves the
//! model is still counted, as a ghost, for good. The list then holds only
//! elements that have an entry, and ghosts, which bounds both it and the clones
//! made from it. [`sim::Sim::cost`] counts entries, implied table parts (two
//! for each table and template, one for each section),
//! formatting entries twice more (a clone each, and the adoption agency, which
//! can put one element between a block and its children for each formatting
//! element it reparents) and ghosts three times: a bound on the open elements,
//! the active formatting elements, the template insertion modes (one per open
//! template) and the depth of the tree.
//!
//! That argument is checked against the tree builder itself, by a seeded fuzz of
//! tag soup that counts what it holds after every token (this module's tests).
//!
//! # Reading tokens as the tree builder would
//!
//! The tokenizer depends on the tree builder for two things: which start tags
//! switch it to raw text (`<script>`, `<style>`, `<textarea>`, `<title>`,
//! `<xmp>`, `<iframe>`, `<noembed>`, `<noframes>`, `<noscript>`, `<plaintext>`:
//! only as HTML, not in SVG or MathML outside an integration point), and whether
//! `<![CDATA[` starts a CDATA section (only in SVG or MathML). Reading either
//! differently could hide markup from the model, so the model answers only when
//! every element that may be the tree builder's current node (the entries down to
//! the first sure one, and the HTML elements it may have made above them) reads
//! the token alike; when they do not, or a template may be reading its content
//! as a column group (where such tags are ignored), the fragment counts as over
//! the limit.

pub(crate) mod names;
mod sim;

use std::cell::{Cell, RefCell};

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

use names::raw_state;
use sim::{Ns, Read, Sim};

/// The most elements the tree builder may hold open (counted as
/// [`sim::Sim::cost`] counts them) for a fragment to be parsed into a tree.
pub(crate) const LIMIT: usize = super::MAX_NESTING;

/// The first pass's token sink.
struct Measure {
    sim: RefCell<Sim>,
    /// Over the limit, or read in a way the model could not follow.
    over: Cell<bool>,
    /// The highest cost seen.
    peak: Cell<usize>,
}

impl TokenSink for Measure {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        if self.over.get() {
            return TokenSinkResult::Continue;
        }
        let mut sim = self.sim.borrow_mut();
        let mut result = TokenSinkResult::Continue;
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => match sim.start(&tag) {
                None => self.over.set(true),
                Some(Ns::Html) => {
                    if let Some(raw) = raw_state(&tag.name) {
                        result = raw;
                    }
                }
                Some(_) => {}
            },
            Token::TagToken(tag) => sim.end(&tag),
            Token::CharacterTokens(_) | Token::NullCharacterToken => sim.text(),
            Token::CommentToken(_)
            | Token::DoctypeToken(_)
            | Token::ParseError(_)
            | Token::EOFToken => {}
        }
        let cost = sim.cost();
        self.peak.set(self.peak.get().max(cost));
        if cost > LIMIT {
            self.over.set(true);
        }
        result
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        match self.sim.borrow().readings(Read::Cdata).single() {
            Some(Ns::Html) => false,
            Some(_) => true,
            None => {
                self.over.set(true);
                false
            }
        }
    }
}

/// The highest cost the model reaches for `html`, or `None` when that is over
/// [`LIMIT`] (or the model could not follow the markup).
pub(crate) fn peak_cost(html: &str) -> Option<usize> {
    let tokenizer = Tokenizer::new(
        Measure {
            sim: RefCell::default(),
            over: Cell::new(false),
            peak: Cell::new(0),
        },
        TokenizerOpts::default(),
    );
    let input = BufferQueue::default();
    input.push_back(StrTendril::from(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let measure = tokenizer.sink;
    (!measure.over.get()).then(|| measure.peak.get())
}

/// Whether `html` may be parsed into a tree (see the module documentation).
pub(crate) fn within_limit(html: &str) -> bool {
    peak_cost(html).is_some()
}

#[cfg(test)]
mod tests;
