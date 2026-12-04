//! The tests' CSS reader: just enough of CSS to list a sheet's style rules
//! and tell whether a selector can match only owned markup.
//!
//! It is strict on purpose. Anything it can't follow (a nested rule, an
//! `@import`, an at-rule it doesn't know) is an error rather than skipped, so
//! a leak hidden there fails the test instead of passing unread.

/// A style rule: its selectors and its declaration text.
pub type Rule = (Vec<String>, String);

/// What an open `{ … }` block holds.
#[derive(Clone, Copy)]
enum Block {
    /// Rules: the sheet itself, or a conditional group (`@media`, …).
    Rules,
    /// A style rule's declarations, for `out[_]`.
    Style(usize),
    /// Something that matches no element by selector (`@keyframes` stops,
    /// `@font-face` descriptors, …): read past.
    Skip,
}

/// At-rules whose block holds rules that are read: their selectors match
/// elements the way top-level ones do (inside `@scope` a selector is relative
/// to the scope root, so reading it as top-level is the stricter reading).
const GROUP_AT_RULES: &[&str] = &[
    "media",
    "supports",
    "layer",
    "container",
    "scope",
    "starting-style",
    "document",
];

/// At-rules whose block selects no element: descriptors, keyframe stops,
/// page-margin boxes.
const SKIP_AT_RULES: &[&str] = &[
    "keyframes",
    "-webkit-keyframes",
    "font-face",
    "property",
    "counter-style",
    "font-feature-values",
    "font-palette-values",
    "page",
    "view-transition",
    "position-try",
];

/// Statement at-rules (no block) that pull nothing in.
const STATEMENT_AT_RULES: &[&str] = &["charset", "namespace", "layer"];

/// Every style rule in `css`, or why the sheet can't be read.
pub fn rules(css: &str) -> Result<Vec<Rule>, String> {
    let text = strip_comments(css)?;
    let mut blocks: Vec<Block> = Vec::new();
    let mut out: Vec<Rule> = Vec::new();
    let mut prelude = String::new();
    let mut quote: Option<char> = None;
    for ch in text.chars() {
        let block = blocks.last().copied().unwrap_or(Block::Rules);
        if let Block::Style(i) = block
            && ch != '}'
        {
            out[i].1.push(ch);
        }
        if let Some(q) = quote {
            prelude.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                prelude.push(ch);
            }
            '{' => {
                let head = prelude.trim().to_owned();
                prelude.clear();
                blocks.push(match block {
                    Block::Skip => Block::Skip,
                    Block::Style(_) => {
                        return Err(format!(
                            "nested rule `{head}` inside a style rule: this reader doesn't resolve nesting"
                        ));
                    }
                    Block::Rules => match head.strip_prefix('@') {
                        Some(at) => {
                            let name = at_name(at);
                            if GROUP_AT_RULES.contains(&name) {
                                Block::Rules
                            } else if SKIP_AT_RULES.contains(&name) {
                                Block::Skip
                            } else {
                                return Err(format!("unknown at-rule `@{name}`"));
                            }
                        }
                        None => {
                            let selectors = split_top_level(&head, ',');
                            out.push((selectors, String::new()));
                            Block::Style(out.len() - 1)
                        }
                    },
                });
            }
            '}' => {
                if blocks.pop().is_none() {
                    return Err("unbalanced `}`".to_owned());
                }
                prelude.clear();
            }
            ';' => {
                let statement = prelude.trim().to_owned();
                prelude.clear();
                if let (Block::Rules, Some(at)) = (block, statement.strip_prefix('@')) {
                    let name = at_name(at);
                    if !STATEMENT_AT_RULES.contains(&name) {
                        return Err(format!(
                            "`@{name}` statement: it can pull in rules this reader can't see"
                        ));
                    }
                }
            }
            _ => prelude.push(ch),
        }
    }
    if !blocks.is_empty() {
        return Err("unclosed block".to_owned());
    }
    Ok(out)
}

