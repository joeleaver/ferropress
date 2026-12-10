//! Markup found in review to break earlier models of the tree builder, kept so
//! that none breaks this one: each is within the limit with what the tree
//! builder holds counted after every token, or over it with its text kept.

use super::*;

/// One unit repeated, then `m_end_`: bounded, or kept as text with the marker.
fn check_repeated(unit: &str, times: usize) {
    let html = unit.repeat(times) + "m_end_";
    check(&html, &["m_end_".to_owned()]);
}

#[test]
fn units_found_in_review_are_bounded() {
    for unit in [
        // Formatting elements closed out of order, reopened, adopted.
        "<b><i></b></i>x",
        "<a><a>x",
        "<a href=1>x<a href=2>y",
        "<p><a>x<p><a>y",
        "<p><b id=1>x<p><b id=2>x<p><b id=3>x<p><b id=4>x<p><b id=5>x",
        "<div><b>x</div>",
        "<li><b>x<li><i>y",
        "<p><b>x</p><p></b>y",
        "<b><p>x</b>y",
        "<b><div>x</b>y</div>",
        "<a><div>x<a>y</div>",
        "<p><b><i><u>x</p>",
        "<h2><b>x<h3>y",
        "<nobr>x<nobr>y",
        "<p><nobr>x</p>",
        "<button><p><b>x</button>",
        "<p><button><b>x</button>y",
        // Markers: cells, captions, objects, templates.
        "<td><b>x<td><i>y",
        "<p><b>x<table><td>y</table>",
        "<object><b>x</object>",
        "<p><object><b>x</p>",
        "<marquee><b></marquee>x",
        "<template><b>x</template>",
        "<table><b>x<tr><td>y</table>",
        "<caption><b>x</caption>",
        "<table><caption><b>x<td>y</table>",
        "<p><table>x",
        "<p><b><table>x</table>y",
        "<object><p><b>x</object>y",
        "<td><p><b>x</td>y",
        "<applet><b>x</p>y",
        // The form element pointer, select, foreign content.
        "<form><p><b>x<form>y",
        "<form><template><form>x</template><p><b>y<form>z",
        "<p><select><b>x",
        "<svg><b>x</svg>",
        "<p><svg><p>x",
    ] {
        for times in [10, 100, 1_000, 5_000] {
            check_repeated(unit, times);
        }
    }
}

#[test]
fn prefixed_units_found_in_review_are_bounded() {
    for (pre, unit) in [
        ("", "<p><b><i><u><s></p>x"),
        ("", "<b id=1><i id=2><u id=3></p><p>x"),
        ("<div>", "<a>x<div>y</a>"),
        ("<a><div>", "k<a>z"),
        ("<b><div>", "k</b>"),
        ("<b>", "<div>k</b>"),
        ("<table>", "<b>x<tr><td>"),
        ("<table>", "x<b>y</table><table>"),
        ("", "<table><b>x"),
        ("<svg>", "<g><foreignObject><p>x</foreignObject></g>"),
        ("", "<math><mi><b>x</math>"),
        ("", "<select><option>x<b>"),
        ("", "<object><b></object>x"),
        ("", "<marquee><b>x</marquee>"),
        ("", "<button>x<button>y"),
        ("", "</b></i></div></p>x"),
        ("<div>", "x<b>y</div><div>"),
        ("<b><i><u><s><em><strong><code><tt>", "<p>x</p>"),
        ("<b><i><u><s><em><strong><code><tt><div>", "k</tt>"),
        ("<b>", "<div>x<b>y</b></div>"),
        ("", "<frameset>x"),
        ("", "<dd>x<dt>y"),
        ("", "<form>x<form>"),
        ("<form>", "<div>x</form>"),
        ("", "<ruby>x<rb>y<rt>z"),
        ("<table>", "<caption><b>x</caption>"),
        ("<table>", "<td><b>x</td>"),
        ("<p>", "<b>x<p>"),
        ("<div><b>", "<p>x</p>"),
    ] {
        for times in [10, 1_000] {
            check(
                &format!("{pre}{}m_end_", unit.repeat(times)),
                &["m_end_".to_owned()],
            );
        }
    }
}

