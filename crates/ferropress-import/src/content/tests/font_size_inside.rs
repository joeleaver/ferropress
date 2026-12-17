//! A font size in the attributes of a block inside one that is converted from the HTML it
//! saved: that HTML is read exactly as WordPress saved it, so the page is the one the same
//! body makes without the size, and the size is reported.

use super::font_size::{THEME, dropped, sized};
use super::*;

/// What a block the importer doesn't know saved, `~` where the block inside it stands.
const PARENTS: &[&str] = &[
    "~",
    "<div>~</div>",
    "<div>W8 ~ W9</div>",
    "<p>W8 ~ W9</p>",
    "<p>W8 <b>~</b> W9</p>",
    "<p>W8 <a href=\"/x\">~</a></p>",
    "<h2>W8 ~</h2>",
    "<ul>~</ul>",
    "<ul><li>W8</li>~</ul>",
    "<ol><li>W8 ~</li></ol>",
    "<ul><li>W8<ul>~</ul></li></ul>",
    "<table>~</table>",
    "<table><tbody>~</tbody></table>",
    "<table><tr>~<td>W9</td></tr></table>",
    "<table><tr><td>~</td><td>W9</td></tr></table>",
    "<figure>~</figure>",
    "<figure><img class=\"wp-image-20\">~</figure>",
    "<figure><img class=\"wp-image-20\"><figcaption>~</figcaption></figure>",
    "<figure class=\"wp-block-gallery\">~</figure>",
    "<details>~</details>",
    "<details><summary>~</summary><p>W9</p></details>",
    "<dl>~</dl>",
    "<dl><dt>~</dt><dd>W9</dd></dl>",
    "<blockquote>~</blockquote>",
    "<blockquote><p>W8</p><cite>~</cite></blockquote>",
    "<pre>~</pre>",
    "<pre class=\"wp-block-verse\">~</pre>",
    "<div class=\"wp-block-buttons\"><div class=\"wp-block-button\">~</div></div>",
    "<a class=\"wp-block-button__link\" href=\"/go\">~</a>",
    "<div class=\"has-small-font-size\">~<p>W9</p></div>",
];

/// What the block inside saved. One that shows text has a `W` in it.
const INNERS: &[&str] = &[
    "",
    "\n",
    "<p></p>",
    "<hr>",
    "<!-- note -->",
    "<img class=\"wp-image-20\">",
    "<script>no()</script>",
    "W1",
    " W1 words ",
    "<p>W1</p>",
    "\n<p>W1</p>\n",
    "<p>W1</p><p>W2</p>",
    "<h2>W1</h2><p>W2</p>",
    "<span>W1</span>",
    "<b>W1</b> W2",
    "<div><p>W1</p></div>",
    "<!-- note --><div>W1</div>",
    "<li>W1</li>",
    "<li>W1</li><li>W2</li>",
    "<ul><li>W1</li></ul>",
    "<tr><td>W1</td></tr>",
    "<tr><td><p>W1</p></td></tr>",
    "<td>W1</td>",
    "<td>W1</td><td>W2</td>",
    "<tbody><tr><td>W1</td></tr></tbody>",
    "<caption>W1</caption>",
    "<table><tr><td>W1</td></tr></table>",
    "<img class=\"wp-image-20\"><figcaption>W1</figcaption>",
    "<figure><img src=\"https://other.example/x.png\"><figcaption>W1</figcaption></figure>",
    "<summary>W1</summary><p>W2</p>",
    "<dt>W1</dt><dd>W2</dd>",
    "<p>W1</p><cite>W2</cite>",
    "<blockquote>W1</blockquote>",
    "<a class=\"wp-block-button__link\" href=\"/go\">W1</a>",
    "</div>W1",
    "</p>W1",
    "<div>W1",
    "<b>W1",
    "[caption]<img class=\"wp-image-20\"> W1[/caption]",
    "<my-card>W1</my-card>",
];

