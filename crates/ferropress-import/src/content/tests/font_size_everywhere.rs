//! A font size at every place a body can have one. Each template marks the places with `@`
//! (in a tag, or as the attributes of a block's comment); sizes are put at one place, then at
//! every two, and what the converter kept and reported is compared with what a browser would
//! have shown, read from the template's own markup: every word under a size wears it or the
//! size is reported, no size is reported for nothing, and nothing but the sizes changes.
//!
//! One place is different: the attributes of a block inside a block that is converted from
//! its saved HTML. A size there is never worn. It is reported unless the block's own markup
//! puts every word it shows under the same size.

use std::collections::{BTreeMap, BTreeSet};

use scraper::{ElementRef, Html};

use super::font_size::{THEME, dropped, sized};
use super::*;

/// Bodies with a place for a size at every `@`. The words (`W1`, `W2`…) are the text to
/// account for.
const BODIES: &[&str] = &[
    // Paragraphs, headings, containers and inline elements.
    "<div@><p@>W1 <span@>W2</span> <a href=\"/x\"@>W3 <b@>W4</b></a></p><h3@>W5 <em@>W6</em></h3></div><p>W7</p>",
    "<section@>W1 <div@>W2</div> <span@>W3</span> W4</section>",
    "<div@><h2@><span@>W1</span></h2></div><p@>W2</p>",
    "<p@>W1<br@>W2 <img@ src=\"https://t.example/p.gif\" width=\"1\" height=\"1\"> W3</p>",
    "W1 <span@>W2</span> <script@>no()</script> W3 <button@>No</button>\n\nW4 <i@>W5\n\nW6</i> W7",
    "<center@>W1<hr@>W2</center><foo@>W3</foo>",
    "<div@></div><p@> </p><p@>&nbsp;</p><div@><script>no()</script></div>",
    // Lists, quotes, code.
    "<ul@><li@>W1<ol@><li@>W2</li></ol></li><li@><p@>W3</p></li><li@><h4@>W4</h4></li><ul@><li>W5</li></ul></ul>",
    "<div@><blockquote@><p@>W1</p><h3@>W2</h3><cite@>W3</cite></blockquote><p>W4</p></div>",
    "<div@><pre@><code@>W1</code></pre><pre class=\"wp-block-verse\"@>W2 <i@>W3</i></pre></div>",
    "<dl@><dt@>W1</dt><dd@>W2<p@>W3</p></dd></dl><details@><summary@>W4</summary><p@>W5</p></details>",
    // Text in a figure that its picture doesn't keep.
    "<figure@>[code]W1[/code]<img class=\"wp-image-20\"><figcaption@>W2</figcaption></figure>",
    "<figure@><span@>[caption]<img class=\"wp-image-20\">W1[/caption]</span>[audio src=\"https://old.example/a.mp3\"]<img class=\"wp-image-20\"></figure>",
    // Tables.
    "<div@><table@><caption@>W1</caption><thead@><tr@><th@>W2</th></tr></thead><tbody@><tr@><td@>W3 <b@>W4</b></td><td@>W5</td></tr></tbody></table></div>",
    // Pictures: held, and not held (a link and the caption as a paragraph).
    "<div@><figure@><img class=\"wp-image-20\"@><figcaption@>W1 <i@>W2</i></figcaption></figure></div>",
    "<div@><figure@><img@ src=\"https://other.example/x.png\"><figcaption@>W1 <i@>W2</i></figcaption></figure></div>",
    "<figure@><img src=\"https://t.example/p.gif\" width=\"1\" height=\"1\"><figcaption@>W1</figcaption></figure>",
    "<figure@><img src=\"https://other.example/x.png\"><figcaption@>W1<ul@><li@>W2</li></ul>W3</figcaption></figure>",
    "<figure class=\"gallery\"@><figure@><img class=\"wp-image-20\"><figcaption@>W1</figcaption></figure><figure@><img src=\"https://other.example/x.png\"><figcaption@>W2</figcaption></figure><figcaption@>W3</figcaption></figure>",
    "<figure@><table@><tr><td@>W1</td></tr></table><figcaption@>W2</figcaption></figure>",
    "<div@><figure class=\"wp-block-embed\"@><div class=\"wp-block-embed__wrapper\"@>https://youtu.be/abc</div><figcaption@>W1</figcaption></figure></div>",
    "<div@><video@ src=\"https://old.example/a.mp4\">No</video><iframe@ src=\"https://youtu.be/abc\"></iframe></div>",
    "<p@>https://youtu.be/W1</p>\n\n<div@>https://youtu.be/W2\n\nW3</div>",
    // Not an embed where WordPress makes none: the address is words.
    "<h3@>\n\nhttps://youtu.be/W1\n\n</h3><b@>\n\nhttps://youtu.be/W2\n\n</b>",
    // Buttons, with a link and without.
    "<div@><div class=\"wp-block-buttons\"@><div class=\"wp-block-button\"@><a class=\"wp-block-button__link\"@ href=\"/go\"><span@>W1</span></a></div><p@>W2</p></div></div>",
    "<div@><div class=\"wp-block-button\"@><a class=\"wp-block-button__link\"@><span@>W1</span></a></div></div>",
    "<div@><div class=\"wp-block-button\"@><p@>W1</p></div></div>",
    // Shortcodes.
    "<div@>[caption width=\"9\"]<img class=\"wp-image-20\"> W1 <i@>W2</i>[/caption]</div>",
    "<div@>[caption width=\"9\"]<img src=\"https://other.example/x.png\"> W1 <i@>W2</i>[/caption]</div>",
    "<div@>[caption width=\"9\"]<p@>W1</p><h3@>W2</h3>[/caption]</div>",
    "<div@>[caption width=\"9\"]<img class=\"wp-image-20\"><h3@>W1</h3> W2[/caption]</div>",
    "<div@><h3@>W1 [code]W2[/code]</h3><span@>[code]W3[/code]</span></div>",
    "<div@>[embed]https://youtu.be/abc[/embed][audio src=\"https://old.example/a.mp3\"][playlist ids=\"1\"]</div>",
    "<div@>[acme a=\"1\"]<p@>W1</p>[/acme]</div>",
    // Blocks.
    "<!-- wp:paragraph {@} --><p@>W1 <b@>W2</b></p><!-- /wp:paragraph -->",
    "<!-- wp:paragraph {@} --><p@>W1 [code]W2[/code]</p><!-- /wp:paragraph -->",
    "<!-- wp:list {@} --><ul@><!-- wp:list-item {@} --><li@>W1</li><!-- /wp:list-item --></ul><!-- /wp:list -->",
    "<!-- wp:quote {@} --><blockquote@><!-- wp:paragraph {@} --><p@>W1</p><!-- /wp:paragraph --><cite@>W2</cite></blockquote><!-- /wp:quote -->",
    "<!-- wp:code {@} --><pre@><code@>W1</code></pre><!-- /wp:code --><!-- wp:verse {@} --><pre class=\"wp-block-verse\"@>W2</pre><!-- /wp:verse -->",
    "<!-- wp:details {@} --><details@><summary@>W1</summary><!-- wp:paragraph {@} --><p@>W2</p><!-- /wp:paragraph --></details><!-- /wp:details -->",
    "<!-- wp:table {@} --><figure@><table@><tbody><tr><td@>W1</td></tr></tbody></table><figcaption@>W2</figcaption></figure><!-- /wp:table -->",
    "<!-- wp:group {@} --><div class=\"wp-block-group\"><!-- wp:paragraph {@} --><p@>W1</p><!-- /wp:paragraph --><!-- wp:image {\"id\":20} --><figure><img class=\"wp-image-20\"></figure><!-- /wp:image --></div><!-- /wp:group -->",
    "<!-- wp:group {@} --><div class=\"wp-block-group\"><!-- wp:image {\"id\":20} --><figure><img class=\"wp-image-20\"></figure><!-- /wp:image --></div><!-- /wp:group -->",
    "<!-- wp:group --><div class=\"wp-block-group\"@><!-- wp:paragraph {@} --><p@>W1</p><!-- /wp:paragraph --></div><!-- /wp:group -->",
    "<!-- wp:columns {@} --><div class=\"wp-block-columns\"><!-- wp:column {@} --><div class=\"wp-block-column\"><!-- wp:paragraph {@} --><p@>W1</p><!-- /wp:paragraph --></div><!-- /wp:column --><!-- wp:column {@} --><div class=\"wp-block-column\"><!-- wp:list {@} --><ul@><li@>W2</li></ul><!-- /wp:list --></div><!-- /wp:column --></div><!-- /wp:columns -->",
    "<!-- wp:columns {@} --><div class=\"wp-block-columns\"><!-- wp:column {@} --><div class=\"wp-block-column\"><!-- wp:paragraph {@} --><p>W1</p><!-- /wp:paragraph --></div><!-- /wp:column --><!-- wp:paragraph {@} --><p>W2</p><!-- /wp:paragraph --></div><!-- /wp:columns -->",
    "<!-- wp:media-text {@} --><div class=\"wp-block-media-text\"><figure><img class=\"wp-image-20\"></figure><div class=\"wp-block-media-text__content\"><!-- wp:paragraph {@} --><p@>W1</p><!-- /wp:paragraph --></div></div><!-- /wp:media-text -->",
    "<!-- wp:image {@} --><figure@><img class=\"wp-image-20\"><figcaption@>W1 <i@>W2</i></figcaption></figure><!-- /wp:image -->",
    "<!-- wp:image {@} --><figure@><img src=\"https://other.example/x.png\"><figcaption@>W1 <i@>W2</i></figcaption></figure><!-- /wp:image -->",
    "<!-- wp:gallery {@} --><figure class=\"wp-block-gallery\"><!-- wp:image {@} --><figure@><img src=\"https://other.example/x.png\"><figcaption@>W1</figcaption></figure><!-- /wp:image --><!-- wp:image {@} --><figure><img class=\"wp-image-20\"><figcaption@>W2</figcaption></figure><!-- /wp:image --><figcaption@>W3</figcaption></figure><!-- /wp:gallery -->",
    "<!-- wp:gallery {@} --><ul@><li@><figure><img class=\"wp-image-20\"><figcaption@>W1</figcaption></figure></li></ul><!-- /wp:gallery -->",
    "<!-- wp:video {@} --><figure@><video src=\"https://old.example/a.mp4\">No</video><figcaption@>W1 <i@>W2</i></figcaption></figure><!-- /wp:video -->",
    "<!-- wp:audio {@} --><figure@><audio src=\"https://old.example/a.mp3\"></audio><figcaption@>W1</figcaption></figure><!-- /wp:audio -->",
    "<!-- wp:embed {@} --><figure class=\"wp-block-embed\"@><div class=\"wp-block-embed__wrapper\"@>https://youtu.be/abc</div><figcaption@>W1 <i@>W2</i></figcaption></figure><!-- /wp:embed -->",
    "<!-- wp:embed {@} --><figure class=\"wp-block-embed\"@><div class=\"wp-block-embed__wrapper\"@>https://youtu.be/abc</div></figure><!-- /wp:embed -->",
    "<!-- wp:buttons {@} --><div class=\"wp-block-buttons\"><!-- wp:button {@} --><div class=\"wp-block-button\"@><a class=\"wp-block-button__link\"@ href=\"/go\"><span@>W1</span></a></div><!-- /wp:button --><!-- wp:button {@} --><div class=\"wp-block-button\"@><a class=\"wp-block-button__link\"@>W2</a></div><!-- /wp:button --></div><!-- /wp:buttons -->",
    "<!-- wp:acme/box {@} --><div@><!-- wp:paragraph {@} --><p@>W1</p><!-- /wp:paragraph --><h3@>W2</h3></div><!-- /wp:acme/box -->",
    // Blocks in a block that save no element of their own, or several, or a comment first.
    "<!-- wp:query --><div class=\"wp-block-query\"><!-- wp:post-template {@} -->\n<!-- wp:paragraph {@} --><p@>W1</p><!-- /wp:paragraph -->\n<!-- /wp:post-template --></div><!-- /wp:query -->",
    "<!-- wp:acme/box {@} --><div@><!-- wp:acme/in {@} --><h2@>W1</h2><p@>W2</p><!-- /wp:acme/in --></div><!-- /wp:acme/box -->",
    "<!-- wp:acme/box {@} --><div@><!-- wp:acme/in {@} -->W1 words<!-- /wp:acme/in --></div><!-- /wp:acme/box -->",
    "<!-- wp:quote --><blockquote@><!-- wp:acme/in {@} --><!-- note --><div@><p@>W1</p></div><!-- /wp:acme/in --></blockquote><!-- /wp:quote -->",
    "<!-- wp:list {@} --><ul@><!-- wp:acme/items {@} --><li@>W1</li><li@>W2</li><!-- /wp:acme/items --></ul><!-- /wp:list -->",
    // A builder's text.
    "[et_pb_section][et_pb_row][et_pb_column type=\"4_4\"][et_pb_text]<div@><p@>W1</p><h2@>W2 <i@>W3</i></h2></div>[/et_pb_text][et_pb_toggle title=\"x\"]<p@>W4</p>[/et_pb_toggle][/et_pb_column][/et_pb_row][/et_pb_section]",
];

