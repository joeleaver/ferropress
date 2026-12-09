//! Where the markup at a `<` ends, for the shortcode expander, which copies
//! markup as written ([`super::shortcodes`]).
//!
//! A shortcode inside a tag (in an attribute value) is not expanded: a
//! placeholder there would break the tag. Nor is one inside a comment or a CDATA
//! section (WordPress leaves those alone too), or inside `<pre>` or `<code>`,
//! which show text as written. Tags are read as the HTML tokenizer reads them, so
//! a quote only opens a value right after `=` (`title=Joe's` is no quote), and a
//! quoted value may hold `>`.
//!
//! Every scan is linear in the text: the search for each `</pre>` or `</code>` is
//! remembered, so many such elements are not each searched to the end.

/// The elements whose content is copied as written.
const VERBATIM: [&str; 2] = ["pre", "code"];

/// One pass over a text: where each verbatim element's next end tag is.
#[derive(Default)]
pub(crate) struct Markup {
    /// By [`VERBATIM`] index: the last answer for that end tag, and the position
    /// it was searched from (`None`: there is none after that position).
    end_tags: [Option<(usize, Option<usize>)>; 2],
}

impl Markup {
    /// Just after the markup at the `<` at `start`: a tag, a comment, a CDATA
    /// section, or the whole of a `<pre>` or `<code>` element up to its end tag (a
    /// `<pre>` or `<code>` that is never closed is only its tag). A `<` that starts
    /// no markup is one character.
    pub(crate) fn skip(&mut self, s: &str, start: usize) -> usize {
        let rest = &s[start..];
        if rest.starts_with("<!--") {
            return find_from(s, start + 4, "-->").map_or(s.len(), |e| e + 3);
        }
        if rest.starts_with("<![CDATA[") {
            return find_from(s, start + 9, "]]>").map_or(s.len(), |e| e + 3);
        }
        match rest.as_bytes().get(1) {
            Some(c) if c.is_ascii_alphabetic() => {
                let end = start_tag_end(s, start);
                match self.verbatim(s, start) {
                    Some(which) => self.end_tag(s, which, end).unwrap_or(end),
                    None => end,
                }
            }
            // An end tag, `<!…>` or `<?…>`: up to the first `>`.
            Some(b'/' | b'!' | b'?') => find_from(s, start + 2, ">").map_or(s.len(), |e| e + 1),
            _ => start + 1,
        }
    }

    /// Which [`VERBATIM`] element the start tag at `start` opens, if one.
    fn verbatim(&self, s: &str, start: usize) -> Option<usize> {
        let name = &s.as_bytes()[start + 1..];
        let len = name
            .iter()
            .position(|c| is_space(*c) || matches!(c, b'/' | b'>'))
            .unwrap_or(name.len());
        VERBATIM
            .iter()
            .position(|v| name[..len].eq_ignore_ascii_case(v.as_bytes()))
    }

    /// Where the first end tag of `VERBATIM[which]` at or after `from` starts.
    fn end_tag(&mut self, s: &str, which: usize, from: usize) -> Option<usize> {
        // Positions only grow within one pass: an answer found from earlier holds
        // if it is not behind `from`, and "none" stays none.
        if let Some((searched_from, found)) = self.end_tags[which]
            && searched_from <= from
            && found.is_none_or(|at| at >= from)
        {
            return found;
        }
        let name = VERBATIM[which].as_bytes();
        let bytes = s.as_bytes();
        let found = s[from..]
            .match_indices("</")
            .map(|(at, _)| from + at)
            .find(|&at| {
                let after = at + 2 + name.len();
                bytes
                    .get(at + 2..after)
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
                    && bytes
                        .get(after)
                        .is_none_or(|c| is_space(*c) || matches!(c, b'/' | b'>'))
            });
        self.end_tags[which] = Some((from, found));
        found
    }
}

/// The first `needle` at or after `from`.
fn find_from(s: &str, from: usize, needle: &str) -> Option<usize> {
    s.get(from..)?.find(needle).map(|at| from + at)
}

/// HTML's whitespace.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// Just after the `>` that ends the start tag at `start`, reading its attributes
/// as the HTML tokenizer does; the end of the text when it never ends.
fn start_tag_end(s: &str, start: usize) -> usize {
    let b = s.as_bytes();
    let len = b.len();
    let mut i = start + 1;
    let word = |mut i: usize, stop: &[u8]| {
        while i < len && !is_space(b[i]) && !stop.contains(&b[i]) {
            i += 1;
        }
        i
    };
    let spaces = |mut i: usize| {
        while i < len && is_space(b[i]) {
            i += 1;
        }
        i
    };
    i = word(i, b"/>");
    loop {
        while i < len && (is_space(b[i]) || b[i] == b'/') {
            i += 1;
        }
        if i >= len {
            return len;
        }
        if b[i] == b'>' {
            return i + 1;
        }
        // An attribute name (its first character may be anything, `=` included).
        i = spaces(word(i + 1, b"/>="));
        if b.get(i) != Some(&b'=') {
            continue;
        }
        i = spaces(i + 1);
        i = match b.get(i) {
            Some(&quote @ (b'"' | b'\'')) => b[i + 1..]
                .iter()
                .position(|&c| c == quote)
                .map_or(len, |at| i + 1 + at + 1),
            _ => word(i, b">"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skip(s: &str) -> &str {
        &s[..Markup::default().skip(s, 0)]
    }

    #[test]
    fn tags_end_where_the_tokenizer_ends_them() {
        assert_eq!(skip("<a href='x'>y"), "<a href='x'>");
        assert_eq!(
            skip(r#"<a title="a>b [x]" href=y>z"#),
            r#"<a title="a>b [x]" href=y>"#
        );
        assert_eq!(skip("<a title=Joe's>[x]'>"), "<a title=Joe's>");
        assert_eq!(skip("<img src=x/>[x]"), "<img src=x/>");
        assert_eq!(skip("</p >[x]"), "</p >");
        assert_eq!(skip("<!-- [x] > -->[y]"), "<!-- [x] > -->");
        assert_eq!(skip("<![CDATA[ [x] > ]]>[y]"), "<![CDATA[ [x] > ]]>");
        assert_eq!(skip("< 1 [x]"), "<");
        assert_eq!(skip("<p class=\"never closed"), "<p class=\"never closed");
    }

    #[test]
    fn verbatim_elements_run_to_their_end_tag() {
        assert_eq!(skip("<pre>[x]</prefix>[y]</PRE>z"), "<pre>[x]</prefix>[y]");
        assert_eq!(skip("<code class=c>[x]</code >"), "<code class=c>[x]");
        assert_eq!(skip("<code>[x]</p>[y]"), "<code>");
        assert_eq!(skip("<prefix>[x]</prefix>"), "<prefix>");
    }

    #[test]
    fn many_verbatim_elements_are_linear() {
        for s in [
            "<code>x</code> ".repeat(100_000),
            "<code>x ".repeat(100_000),
        ] {
            let started = std::time::Instant::now();
            let mut markup = Markup::default();
            let mut i = 0;
            while let Some(at) = s[i..].find('<') {
                i = markup.skip(&s, i + at);
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(5));
        }
    }
}
