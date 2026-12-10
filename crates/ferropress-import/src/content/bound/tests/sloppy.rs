//! The first pass on the sloppy markup real posts have (unclosed paragraphs,
//! items and inline elements): what the tree builder keeps shallow is within the
//! limit, however long the post, and the pass counts not much more than the tree
//! builder holds.

use super::*;

/// Markup that leaves elements unclosed but that the tree builder keeps shallow,
/// repeated.
const SHALLOW: [&str; 19] = [
    "<p><span>x</p>",
    "<div><span>x</div>",
    "<h2>T<h3>s",
    "<p><a href=x>link</p>",
    "<p><b>x<p>y",
    "<li><b>x",
    "<p><em>x</p>",
    "<p><strong>x<br>",
    "<li><a href=x>y",
    "<p><span><b>x</p>",
    "<p><b>x<p>y\n",
    "<li><b>x\n",
    "<p><a href=x>link</p>\n",
    "<li><a href=x>y\n",
    "<h2>T<h3>s\n",
    "<p><i class=a>x<p><i class=b>y<p><i class=c>z<p><i class=d>w",
    // A cell outside a table is ignored.
    "<p>x<th><b>y</p>",
    // A link put in a table's place stays in the list when the table ends.
    "<p><table><a href=x>y</table><p>z",
    "<table><td><a href=x>y</table><p>z",
];

#[test]
fn sloppy_markup_the_parser_keeps_shallow_is_parsed() {
    let units = SHALLOW.iter().map(|u| u.to_string()).chain([
        // Cells close each other in a row (outside a table `<td>` is ignored,
        // and its spans do nest).
        "<td><span>x".to_owned(),
        "<tr><td><b>x".to_owned(),
    ]);
    for unit in units {
        let html = if unit.starts_with("<t") {
            format!("<table>{}", unit.repeat(10_000))
        } else {
            unit.repeat(10_000)
        };
        // Within the limit however often it repeats, and counted closely.
        let cost = peak_cost(&html);
        let (_, held) = parse_counted(&html);
        assert!(
            cost.is_some_and(|c| c <= slack(held)),
            "{unit:?}: {cost:?}, {held}"
        );
        assert!(check(&html, &[]), "{unit:?}");
    }
}

#[test]
fn sloppy_markup_the_parser_nests_is_over_the_limit() {
    // A formatting element left open in a paragraph is reopened by the text
    // after it, outside the paragraph, where it stays open: the next paragraph
    // goes inside it, and so on, one level deeper each time.
    for unit in [
        "<p><font face=Arial>x</p>\n",
        "<p><b>x</p>\n",
        "<p><span><em>x</p>\n",
    ] {
        let html = unit.repeat(LIMIT) + "m_end_";
        assert!(!check(&html, &["m_end_".to_owned()]), "{unit:?}");
        // As the tree builder does.
        let (doc, _) = parse_counted(&html);
        assert!(depth(&doc) > LIMIT, "{unit:?}");
    }
}

/// Some inline content: text, marks, links and breaks, some left unclosed.
fn inline(r: &mut Rng, out: &mut String, nest: usize) {
    const OPEN: [(&str, &str); 8] = [
        ("<b>", "</b>"),
        ("<strong>", "</strong>"),
        ("<em>", "</em>"),
        ("<i>", "</i>"),
        ("<a href=\"/x\">", "</a>"),
        ("<span class=\"k\">", "</span>"),
        ("<code>", "</code>"),
        ("<font color=red>", "</font>"),
    ];
    for _ in 0..1 + r.below(5) {
        match r.below(6) {
            0 | 1 => out.push_str("words "),
            2 => out.push_str(["<br>", "<img src=\"/a.jpg\">", "&amp; "][r.below(3)]),
            _ => {
                let (open, close) = OPEN[r.below(OPEN.len())];
                out.push_str(open);
                out.push_str("text ");
                if nest < 2 && r.below(3) == 0 {
                    inline(r, out, nest + 1);
                }
                // Most are closed.
                if r.below(8) != 0 {
                    out.push_str(close);
                }
            }
        }
    }
}