/// `parent` around a block that saved `inner`, with `attrs`; `nested`: in a block of its own
/// in there.
fn body(parent: &str, inner: &str, attrs: &str, nested: bool) -> String {
    let mut block = format!("<!-- wp:acme/in {attrs}-->{inner}<!-- /wp:acme/in -->");
    if nested {
        block = format!("<!-- wp:acme/mid -->{block}<!-- /wp:acme/mid -->");
    }
    let saved = parent.replace('~', &block);
    format!("<!-- wp:acme/out -->{saved}<!-- /wp:acme/out -->")
}

/// A body's blocks but for their ids, and what was reported but font sizes.
fn page(c: &Converted) -> (String, Vec<String>) {
    fn unnamed(blocks: &mut [Block]) {
        for b in blocks {
            b.uid.clear();
            unnamed(&mut b.children);
        }
    }
    let mut blocks = c.tree.blocks.clone();
    unnamed(&mut blocks);
    let other = c.issues.iter().filter(|i| i.code != "font_size_dropped");
    (
        format!("{blocks:#?}"),
        other.map(|i| format!("{i:?}")).collect(),
    )
}

/// The page `inner` makes in `parent` is the same with the size and without, and the size is
/// reported if `shown`.
fn check(fx: &Fixture, parent: &str, inner: &str, nested: bool, attrs: &str, shown: bool) {
    let plain = fx.convert_styled(&body(parent, inner, "", nested), 1, &THEME);
    let html = body(parent, inner, &format!("{attrs} "), nested);
    let out = fx.convert_styled(&html, 1, &THEME);
    assert_eq!(page(&out), page(&plain), "{html}");
    assert!(dropped(&plain).len() <= 1, "{html}");
    let more = dropped(&out).len() - dropped(&plain).len();
    assert_eq!(more, usize::from(shown), "{html}: {:?}", dropped(&out));
}

#[test]
fn a_size_on_a_block_inside_another_changes_nothing_and_is_reported_if_it_shows_text() {
    let fx = Fixture::new();
    for parent in PARENTS {
        for inner in INNERS {
            for nested in [false, true] {
                for attrs in ["{\"fontSize\":\"large\"}", "{\"customFontSize\":9}"] {
                    check(&fx, parent, inner, nested, attrs, inner.contains('W'));
                }
            }
        }
    }
}

#[test]
fn a_block_inside_a_paragraph_does_not_split_it() {
    let fx = Fixture::new();
    for outer in ["paragraph", "acme/out"] {
        let by = format!(
            "<!-- wp:{outer} --><p>By <!-- wp:post-author-name {{\"fontSize\":\"small\"}} /--> today</p><!-- /wp:{outer} -->"
        );
        let out = fx.convert_styled(&by, 1, &THEME);
        assert_eq!(
            sized(&out.tree.blocks),
            [("By today".to_owned(), None)],
            "{by}"
        );
        assert!(dropped(&out).is_empty(), "{by}: {:?}", out.issues);

        let words = format!(
            "<!-- wp:{outer} --><p>By <!-- wp:acme/in {{\"fontSize\":\"large\"}} -->W1<!-- /wp:acme/in --> today</p><!-- /wp:{outer} -->"
        );
        let out = fx.convert_styled(&words, 1, &THEME);
        assert_eq!(
            sized(&out.tree.blocks),
            [("By W1 today".to_owned(), None)],
            "{words}"
        );
        let lost = dropped(&out);
        assert!(
            lost.len() == 1 && lost[0].contains("\"large\"") && lost[0].contains("inside another"),
            "{words}: {lost:?}"
        );
    }
}

