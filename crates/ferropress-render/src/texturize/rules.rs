//! The curling rules, one pass each, in WordPress's order.
//!
//! Each pass reads the tokens as the previous pass left them and writes a new
//! sequence, deciding every case on the tokens it read (never on what it has just
//! written), and resumes after each replacement: the way one global
//! search-and-replace treats its subject. Rules that look at a neighbour use
//! [`Tok::last_char`] / [`Tok::first_char`], so a curled character or a marker next
//! to a quote counts as what WordPress has in that place.

use super::primes::primes;
use super::tokens::{Flag, Tok, closes, digit, space, word};

const APOS: char = '\u{2019}';
const OPEN_SINGLE: char = '\u{2018}';
const CLOSE_SINGLE: char = '\u{2019}';
const OPEN_DOUBLE: char = '\u{201c}';
const CLOSE_DOUBLE: char = '\u{201d}';
const PRIME: char = '\u{2032}';
const DOUBLE_PRIME: char = '\u{2033}';
const EN_DASH: char = '\u{2013}';
const EM_DASH: char = '\u{2014}';

/// Curl one run of text, in place.
pub(super) fn curl(toks: &mut Vec<Tok>) {
    fixed_strings(toks);
    if toks.iter().any(|t| t.is('\'')) {
        *toks = quoted_two_digits(toks, '\'', CLOSE_SINGLE);
        *toks = quoted_two_digits(toks, '"', CLOSE_DOUBLE);
        *toks = abbreviated_years(toks);
        *toks = quoted_number(toks, '\'', Flag::OpenSingle, CLOSE_SINGLE);
        *toks = opening_singles(toks);
        *toks = apostrophes(toks);
        *toks = primes(toks, '\'', PRIME, Flag::OpenSingle, CLOSE_SINGLE);
        resolve(toks, Flag::Apos, APOS);
        resolve(toks, Flag::OpenSingle, OPEN_SINGLE);
    }
    if toks.iter().any(|t| t.is('"')) {
        *toks = quoted_number(toks, '"', Flag::OpenDouble, CLOSE_DOUBLE);
        *toks = opening_doubles(toks);
        *toks = primes(toks, '"', DOUBLE_PRIME, Flag::OpenDouble, CLOSE_DOUBLE);
        resolve(toks, Flag::OpenDouble, OPEN_DOUBLE);
    }
    if toks.iter().any(|t| t.is('-')) {
        *toks = dashes(toks);
    }
    *toks = times(toks);
}

/// Replace every marker `flag` with the character `c`.
fn resolve(toks: &mut [Tok], flag: Flag, c: char) {
    for t in toks.iter_mut() {
        if *t == Tok::Flag(flag) {
            *t = Tok::Put(c);
        }
    }
}

/// Whether `toks[at..]` starts with the characters of `s`, as written.
fn starts_with(toks: &[Tok], at: usize, s: &str) -> bool {
    s.chars()
        .enumerate()
        .all(|(k, c)| toks.get(at + k) == Some(&Tok::C(c)))
}

/// The fixed strings, each replaced everywhere before the next is looked for:
/// `...`, ` `` `, `''`, ` (tm)` (only after a space, and only lowercase), then the
/// words that start with an apostrophe English drops a letter for (`'tis`, `'em`,
/// …), wherever they occur, as WordPress replaces them.
fn fixed_strings(toks: &mut Vec<Tok>) {
    const WORDS: [&str; 11] = [
        "'tain't", "'twere", "'twas", "'tis", "'twill", "'til", "'bout", "'nuff", "'round",
        "'cause", "'em",
    ];
    let mut table: Vec<(String, Vec<Tok>)> = vec![
        ("...".to_owned(), vec![Tok::Put('\u{2026}')]),
        ("``".to_owned(), vec![Tok::Put(OPEN_DOUBLE)]),
        ("''".to_owned(), vec![Tok::Put(CLOSE_DOUBLE)]),
        (" (tm)".to_owned(), vec![Tok::C(' '), Tok::Put('\u{2122}')]),
    ];
    for w in WORDS {
        let curled = w
            .chars()
            .map(|c| if c == '\'' { Tok::Put(APOS) } else { Tok::C(c) })
            .collect();
        table.push((w.to_owned(), curled));
    }
    for (find, put) in &table {
        if !toks
            .iter()
            .any(|t| t.is(find.chars().next().unwrap_or(' ')))
        {
            continue;
        }
        let len = find.chars().count();
        let mut out = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            if starts_with(toks, i, find) {
                out.extend_from_slice(put);
                i += len;
            } else {
                out.push(toks[i]);
                i += 1;
            }
        }
        *toks = out;
    }
}