/// A heading block, whose attributes size the heading itself. (Apart: for the rest, a
/// heading takes no size from around it.)
const HEADING: &str = "<!-- wp:heading {@} --><h2@>W1 <b@>W2</b></h2><!-- /wp:heading -->";

/// A size, as it is put on an element, in a block's attributes, and in a report.
struct Try {
    attr: &'static str,
    json: &'static str,
    reported: &'static str,
}

impl Try {
    /// Whether [`THEME`] declares it.
    fn declared(&self) -> bool {
        matches!(self.reported, "\"large\"" | "\"small\"")
    }
}

const LARGE: Try = Try {
    attr: " class=\"has-large-font-size\"",
    json: "\"fontSize\":\"large\"",
    reported: "\"large\"",
};
const TRIES: [Try; 4] = [
    LARGE,
    Try {
        attr: " class=\"has-small-font-size\"",
        json: "\"fontSize\":\"small\"",
        reported: "\"small\"",
    },
    Try {
        attr: " class=\"has-huge-font-size\"",
        json: "\"fontSize\":\"huge\"",
        reported: "\"huge\"",
    },
    Try {
        attr: " style=\"font-size:9px\"",
        // As old editors wrote it: a `style` on a button is reported as its look, too.
        json: "\"customFontSize\":9",
        reported: "9px",
    },
];

