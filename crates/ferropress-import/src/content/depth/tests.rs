//! Bounded parsing: ordinary markup parses as without the bound, deep markup
//! keeps its content and order, and every input parses in linear time.

use super::*;

/// The deepest element nesting in a parsed fragment (its root counts 0).
fn max_depth(doc: &Html) -> usize {
    doc.tree
        .nodes()
        .filter(|n| n.value().is_element())
        .map(|n| n.ancestors().filter(|a| a.value().is_element()).count())
        .max()
        .unwrap_or(0)
}

fn same_as_unbounded(html: &str) {
    let (doc, flattened) = parse_bounded(html);
    assert!(!flattened, "{html}");
    assert_eq!(doc.html(), Html::parse_fragment(html).html(), "{html}");
}

#[test]
fn ordinary_markup_parses_as_scraper_parses_it() {
    same_as_unbounded("<div><p>a<p>b</div><ul><li>1<li>2</ul>");
    same_as_unbounded("<p><b>bold <i>both</b> italic</i></p><table><td>cell</table>");
    same_as_unbounded("<script>if (a<b && c>d) {}</script><textarea><div></textarea>");
    same_as_unbounded("<svg><g/><circle r=1></circle></svg><br/><img src=x>1 < 2");
    same_as_unbounded(&"<p>unclosed ".repeat(10_000));
}

#[test]
fn deep_markup_is_flattened_keeping_its_text() {
    let html = format!("{}<p>deep</p>", "<div>".repeat(MAX_NESTING + 10));
    let (doc, flattened) = parse_bounded(&html);
    assert!(flattened);
    assert!(max_depth(&doc) <= MAX_NESTING + 1);
    assert!(doc.root_element().text().any(|t| t == "deep"));
}

#[test]
fn deep_markup_keeps_comments_cdata_and_attributes() {
    let inner = concat!(
        "<!-- </div> <p>x -->",
        "<svg><text><![CDATA[ a < b </div> ]]></text></svg>",
        r#"<a title="a > b <div> 'q'" data-x='say "hi"' href="/x">link</a>"#,
    );
    let (doc, flattened) = parse_bounded(&format!("{}{inner}", "<div>".repeat(300)));
    assert!(flattened);
    let (shallow, _) = parse_bounded(inner);
    let comments = |doc: &Html| -> Vec<String> {
        doc.tree
            .nodes()
            .filter_map(|n| n.value().as_comment().map(|c| c.to_string()))
            .collect()
    };
    assert_eq!(comments(&doc), [" </div> <p>x "]);
    assert!(doc.root_element().text().any(|t| t == " a < b </div> "));
    let a = |doc: &Html| -> Vec<(String, String)> {
        let sel = scraper::Selector::parse("a").expect("a selector");
        let a = doc.select(&sel).next().expect("the link");
        a.value()
            .attrs()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    };
    assert_eq!(a(&doc), a(&shallow));
    assert_eq!(comments(&doc), comments(&shallow));
}

#[test]
fn integration_points_past_the_limit_still_read_html() {
    let deep = "<div>".repeat(MAX_NESTING - 1);
    for inner in [
        "<math><mi><script>var s='<!--';</script></mi></math><p>real content</p><p>more</p>",
        "<svg><foreignObject><script>var s='<!--';</script></foreignObject></svg><p>real content</p><p>more</p>",
        "<svg><desc><textarea><!-- x</textarea></desc></svg><p>real content</p><p>more</p>",
        "<math><annotation-xml encoding=Text/HTML><style><!--</style></annotation-xml></math><p>real content</p><p>more</p>",
    ] {
        for html in [inner.to_owned(), format!("{deep}{inner}")] {
            let (doc, _) = parse_bounded(&html);
            let text: String = doc.root_element().text().collect();
            assert!(text.ends_with("real contentmore"), "{html}: {text}");
        }
    }
}

#[test]
fn deep_markup_keeps_its_text_in_order() {
    for inner in [
        "<div>1<span>2</span>3</div>4",
        "<b>1<p>2</b>3</p>4",
        "<a href=x>1<div>2</a>3</div>4",
        "<b>1<div><i>2<p>3</b>4</i>5</div>6",
        "<table><tr><td>1</td><td>2</td></tr></table>3",
        "<table><caption>1</caption><tr><td>2<table><tr><td>3</td></tr></table>4</td></tr></table>5",
        "<table><template><template>1</template>2</template></table>3",
        "<template><col><template>1</template></template>2",
        "<ul><li>1<ul><li>2</ul><li>3</ul>4",
    ] {
        for depth in MAX_NESTING - 8..MAX_NESTING + 8 {
            let html = format!("{}{inner}", "<div>".repeat(depth));
            let (doc, _) = parse_bounded(&html);
            let text: String = doc.root_element().text().collect();
            let plain: String = Html::parse_fragment(&html).root_element().text().collect();
            assert_eq!(text, plain, "{depth} divs, then {inner}");
        }
    }
}

#[test]
fn an_end_tag_for_an_element_closed_early_closes_nothing_else() {
    // The `</div>` of the div closed past the limit does not close the one
    // its content went into, so what follows stays there.
    let html = format!("{}<div>a</div><!-- -->b", "<div>".repeat(MAX_NESTING));
    let (doc, flattened) = parse_bounded(&html);
    assert!(flattened);
    let depth_of_b = |doc: &Html| {
        let b = doc
            .tree
            .nodes()
            .find(|n| n.value().as_text().is_some_and(|t| &**t == "b"));
        b.expect("b")
            .ancestors()
            .filter(|a| a.value().is_element())
            .count()
    };
    assert_eq!(depth_of_b(&doc), depth_of_b(&Html::parse_fragment(&html)));
}

#[test]
fn deep_markup_is_linear() {
    for deep in [
        "<div>".repeat(20_000) + "text",
        "<b>".repeat(20_000) + "text",
        "<div><b id=x>".repeat(20_000) + "text",
        "<table><tr><td>".repeat(10_000) + "text",
        "<svg><g>".repeat(20_000) + "text",
        "<svg><foreignObject><div>".repeat(10_000) + "text",
        "<math><mi><svg><desc>".repeat(10_000) + "text",
        // Integration points stay open past the limit, but chains of them
        // are still closed where content reads the same one level up.
        "<svg><foreignObject>".repeat(20_000) + "text",
        "<svg><desc>".repeat(20_000) + "text",
        "<math><mi>".repeat(20_000) + "text",
        "<math><annotation-xml encoding=text/html>".repeat(20_000) + "text",
        "<math><mi><svg><foreignObject><div>".repeat(10_000) + "text",
        // Inside a template no form is remembered, so every `<form>` opens.
        "<template>".to_owned() + &"<form>".repeat(100_000) + "text",
        "<template>".to_owned() + &"<form><div>".repeat(50_000) + "text",
        // Templates read their content by its first element; tables keep
        // what follows them in order.
        "<template><col>".repeat(20_000) + "<template>text",
        "<template><tbody><tr><td>".repeat(10_000) + "text",
        "<table><caption>".repeat(20_000) + "text",
        "<table><td><select><template><tr>".repeat(10_000) + "text",
    ] {
        let started = std::time::Instant::now();
        let (doc, flattened) = parse_bounded(&deep);
        assert!(flattened);
        assert!(doc.root_element().text().any(|t| t.contains("text")));
        assert!(
            max_depth(&doc) <= 2 * MAX_NESTING + 2,
            "{}",
            max_depth(&doc)
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }
}
