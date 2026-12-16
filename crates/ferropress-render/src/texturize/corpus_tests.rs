//! The texturize corpus: sentences written for these tests, each with what WordPress's
//! `wptexturize` shows for it. Each expected output was checked against WordPress's
//! own function (run locally on the same input), with its entities written here as
//! the characters they stand for. The one row that differs from WordPress on purpose
//! is the `<samp>` one: WordPress curls sample output, Ferropress leaves it as typed
//! (see the module docs).
//!
//! Some rows show WordPress's oddities, kept so a moved site looks as it did: the
//! quote after a closing tag in `'<em>x</em>'` opens again, since WordPress curls the
//! text between tags without looking past them; `5'10"` reads as an abbreviated year
//! (`’10”`) where `5' 10"` gets primes; `'Twas` (capitalised) is not in WordPress's
//! word list, so its quote opens.

use super::texturize_html;

/// `(as typed, as shown)`.
const CORPUS: &[(&str, &str)] = &[
    ("\"Hello,\" she said.", "\u{201c}Hello,\u{201d} she said."),
    (
        "'Single quoted,' he replied.",
        "\u{2018}Single quoted,\u{2019} he replied.",
    ),
    (
        "He said, \"It's fine.\"",
        "He said, \u{201c}It\u{2019}s fine.\u{201d}",
    ),
    (
        "don't, won't, can't, it's, o'clock",
        "don\u{2019}t, won\u{2019}t, can\u{2019}t, it\u{2019}s, o\u{2019}clock",
    ),
    (
        "The '90s were loud; the '80s louder.",
        "The \u{2019}90s were loud; the \u{2019}80s louder.",
    ),
    ("rock 'n' roll", "rock \u{2018}n\u{2019} roll"),
    ("He is 5'10\" tall.", "He is 5\u{2019}10\u{201d} tall."),
    ("He is 5' 10\" tall.", "He is 5\u{2032} 10\u{2033} tall."),
    (
        "A 6' fence and a 12\" ruler.",
        "A 6\u{2032} fence and a 12\u{2033} ruler.",
    ),
    (
        "Pages 10--20, and a pause -- like this --- or this.",
        "Pages 10\u{2013}20, and a pause \u{2014} like this \u{2014} or this.",
    ),
    (
        "a - b and a-b and xn--bcher-kva.example",
        "a \u{2013} b and a-b and xn--bcher-kva.example",
    ),
    ("Wait for it...", "Wait for it\u{2026}"),
    (
        "Acme (tm) and Acme(tm) and (c) and (r)",
        "Acme \u{2122} and Acme(tm) and (c) and (r)",
    ),
    (
        "A 1920x1080 screen, a 2x4 board, 0x9999, 10x10px, 3x",
        "A 1920\u{d7}1080 screen, a 2\u{d7}4 board, 0x9999, 10x10px, 3x",
    ),
    ("``Old style'' quotes", "\u{201c}Old style\u{201d} quotes"),
    (
        "'tis the season, 'til then, 'cause I said, rock 'em",
        "\u{2019}tis the season, \u{2019}til then, \u{2019}cause I said, rock \u{2019}em",
    ),
    (
        "'99' and '99\" and '99% and '999 and '99.5 and '99s",
        "\u{2019}99\u{2019} and \u{2019}99\u{201d} and \u{2018}99% and \u{2018}999 and \u{2018}99.5 and \u{2019}99s",
    ),
    (
        "'0.42' and \"42\" and \"3.14\"",
        "\u{2018}0.42\u{2019} and \u{201c}42\u{201d} and \u{201c}3.14\u{201d}",
    ),
    (
        "\"Nested 'quotes' work,\" she said.",
        "\u{201c}Nested \u{2018}quotes\u{2019} work,\u{201d} she said.",
    ),
    (
        "(\"parenthetical\") [\"bracketed\"] {'braced'}",
        "(\u{201c}parenthetical\u{201d}) [\u{201c}bracketed\u{201d}] {\u{2018}braced\u{2019}}",
    ),
    (
        "<p>\"<em>Emphasis</em>\" here</p>",
        "<p>\u{201c}<em>Emphasis</em>\u{201d} here</p>",
    ),
    (
        "<p>Code: <code>\"x\" -- 'y'</code> and \"z\"</p>",
        "<p>Code: <code>\"x\" -- 'y'</code> and \u{201c}z\u{201d}</p>",
    ),
    (
        "<pre>\"keep\" -- this\n'too'</pre> \"curl\"",
        "<pre>\"keep\" -- this\n'too'</pre> \u{201c}curl\u{201d}",
    ),
    (
        "<kbd>Ctrl--C</kbd> <samp>\"out\"</samp> <tt>'tt'</tt>",
        "<kbd>Ctrl--C</kbd> <samp>\"out\"</samp> <tt>'tt'</tt>",
    ),
    (
        "<script>var a = \"b\"; // 'c'</script> \"d\"",
        "<script>var a = \"b\"; // 'c'</script> \u{201c}d\u{201d}",
    ),
    (
        "<style>a::after{content:\"--\"}</style> 'e'",
        "<style>a::after{content:\"--\"}</style> \u{2018}e\u{2019}",
    ),
    (
        "<a href=\"http://example.com/a--b?x='y'\" title=\"'t'\">\"link\" text</a>",
        "<a href=\"http://example.com/a--b?x='y'\" title=\"'t'\">\u{201c}link\u{201d} text</a>",
    ),
    (
        "<!-- \"comment\" -- 'here' --> \"after\"",
        "<!-- \"comment\" -- 'here' --> \u{201c}after\u{201d}",
    ),
    (
        "a &lt;'tag'&gt; and &nbsp;'nbsp' and 'quote'&nbsp;x",
        "a &lt;\u{2018}tag\u{2019}&gt; and &nbsp;\u{2018}nbsp\u{2019} and \u{2018}quote\u{2019}&nbsp;x",
    ),
    (
        "Ain't nothin' but a hound dog",
        "Ain\u{2019}t nothin\u{2019} but a hound dog",
    ),
    ("\"Quote at end\"", "\u{201c}Quote at end\u{201d}"),
    ("The 'quoted' phrase.", "The \u{2018}quoted\u{2019} phrase."),
    (
        "It's the dog's bone; the dogs' bones.",
        "It\u{2019}s the dog\u{2019}s bone; the dogs\u{2019} bones.",
    ),
    (
        "He said \"5\" and she said \"10.\"",
        "He said \u{201c}5\u{201d} and she said \u{201c}10.\u{201d}",
    ),
    (
        "Height: 6'2\". Width: 3' 4\".",
        "Height: 6\u{2019}2\u{2033}. Width: 3\u{2032} 4\u{2033}.",
    ),
    (
        "\"I'm 5'10\",\" he said.",
        "\u{201c}I\u{2019}m 5\u{2019}10\u{201d},\u{201d} he said.",
    ),
    ("a '<em>x</em>' b", "a \u{2018}<em>x</em>\u{2018} b"),
    ("x--y -- z---w", "x\u{2013}y \u{2014} z\u{2014}w"),
    (
        "<p>One</p>\n<p>\"Two\"</p>",
        "<p>One</p>\n<p>\u{201c}Two\u{201d}</p>",
    ),
    (
        "1,000x2,000 and 1.5x2.5",
        "1,000\u{d7}2,000 and 1.5\u{d7}2.5",
    ),
    (
        "'Twas brillig; 'Tis true",
        "\u{2018}Twas brillig; \u{2018}Tis true",
    ),
    (
        "Mr. O'Brien's \"great\" idea.",
        "Mr. O\u{2019}Brien\u{2019}s \u{201c}great\u{201d} idea.",
    ),
    (
        "The answer -- \"no\" -- was final.",
        "The answer \u{2014} \u{201c}no\u{201d} \u{2014} was final.",
    ),
    ("\"Hello\" -she said", "\u{201c}Hello\u{201d} -she said"),
    ("'", "\u{2018}"),
    ("\"", "\u{201c}"),
    ("--", "\u{2014}"),
    ("-", "\u{2013}"),
    ("<pre>\"unclosed", "<pre>\"unclosed"),
    (
        "<code class=\"lang\">\"x\"</code>\"y\"",
        "<code class=\"lang\">\"x\"</code>\u{201c}y\u{201d}",
    ),
    (
        "<pre><code>\"a\"</code>\"b\"</pre>\"c\"",
        "<pre><code>\"a\"</code>\"b\"</pre>\u{201c}c\u{201d}",
    ),
    (
        "<pre>a</code>\"b\"</pre>\"c\"",
        "<pre>a</code>\"b\"</pre>\u{201c}c\u{201d}",
    ),
    (
        "text with 'single' and \"double\" and 'unmatched",
        "text with \u{2018}single\u{2019} and \u{201c}double\u{201d} and \u{2018}unmatched",
    ),
    (
        "The \"best\" 5\" pizza",
        "The \u{201c}best\u{201d} 5\u{2033} pizza",
    ),
    (
        "He said 'It's 5'' and left",
        "He said \u{2018}It\u{2019}s 5\u{201d} and left",
    ),
    ("the 80's", "the 80\u{2019}s"),
    (
        "In '85, we had 99 'luftballons'",
        "In \u{2019}85, we had 99 \u{2018}luftballons\u{2019}",
    ),
    (
        "\"Don't\" - she said - \"go.\"",
        "\u{201c}Don\u{2019}t\u{201d} \u{2013} she said \u{2013} \u{201c}go.\u{201d}",
    ),
];

#[test]
fn corpus_matches_wordpress() {
    let mut wrong = Vec::new();
    for (typed, shown) in CORPUS {
        let got = texturize_html(typed);
        if got != *shown {
            wrong.push(format!("{typed:?}\n  want {shown:?}\n  got  {got:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} rows differ:\n{}",
        wrong.len(),
        CORPUS.len(),
        wrong.join("\n")
    );
}

/// Curling what is already curled changes nothing: every rule looks for a straight
/// character, and the ones it puts in are never straight.
#[test]
fn curled_text_stays_as_it_is() {
    for (_, shown) in CORPUS {
        assert_eq!(texturize_html(shown), *shown, "curled twice: {shown:?}");
    }
}
