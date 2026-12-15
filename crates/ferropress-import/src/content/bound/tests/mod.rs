//! The first pass against the tree builder itself: a seeded fuzz of tag soup
//! (raw text, SVG and MathML, tables, templates, formatting elements), checking
//! for every fragment the pass lets through that the tree builder never held
//! more than the pass counted, and for every one it stops, that the plain-text
//! path keeps all its text, in order.

use std::cell::{Cell, RefCell};

use ego_tree::NodeRef;
use html5ever::TokenizerResult;
use html5ever::tokenizer::{BufferQueue, Token, TokenSink, TokenSinkResult};
use html5ever::tree_builder::{TreeBuilder, TreeSink, create_element};
use html5ever::{QualName, local_name, ns};
use scraper::{Html, HtmlTreeSink, Node};

use super::*;
use crate::content::flat;

/// The tree builder, counting after each token what it holds: the document, its
/// open elements, its active formatting elements, its form and context elements.
struct Counted {
    tb: TreeBuilder<ego_tree::NodeId, HtmlTreeSink>,
    held: RefCell<Vec<usize>>,
}

struct Count<'c>(&'c Cell<usize>);

impl html5ever::tree_builder::Tracer for Count<'_> {
    type Handle = ego_tree::NodeId;
    fn trace_handle(&self, _: &ego_tree::NodeId) {
        self.0.set(self.0.get() + 1);
    }
}

impl TokenSink for Counted {
    type Handle = ego_tree::NodeId;

    fn process_token(&self, token: Token, line: u64) -> TokenSinkResult<Self::Handle> {
        let result = self.tb.process_token(token, line);
        let n = Cell::new(0);
        self.tb.trace_handles(&Count(&n));
        self.held.borrow_mut().push(n.get());
        result
    }

