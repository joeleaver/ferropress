//! The groups of tag names the HTML tree builder treats alike, as the first pass
//! ([`super`]) needs them. Names are as the tokenizer gives them: lower case.

use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{Tag, TokenSinkResult};

/// The formatting elements: the tree builder keeps them in its list of active
/// formatting elements and may reopen them (as clones) later.
pub(super) const FORMATTING: [&str; 14] = [
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

/// Elements whose end tags the tree builder generates where it closes others
/// ("generate implied end tags").
pub(super) const IMPLIED: [&str; 10] = [
    "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc",
];

/// The parts of a table: a start tag of one of these, in a table or template,
/// may close any of them (and a table) that are open; their end tags likewise.
pub(super) const TABLE_PARTS: [&str; 9] = [
    "caption", "col", "colgroup", "table", "tbody", "td", "tfoot", "th", "thead",
];

/// The table parts and rows, for closing.
pub(super) const TABLE_OPEN: [&str; 9] = [
    "caption", "colgroup", "table", "tbody", "td", "tfoot", "th", "thead", "tr",
];

/// Start tags that close a `p` element in button scope.
const P_CLOSERS: [&str; 39] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hgroup",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "search",
    "section",
    "summary",
    "ul",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "pre",
    "listing",
    "form",
    "plaintext",
    "hr",
    "xmp",
    "li",
    "dd",
];

pub(super) const HEADINGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];

/// Whether a start tag closes a `p` in button scope. `dt` too; `table` only
/// outside quirks mode, which a fragment never is, but it is counted as one that
/// may (see [`super::sim`]).
pub(super) fn closes_p(name: &str) -> bool {
    P_CLOSERS.contains(&name) || name == "dt" || name == "table"
}

/// Start tags that, met in SVG or MathML (outside an integration point), close
/// the foreign elements up to the nearest HTML one or integration point and are
/// then read as HTML. `</br>` and `</p>` do too.
const BREAKOUT: [&str; 44] = [
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "center",
    "code",
    "dd",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "hr",
    "i",
    "img",
    "li",
    "listing",
    "menu",
    "meta",
    "nobr",
    "ol",
    "p",
    "pre",
    "ruby",
    "s",
    "small",
    "span",
    "strong",
    "strike",
    "sub",
    "sup",
    "table",
    "tt",
    "u",
    "ul",
    "var",
];

/// Whether a start tag breaks out of foreign content.
pub(super) fn breaks_out(tag: &Tag) -> bool {
    BREAKOUT.contains(&&*tag.name)
        || (&*tag.name == "font"
            && tag
                .attrs
                .iter()
                .any(|a| matches!(&*a.name.local, "color" | "face" | "size")))
}

/// Elements the HTML rules insert and close at once (never left open).
pub(super) fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "basefont"
            | "bgsound"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "image"
            | "img"
            | "input"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Start tags the HTML rules ignore in a fragment parsed for `<body>`.
pub(super) fn ignored_in_body(name: &str) -> bool {
    matches!(name, "body" | "frame" | "frameset" | "head" | "html")
}

/// The tokenizer state an HTML start tag switches to, if any (as the tree
/// builder tells the tokenizer, scripting enabled as the parser has it).
pub(crate) fn raw_state(name: &str) -> Option<TokenSinkResult<()>> {
    Some(match name {
        "title" | "textarea" => TokenSinkResult::RawData(RawKind::Rcdata),
        "style" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" => {
            TokenSinkResult::RawData(RawKind::Rawtext)
        }
        "script" => TokenSinkResult::RawData(RawKind::ScriptData),
        "plaintext" => TokenSinkResult::Plaintext,
        _ => return None,
    })
}

/// SVG elements that are HTML integration points: start tags and text in them
/// are read as HTML.
pub(super) fn svg_html_point(name: &str) -> bool {
    matches!(name, "foreignobject" | "desc" | "title")
}

/// MathML text integration points: text and start tags (but `mglyph` and
/// `malignmark`) in them are read as HTML.
pub(super) fn math_text_point(name: &str) -> bool {
    matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext")
}
