//! Whether an HTML fragment is simple enough to parse into a tree: a linear first
//! pass over its tokens.
//!
//! The HTML parser's tree builder checks its stack of open elements and its list
//! of active formatting elements as it handles each tag, so markup that keeps
//! hundreds of thousands of elements open costs time that grows with the square
//! of its length. No real post comes near [`LIMIT`]. So before a fragment is
//! parsed, html5ever's own tokenizer reads it once, with a crude model of the
//! tree builder ([`model`]) in place of the tree builder, and the fragment is
//! parsed only when the model shows the tree builder never holds more than
//! [`LIMIT`] elements; otherwise its text is kept as plain paragraphs
//! ([`super::flat`]). The model costs a bounded amount per token (it stops at
//! the limit), so the pass is linear, and so is the parse after it.
//!
//! # The bound
//!
//! After every token, what the tree builder holds is at most what the model
//! counts ([`model::Model::cost`]): with O its stack of open elements, A the
//! elements in its list of active formatting elements and F its form element
//! pointer,
//!
//! ```text
//! (|O| - 1) + |A| + [F set]  <=  entries + formatting entries + ghosts + [form]
//! ```
//!
//! (`- 1` for the root `html`; the document and the context element are the
//! tree builder's own three handles more. Templates are never followed, so its
//! stack of template modes stays empty.) The model is crude on purpose: it
//! follows the tree builder exactly only where it can prove what the tree
//! builder does, and everywhere else keeps whatever may still be there.
//!
//! The model keeps a stack of *entries*, one for each element the tree builder
//! may have open, and *ghosts*: formatting elements the tree builder may have
//! closed but still list, kept by the marker they follow, by name and
//! attributes, three alike at most (the parser's "Noah's Ark" clause never lets
//! a fourth stay). An entry is *sure* when the tree builder certainly has its
//! element open; *clones above* when the tree builder may have opened elements
//! (clones of formatting elements, or one the adoption agency moved) right
//! above its element. These invariants hold after every token:
//!
//! 1. **Count.** Each element in O but the root is the element of a different
//!    entry; each element in A is that of a different formatting entry, or of a
//!    ghost (no more alike after a marker than the model has ghosts alike
//!    there); F set means `form`.
//! 2. **Sure.** A sure entry's element is open. A sure formatting entry that is
//!    *paired* is also listed.
//! 3. **Order.** Above a sure entry's element in O are only elements of later
//!    entries, or, when an entry at or above it has clones above, elements of
//!    entries that are not sure. Only formatting elements are ever cloned or
//!    moved in O, so the element of a non-formatting entry sits in O as the
//!    entries do.
//! 4. **Markers.** The markers in A are exactly those of the marker entries
//!    (`applet`, `caption`, `marquee`, `object`, `td`, `th`), all sure: the
//!    topmost marker entry (the *floor*) has the last marker.
//! 5. **Listed after.** An element listed in A after a sure formatting entry's
//!    element was made after it: it is the element of an entry above it, or
//!    one of the ghosts.
//!
//! The model keeps them so, token by token (each rule cites the tree builder
//! step it follows; anything it can't follow is the last case of its list):
//!
//! * **Start tags push** an entry, sure only when the tag is certainly read as
//!   HTML (or certainly as SVG or MathML) by a mode the model knows, in which it
//!   certainly pushes an element. A marker entry that would not be sure is over
//!   the limit (4). Before a formatting entry is pushed, if three alike may
//!   already follow the floor, the earliest may be dropped from A: every alike
//!   entry stops being paired (2).
//! * **Implied closes** (`p` by a block, `li`, `dd`, `dt`, a heading after a
//!   heading, `</p>`, `</li>`, `</dd>`, `</dt>`, headings, block end tags, and
//!   any other end tag walking down to its element) pop entries only when the
//!   topmost entry that may be that element is sure HTML and no entry above it
//!   may bound the scope or be special: by 3, that element is in scope and the
//!   topmost of its name, and the tree builder pops it with everything above,
//!   whose formatting elements stay listed (they become ghosts, so 1 holds;
//!   popping a marker entry this way is over the limit). Otherwise the entries
//!   from the lowest that may be closed up stop being sure.
//! * **Formatting end tags** ([`model`]'s `agency` module): with the top entry
//!   a sure HTML element of that name, no clones above, and no ghost of that
//!   name, by 3 and 5 it is the current node and the last of its name listed:
//!   popped, and unlisted, either way the tree builder reads the tag. With the
//!   top entry the only one of that name after the floor, no clones anywhere
//!   above the floor and no ghost of that name, the tag pops its element if
//!   open, unlists it if listed, or finds nothing: the entry comes off.
//!   Otherwise the adoption agency runs. With the topmost entry of that name
//!   sure and paired, no ghost of it, no clones from it up, and nothing above
//!   it that may be special or bound the scope, by 2 and 5 its element is open
//!   and the last of its name listed: the agency pops it with everything above
//!   (ghosts for the formatting ones). Failing that, with one paired entry of
//!   that name, no ghost of it, nothing above it that may bound the scope and
//!   fewer than eight entries that may be special, the agency takes that
//!   element (if open, it is listed by 2), moves it past each special element,
//!   and pops it: the entry comes off, and the entries above it stop being
//!   sure (sure special ones have clones above). Otherwise the entries from
//!   the lowest of that name up stop being sure, and sure special ones among
//!   them have clones above.
//! * **`<a>` with a link listed** goes through the agency the same way; with no
//!   entry that may be that link, it was a ghost, and when all the ghosts of
//!   that name are alike one of them goes.
//! * **Reopening** (text, most start tags): when no ghost follows the floor
//!   and the topmost formatting entry above the floor is sure and paired (with
//!   no clones above anything over it), by 5 the tree builder's last listed
//!   element is open, and it reopens nothing. Otherwise each ghost becomes an
//!   entry that is not sure, and if a formatting entry above the floor is not
//!   sure, the top entry has clones above (the tree builder's clones are the
//!   elements of those entries now).
//! * **Markers** come off only with the tag that clears A back to them (a
//!   cell, a caption, `</object>`): any other way of closing one, or a marker
//!   entry that stops being sure, is over the limit (4).
//! * **Tables** follow the table modes while the mode is known: the topmost
//!   entry that may set it is sure HTML, as are the table elements below it
//!   that mode needs. Their implied elements
//!   (`tbody`, `tr`, `colgroup`) get entries too. With the mode unknown, a
//!   table tag makes every entry from the lowest table element up not sure, and
//!   `<td>`, `<th>` and `<caption>` are over the limit. Templates are over the
//!   limit.
//! * **Foreign content**: tags read as SVG or MathML push and pop by the
//!   foreign rules only when every entry they pass is surely foreign; a tag
//!   that breaks out pops entries that are certainly foreign and no integration
//!   point. Anything less sure makes entries not sure, from the lowest the tag
//!   may close.
//! * **`<form>`** sets `form`, and is never followed further: whether the tree
//!   builder ignores it depends on F, so it closes no `p` for sure.
//!
//! The count is the entries, plus, for the list, of each name and attributes
//! the fewer of: the formatting entries and ghosts alike (1), and three for
//! each marker entry and three before the first (the Noah's Ark clause, with 4).
//! So a sloppy post that leaves the same formatting element open again and
//! again (`<p>a <em>b</p>`, repeated) costs one entry for each, not two.
//!
//! An entry that stops being sure stays counted; that is what makes the model
//! crude, and it can only count more. The fuzz in this module's tests holds
//! the tree builder itself to the bound after every token, on seeded tag soup,
//! on units repeated thousands of times, and on every markup found in review to
//! break an earlier model.
//!
//! # The depth of the tree
//!
//! The conversion's walk stops at [`super::MAX_NESTING`] levels on its own
//! (keeping the text of anything deeper), so the depth of the tree is not what
//! the bound protects. The tests still check that it stays within the peak
//! count plus two for everything within the limit, which keeps real posts
//! whole.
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
//! the token alike; when they do not, the fragment counts as over the limit.