/// Every selector in `css`: [`rules`]' selector lists, flattened.
pub fn selectors(css: &str) -> Vec<String> {
    rules(css)
        .expect("the sheet reads")
        .into_iter()
        .flat_map(|(selectors, _)| selectors)
        .collect()
}

/// The declarations in a rule's declaration text, as `(property, value)`.
pub fn declarations(text: &str) -> Vec<(String, String)> {
    split_top_level(text, ';')
        .into_iter()
        .filter_map(|d| {
            d.split_once(':')
                .map(|(p, v)| (p.trim().to_owned(), v.trim().to_owned()))
        })
        .collect()
}

/// The property names declared in a rule's declaration text.
pub fn properties(text: &str) -> Vec<String> {
    declarations(text).into_iter().map(|(p, _)| p).collect()
}

/// Whether `selector` can match only inside markup carrying one of the
/// `owners` (class or attribute prefixes such as `.fp-` or `[data-rinch`).
///
/// The selector's subject, or an ancestor it is reached from by descendant or
/// child combinators, must name an owner directly in its compound, not inside
/// a functional pseudo-class: `.fp-a p` is owned, while `.fp-a + p` (a sibling
/// of owned markup), `*:not(.fp-a)` and `body:has(.fp-a)` are not. A selector
/// naming `html`, `body` or `:root` anywhere is never owned: owned markup is
/// never the page's root or body, so it can only match the page itself.
pub fn owned_by(selector: &str, owners: &[&str]) -> bool {
    let compounds = compounds(selector);
    if compounds.iter().any(|(_, c)| names_page_root(c)) {
        return false;
    }
    let subject_chain = compounds
        .iter()
        .rposition(|(combinator, _)| matches!(combinator, '+' | '~'))
        .unwrap_or(0);
    compounds[subject_chain..].iter().any(|(_, c)| {
        simple_selectors(&outside_parens(c))
            .iter()
            .any(|simple| owners.iter().any(|o| simple.starts_with(o)))
    })
}

fn strip_comments(css: &str) -> Result<String, String> {
    let mut text = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        text.push_str(&rest[..start]);
        let end = rest[start..].find("*/").ok_or("unclosed comment")? + start + 2;
        rest = &rest[end..];
    }
    text.push_str(rest);
    Ok(text)
}

fn at_name(at: &str) -> &str {
    at.split(|c: char| !c.is_alphanumeric() && c != '-')
        .next()
        .unwrap_or("")
}

/// `text` split at `sep` where it is outside brackets, parentheses and quotes,
/// each part trimmed; empty parts are dropped.
pub fn split_top_level(text: &str, sep: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for ch in text.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth = depth.saturating_sub(1),
            (None, c) if c == sep && depth == 0 => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().expect("one part").push(ch);
    }
    parts
        .into_iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect()
}

/// A complex selector's compound selectors, each with the combinator before
/// it (`' '` descendant, `'>'`, `'+'`, `'~'`; the first gets `' '`).
fn compounds(selector: &str) -> Vec<(char, String)> {
    let mut out: Vec<(char, String)> = Vec::new();
    let mut current = String::new();
    let mut combinator = ' ';
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for ch in selector.trim().chars() {
        if let Some(q) = quote {
            current.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && (ch.is_whitespace() || matches!(ch, '>' | '+' | '~')) {
            if !current.is_empty() {
                out.push((combinator, std::mem::take(&mut current)));
                combinator = ' ';
            }
            if !ch.is_whitespace() {
                combinator = ch;
            }
            continue;
        }
        current.push(ch);
    }
    if !current.is_empty() {
        out.push((combinator, current));
    }
    out
}

/// A compound with the arguments of its functional pseudo-classes removed:
/// `a:not(.x)` → `a:not`, `[class^="rinch-"]` stays as it is.
fn outside_parens(compound: &str) -> String {
    let mut depth = 0usize;
    compound
        .chars()
        .filter(|&ch| {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    return false;
                }
                _ => {}
            }
            depth == 0
        })
        .collect()
}