/// `body` with `sizes` at the places they name, as it is converted (`marked` false), or
/// with every block an element and each size in a `data-size` (its index in [`TRIES`]).
fn with_sizes(body: &str, sizes: &[(usize, usize)], marked: bool) -> String {
    let mut out = String::new();
    for (n, part) in body.split('@').enumerate() {
        if n > 0
            && let Some((_, t)) = sizes.iter().find(|(place, _)| *place == n - 1)
        {
            match (marked, out.ends_with('{')) {
                (true, _) => out.push_str(&format!(" data-size=\"{t}\"")),
                (false, true) => out.push_str(TRIES[*t].json),
                // Before the element's own class, if it has one, as one attribute.
                (false, false) => {
                    let open = out.rfind('<').unwrap();
                    let own = TRIES[*t].attr.strip_prefix(" class=\"");
                    match (own, out[open..].find("class=\"")) {
                        (Some(own), Some(at)) => out
                            .insert_str(open + at + 7, &format!("{} ", own.trim_end_matches('"'))),
                        _ => out.push_str(TRIES[*t].attr),
                    }
                }
            }
        }
        out.push_str(part);
    }
    if marked { as_elements(&out) } else { out }
}

/// Blocks whose inner blocks are converted one by one.
const ONE_BY_ONE: [&str; 6] = [
    "group",
    "columns",
    "column",
    "media-text",
    "gallery",
    "buttons",
];