/// `'99'` and `'99"`: an abbreviated year at the end of a quotation, its quote an
/// apostrophe and the closing quote after it, when what follows ends a quotation.
fn quoted_two_digits(toks: &[Tok], close: char, put: char) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        if toks[i].is('\'')
            && digit(toks.get(i + 1))
            && digit(toks.get(i + 2))
            && toks.get(i + 3).is_some_and(|t| t.is(close))
            && closes(toks.get(i + 4))
        {
            out.extend([
                Tok::Flag(Flag::Apos),
                toks[i + 1],
                toks[i + 2],
                Tok::Put(put),
            ]);
            i += 4;
        } else {
            out.push(toks[i]);
            i += 1;
        }
    }
    out
}

/// `'99`, `'99s`, `'99's`: an apostrophe before exactly two digits, but never before
/// `'99%`, `'999` or `'99.5`.
fn abbreviated_years(toks: &[Tok]) -> Vec<Tok> {
    let mut out = toks.to_vec();
    for i in 0..toks.len() {
        if !toks[i].is('\'') || !digit(toks.get(i + 1)) || !digit(toks.get(i + 2)) {
            continue;
        }
        let after = toks.get(i + 3);
        let blocked = after.is_some_and(|t| t.is('%') || t.is_digit())
            || (after.is_some_and(|t| t.is('.') || t.is(',')) && digit(toks.get(i + 4)));
        if !blocked {
            out[i] = Tok::Flag(Flag::Apos);
        }
    }
    out
}

/// A quoted number, `'0.42'` or `"42"`, after a space or at the start: quoted, not
/// primed.
fn quoted_number(toks: &[Tok], quote: char, open: Flag, close: char) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        let at_start = i == 0 || toks[i - 1].is_space();
        if at_start && toks[i].is(quote) && digit(toks.get(i + 1)) {
            let mut j = i + 2;
            while toks
                .get(j)
                .is_some_and(|t| t.is_digit() || t.is('.') || t.is(','))
            {
                j += 1;
            }
            if toks.get(j).is_some_and(|t| t.is(quote)) {
                out.push(Tok::Flag(open));
                out.extend_from_slice(&toks[i + 1..j]);
                out.push(Tok::Put(close));
                i = j + 1;
                continue;
            }
        }
        out.push(toks[i]);
        i += 1;
    }
    out
}

/// Whether a quote after `prev` opens a quotation: at the start, after a space, or
/// after `<` as text or one of `( [ { -` (and, for a single quote, `"`).
fn opens_after(prev: Option<&Tok>, double_quote_too: bool) -> bool {
    match prev {
        None => true,
        Some(Tok::Lt { .. }) => true,
        Some(t) if t.is_space() => true,
        Some(t) => {
            let c = t.last_char();
            matches!(c, '(' | '[' | '{' | '-') || (double_quote_too && c == '"')
        }
    }
}

/// A single quote that opens: see [`opens_after`].
fn opening_singles(toks: &[Tok]) -> Vec<Tok> {
    let mut out = toks.to_vec();
    for i in 0..toks.len() {
        let prev = i.checked_sub(1).map(|p| &toks[p]);
        if toks[i].is('\'') && opens_after(prev, true) {
            out[i] = Tok::Flag(Flag::OpenSingle);
        }
    }
    out
}

/// A single quote inside a word: not after a space, and not before the end, a
/// space, `<` or `>` as text, a quote, or one of `. , : ; ! ? ( ) { } [ ] -`.
fn apostrophes(toks: &[Tok]) -> Vec<Tok> {
    let mut out = toks.to_vec();
    for i in 0..toks.len() {
        if !toks[i].is('\'') || (i > 0 && toks[i - 1].is_space()) {
            continue;
        }
        let next = toks.get(i + 1);
        let ends_word = match next {
            None => true,
            Some(Tok::Lt { .. } | Tok::Gt { .. }) => true,
            Some(t) if t.is_space() => true,
            Some(t) => matches!(
                t.first_char(),
                '.' | ','
                    | ':'
                    | ';'
                    | '!'
                    | '?'
                    | '"'
                    | '\''
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '['
                    | ']'
                    | '-'
            ),
        };
        if !ends_word {
            out[i] = Tok::Flag(Flag::Apos);
        }
    }
    out
}

