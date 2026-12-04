//! Inline runs → Markdown text, escaped so it parses back to the same runs.
//!
//! # Marks
//!
//! Runs become a stream of [`Tok`]ens: text, emphasis delimiters (`**` bold,
//! `_` italic, `~~` strike), and raw syntax (link brackets, code spans, image
//! syntax). Marks and links open and close as a stack, so spans always nest
//! properly. Each mark has its own delimiter character, and the stack never
//! closes a mark and reopens it with nothing between, so two delimiter runs of
//! the same character are never adjacent (where CommonMark would merge them).
//!
//! CommonMark only lets a delimiter run open when it is *left-flanking* and close
//! when it is *right-flanking*, which depends on the characters on either side.
//! The writer guarantees, for every delimiter:
//!
//! - the character on its *inner* side is not whitespace, and
//! - the character on its *outer* side is ASCII whitespace or ASCII punctuation
//!   (or the edge of the line).
//!
//! Under those two conditions every opener is left-flanking and every closer is
//! right-flanking, for `*`, `_` and `~` alike (and `_` gets its extra
//! "not both-flanking, or next to punctuation" condition for free). Where the text
//! breaks a condition, the offending character is written as a numeric character
//! reference (`&#32;`, `&#120;`): a reference starts with `&` and ends with `;`,
//! both punctuation and neither whitespace, so it satisfies both sides.
//!
//! # Text
//!
//! Characters that would start Markdown syntax are backslash-escaped: always
//! `\` `` ` `` `*` `_` `~` `[` `]` `<` `|`; `&` before something that could be
//! an entity; `!` at the end of a text stretch (it could precede a link's `[`);
//! and at the start of a line `#` `>` `-` `+` `=` and the `.`/`)` after a leading
//! number (list markers, headings, quotes, setext underlines). In headings `#`
//! is always escaped (a trailing `#` sequence would close the heading).
//!
//! Characters CommonMark strips or reinterprets become references: spaces and
//! tabs at the start or end of a line, control characters, and line breaks that
//! a hard break cannot carry (the first or last character of a text stretch, so
//! at the edges of a block, a link text or a span; and anywhere in a heading).
//! Other line breaks are written as hard breaks (`\` at the end of the line).
//!
//! # Cost
//!
//! Writing is linear in the runs' size: no step does work that scales with
//! anything but what it writes. A segment borrows its link target from its run
//! rather than copying it (a code run split at each of its line breaks made one
//! copy per line), neighbouring runs with equal targets share one borrow, so
//! comparing segments' links is a pointer check, and the flanking rules are
//! settled with a worklist rather than repeated passes over every delimiter.

use std::collections::HashSet;

use ferropress_core::InlineRun;

use crate::marks::Mark;

/// A stretch of inline content ready to write: canonical marks (without code),
/// whether it is a code span, and its link (borrowed from a run; see
/// [`segments`]).
#[derive(Debug, Clone)]
pub(super) struct Seg<'r> {
    text: String,
    marks: Vec<Mark>,
    code: bool,
    href: Option<&'r str>,
}

/// One token of written inline Markdown.
pub(super) enum Tok {
    Text(Vec<char>),
    Open(Mark),
    Close(Mark),
    /// Syntax written verbatim (it never contains a line break).
    Raw(String),
}

/// An open span while writing runs.
#[derive(Clone, Copy)]
enum Span<'r> {
    Link(&'r str),
    Mark(Mark),
}

impl PartialEq for Span<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Span::Link(a), Span::Link(b)) => same_target(Some(a), Some(b)),
            (Span::Mark(a), Span::Mark(b)) => a == b,
            _ => false,
        }
    }
}

