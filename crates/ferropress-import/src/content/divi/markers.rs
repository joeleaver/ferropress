//! Block markers left in a Divi page.
//!
//! Switching a block-editor page to the Divi Builder wraps what the page held in the
//! builder's shortcodes and leaves the block editor's comments in it, often one half of a
//! pair, or around the wrong markup:
//!
//! ```text
//! [et_pb_text]<p><!-- wp:heading {"level":1} --></p>
//! <h1>Releases<!-- /wp:heading --></h1>[/et_pb_text]
//! ```
//!
//! WordPress takes every marker out of a body before it expands the shortcodes, so it
//! shows such a page as Divi built it. Read as blocks, the page would be cut up at its
//! markers, its sections lost.
//!
//! **The rule.** A body is a Divi page when a section is *the builder's*: its opening or
//! its closing tag stands outside every block. A block here is a self-closing marker, or an opening marker with
//! its closing one; a marker without its other half makes no block, and neither does a
//! pair around a whole section that stands outside the element such a block saves
//! ([`end_tags`]: `<!-- wp:paragraph -->[et_pb_section]…`, where a paragraph's section
//! would be in its `<p>`). A section with both tags inside blocks is one the blocks
//! mention, or hold (`divi/placeholder`), and alone makes no Divi page.
//!
//! On a Divi page ([`page`]) the markers between the tags of the builder's shortcodes,
//! and those that make no block, are left over: they are taken out, and the text around
//! them is Divi content. The blocks that remain, between sections, are converted as blocks.
//!
//! A marker's other half may itself be left over, so the reading is repeated until it
//! settles, [`ROUNDS`] times at most; each is one pass over the body. A body that has not
//! settled by then (it takes a marker opened before each section and closed in the next, all
//! the way along) keeps the blocks the last round found, and the report says so
//! ([`Page::tangled`]): a bound on hostile input, as [`super::super::MAX_NESTING`] is.

use std::collections::HashMap;
use std::ops::Range;

use super::super::gutenberg::{Delimiter, delimiters};
use super::super::shortcodes::open_tag;

/// How often the markers are read again. Each further round needs a marker before one
/// section whose other half is inside the next; real pages settle in two.
const ROUNDS: usize = 8;

/// A Divi page's body.
pub(crate) struct Page<'s> {
    pub(crate) parts: Vec<Part<'s>>,
    /// Whether a left-over marker made a block of it, for a converter that read every
    /// marker as a block's.
    pub(crate) misread: bool,
    /// Whether the markers had not settled after [`ROUNDS`] readings.
    pub(crate) tangled: bool,
}

/// A stretch of a Divi page.
#[derive(Debug, PartialEq)]
pub(crate) enum Part<'s> {
    /// Divi content, and text between sections, the left-over markers taken out. A
    /// self-closing one stays: it is a block with something to show, or to report.
    Divi(String),
    /// Blocks between sections, as written.
    Blocks(&'s str),
}

/// One of the builder's shortcodes, as far as its tags.
struct Tags {
    section: bool,
    open: usize,
    /// Its closing tag, when it has one.
    close: Option<Range<usize>>,
    /// Whether a tag of it stands outside every block.
    outside: bool,
}

/// `content` as a Divi page, or `None` when it is not one that holds block markers.
pub(crate) fn page(content: &str) -> Option<Page<'_>> {
    if !super::is_divi(content) {
        return None;
    }
    let marks: Vec<Delimiter> = delimiters(content).collect();
    if marks.is_empty() {
        return None;
    }
    let mut tags = tags(content, &marks);
    let mut left_over = Vec::new();
    let mut blocks = blocks(content, &marks, &tags, &left_over);
    let outside = |t: &Tags, blocks: &[Range<usize>]| {
        !within(blocks, t.open) || t.close.as_ref().is_some_and(|c| !within(blocks, c.start))
    };
    if !tags.iter().any(|t| t.section && outside(t, &blocks)) {
        return None;
    }
    for _ in 0..ROUNDS {
        let mut settled = true;
        for t in tags.iter_mut().filter(|t| !t.outside) {
            t.outside = outside(t, &blocks);
            settled &= !t.outside;
        }
        if settled {
            break;
        }
        left_over = extents(&tags);
        blocks = self::blocks(content, &marks, &tags, &left_over);
    }
    let tangled = tags.iter().any(|t| !t.outside && outside(t, &blocks));
    let last_tag = tags.last().map_or(0, |t| t.open);
    let mut page = split(content, &marks, &blocks, &left_over, last_tag);
    page.tangled = tangled;
    Some(page)
}