/// A double quote that opens: see [`opens_after`]; and never one before a space.
fn opening_doubles(toks: &[Tok]) -> Vec<Tok> {
    let mut out = toks.to_vec();
    for i in 0..toks.len() {
        let prev = i.checked_sub(1).map(|p| &toks[p]);
        if toks[i].is('"') && opens_after(prev, false) && !space(toks.get(i + 1)) {
            out[i] = Tok::Flag(Flag::OpenDouble);
        }
    }
    out
}

/// Whether a dash at `i` of length `len` stands alone: at the start or after a space,
/// and at the end or before one.
fn alone(toks: &[Tok], i: usize, len: usize) -> bool {
    (i == 0 || toks[i - 1].is_space()) && toks.get(i + len).is_none_or(|t| t.is_space())
}

/// The dashes, each rule over the whole text in turn: `---` is an em dash; `--`
/// standing alone is an em dash; any other `--` an en dash, except after `xn` (an
/// internationalised domain name, `xn--…`); and `-` standing alone an en dash.
fn dashes(toks: &[Tok]) -> Vec<Tok> {
    let pass = |toks: &[Tok], len: usize, put: &dyn Fn(&[Tok], usize) -> Option<char>| {
        let mut out = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            let run = (0..len).all(|k| toks.get(i + k).is_some_and(|t| t.is('-')));
            match run.then(|| put(toks, i)).flatten() {
                Some(c) => {
                    out.push(Tok::Put(c));
                    i += len;
                }
                None => {
                    out.push(toks[i]);
                    i += 1;
                }
            }
        }
        out
    };
    let toks = pass(toks, 3, &|_, _| Some(EM_DASH));
    let toks = pass(&toks, 2, &|t, i| alone(t, i, 2).then_some(EM_DASH));
    let toks = pass(&toks, 2, &|t, i| {
        let after_xn = i >= 2 && t[i - 2].is('x') && t[i - 1].is('n');
        (!after_xn).then_some(EN_DASH)
    });
    pass(&toks, 1, &|t, i| alone(t, i, 1).then_some(EN_DASH))
}

/// Whether a `\b` boundary falls before `toks[i]` (between `toks[i - 1]` and it).
fn boundary(toks: &[Tok], i: usize) -> bool {
    let before = i.checked_sub(1).is_some_and(|p| word(toks[p].last_char()));
    let after = toks.get(i).is_some_and(|t| word(t.first_char()));
    before != after
}

/// `9x9` becomes `9×9` between two numbers standing as words of their own, but a
/// number that starts with `0` needs more than one character, so `0x9999` (hex) stays.
fn times(toks: &[Tok]) -> Vec<Tok> {
    if !toks.iter().any(|t| t.is('x')) {
        return toks.to_vec();
    }
    let numeric = |t: &Tok| t.is_digit() || t.is('.') || t.is(',');
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        if let Some(end) = times_at(toks, i, &numeric) {
            let x = (i..end).find(|&k| toks[k].is('x')).unwrap_or(end);
            out.extend_from_slice(&toks[i..x]);
            out.push(Tok::Put('\u{d7}'));
            out.extend_from_slice(&toks[x + 1..end]);
            i = end;
        } else {
            out.push(toks[i]);
            i += 1;
        }
    }
    out
}

/// The end of a `9x9` match starting at `i`, if one does.
fn times_at(toks: &[Tok], i: usize, numeric: &dyn Fn(&Tok) -> bool) -> Option<usize> {
    if !toks[i].is_digit() || !boundary(toks, i) {
        return None;
    }
    let mut x = i + 1;
    while toks.get(x).is_some_and(numeric) {
        x += 1;
    }
    let zero_alone = toks[i].is('0') && x == i + 1;
    if zero_alone || !toks.get(x).is_some_and(|t| t.is('x')) || !digit(toks.get(x + 1)) {
        return None;
    }
    let mut end = x + 2;
    while toks.get(end).is_some_and(numeric) {
        end += 1;
    }
    // The longest number after the `x` that ends on a word boundary.
    (x + 2..=end).rev().find(|&e| boundary(toks, e))
}