/// Whether two link targets are equal. Targets [`segments`] gave out are shared
/// whenever neighbours are equal, so the pointer check settles nearly every call;
/// the byte comparison runs only where the link changes.
fn same_target(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

/// Normalize runs for writing: marks read through their aliases (any other mark
/// is dropped and reported), line breaks lifted out of code spans (reported),
/// empty runs dropped and equal neighbours merged. `at` locates the content in
/// the messages added to `dropped`.
///
/// A segment's target borrows its run's; a run whose target equals the previous
/// segment's borrows that one instead, so equal neighbours share one pointer.
pub(super) fn segments<'r>(
    runs: &'r [InlineRun],
    at: &str,
    dropped: &mut Vec<String>,
) -> Vec<Seg<'r>> {
    // In first-seen order, without a rescan per note: a tree can name thousands
    // of distinct unknown marks.
    let mut notes: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut note = |message: String| {
        if seen.insert(message.clone()) {
            notes.push(message);
        }
    };
    let mut out: Vec<Seg<'r>> = Vec::new();
    for run in runs {
        let mut marks = Vec::new();
        let mut code = false;
        for name in &run.marks {
            match Mark::from_name(name) {
                Some(Mark::Code) => code = true,
                Some(mark) => marks.push(mark),
                None if name == "underline" => {
                    note(format!("{at}: underline formatting (the text is kept)"));
                }
                None => note(format!("{at}: the `{name}` mark (the text is kept)")),
            }
        }
        marks.sort();
        marks.dedup();
        if run.text.contains('\0') || run.href.as_deref().is_some_and(|h| h.contains('\0')) {
            note(format!(
                "{at}: a NUL character (CommonMark reads it as U+FFFD)"
            ));
        }
        let href = match (out.last().and_then(|last| last.href), run.href.as_deref()) {
            (Some(previous), Some(own)) if previous == own => Some(previous),
            (_, own) => own,
        };
        let mut push = |text: &str, code: bool| {
            if text.is_empty() {
                return;
            }
            match out.last_mut() {
                Some(last)
                    if last.code == code && last.marks == marks && same_target(last.href, href) =>
                {
                    last.text.push_str(text);
                }
                _ => out.push(Seg {
                    text: text.to_owned(),
                    marks: marks.clone(),
                    code,
                    href,
                }),
            }
        };
        if code && run.text.contains(['\n', '\r']) {
            note(format!(
                "{at}: a line break inside inline code (written as a line break outside the \
                 code span)"
            ));
            let mut rest = run.text.as_str();
            while let Some(i) = rest.find(['\n', '\r']) {
                push(&rest[..i], true);
                push(&rest[i..=i], false);
                rest = &rest[i + 1..];
            }
            push(rest, true);
        } else {
            push(&run.text, code);
        }
    }
    dropped.extend(notes);
    out
}

/// Write runs (already [`segments`]) as the content of one block. `heading`
/// selects heading rules. Returns the Markdown and whether it unavoidably reads
/// as a link reference definition (see [`reads_as_definition`]).
pub(super) fn write_runs(segs: &[Seg], heading: bool) -> (String, bool) {
    let md = write(&tokens(segs, false), heading);
    if heading || !reads_as_definition(&md) {
        return (md, false);
    }
    // Opening the first run's marks outside its link moves the `[` off the
    // start of the paragraph. Without marks there is no other way to write it.
    let reordered = write(&tokens(segs, true), heading);
    if reads_as_definition(&reordered) {
        (md, true)
    } else {
        (reordered, false)
    }
}

/// Whether paragraph text `md` starts like a link reference definition
/// (`[label]:`), which CommonMark would take out of the paragraph. Text never
/// does (its brackets are escaped), but a link whose text holds a code span
/// containing `]:` can, since backslashes do not escape inside code. This errs
/// on the side of "yes" (it does not check what follows the colon).
fn reads_as_definition(md: &str) -> bool {
    let Some(rest) = md.strip_prefix('[') else {
        return false;
    };
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' => return false,
            ']' => {
                return rest[i + 1..].starts_with(':')
                    && rest[..i].chars().any(|c| !c.is_whitespace());
            }
            _ => {}
        }
    }
    false
}

/// The tokens for `segs`, with spans opened and closed as a stack. A link opens
/// outside the marks it shares a run with, except for the first run when
/// `marks_first` is set.
pub(super) fn tokens(segs: &[Seg], marks_first: bool) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut stack: Vec<Span> = Vec::new();
    for (k, seg) in segs.iter().enumerate() {
        let mut want: Vec<Span> = seg.marks.iter().map(|&m| Span::Mark(m)).collect();
        if let Some(href) = seg.href {
            let link = Span::Link(href);
            if marks_first && k == 0 {
                want.push(link);
            } else {
                want.insert(0, link);
            }
        }
        let keep = stack
            .iter()
            .position(|span| !want.contains(span))
            .unwrap_or(stack.len());
        while stack.len() > keep {
            if let Some(span) = stack.pop() {
                toks.push(close(span));
            }
        }
        for span in want {
            if !stack.contains(&span) {
                toks.push(open(&span));
                stack.push(span);
            }
        }
        if seg.code {
            toks.push(Tok::Raw(code_span(&seg.text)));
        } else {
            toks.push(Tok::Text(seg.text.chars().collect()));
        }
    }
    while let Some(span) = stack.pop() {
        toks.push(close(span));
    }
    toks
}

