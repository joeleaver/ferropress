//! Embeds the converter recognises by their frame: Kindle Instant Preview cards.

use super::*;

const KINDLE_HTML_BLOCK: &str = "<!-- wp:html -->\n<iframe type=\"text/html\" sandbox=\"allow-scripts allow-same-origin allow-popups\" \
    width=\"336\" height=\"550\" frameborder=\"0\" allowfullscreen style=\"max-width:100%\" \
    src=\"https://read.amazon.com/kp/card?asin=B00EXAMPLE&amp;preview=inline&amp;linkCode=kpe&amp;ref_=cm_sw_r_kb_dp_X&amp;tag=someone-20\"></iframe>\n\
    <!-- /wp:html -->";

fn only_embed(out: &Converted) -> (&str, &str) {
    match out.tree.blocks.as_slice() {
        [b] => match &b.kind {
            BlockKind::Embed { provider, url } => (provider.as_str(), url.as_str()),
            other => panic!("not an embed: {other:?}"),
        },
        other => panic!("not one block: {other:?}"),
    }
}

#[test]
fn a_kindle_card_in_a_custom_html_block_is_a_kindle_embed() {
    let out = Fixture::new().convert_str(KINDLE_HTML_BLOCK, 1);
    assert_eq!(
        only_embed(&out),
        (
            "kindle",
            "https://read.amazon.com/kp/card?asin=B00EXAMPLE&preview=inline"
        )
    );
    let codes = codes(&out);
    assert!(codes.contains(&"embed_from_iframe"), "{codes:?}");
}

#[test]
fn a_kindle_card_in_an_embed_block_is_a_kindle_embed_too() {
    let body = "<!-- wp:embed {\"url\":\"https://read.amazon.com/kp/card?asin=B0X\\u0026tag=t-20\"} -->\
        <figure class=\"wp-block-embed\"><div class=\"wp-block-embed__wrapper\">\
        https://read.amazon.com/kp/card?asin=B0X&amp;tag=t-20</div></figure><!-- /wp:embed -->";
    let out = Fixture::new().convert_str(body, 1);
    assert_eq!(
        only_embed(&out),
        ("kindle", "https://read.amazon.com/kp/card?asin=B0X")
    );
}

#[test]
fn a_look_alike_host_is_an_ordinary_embed() {
    let body = "<iframe src=\"https://read.amazon.com.example.net/kp/card?asin=B0X\"></iframe>";
    let out = Fixture::new().convert_str(body, 1);
    assert_eq!(
        only_embed(&out),
        (
            "read.amazon.com.example.net",
            "https://read.amazon.com.example.net/kp/card?asin=B0X"
        )
    );
}