/// `body` with each block's comments (`<!-- wp:x {…} -->` … `<!-- /wp:x -->`) an element
/// around what the block holds, a `data-size` among its attributes on that element (a
/// `data-inside`, if the block is inside one converted from its saved HTML).
fn as_elements(body: &str) -> String {
    let mut out = String::new();
    // Of each open block, whether what it holds is converted from its saved HTML.
    let mut whole: Vec<bool> = Vec::new();
    let mut rest = body;
    while let Some((before, after)) = rest.split_once("<!-- ") {
        let (comment, after) = after.split_once(" -->").unwrap();
        out.push_str(before);
        if comment.starts_with("/wp:") {
            out.push_str("</x-block>");
            whole.pop();
        } else if let Some(opener) = comment.strip_prefix("wp:") {
            let size = comment
                .find("data-size")
                .map_or("", |at| comment[at..].trim_end_matches('}'));
            let inside = whole.last() == Some(&true);
            let size = match inside {
                true => size.replace("data-size", "data-inside"),
                false => size.to_owned(),
            };
            out.push_str(&format!("<x-block {size}>"));
            let name = opener.split(' ').next().unwrap();
            whole.push(inside || !ONE_BY_ONE.contains(&name));
        }
        rest = after;
    }
    out + rest
}

/// A size written on an element: which, whether any word wears it, and what else is under it.
#[derive(Default)]
struct Under {
    size: usize,
    worn: bool,
    bare: bool,
    heading: bool,
}