#[test]
fn this_rounds_hostile_markup_is_bounded() {
    // A ghost per paragraph, hidden from `</b>` by the cell's marker.
    for n in [200, 5_000] {
        let units: String = (0..n)
            .map(|k| format!("<p><b id={k}>x</p><table><hr><td></b></td></table>"))
            .collect();
        check(&format!("<dd>{units}m_end_"), &["m_end_".to_owned()]);
    }
    check_repeated("<b><nobr><a href=2><table><caption><p>", 100);
    check_repeated("<b><nobr><a href=2><table><caption><p>", 38);
    check(
        &("<dd>".to_owned() + &"<table><hr><td><p><a>".repeat(100) + "m_end_"),
        &["m_end_".to_owned()],
    );
}

/// Tags the focused fuzz below builds its units from: formatting elements
/// alike and not, the tags that close them, markers, tables, forms.
const VOCABULARY: &[&str] = &[
    "<b>",
    "<b id=1>",
    "<b id=2>",
    "<b class=c>",
    "<b id=3>",
    "</b>",
    "<i>",
    "</i>",
    "<i id=1>",
    "<a href=1>",
    "<a href=2>",
    "<a>",
    "</a>",
    "<nobr>",
    "<nobr id=1>",
    "</nobr>",
    "<font>",
    "<font color=r>",
    "</font>",
    "<em>",
    "</em>",
    "<u>",
    "</u>",
    "<p>",
    "</p>",
    "<div>",
    "</div>",
    "<li>",
    "</li>",
    "<ul>",
    "</ul>",
    "<h2>",
    "<h3>",
    "</h2>",
    "</h3>",
    "<dd>",
    "<dt>",
    "</dd>",
    "<blockquote>",
    "</blockquote>",
    "<address>",
    "<button>",
    "</button>",
    "<object>",
    "</object>",
    "<applet>",
    "</applet>",
    "<marquee>",
    "</marquee>",
    "<td>",
    "</td>",
    "<th>",
    "<caption>",
    "</caption>",
    "<template>",
    "</template>",
    "<table>",
    "</table>",
    "<tr>",
    "</tr>",
    "<tbody>",
    "</tbody>",
    "<col>",
    "<colgroup>",
    "<form>",
    "</form>",
    "<select>",
    "</select>",
    "<option>",
    "<br>",
    "</br>",
    "<span>",
    "</span>",
    "<hr>",
    "<svg>",
    "</svg>",
    "<math>",
    "<mi>",
    "<foreignObject>",
    "x",
    "x",
    "x",
    "x",
    "<img>",
    "<input>",
    "<input type=hidden>",
    "<pre>",
    "<center>",
    "</center>",
    "<section>",
    "</section>",
    "</body>",
];

/// `</col>` in a column group is ignored, so the colgroup stays open (it was
/// counted closed, one fewer than the tree builder held).
#[test]
fn an_end_tag_a_column_group_ignores_closes_nothing() {
    for html in [
        "<table><col></col>x",
        "<table><colgroup></col>x",
        "<table><colgroup><col></col></col><col>x</table>",
    ] {
        check(html, &[]);
    }
}

/// Short units of [`VOCABULARY`], after a short prefix, repeated a few times
/// to some thousand: what one unit leaves behind builds up with each repeat.
#[test]
fn repeated_units_of_tag_soup_are_bounded() {
    let mut r = Rng(setting("BOUND_FUZZ_SEED", 0x1234_5678_9abc).max(1));
    let cases = setting("BOUND_FUZZ_CASES", 3_000) / 10;
    let vocabulary = with_end_tags(VOCABULARY);
    let unit = |r: &mut Rng, n: usize| -> String {
        (0..n)
            .map(|_| vocabulary[r.below(vocabulary.len())].as_str())
            .collect()
    };
    for _ in 0..cases {
        let n = 1 + r.below(12);
        let body = unit(&mut r, n);
        let n = r.below(6);
        let pre = unit(&mut r, n);
        let times = [3, 40, 300, 1_200][r.below(4)];
        check(
            &format!("{pre}{}m_end_", body.repeat(times)),
            &["m_end_".to_owned()],
        );
    }
}