#[test]
fn a_size_the_saved_markup_has_too_is_kept_from_there() {
    let fx = Fixture::new();
    let at = |inner: &str| {
        let html = body("<div>~</div>", inner, "{\"fontSize\":\"large\"} ", false);
        fx.convert_styled(&html, 1, &THEME)
    };
    let out = at("<p class=\"has-large-font-size\">W1</p>");
    assert_eq!(sized(&out.tree.blocks), [("W1".to_owned(), Some("large"))]);
    assert!(dropped(&out).is_empty(), "{:?}", out.issues);
    // Only some of its text, or at another size: the attribute's size is not all there.
    for inner in [
        "<p class=\"has-large-font-size\">W1</p><p>W2</p>",
        "<p class=\"has-small-font-size\">W1</p>",
    ] {
        let out = at(inner);
        let lost = dropped(&out);
        assert!(
            lost.len() == 1 && lost[0].contains("\"large\""),
            "{inner}: {lost:?}"
        );
    }
    // Kept nowhere by the markup's own account: reported once for that, not twice.
    let out = at("<blockquote class=\"has-large-font-size\">W1</blockquote>");
    let lost = dropped(&out);
    assert!(
        lost.len() == 1 && lost[0].contains("on other text"),
        "{lost:?}"
    );
}

#[test]
fn a_size_inside_markup_too_deep_to_read_is_reported() {
    let fx = Fixture::new();
    let deep = |text: &str| format!("{}{text}{}", "<div>".repeat(400), "</div>".repeat(400));
    for (inner, reports) in [(deep("W1"), 1), (deep(""), 0)] {
        for (open, close) in [
            ("<!-- wp:acme/out -->", "<!-- /wp:acme/out -->"),
            ("<!-- wp:buttons -->", "<!-- /wp:buttons -->"),
            ("<!-- wp:gallery -->", "<!-- /wp:gallery -->"),
        ] {
            let html = format!(
                "{open}<!-- wp:acme/in {{\"fontSize\":\"large\"}} -->{inner}<!-- /wp:acme/in -->{close}"
            );
            let out = fx.convert_styled(&html, 1, &THEME);
            assert_eq!(dropped(&out).len(), reports, "{open}: {:?}", out.issues);
        }
    }
}

#[test]
fn every_block_read_whole_reports_the_sizes_inside_it() {
    let fx = Fixture::new();
    let image = "<figure><img class=\"wp-image-20\"><figcaption>~</figcaption></figure>";
    let button = "<div class=\"wp-block-button\"><a class=\"wp-block-button__link\" href=\"/go\">~</a></div>";
    for (name, saved) in [
        ("html", "<p>~</p>"),
        ("freeform", "<p>~</p>"),
        ("shortcode", "~"),
        ("heading", "<h2>~</h2>"),
        ("list", "<ul><li>~</li></ul>"),
        ("image", image),
        (
            "video",
            "<figure><video src=\"https://old.example/a.mp4\"></video><figcaption>~</figcaption></figure>",
        ),
        (
            "audio",
            "<figure><audio src=\"https://old.example/a.mp3\"></audio><figcaption>~</figcaption></figure>",
        ),
        (
            "embed",
            "<figure><div class=\"wp-block-embed__wrapper\">https://youtu.be/abc</div><figcaption>~</figcaption></figure>",
        ),
        ("button", button),
    ] {
        let at = |attrs: &str| {
            let inner = format!("<!-- wp:acme/in {attrs}-->W1<!-- /wp:acme/in -->");
            let block = saved.replace('~', &inner);
            let block = format!("<!-- wp:{name} -->{block}<!-- /wp:{name} -->");
            // A button is converted by the group it is in.
            let html = match name {
                "button" => format!("<!-- wp:buttons --><div>{block}</div><!-- /wp:buttons -->"),
                _ => block,
            };
            fx.convert_styled(&html, 1, &THEME)
        };
        let (plain, out) = (at(""), at("{\"fontSize\":\"large\"} "));
        assert_eq!(page(&out), page(&plain), "{name}");
        assert!(dropped(&plain).is_empty(), "{name}");
        assert_eq!(dropped(&out).len(), 1, "{name}: {:?}", out.issues);
    }
}