mod model;
pub(crate) mod names;

use std::cell::{Cell, RefCell};

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

use model::{Model, Ns, Read, whitespace};
use names::raw_state;

/// The most the tree builder may hold (counted as [`Model::cost`] counts it)
/// for a fragment to be parsed into a tree.
///
/// Two under [`super::MAX_NESTING`], the most levels the conversion's walk of the
/// tree enters.
pub(crate) const LIMIT: usize = super::MAX_NESTING - 2;

/// The first pass's token sink.
struct Measure {
    model: RefCell<Model>,
    /// The most the cost may reach.
    limit: usize,
    /// Over the limit, or read in a way the model could not follow.
    over: Cell<bool>,
    /// The highest cost seen.
    peak: Cell<usize>,
    /// The cost after each token (for the tests, which hold the tree builder
    /// to it).
    #[cfg(test)]
    trace: RefCell<Vec<usize>>,
}

impl TokenSink for Measure {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        if self.over.get() {
            return TokenSinkResult::Continue;
        }
        let mut model = self.model.borrow_mut();
        let mut result = TokenSinkResult::Continue;
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => {
                if model.start(&tag) == Some(Ns::Html)
                    && let Some(raw) = raw_state(&tag.name)
                {
                    result = raw;
                }
            }
            Token::TagToken(tag) => model.end(&tag),
            Token::CharacterTokens(text) => model.text(whitespace(&text)),
            Token::NullCharacterToken => model.text(false),
            Token::CommentToken(_)
            | Token::DoctypeToken(_)
            | Token::ParseError(_)
            | Token::EOFToken => {}
        }
        let cost = model.cost();
        #[cfg(test)]
        self.trace.borrow_mut().push(cost);
        self.peak.set(self.peak.get().max(cost));
        if model.over || cost > self.limit {
            self.over.set(true);
        }
        result
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        let single = self.model.borrow().readings(Read::Cdata).single();
        match single {
            Some(Ns::Html) => false,
            Some(_) => true,
            None => {
                self.over.set(true);
                false
            }
        }
    }
}