/// The words (`W1`, `W2`…) in `text`, also where nothing is between them.
fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('W').map(|(at, _)| {
        let digits = text[at + 1..].find(|c: char| !c.is_ascii_digit());
        &text[at..digits.map_or(text.len(), |n| at + 1 + n)]
    })
}

/// What a report of a theme's size on an inner block says, and no other does.
const INSIDE: &str = "a block inside another one";

/// The sizes that a block inside one converted from its saved HTML gives words its own
/// markup doesn't put under the same size.
fn losses_inside(marked: &str) -> BTreeSet<(&'static str, bool)> {
    let doc = Html::parse_fragment(marked);
    let blocks = doc.root_element().descendent_elements();
    blocks
        .filter_map(|b| {
            let size = b.value().attr("data-inside")?;
            let said = |text: ego_tree::NodeRef<_>| {
                text.ancestors()
                    .take_while(|a| a.id() != b.id())
                    .filter_map(ElementRef::wrap)
                    .find_map(|el| el.value().attr("data-size"))
                    == Some(size)
            };
            let t = &TRIES[size.parse::<usize>().unwrap()];
            b.descendants()
                .filter(|n| n.value().as_text().is_some_and(|t| t.contains('W')))
                .any(|text| !said(text))
                .then_some((t.reported, t.declared()))
        })
        .collect()
}

/// The sizes a conversion that made `worn` of `marked` has to report, `embeds` the blocks
/// that show no words of their address. (With each, whether [`INSIDE`] is the reason.)
fn losses(
    marked: &str,
    worn: &BTreeMap<String, Option<String>>,
    embeds: &str,
) -> BTreeSet<(&'static str, bool)> {
    let doc = Html::parse_fragment(marked);
    let size_of = |el: ElementRef| el.value().attr("data-size").map(|t| t.parse().unwrap());
    let mut under: BTreeMap<_, Under> = BTreeMap::new();
    for text in doc.root_element().descendants() {
        let Some(words) = text.value().as_text() else {
            continue;
        };
        for word in words_of(words) {
            if !worn.contains_key(word) && words_of(embeds).any(|w| w == word) {
                continue;
            }
            let mut above = text.ancestors().filter_map(ElementRef::wrap);
            let mut heading = false;
            let source = above.by_ref().find(|el| {
                let sets = size_of(*el).is_some();
                heading |= !sets && matches!(el.value().name(), "h1" | "h2" | "h3" | "h4");
                sets
            });
            let Some(mut source) = source else {
                assert!(
                    !matches!(worn.get(word), Some(Some(_))),
                    "{word} in {marked}"
                );
                continue;
            };
            let size: usize = size_of(source).unwrap();
            // The same size set again inside itself is one.
            for el in above {
                match size_of(el) {
                    Some(s) if s == size => source = el,
                    Some(_) => break,
                    None => {}
                }
            }
            let u = under.entry(source.id()).or_default();
            u.size = size;
            let name = TRIES[size].reported.trim_matches('"');
            match worn.get(word) {
                Some(Some(w)) if w == name => u.worn = true,
                _ if heading => u.heading = true,
                _ => u.bare = true,
            }
        }
    }
    under
        .values()
        .filter(|u| u.bare || (u.heading && !u.worn))
        .map(|u| (TRIES[u.size].reported, false))
        .chain(losses_inside(marked))
        .collect()
}

/// The addresses `blocks` embed.
fn embedded(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Embed { url, .. } => format!("{url} "),
            _ => embedded(&b.children),
        })
        .collect()
}

/// The blocks without their ids and sizes, and everything reported but the sizes.
fn but_for_sizes(c: &Converted) -> (String, Vec<(&str, &str)>) {
    fn strip(blocks: &mut [Block]) {
        for b in blocks {
            b.uid.clear();
            if let BlockKind::Paragraph { font_size, .. } | BlockKind::Heading { font_size, .. } =
                &mut b.kind
            {
                *font_size = None;
            }
            strip(&mut b.children);
        }
    }
    let mut blocks = c.tree.blocks.clone();
    strip(&mut blocks);
    let issues = c
        .issues
        .iter()
        .filter(|i| i.code != "font_size_dropped")
        .map(|i| (i.code, i.message.as_str()))
        .collect();
    (format!("{blocks:#?}"), issues)
}

