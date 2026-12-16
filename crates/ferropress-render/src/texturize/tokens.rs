//! The token form a run of text is curled in.
//!
//! WordPress curls HTML source text, where some characters are written as entities
//! (`&lt;`, `&gt;`, `&nbsp;`) and every character it puts in is an entity too
//! (`&#8217;`). Its rules look one character to either side of a quote or dash, so
//! what decides a case is the first or last character of whatever sits next to it.
//! A [`Tok`] keeps each such unit whole and answers for the character WordPress's
//! rules would see on each side of it, so the rules here decide exactly as
//! WordPress's do while the output carries real characters.

/// A marker one pass leaves for a later one to resolve, standing where WordPress
/// leaves an HTML-comment placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flag {
    /// An apostrophe, resolved to `’` once the closing single quotes are found.
    Apos,
    /// An opening single quote `‘`: also where a quoted "sentence" starts.
    OpenSingle,
    /// An opening double quote `“`: also where a quoted "sentence" starts.
    OpenDouble,
    /// A quote that is either a closing quote or a prime, decided per sentence.
    PrimeOrQuote,
}

/// One unit of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tok {
    /// A character as written.
    C(char),
    /// `<` as text: `&lt;` in HTML (`raw` false), the bare character in plain text.
    Lt { raw: bool },
    /// `>` as text: `&gt;` in HTML (`raw` false), the bare character in plain text.
    Gt { raw: bool },
    /// `&nbsp;` written as an entity in HTML.
    Nbsp,
    /// A character a rule put in (a curled quote, a dash, `…`, `™`, `×`, a prime).
    Put(char),
    /// A marker for a later pass.
    Flag(Flag),
}

impl Tok {
    /// The character WordPress's rules see at this token's right edge, looking
    /// back from what follows it: its last character.
    pub(super) fn last_char(self) -> char {
        match self {
            Tok::C(c) => c,
            // `&lt;`, `&gt;`, `&nbsp;` and `&#8217;` all end in `;` (a bare `<` or `>`
            // in plain text stands for its entity).
            Tok::Lt { .. } | Tok::Gt { .. } | Tok::Nbsp | Tok::Put(_) => ';',
            // WordPress's placeholders are HTML comments, `<!--…-->`.
            Tok::Flag(_) => '>',
        }
    }

    /// The character WordPress's rules see at this token's left edge, looking
    /// ahead from what precedes it: its first character.
    pub(super) fn first_char(self) -> char {
        match self {
            Tok::C(c) => c,
            Tok::Lt { .. } | Tok::Gt { .. } | Tok::Nbsp | Tok::Put(_) => '&',
            Tok::Flag(_) => '<',
        }
    }

    /// Whether this is one of the characters WordPress counts as a space: space,
    /// tab, CR, LF and the no-break space, as a character or as `&nbsp;`.
    pub(super) fn is_space(self) -> bool {
        matches!(
            self,
            Tok::C(' ' | '\t' | '\n' | '\r' | '\u{a0}') | Tok::Nbsp
        )
    }

    /// Whether this is an ASCII digit as written (WordPress's `\d`, byte-wise).
    pub(super) fn is_digit(self) -> bool {
        matches!(self, Tok::C(c) if c.is_ascii_digit())
    }

    /// Whether this is the character `c` as written.
    pub(super) fn is(self, c: char) -> bool {
        self == Tok::C(c)
    }
}

/// Whether the token is a space, where `None` (the edge of the text) is not one.
pub(super) fn space(t: Option<&Tok>) -> bool {
    t.is_some_and(|t| t.is_space())
}

/// Whether the token is a digit, where `None` is not one.
pub(super) fn digit(t: Option<&Tok>) -> bool {
    t.is_some_and(|t| t.is_digit())
}

/// Whether a quote followed by `next` ends a quotation: the end of the text, a
/// space, `>` as text, or one of `. , : ; ! ? ) } - ]`.
pub(super) fn closes(next: Option<&Tok>) -> bool {
    match next {
        None => true,
        Some(Tok::Gt { .. }) => true,
        Some(t) if t.is_space() => true,
        Some(t) => matches!(
            t.first_char(),
            '.' | ',' | ':' | ';' | '!' | '?' | ')' | '}' | '-' | ']'
        ),
    }
}

/// Whether the character is a word character for `\b` (ASCII letters, digits, `_`).
pub(super) fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Read one HTML text segment into tokens: `&lt;`, `&gt;` and `&nbsp;` become one
/// token each; every other character, other entities included, stays as written
/// (WordPress reads those character by character too).
pub(super) fn from_html(text: &str) -> Vec<Tok> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '&' {
            let entity = [
                ("&lt;", Tok::Lt { raw: false }),
                ("&gt;", Tok::Gt { raw: false }),
                ("&nbsp;", Tok::Nbsp),
            ]
            .into_iter()
            .find(|(name, _)| rest.starts_with(name));
            if let Some((name, tok)) = entity {
                out.push(tok);
                rest = &rest[name.len()..];
                continue;
            }
        }
        out.push(Tok::C(c));
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Read plain text into tokens. Plain text is what its HTML-escaped form says, so a
/// bare `<` or `>` counts as `&lt;` or `&gt;` would.
pub(super) fn from_text(text: &str) -> Vec<Tok> {
    text.chars()
        .map(|c| match c {
            '<' => Tok::Lt { raw: true },
            '>' => Tok::Gt { raw: true },
            c => Tok::C(c),
        })
        .collect()
}

/// Write tokens back out, each as it was read, or as the character a rule put in.
/// Every marker has been resolved by then.
pub(super) fn write(toks: &[Tok], out: &mut String) {
    for t in toks {
        match *t {
            Tok::C(c) | Tok::Put(c) => out.push(c),
            Tok::Lt { raw: true } => out.push('<'),
            Tok::Gt { raw: true } => out.push('>'),
            Tok::Lt { raw: false } => out.push_str("&lt;"),
            Tok::Gt { raw: false } => out.push_str("&gt;"),
            Tok::Nbsp => out.push_str("&nbsp;"),
            Tok::Flag(f) => {
                debug_assert!(false, "an unresolved {f:?} marker reached the output");
            }
        }
    }
}