/// A block of a post, with its end tag left out now and then.
fn block(r: &mut Rng, out: &mut String, nest: usize) {
    let end = |r: &mut Rng, out: &mut String, tag: &str| {
        if r.below(5) != 0 {
            out.push_str(tag);
        }
    };
    match r.below(9) {
        0..=2 => {
            out.push_str("<p>");
            inline(r, out, 0);
            end(r, out, "</p>");
        }
        3 => {
            let h = 2 + r.below(3);
            out.push_str(&format!("<h{h}>"));
            inline(r, out, 0);
            end(r, out, &format!("</h{h}>"));
        }
        4 => {
            let list = ["ul", "ol"][r.below(2)];
            out.push_str(&format!("<{list}>"));
            for _ in 0..1 + r.below(4) {
                out.push_str("<li>");
                inline(r, out, 0);
                if nest < 2 && r.below(4) == 0 {
                    block(r, out, nest + 1);
                }
                end(r, out, "</li>");
            }
            end(r, out, &format!("</{list}>"));
        }
        5 => {
            out.push_str("<table>");
            if r.below(2) == 0 {
                out.push_str("<tbody>");
            }
            for _ in 0..1 + r.below(3) {
                out.push_str("<tr>");
                for _ in 0..1 + r.below(3) {
                    out.push_str(["<td>", "<th>"][r.below(2)]);
                    inline(r, out, 0);
                    end(r, out, "</td>");
                }
                end(r, out, "</tr>");
            }
            out.push_str("</table>");
        }
        6 if nest < 3 => {
            let wrap = ["div class=\"w\"", "blockquote", "section", "figure"][r.below(4)];
            out.push_str(&format!("<{wrap}>"));
            for _ in 0..1 + r.below(3) {
                block(r, out, nest + 1);
            }
            let name = wrap.split(' ').next().unwrap_or(wrap);
            out.push_str(&format!("</{name}>"));
        }
        7 => out.push_str(
            [
                "<figure><img src=\"/a.jpg\"><figcaption>c</figcaption></figure>",
                "<pre><code>let x = 1;</code></pre>",
                "<hr>",
            ][r.below(3)],
        ),
        _ => out.push('\n'),
    }
    if r.below(2) == 0 {
        out.push('\n');
    }
}

/// The most the pass may count, on ordinary markup, for what the tree builder
/// holds at most (its open elements and active formatting elements).
///
/// The pass counts each formatting element three times (itself, the clone the
/// tree builder may make of it, and the element an adoption agency may put
/// between a block and its children), and each formatting element a tag closed
/// while the tree builder may keep it in its list three times as well (up to
/// three alike after each marker). The tree builder holds at least one handle
/// on each of these (the element open, or in the list), and four of its own
/// (the document, its root, the context element and the template contents,
/// none counted by the pass), so on markup the model follows exactly the pass
/// counts at most three times what the tree builder holds. Anything past that
/// is an entry the model kept where the tree builder certainly closed it: a
/// missing rule, which this catches.
fn slack(held: usize) -> usize {
    3 * held
}

/// The same against the depth of the tree, which can be lower than what the
/// tree builder holds (elements left in its list, siblings it closed): four a
/// level, plus eight for the elements of the tree builder's own and the
/// formatting elements that sit beside the deepest path rather than on it.
/// (The most seen, over 900,000 generated posts, is four a level plus four.)
fn depth_slack(depth: usize) -> usize {
    4 * depth + 8
}

#[test]
fn ordinary_posts_are_counted_closely() {
    let mut r = Rng(setting("BOUND_FUZZ_SEED", 0x0dd5_eed5_0ff0_0d00).max(1));
    let cases = setting("BOUND_FUZZ_CASES", 3_000) / 3;
    let (mut within, mut worst) = (0, (0, 0));
    for _ in 0..cases {
        let mut html = String::new();
        for _ in 0..1 + r.below(150) {
            block(&mut r, &mut html, 0);
        }
        let Some(cost) = peak_cost(&html) else {
            continue;
        };
        within += 1;
        let (doc, held) = parse_counted(&html);
        let deep = depth(&doc);
        assert!(cost <= slack(held), "counted {cost}, held {held}: {html:?}");
        assert!(
            cost <= depth_slack(deep),
            "counted {cost}, depth {deep}: {html:?}"
        );
        if cost * worst.1 > worst.0 * held {
            worst = (cost, held);
        }
    }
    // Nearly every post is parsed into a tree.
    assert!(within * 10 > cases * 9, "{within} of {cases}");
    eprintln!("worst: counted {}, held {}", worst.0, worst.1);
}