/// Convert `body` with `sizes`, and check every word under one of them.
fn check(fx: &Fixture, body: &str, sizes: &[(usize, usize)], plain: &Converted) {
    let html = with_sizes(body, sizes, false);
    let out = fx.convert_styled(&html, 1, &THEME);
    assert_eq!(but_for_sizes(&out), but_for_sizes(plain), "{html}");
    let mut worn = BTreeMap::new();
    for (text, size) in sized(&out.tree.blocks) {
        for word in words_of(&text) {
            worn.insert(word.to_owned(), size.map(str::to_owned));
        }
    }
    let got = dropped(&out);
    let reported: BTreeSet<(&str, bool)> = got
        .iter()
        .map(|m| {
            let size = TRIES
                .iter()
                .find(|t| m.contains(&format!("size {} was", t.reported)));
            (size.unwrap().reported, m.contains(INSIDE))
        })
        .collect();
    let want = losses(
        &with_sizes(body, sizes, true),
        &worn,
        &embedded(&out.tree.blocks),
    );
    assert_eq!(reported, want, "{html}\n{got:#?}\n{worn:#?}");
    assert_eq!(got.len(), want.len(), "{html}\n{got:#?}");
}

#[test]
fn a_size_anywhere_is_worn_or_reported_and_changes_nothing_else() {
    let fx = Fixture::new();
    for body in BODIES {
        let plain = fx.convert_styled(&with_sizes(body, &[], false), 1, &THEME);
        assert!(dropped(&plain).is_empty(), "{body}");
        let places = body.matches('@').count();
        for a in 0..places {
            for t in 0..TRIES.len() {
                check(&fx, body, &[(a, t)], &plain);
                for b in a + 1..places {
                    for u in 0..TRIES.len() {
                        check(&fx, body, &[(a, t), (b, u)], &plain);
                    }
                }
            }
        }
    }
}

#[test]
fn a_heading_wears_the_size_of_its_own_block() {
    let fx = Fixture::new();
    let at =
        |sizes: &[(usize, usize)]| fx.convert_styled(&with_sizes(HEADING, sizes, false), 1, &THEME);
    let out = at(&[(0, 0)]);
    assert_eq!(
        sized(&out.tree.blocks),
        [("W1 W2".to_owned(), Some("large"))]
    );
    assert!(out.issues.is_empty(), "{:?}", out.issues);
    // What the markup says wins, as on the page; words in it that differ are reported.
    let out = at(&[(0, 0), (1, 1)]);
    assert_eq!(
        sized(&out.tree.blocks),
        [("W1 W2".to_owned(), Some("small"))]
    );
    assert!(out.issues.is_empty(), "{:?}", out.issues);
    let out = at(&[(0, 0), (2, 1)]);
    assert_eq!(
        sized(&out.tree.blocks),
        [("W1 W2".to_owned(), Some("large"))]
    );
    assert_eq!(dropped(&out).len(), 1, "{:?}", out.issues);
}

#[test]
fn a_blocks_size_is_around_what_it_holds() {
    let marked = with_sizes(
        "<!-- wp:group --><div@><!-- wp:image {\"id\":20} --><p>W1</p><!-- /wp:image -->\
         <!-- wp:paragraph {@} --><p@>W2</p><!-- /wp:paragraph --></div><!-- /wp:group -->",
        &[(0, 3), (1, 0)],
        true,
    );
    assert_eq!(
        marked,
        "<x-block ><div data-size=\"3\"><x-block ><p>W1</p></x-block>\
         <x-block data-size=\"0\"><p>W2</p></x-block></div></x-block>"
    );
}

#[test]
fn a_block_inside_another_is_not_inside_one_converted_piece_by_piece() {
    let marked = with_sizes(
        "<!-- wp:group {@} --><!-- wp:acme/in {@} --><!-- wp:group --><!-- wp:b {@} -->W1\
         <!-- /wp:b --><!-- /wp:group --><!-- /wp:acme/in --><!-- /wp:group -->",
        &[(0, 3), (1, 0), (2, 1)],
        true,
    );
    assert_eq!(
        marked,
        "<x-block data-size=\"3\"><x-block data-size=\"0\"><x-block ><x-block data-inside=\"1\">W1\
         </x-block></x-block></x-block></x-block>"
    );
    assert_eq!(
        losses_inside(&marked),
        BTreeSet::from([("\"small\"", true)])
    );
}