/// A compound's simple selectors: `p.fp-a[x="1.2"]:hover` →
/// `p`, `.fp-a`, `[x="1.2"]`, `:hover`. An attribute selector is one simple
/// selector, quotes and all, so an owner quoted in its value is not taken for
/// a class.
fn simple_selectors(compound: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut in_brackets = false;
    let mut quote: Option<char> = None;
    for ch in compound.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if in_brackets {
            match ch {
                '"' | '\'' => quote = Some(ch),
                ']' => in_brackets = false,
                _ => {}
            }
        } else if matches!(ch, '.' | '#' | ':' | '[') {
            // `::before` stays one simple selector.
            if !(ch == ':' && out.last().is_some_and(|l| l == ":")) {
                out.push(String::new());
            }
            in_brackets = ch == '[';
        } else if out.is_empty() {
            out.push(String::new());
        }
        out.last_mut().expect("a simple selector").push(ch);
    }
    out
}

/// Whether a compound names the page's root or body: a `html`/`body` type
/// selector, or `:root`, outside any functional pseudo-class.
fn names_page_root(compound: &str) -> bool {
    let top = outside_parens(compound).to_ascii_lowercase();
    let type_name: String = top
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '-')
        .collect();
    matches!(type_name.as_str(), "html" | "body") || top.contains(":root")
}

#[test]
fn reads_rules_in_groups_and_skips_descriptors() {
    let css = "/* c { } */ :root { --a: 1; } @media (x) { body, .fp-a h1 { m: 0 } } \
               @keyframes k { from { o: 0 } 50% { o: 1 } } .fp-b + p { c: red } \
               @container (w > 1px) { .c1 { } } @scope (.s) { .c2 { } } \
               @starting-style { .c3 { } } @layer l { .c4 { } } @layer a, b; \
               @font-face { font-family: x } [title=\"a{b;c}\"] { }";
    assert_eq!(
        selectors(css),
        [
            ":root",
            "body",
            ".fp-a h1",
            ".fp-b + p",
            ".c1",
            ".c2",
            ".c3",
            ".c4",
            "[title=\"a{b;c}\"]"
        ]
    );
    let root = &rules(css).unwrap()[0];
    assert_eq!(properties(&root.1), ["--a"]);
    let both = rules(":root { --a: url(x); color-scheme: dark }").unwrap();
    assert_eq!(properties(&both[0].1), ["--a", "color-scheme"]);
}

#[test]
fn refuses_what_it_cannot_read() {
    for css in [
        "@import url(x.css);",
        "@import 'x.css' layer(a);",
        "@font-feature-x { body { } }",
        "@unknown (x) { body { } }",
        ".fp-a { & body { } }",
        ".fp-a { m: 0 } }",
        ".fp-a { m: 0",
    ] {
        assert!(rules(css).is_err(), "read `{css}` without complaint");
    }
}

#[test]
fn splits_compounds_into_simple_selectors() {
    assert_eq!(
        simple_selectors("p.fp-a[x=\"1.2\"]:hover::before"),
        ["p", ".fp-a", "[x=\"1.2\"]", ":hover", "::before"]
    );
}

#[test]
fn owned_selectors() {
    for s in [
        ".fp-a",
        ".fp-a p",
        ".fp-a > p",
        "p .fp-a",
        ".fp-x + .fp-a",
        ".fp-a:hover",
        ".fp-a:not(.x)",
        "[class*=\" fp-\"]",
        ".x ~ .fp-a p",
    ] {
        assert!(owned_by(s, &[".fp-", "[class*=\" fp-\"]"]), "`{s}`");
    }
}

#[test]
fn unowned_selectors() {
    for s in [
        "body",
        "*",
        "p",
        ".fp-a + p",
        ".fp-a ~ p",
        ".fp-a + p span",
        "body:has(.fp-x)",
        "*:not(.fp-x)",
        ":is(.fp-x, p)",
        "p:where(.fp-x)",
        "html.fp-x body",
        "html .fp-x",
        "body > .fp-x",
        ":root .fp-x",
        ".fp-x :root",
        "[title=\"x .fp-y\"]",
    ] {
        assert!(!owned_by(s, &[".fp-"]), "`{s}`");
    }
}