/// Cut a page at its blocks, taking the left-over markers out of the rest.
fn split<'s>(
    content: &'s str,
    marks: &[Delimiter],
    blocks: &[Range<usize>],
    left_over: &[Range<usize>],
    last_tag: usize,
) -> Page<'s> {
    let mut page = Page {
        parts: Vec::new(),
        misread: false,
        tangled: false,
    };
    let mut text = String::new();
    let mut pos = 0;
    let mut marks = marks.iter().peekable();
    for block in blocks.iter().cloned().map(Some).chain([None]) {
        let end = block.as_ref().map_or(content.len(), |b| b.start);
        while let Some(m) = marks.next_if(|m| m.start < end) {
            // Read as a block's, a marker between the builder's tags cut its shortcodes
            // apart, and an opening one took in what follows it, which matters when a
            // shortcode does. A closing one between sections always was nothing.
            page.misread |= within(left_over, m.start) || (!m.closer && m.start < last_tag);
            if !m.void {
                text.push_str(&content[pos..m.start]);
                pos = m.end;
            }
        }
        text.push_str(&content[pos..end]);
        if !text.trim().is_empty() {
            page.parts.push(Part::Divi(std::mem::take(&mut text)));
        }
        text.clear();
        if let Some(block) = block {
            while marks.next_if(|m| m.start < block.end).is_some() {}
            pos = block.end;
            page.parts.push(Part::Blocks(&content[block]));
        }
    }
    page
}

/// The builder's shortcodes in `content`, in order. A closing tag is the last open
/// shortcode's of its name (Divi nests none in its own kind), so one only mentioned does
/// not take a later section's. Tags in a marker's attributes, and escaped ones
/// (`[[et_pb_section]]`), are text.
fn tags(content: &str, marks: &[Delimiter]) -> Vec<Tags> {
    let mut out: Vec<Tags> = Vec::new();
    // The last open shortcode of each name; `None` for an escaped one.
    let mut open: HashMap<&str, Option<usize>> = HashMap::new();
    let mut marks = marks.iter().peekable();
    for (at, _) in content.match_indices("et_pb_") {
        while marks.next_if(|m| m.end <= at).is_some() {}
        if marks.peek().is_some_and(|m| m.start < at) {
            continue;
        }
        let before = &content[..at];
        if before.ends_with("[[/") {
            // An escaped closing tag is text.
            continue;
        } else if before.ends_with("[/") {
            let name = &content[at..];
            let len = name
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(name.len());
            if name[len..].starts_with(']')
                && let Some(Some(i)) = open.remove(&name[..len])
            {
                out[i].close = Some(at - 2..at + len + 1);
            }
        } else if before.ends_with('[')
            && let Some(tag) = open_tag(content, at - 1)
        {
            if before.ends_with("[[") {
                if !content[tag.after_open..].starts_with(']') {
                    open.insert(tag.name, None);
                }
                continue;
            }
            if !tag.self_closing {
                open.insert(tag.name, Some(out.len()));
            }
            out.push(Tags {
                section: tag.name == "et_pb_section",
                open: at - 1,
                close: None,
                outside: false,
            });
        }
    }
    out
}

/// What the shortcodes known to be the builder's enclose, tags included, the ones inside
/// another merged into it.
fn extents(tags: &[Tags]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for t in tags.iter().filter(|t| t.outside) {
        let Some(close) = &t.close else { continue };
        match out.last_mut() {
            Some(last) if t.open < last.end => last.end = last.end.max(close.end),
            _ => out.push(t.open..close.end),
        }
    }
    out
}

/// Whether `at` is in one of `ranges` (in order, none overlapping).
fn within(ranges: &[Range<usize>], at: usize) -> bool {
    let next = ranges.partition_point(|r| r.end <= at);
    ranges.get(next).is_some_and(|r| r.start <= at)
}

/// The markers open at some point in the body, outermost first, by their index.
#[derive(Default)]
struct Open<'m> {
    marks: Vec<(usize, &'m str)>,
    /// Where in `marks` each name is, so a closing marker looks at no other.
    by_name: HashMap<&'m str, Vec<usize>>,
}

impl<'m> Open<'m> {
    fn push(&mut self, index: usize, name: &'m str) {
        let depth = self.marks.len();
        self.by_name.entry(name).or_default().push(depth);
        self.marks.push((index, name));
    }

    fn pop(&mut self) -> Option<usize> {
        let (index, name) = self.marks.pop()?;
        self.by_name.get_mut(name)?.pop();
        Some(index)
    }

    /// Close the last `name`, and what is open inside it: its opening marker.
    fn close(&mut self, name: &str) -> Option<usize> {
        let depth = *self.by_name.get(name)?.last()?;
        while self.marks.len() > depth + 1 {
            self.pop();
        }
        self.pop()
    }
}