fn open(span: &Span) -> Tok {
    match span {
        Span::Link(_) => Tok::Raw("[".to_owned()),
        Span::Mark(mark) => Tok::Open(*mark),
    }
}

fn close(span: Span) -> Tok {
    match span {
        Span::Link(href) => Tok::Raw(format!("]({})", link_destination(href))),
        Span::Mark(mark) => Tok::Close(mark),
    }
}

fn delimiter(mark: Mark) -> &'static str {
    match mark {
        Mark::Bold => "**",
        Mark::Italic => "_",
        Mark::Strike => "~~",
        // Code is written as a code span, never as a delimiter run.
        Mark::Code => "`",
    }
}

/// A code span holding `text` verbatim (which has no line breaks): fenced by one
/// backtick more than the longest backtick run inside, and padded with a space
/// on each side when CommonMark would otherwise eat a space or a backtick.
fn code_span(text: &str) -> String {
    let fence = "`".repeat(longest_run(text, '`') + 1);
    let pad = text.starts_with('`')
        || text.ends_with('`')
        || (text.starts_with(' ') && text.ends_with(' ') && !text.chars().all(|c| c == ' '));
    let pad = if pad { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// The length of the longest run of `ch` in `text`.
pub(super) fn longest_run(text: &str, ch: char) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for c in text.chars() {
        if c == ch {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

/// A link destination that parses back to exactly `href`: bare when it is plain,
/// otherwise in angle brackets with `\`, `<`, `>` and `&` escaped and control
/// characters (including line breaks) written as references.
fn link_destination(href: &str) -> String {
    let plain = !href.is_empty()
        && href.chars().all(|c| {
            !c.is_ascii_control() && !matches!(c, ' ' | '<' | '>' | '(' | ')' | '\\' | '&')
        });
    if plain {
        return href.to_owned();
    }
    let mut out = String::from("<");
    for c in href.chars() {
        match c {
            '\\' | '<' | '>' | '&' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii_control() => push_reference(&mut out, c),
            c => out.push(c),
        }
    }
    out.push('>');
    out
}

/// Write `c` as a numeric character reference.
pub(super) fn push_reference(out: &mut String, c: char) {
    out.push_str(&format!("&#{};", u32::from(c)));
}

/// Whether `c` may sit on the outer side of a delimiter run.
fn safe_outside(c: char) -> bool {
    c.is_ascii_punctuation() || matches!(c, ' ' | '\t' | '\n')
}

/// Write `toks` as the content of one block. `heading` selects heading rules
/// (no hard breaks, `#` always escaped).
pub(super) fn write(toks: &[Tok], heading: bool) -> String {
    let (ref_first, ref_last) = flanking_references(toks);
    let n = toks.len();
    let mut out = String::new();
    let mut line_start = true;
    for (i, tok) in toks.iter().enumerate() {
        match tok {
            Tok::Open(mark) | Tok::Close(mark) => {
                out.push_str(delimiter(*mark));
                line_start = false;
            }
            Tok::Raw(raw) => {
                out.push_str(raw);
                line_start = false;
            }
            Tok::Text(cs) => {
                let block_last = i + 1 == n;
                let flags = (ref_first[i], ref_last[i]);
                write_text(&mut out, cs, flags, block_last, heading, &mut line_start);
            }
        }
    }
    out
}

/// Which text tokens must write their first / last character as a reference so
/// that every delimiter next to them opens or closes (see the module docs).
///
/// A delimiter's inner character must not be whitespace, and its outer character
/// must be ASCII whitespace or punctuation — except that `**` and `~~` may sit
/// inside a word: when their inner character is alphanumeric they open/close
/// whatever is outside (CommonMark's rule for `*`; pulldown-cmark's for `~~`),
/// which keeps `un**believ**able` readable. Writing a character as a reference
/// turns it into punctuation, which can make a neighbouring delimiter's inner
/// character punctuation in turn, so marking a text token rechecks the delimiters
/// on either side of it (the only ones whose rules read it). Marks are only ever
/// added, and the rules only fire more as marks are added, so the result does not
/// depend on the order the delimiters are checked in. Each text token gains at
/// most two marks, so the work is linear; a pass over every delimiter per change
/// would not be.
fn flanking_references(toks: &[Tok]) -> (Vec<bool>, Vec<bool>) {
    let n = toks.len();
    let mut first = vec![false; n];
    let mut last = vec![false; n];
    // The character at one end of token `i` (if it is text), and whether it is
    // already marked to be written as a reference.
    let end = |i: usize, at_first: bool, first: &[bool], last: &[bool]| {
        let Some(Tok::Text(cs)) = toks.get(i) else {
            return None;
        };
        let c = if at_first { cs.first() } else { cs.last() }?;
        let marked = if cs.len() == 1 {
            first[i] || last[i]
        } else if at_first {
            first[i]
        } else {
            last[i]
        };
        Some((*c, marked))
    };
    // Delimiters still to check, the first on top.
    let mut pending: Vec<usize> = (0..n).rev().collect();
    let recheck_around = |k: usize, pending: &mut Vec<usize>| {
        pending.push(k + 1);
        if let Some(before) = k.checked_sub(1) {
            pending.push(before);
        }
    };
    while let Some(i) = pending.pop() {
        let (mark, opens) = match toks.get(i) {
            Some(Tok::Open(mark)) => (*mark, true),
            Some(Tok::Close(mark)) => (*mark, false),
            Some(Tok::Text(_) | Tok::Raw(_)) | None => continue,
        };
        // Inner: the text after an opener / before a closer.
        let inner_at = if opens { Some(i + 1) } else { i.checked_sub(1) };
        let outer_at = if opens { i.checked_sub(1) } else { Some(i + 1) };
        let inner = inner_at.and_then(|k| end(k, opens, &first, &last));
        if let (Some(k), Some((c, false))) = (inner_at, inner)
            && c.is_whitespace()
        {
            let flags = if opens { &mut first } else { &mut last };
            flags[k] = true;
            recheck_around(k, &mut pending);
        }
        let inner = inner_at.and_then(|k| end(k, opens, &first, &last));
        let intraword = matches!(mark, Mark::Bold | Mark::Strike)
            && matches!(inner, Some((c, false)) if c.is_alphanumeric());
        if intraword {
            continue;
        }
        let outer = outer_at.and_then(|k| end(k, !opens, &first, &last));
        if let (Some(k), Some((c, false))) = (outer_at, outer)
            && !safe_outside(c)
        {
            let flags = if opens { &mut last } else { &mut first };
            flags[k] = true;
            recheck_around(k, &mut pending);
        }
    }
    (first, last)
}

/// Write one text token (see the module docs for the rules).
fn write_text(
    out: &mut String,
    cs: &[char],
    (ref_first, ref_last): (bool, bool),
    block_last: bool,
    heading: bool,
    line_start: &mut bool,
) {
    let len = cs.len();
    // Index of a `.`/`)` that follows a number at the start of a line.
    let mut marker_end: Option<usize> = None;
    for (j, &c) in cs.iter().enumerate() {
        let last_of_block = block_last && j + 1 == len;
        let flagged = (j == 0 && ref_first) || (j + 1 == len && ref_last);
        let next = cs.get(j + 1).copied();
        if c == '\n' {
            // A hard break needs text on both sides within this stretch: at the
            // edge of a block, a link text or a span it would not parse as one.
            if heading || j == 0 || j + 1 == len || last_of_block || flagged {
                push_reference(out, c);
                *line_start = false;
            } else {
                out.push_str("\\\n");
                *line_start = true;
            }
            continue;
        }
        let edge_space =
            matches!(c, ' ' | '\t') && (*line_start || last_of_block || next == Some('\n'));
        if flagged || edge_space || (c.is_control() && c != '\t') {
            push_reference(out, c);
            *line_start = false;
            continue;
        }
        if *line_start && c.is_ascii_digit() {
            let end = cs[j..]
                .iter()
                .position(|d| !d.is_ascii_digit())
                .map_or(len, |k| j + k);
            if matches!(cs.get(end), Some('.' | ')')) {
                marker_end = Some(end);
            }
        }
        let escape = match c {
            '\\' | '`' | '*' | '_' | '~' | '[' | ']' | '<' | '|' => true,
            '&' => next.is_some_and(|d| d == '#' || d.is_ascii_alphanumeric()),
            '!' => j + 1 == len,
            '#' => heading || *line_start,
            '>' | '-' | '+' | '=' => *line_start,
            '.' | ')' => marker_end == Some(j),
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
        *line_start = false;
    }
}