/// Run the first pass over `html` with a limit of `limit`.
fn measure(html: &str, limit: usize) -> Measure {
    let tokenizer = Tokenizer::new(
        Measure {
            model: RefCell::default(),
            limit,
            over: Cell::new(false),
            peak: Cell::new(0),
            #[cfg(test)]
            trace: RefCell::default(),
        },
        TokenizerOpts::default(),
    );
    let input = BufferQueue::default();
    input.push_back(StrTendril::from(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink
}

/// The highest cost the model reaches for `html`, or `None` when that is over
/// [`LIMIT`] (or the model could not follow the markup).
#[cfg(test)]
pub(crate) fn peak_cost(html: &str) -> Option<usize> {
    let m = measure(html, LIMIT);
    (!m.over.get()).then(|| m.peak.get())
}

/// The cost after each token, or `None` when it goes over [`LIMIT`].
#[cfg(test)]
pub(crate) fn cost_trace(html: &str) -> Option<Vec<usize>> {
    let m = measure(html, LIMIT);
    (!m.over.get()).then(|| m.trace.take())
}

/// Whether `html` may be parsed into a tree (see the module documentation).
pub(crate) fn within_limit(html: &str) -> bool {
    within(html, LIMIT)
}

/// Whether `html` may be parsed into a tree whose walk starts `depth` levels
/// down: within what is left of [`LIMIT`].
pub(crate) fn within_from(html: &str, depth: usize) -> bool {
    within(html, LIMIT.saturating_sub(depth))
}

fn within(html: &str, limit: usize) -> bool {
    !measure(html, limit).over.get()
}

#[cfg(test)]
mod tests;