/// The outermost blocks, the markers in `left_over` not counted.
fn blocks(
    content: &str,
    marks: &[Delimiter],
    tags: &[Tags],
    left_over: &[Range<usize>],
) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut open = Open::default();
    let mut tags = tags.iter().peekable();
    for (i, m) in marks.iter().enumerate() {
        while let Some(t) = tags.next_if(|t| t.open < m.start) {
            if t.outside {
                // The builder's: no block is around it.
                while open.pop().is_some() {}
            } else if t.section && t.close.is_some() {
                not_around(content, marks, i, t.open, &mut open);
            }
        }
        if within(left_over, m.start) {
            continue;
        }
        let start = if m.closer {
            let Some(opener) = open.close(&m.name) else {
                continue;
            };
            marks[opener].start
        } else if m.void {
            m.start
        } else {
            open.push(i, &m.name);
            continue;
        };
        while out.last().is_some_and(|b| b.start > start) {
            out.pop();
        }
        out.push(start..m.end);
    }
    out
}

/// Drop from `open` the markers that can't be of a block around the section at `section`
/// (the first `seen` markers are before it): those of a block that saves an element of
/// its own, where the section stands before that element or after it.
fn not_around(content: &str, marks: &[Delimiter], seen: usize, section: usize, open: &mut Open) {
    let mut before = section;
    let mut seen = seen;
    while let Some(&(opener, name)) = open.marks.last() {
        let Some(ends) = end_tags(name) else { return };
        // What is before the section, the markers since `opener` skipped.
        loop {
            before = content[..before].trim_end().len();
            if seen > opener + 1 && marks[seen - 1].end == before && !marks[seen - 1].void {
                seen -= 1;
                before = marks[seen].start;
            } else {
                break;
            }
        }
        let outside =
            marks[opener].end == before || ends.iter().any(|e| content[..before].ends_with(e));
        if !outside {
            return;
        }
        open.pop();
    }
}

