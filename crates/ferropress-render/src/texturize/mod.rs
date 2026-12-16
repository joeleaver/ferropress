//! WordPress-style typography: straight quotes curled, dashes, ellipses.
//!
//! WordPress shows every post through `wptexturize`, which curls `'` and `"` into
//! ‘ ’ “ ”, makes `--` and `---` into dashes, `...` into an ellipsis, a lone ` (tm)`
//! into ™, `9x9` into 9×9, and quotes after digits into primes (′ ″). A site moved
//! from WordPress looks the same only if its text is shown the same way, so this
//! module does what `wptexturize` does, rule for rule, as its source describes them
//! (implemented here independently; nothing of WordPress's code is used).
//!
//! It runs on display only: stored text stays as typed, and the editor shows it so.
//! Whether a site's pages are curled is the site setting the serve layer reads; this
//! module only does the curling, for HTML ([`texturize_html`]) and for plain text
//! such as a title ([`texturize_text`]).
//!
//! What it leaves alone, as WordPress does: everything inside a tag (names and
//! attributes, URLs among them), HTML comments, and the text inside `pre`, `code`,
//! `kbd`, `samp`, `script`, `style` and `tt`. WordPress leaves `samp` curled; it is
//! left alone here, as sample output is as typed. A shortcode is text by then (the
//! importer converted every one it knew), and WordPress too curls the text of a
//! shortcode no plugin registered.
//!
//! WordPress curls the text between two tags without looking past either tag, so
//! `"<em>x</em>"` curls each `"` on its own; this does the same, so the result
//! matches what WordPress showed, oddities included.

mod primes;
mod rules;
mod tokens;

/// How a render shows the text it was given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Typography {
    /// As typed: quotes, dashes and dots as stored.
    #[default]
    AsTyped,
    /// Curled, as WordPress's `wptexturize` shows text (see the module docs).
    Texturized,
}

impl Typography {
    /// `Texturized` when `on`.
    pub fn texturized_if(on: bool) -> Self {
        if on { Self::Texturized } else { Self::AsTyped }
    }

    /// Show the plain text `text` this way.
    pub fn text(self, text: &str) -> String {
        match self {
            Self::AsTyped => text.to_owned(),
            Self::Texturized => texturize_text(text),
        }
    }

    /// Show the HTML `html` this way.
    pub fn html(self, html: &str) -> String {
        match self {
            Self::AsTyped => html.to_owned(),
            Self::Texturized => texturize_html(html),
        }
    }
}

/// Elements whose text is left as typed.
const AS_TYPED_ELEMENTS: [&str; 7] = ["pre", "code", "kbd", "samp", "script", "style", "tt"];

/// Whether `text` holds anything a rule could change, to skip the rest when not.
fn worth_curling(text: &str) -> bool {
    text.contains(['\'', '"', '-', '.', '`', '(', 'x'])
}

/// Curl plain text, such as a title or an excerpt: all of it is text. A `<` or `>`
/// in it counts as the character it is, never as a tag.
pub fn texturize_text(text: &str) -> String {
    if !worth_curling(text) {
        return text.to_owned();
    }
    let mut toks = tokens::from_text(text);
    rules::curl(&mut toks);
    let mut out = String::with_capacity(text.len() + 8);
    tokens::write(&toks, &mut out);
    out
}

/// Curl the text of an HTML fragment, leaving its tags, comments and the text of the
/// elements shown as typed (see the module docs) byte for byte as they were.
pub fn texturize_html(html: &str) -> String {
    if !worth_curling(html) {
        return html.to_owned();
    }
    let mut out = String::with_capacity(html.len() + 16);
    let mut open: Vec<String> = Vec::new();
    for piece in Pieces(html) {
        match piece {
            Piece::Comment(s) => out.push_str(s),
            Piece::Tag(s) => {
                track_element(s, &mut open);
                out.push_str(s);
            }
            Piece::Text(s) if open.is_empty() && worth_curling(s) => {
                let mut toks = tokens::from_html(s);
                rules::curl(&mut toks);
                tokens::write(&toks, &mut out);
            }
            Piece::Text(s) => out.push_str(s),
        }
    }
    out
}

/// Keep `open`, the elements shown as typed that are open, up to date with `tag`:
/// an opening tag of one is pushed, and its closing tag pops it only when it is the
/// innermost one open (so `<pre>a</code>"b"</pre>` keeps `"b"` as typed).
///
/// The name is what follows `<` (or `</`) up to the first space, or up to the last
/// character when there is no space, as WordPress reads it; so `<code class="x">`
/// and `<code>` both name `code`, and names are matched as written, in lowercase.
fn track_element(tag: &str, open: &mut Vec<String>) {
    let bytes = tag.as_bytes();
    let closing = bytes.get(1) == Some(&b'/') || bytes.len() < 2;
    if closing && open.is_empty() {
        return;
    }
    let from = if closing { 2 } else { 1 };
    let to = match tag.find(' ') {
        Some(space) => space,
        None => tag.len().saturating_sub(1),
    };
    let name = tag.get(from..to.max(from)).unwrap_or("");
    if !AS_TYPED_ELEMENTS.contains(&name) {
        return;
    }
    if !closing {
        open.push(name.to_owned());
    } else if open.last().is_some_and(|top| top == name) {
        open.pop();
    }
}

/// One piece of an HTML fragment.
#[derive(Debug, PartialEq, Eq)]
enum Piece<'a> {
    /// `<!--` up to the first `-->` after it, or to the end when none.
    Comment(&'a str),
    /// `<` up to the next `>`, or to the end when none.
    Tag(&'a str),
    /// The text between.
    Text(&'a str),
}

/// The pieces of an HTML fragment, in order.
struct Pieces<'a>(&'a str);

impl<'a> Iterator for Pieces<'a> {
    type Item = Piece<'a>;

    fn next(&mut self) -> Option<Piece<'a>> {
        let rest = self.0;
        if rest.is_empty() {
            return None;
        }
        let (piece, len) = if rest.starts_with("<!--") {
            // The end is looked for from just after `<!`, so it may share the opening's
            // dashes (`<!-->` is a whole comment).
            let end = rest[2..]
                .find("-->")
                .map(|at| 2 + at + 3)
                .unwrap_or(rest.len());
            (Piece::Comment(&rest[..end]), end)
        } else if rest.starts_with('<') {
            let end = rest.find('>').map(|at| at + 1).unwrap_or(rest.len());
            (Piece::Tag(&rest[..end]), end)
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            (Piece::Text(&rest[..end]), end)
        };
        self.0 = &rest[len..];
        Some(piece)
    }
}

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod html_tests;