    fn end(&self) {
        self.tb.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.tb
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

/// Parse as [`Html::parse_fragment`] does, returning the tree and how many
/// handles the tree builder held after each token.
fn parse_counted(html: &str) -> (Html, Vec<usize>) {
    let sink = HtmlTreeSink::new(Html::new_fragment());
    let context = create_element(
        &sink,
        QualName::new(None, ns!(html), local_name!("body")),
        Vec::new(),
    );
    let tb = TreeBuilder::new_for_fragment(sink, context, None, Default::default());
    let opts = TokenizerOpts {
        initial_state: Some(tb.tokenizer_state_for_context_elem(false)),
        ..TokenizerOpts::default()
    };
    let tokenizer = Tokenizer::new(
        Counted {
            tb,
            held: RefCell::default(),
        },
        opts,
    );
    let input = BufferQueue::default();
    input.push_back(StrTendril::from(html));
    while let TokenizerResult::Script(_) = tokenizer.feed(&input) {}
    tokenizer.end();
    let held = tokenizer.sink.held.take();
    (tokenizer.sink.tb.sink.finish(), held)
}

/// [`parse_counted`], with the most handles the tree builder held at once.
fn parse_peak(html: &str) -> (Html, usize) {
    let (doc, held) = parse_counted(html);
    (doc, held.into_iter().max().unwrap_or(0))
}

/// How deep elements nest in the tree.
fn depth(doc: &Html) -> usize {
    let mut deepest = 0;
    let mut stack: Vec<(NodeRef<Node>, usize)> = vec![(doc.tree.root(), 0)];
    while let Some((node, d)) = stack.pop() {
        deepest = deepest.max(d);
        for child in node.children() {
            let d = d + usize::from(child.value().is_element());
            stack.push((child, d));
        }
    }
    deepest
}

/// The text the plain-text path keeps.
fn flat_text(html: &str) -> String {
    let mut text = String::new();
    for b in flat::paragraphs(html, |_| false) {
        if let ferropress_core::BlockKind::Paragraph { runs, .. } = b.kind {
            for r in runs {
                text.push_str(&r.text);
            }
        }
        text.push(' ');
    }
    text
}

/// A small, seeded generator (xorshift), so a failure repeats.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const TOKENS: &[&str] = &[
    "<div>",
    "</div>",
    "<p>",
    "</p>",
    "<b>",
    "</b>",
    "<i>",
    "</i>",
    "<b id=1>",
    "<em>",
    "</em>",
    "<a href=x>",
    "</a>",
    "<nobr>",
    "<font color=red>",
    "<font>",
    "<span>",
    "</span>",
    "<u>",
    "</u>",
    "<s>",
    "<code>",
    "</code>",
    "<strong>",
    "</strong>",
    "<table>",
    "</table>",
    "<tr>",
    "</tr>",
    "<td>",
    "</td>",
    "<th>",
    "<tbody>",
    "</tbody>",
    "<caption>",
    "</caption>",
    "<col>",
    "<colgroup>",
    "<template>",
    "</template>",
    "<svg>",
    "</svg>",
    "<svg/>",
    "<math>",
    "</math>",
    "<mi>",
    "</mi>",
    "<mtext>",
    "<ms>",
    "<mglyph>",
    "<foreignObject>",
    "</foreignObject>",
    "<desc>",
    "<title>t</title>",
    "<g>",
    "</g>",
    "<annotation-xml>",
    "<annotation-xml encoding=text/html>",
    "</annotation-xml>",
    "<select>",
    "</select>",
    "<option>",
    "<optgroup>",
    "<selectedcontent>",
    "<form>",
    "</form>",
    "<li>",
    "<ul>",
    "</ul>",
    "<dl>",
    "<dd>",
    "<dt>",
    "<h1>",
    "</h1>",
    "<h2>",
    "<pre>",
    "<listing>",
    "<button>",
    "</button>",
    "<marquee>",
    "<object>",
    "</object>",
    "<applet>",
    "<blockquote>",
    "<search>",
    "<script>x<!--</script>",
    "<script>q<p>s</script>",
    "<textarea>t<b></textarea>",
    "<style>s</style>",
    "<xmp>&lt;</xmp>",
    "<iframe>i</iframe>",
    "<noembed>n</noembed>",
    "<noframes>f</noframes>",
    "<noscript>",
    "</noscript>",
    "<!--c-->",
    "<![CDATA[cd]]>",
    "<input type=hidden>",
    "<input>",
    "<hr>",
    "<br>",
    "</br>",
    "<img>",
    "<image>",
    "<frameset>",
    "<body>",
    "<html>",
    "</body>",
    "</html>",
    "<plaintext>",
];

/// `tokens` and, for every element a start tag among them opens, its end tag
/// too, so that the fuzz reads every end tag in every mode it reaches (a rule
/// for an end tag never generated is a rule never checked).
pub(super) fn with_end_tags(tokens: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = tokens.iter().map(|t| (*t).to_owned()).collect();
    for t in tokens {
        let Some(rest) = t.strip_prefix('<') else {
            continue;
        };
        if t.ends_with("/>") || t.contains("</") {
            continue;
        }
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let end = format!("</{name}>");
        if !all.contains(&end) {
            all.push(end);
        }
    }
    all
}

/// Tag soup with a marker word (`m<i>_`) after some of its tokens; returns the
/// soup and the markers.
fn soup(r: &mut Rng, tokens: usize) -> (String, Vec<String>) {
    let all = with_end_tags(TOKENS);
    let mut html = String::new();
    let mut markers = Vec::new();
    for i in 0..tokens {
        html.push_str(&all[r.below(all.len())]);
        if r.below(3) == 0 {
            let m = format!("m{i}_");
            html.push_str(&m);
            html.push(' ');
            markers.push(m);
        }
    }
    (html, markers)
}

/// What the tree builder holds besides what [`Model::cost`] counts: the
/// document, the root `html` and the context element.
const UNCOUNTED: usize = 3;

/// Check one fragment: within the limit, after every token, the tree builder
/// holds no more than counted (its open elements but the root, its active
/// formatting elements and its form element), and builds no deeper than the
/// peak count allows; over it, every marker is kept, in source order.
fn check(html: &str, markers: &[String]) -> bool {
    match cost_trace(html) {
        Some(costs) => {
            let (doc, held) = parse_counted(html);
            assert_eq!(costs.len(), held.len(), "tokens read differently: {html}");
            for (i, (&cost, &held)) in costs.iter().zip(&held).enumerate() {
                assert!(cost <= LIMIT);
                assert!(
                    held <= cost + UNCOUNTED,
                    "token {i}: held {held}, counted {cost}: {html}"
                );
            }
            let peak = costs.iter().copied().max().unwrap_or(0);
            // The root `html`, and an element never left open (`<img>`, `<svg/>`)
            // below the deepest open one.
            assert!(
                depth(&doc) <= peak + 2,
                "depth {}, counted {peak}: {html}",
                depth(&doc)
            );
            assert_eq!(doc.html(), Html::parse_fragment(html).html());
            true
        }
        None => {
            let text = flat_text(html);
            let mut from = 0;
            for m in markers {
                let at = text[from..].find(m.as_str());
                assert!(at.is_some(), "{m} lost or out of order: {html}\n{text}");
                from += at.unwrap_or(0) + m.len();
            }
            false
        }
    }
}

#[test]
fn ordinary_markup_is_within_the_limit() {
    for html in [
        "",
        "<p>Hello <b>world</b></p>",
        "<div><p>a<p>b</div><ul><li>1<li>2</ul>",
        "<p><b>bold <i>both</b> italic</i></p><table><td>cell</table>",
        "<script>if (a<b && c>d) {}</script><textarea><div></textarea>",
        "<svg><g/><circle r=1></circle></svg><br/><img src=x>1 < 2",
        "<figure><img src=a><figcaption>c</figcaption></figure>",
    ] {
        assert!(peak_cost(html).is_some_and(|c| c < 16), "{html}");
    }
    // Unclosed paragraphs and items close each other.
    assert!(within_limit(&"<p>unclosed ".repeat(10_000)));
    assert!(within_limit(&"<li>item ".repeat(10_000)));
    assert!(within_limit(&"<b>x</b>".repeat(10_000)));
    assert!(within_limit(
        &"<table><tr><td>x</td></tr></table>".repeat(5_000)
    ));
}

#[test]
fn nesting_past_the_limit_is_over_it() {
    let deep = |n: usize| "<div>".repeat(n) + "x";
    assert!(within_limit(&deep(LIMIT)));
    assert!(!within_limit(&deep(LIMIT + 1)));
    assert!(!within_limit(&("<em>".repeat(LIMIT) + "x")));
    assert!(!within_limit(&("<table><tr><td>".repeat(LIMIT) + "x")));
    assert!(!within_limit(&("<template>".repeat(LIMIT + 1) + "x")));
    assert!(!within_limit(&("<svg><foreignObject>".repeat(LIMIT) + "x")));
}

/// The smallest fragments a fuzz of an earlier design found it mis-reading, with
/// the depth of `<div>`s they needed (then at a limit of 128).
const EARLIER_MINIMA: [(usize, &str); 12] = [
    (
        119,
        "<template><annotation-xml><h1><button><li><select><form><template><col><template><select></template>t ",
    ),
    (
        123,
        "<font><dt><pre><selectedcontent><ul><marquee><svg></div><script>x<!--</script>",
    ),
    (
        123,
        "<ul><ms><span><pre><h1><applet><math></ul><plaintext><script>x<!--</script>",
    ),
    (
        124,
        "<mi><b><optgroup><svg><svg><foreignObject><math></svg><![CDATA[cd]]>",
    ),
    (126, "<desc><pre><button><math></button><noscript><col>"),
    (
        126,
        "<div><annotation-xml><a href=x><svg></a><plaintext><frameset>",
    ),
    (126, "<optgroup><mi><h1><math></h1><xmp>&lt;</xmp>"),
    (127, "<h1><em><math></em><noscript><annotation-xml>"),
    (127, "<i><applet><svg></div><![CDATA[cd]]>"),
    (127, "<mtext><applet><svg></div><xmp>&lt;</xmp>"),
    (128, "<em><svg></em><xmp>&lt;</xmp>"),
    (128, "<object><svg></div><xmp>&lt;</xmp>"),
];

#[test]
fn earlier_minima_on_both_sides_of_the_limit() {
    let after = ["m_after_".to_owned()];
    for (depth, inner) in EARLIER_MINIMA {
        for d in [depth, LIMIT - 16, LIMIT + 1] {
            let html = format!("{}{inner}m_after_ <p>more</p>", "<div>".repeat(d));
            let within = check(&html, &after);
            assert!(d <= LIMIT || !within, "{d}: {inner}");
        }
    }
}

#[test]
fn what_builds_up_is_counted() {
    // Each object leaves a marker that `</template>` does not clear, hiding the
    // `em` from its end tag, so the tree builder's list keeps every `em`.
    let html = "<em><template><object></template></em>".repeat(1_000) + "m0_";
    assert!(!check(&html, &["m0_".to_owned()]));
    for unit in [
        "<td><b>x</td>",
        "<template><b></template>",
        "<object><i></object>",
        "<table><object></table>",
        "<p><b></p>x",
        // A template is read as a table, and implies its parts too.
        "<th><template><template><caption>x",
        "<script>q<p>s</script></td><th>m2_ <template><template><caption>m5_ ",
    ] {
        let html = unit.repeat(500) + "m0_";
        check(&html, &["m0_".to_owned()]);
    }
    // With the form element pointer set (by a form since closed, too),
    // `<form>` is ignored and closes no `p`.
    let spans = "<span>".repeat(8);
    for html in [
        format!("<form><p>{spans}<form>{spans}x"),
        format!("<div><form></div><p>{spans}<form>{spans}x"),
    ] {
        check(&html, &[]);
    }
    // `</form>` clears it, and the `<form>` then closes the `p` and its
    // spans. The model does not follow the pointer, so it keeps them as may be
    // open (with the form above them), which counts more, never less.
    let html = format!("<form></form><p>{spans}<form>x");
    check(&html, &[]);
    assert_eq!(peak_cost(&html), Some(12));
}

#[test]
fn reading_raw_text_and_cdata_as_the_parser_does() {
    // SVG reads `<script>` as an element, not raw text, and `<![CDATA[` as a
    // section; past an integration point, raw text again.
    for html in [
        "<svg><script><!--</script>",
        "<svg><![CDATA[ <div> ]]></svg>",
        "<svg><foreignObject><script><!--</script>",
        "<math><mi><textarea><div></textarea></mi></math>",
        "<math><annotation-xml><svg><![CDATA[x]]></svg></annotation-xml></math>",
    ] {
        assert!(check(html, &[]), "{html}");
    }
}

/// A setting for the fuzz, from the environment (to fuzz longer by hand:
/// `BOUND_FUZZ_SEED=7 BOUND_FUZZ_CASES=100000 cargo test --release -p
/// ferropress-import seeded`).
fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
fn seeded_tag_soup_is_bounded_or_kept_as_text() {
    let mut r = Rng(setting("BOUND_FUZZ_SEED", 0x5eed_f00d_cafe_d00d).max(1));
    let cases = setting("BOUND_FUZZ_CASES", 3_000);
    let (mut within, mut over) = (0, 0);
    for _ in 0..cases {
        // Shallow soup, soup near the limit (to cross it), and a short piece of
        // soup repeated (to find what builds up).
        let (html, markers) = match r.below(4) {
            0 => {
                let prefix = LIMIT - 60 + r.below(100);
                let tokens = 1 + r.below(60);
                let (body, markers) = soup(&mut r, tokens);
                ("<div>".repeat(prefix) + &body, markers)
            }
            1 => {
                let tokens = 1 + r.below(8);
                let (unit, _) = soup(&mut r, tokens);
                let times = 1 + r.below(300);
                (unit.repeat(times) + "m_end_", vec!["m_end_".to_owned()])
            }
            _ => {
                let prefix = r.below(20);
                let tokens = 1 + r.below(60);
                let (body, markers) = soup(&mut r, tokens);
                ("<div>".repeat(prefix) + &body, markers)
            }
        };
        if check(&html, &markers) {
            within += 1;
        } else {
            over += 1;
        }
    }
    // Both paths are exercised.
    assert!(
        within > cases / 3 && over > cases / 10,
        "within {within}, over {over}"
    );
}

mod sloppy;

mod review;