/// How the element ends that a block of this name always saves, all its content inside
/// (none listed where the same tag also ends elements inside it). `None` for a block that
/// may hold a bare shortcode: a shortcode, Custom HTML or placeholder block, a plugin's.
fn end_tags(block: &str) -> Option<&'static [&'static str]> {
    Some(match block {
        "core/paragraph" => &["</p>"],
        "core/heading" => &["</h1>", "</h2>", "</h3>", "</h4>", "</h5>", "</h6>"],
        "core/list" => &["</ul>", "</ol>"],
        "core/quote" => &["</blockquote>"],
        "core/code" | "core/preformatted" | "core/verse" => &["</pre>"],
        "core/group" | "core/columns" | "core/column" => &[],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts of `content` as a Divi page, blocks in braces.
    fn parts(content: &str) -> Option<Vec<String>> {
        page(content).map(|p| {
            p.parts
                .into_iter()
                .map(|part| match part {
                    Part::Divi(text) => text,
                    Part::Blocks(text) => format!("{{{text}}}"),
                })
                .collect()
        })
    }

    const A: &str = "[et_pb_section]a[/et_pb_section]";
    const P: &str = "<!-- wp:paragraph -->";
    const END_P: &str = "<!-- /wp:paragraph -->";

    #[test]
    fn a_marker_without_its_other_half_is_left_over_wherever_it_is() {
        for body in [
            format!("{P}{A}"),
            format!("{A}{P}"),
            format!("{A}{P}{A}"),
            format!("{END_P}{A}{P}"),
            // A paragraph's opening marker with no closing one is no block: WordPress
            // expands the section it shows.
            format!("{P}<p>Start a page with [et_pb_section].</p>"),
            // Around sections, with no `<p>` of a paragraph's own around them.
            format!("{P}\n{A}\n{END_P}"),
            format!("{P}<p>x</p>{A}{END_P}"),
            format!("<!-- wp:group -->{P}{A}{END_P}<!-- /wp:group -->"),
            // Halves on either side of a section's tag.
            format!("{P}<p>[et_pb_section]a{END_P}b[/et_pb_section]"),
            format!("[et_pb_section]a{P}b[/et_pb_section]{END_P}"),
            // The first section's marker closed in the second.
            format!("{P}<p>{A}[et_pb_section]b{END_P}c[/et_pb_section]"),
            // …and then another that would pair with it.
            format!("{P}<p>[et_pb_section]b{END_P}c[/et_pb_section]{END_P}"),
        ] {
            let parts = parts(&body).unwrap_or_else(|| panic!("a Divi page: {body}"));
            let bare = body
                .replace(P, "")
                .replace(END_P, "")
                .replace("<!-- wp:group -->", "")
                .replace("<!-- /wp:group -->", "");
            assert_eq!(parts, [bare], "{body}");
        }
    }

    #[test]
    fn whole_blocks_between_sections_stay_blocks() {
        let x = format!("{P}<p>x</p>{END_P}");
        let void = "<!-- wp:latest-posts /-->";
        assert_eq!(
            parts(&format!("{x}{A}{P}{x}{void}{A}")).unwrap(),
            [
                format!("{{{x}}}"),
                A.to_owned(),
                format!("{{{x}}}"),
                format!("{{{void}}}"),
                A.to_owned()
            ]
        );
        // Inside a section they are left over; a self-closing one stays to be shown.
        assert_eq!(
            parts(&format!("[et_pb_section]{x}{void}[/et_pb_section]")).unwrap(),
            [format!("[et_pb_section]<p>x</p>{void}[/et_pb_section]")]
        );
        // With the section's closing tag cut off, inside its rows too.
        assert_eq!(
            parts(&format!(
                "[et_pb_section][et_pb_row]{x}[/et_pb_row]{x}[et_pb_row]{x}[/et_pb_row]"
            ))
            .unwrap(),
            [
                "[et_pb_section][et_pb_row]<p>x</p>[/et_pb_row]".to_owned(),
                format!("{{{x}}}"),
                "[et_pb_row]<p>x</p>[/et_pb_row]".to_owned()
            ]
        );
    }

    #[test]
    fn a_section_the_blocks_mention_or_hold_makes_no_divi_page() {
        for body in [
            format!("{P}<p>Start with [et_pb_section].</p>{END_P}"),
            format!("{P}<p>{A}</p>{END_P}"),
            format!("{P}<p>From [et_pb_section]</p>{END_P}{P}<p>to [/et_pb_section].</p>{END_P}"),
            format!("<!-- wp:html -->{A}<!-- /wp:html -->"),
            format!("<!-- wp:shortcode -->{A}<!-- /wp:shortcode -->"),
            format!("<!-- wp:acme/box -->{A}<!-- /wp:acme/box -->"),
            format!("<!-- wp:divi/placeholder -->{A}<!-- /wp:divi/placeholder -->"),
            "<!-- wp:acme/box {\"say\":\"[et_pb_section]\"} /-->".to_owned(),
            format!("{P}<p>x</p>{END_P}[[et_pb_section]]"),
            "<!-- wp:code --><pre>[et_pb_section]</pre><!-- /wp:code -->[[/et_pb_section]]"
                .to_owned(),
            format!("{P}<p>x</p>{END_P}"),
            A.to_owned(),
        ] {
            assert_eq!(parts(&body), None, "{body}");
        }
    }

    #[test]
    fn a_mention_takes_no_other_sections_tags() {
        let says = format!("{P}<p>Open with [et_pb_section].</p>{END_P}");
        let to =
            format!("{P}<p>From [et_pb_section]</p>{END_P}{P}<p>to [/et_pb_section].</p>{END_P}");
        assert_eq!(
            parts(&format!("{says}{A}{to}")).unwrap().concat(),
            format!(
                "{{{says}}}{A}{}",
                to.replace(P, &format!("{{{P}"))
                    .replace(END_P, &format!("{END_P}}}"))
            )
        );
        // An escaped pair, its closing tag not an earlier section's.
        let escaped = "[[et_pb_section]x[/et_pb_section]]";
        assert_eq!(parts(&format!("{says}{escaped}{P}<p>x</p>{END_P}")), None);
    }

    #[test]
    fn a_chain_past_the_bound_is_said_to_be_tangled() {
        // Markers opened before sections, each closed in a section of its own after them,
        // the last opened first: each round frees one more.
        let chain = |k: usize| {
            format!("{P}<p>[et_pb_section]a[/et_pb_section]").repeat(k)
                + &format!("[et_pb_section]{END_P}b[/et_pb_section]").repeat(k)
        };
        let (short, long) = (chain(ROUNDS - 1), chain(ROUNDS + 2));
        let short = page(&short).unwrap();
        assert!(!short.tangled);
        assert!(short.parts.iter().all(|p| matches!(p, Part::Divi(_))));
        let long = page(&long).unwrap();
        assert!(long.tangled);
        assert!(long.parts.iter().any(|p| matches!(p, Part::Blocks(_))));
    }

    #[test]
    fn only_a_marker_that_made_a_block_was_misread() {
        let misread = |s: &str| page(s).unwrap().misread;
        assert!(misread(&format!(
            "[et_pb_section]{P}a{END_P}[/et_pb_section]"
        )));
        assert!(misread(&format!("{P}{A}")));
        assert!(!misread(&format!("{A}{P}<p>x</p>{END_P}{A}")));
        assert!(!misread(&format!("{A}{END_P}{A}{P}<p>x</p>{END_P}")));
        // After the last section, an opening marker took in nothing of the builder's.
        assert!(!misread(&format!("{A}{P}<p>x</p>")));
        assert!(misread(&format!("{A}{P}<p>x</p>{A}")));
    }
}
