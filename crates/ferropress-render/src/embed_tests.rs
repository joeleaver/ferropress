//! Embeds: the providers shown as their own frame (Kindle cards, YouTube videos), and
//! every other embed as a link to its page.

use ferropress_core::{Block, BlockKind, BlockTree};

use crate::{EmbedFrames, Embeds, RenderMode, render, render_embeds};

fn html(blocks: Vec<Block>) -> String {
    render(&BlockTree::from_blocks(blocks), RenderMode::Publish).into_string()
}

/// `blocks` as a feed shows them: every embed as its link.
fn feed_html(blocks: Vec<Block>) -> String {
    let embeds = Embeds {
        frames: EmbedFrames::AsLinks,
        ..Embeds::none()
    };
    render_embeds(
        &BlockTree::from_blocks(blocks),
        RenderMode::Publish,
        &embeds,
    )
    .into_string()
}

fn embed(provider: &str, url: &str) -> Block {
    Block {
        uid: "u".to_owned(),
        kind: BlockKind::Embed {
            provider: provider.to_owned(),
            url: url.to_owned(),
        },
        children: Vec::new(),
        style: None,
    }
}

#[test]
fn a_kindle_card_is_its_frame() {
    let out = html(vec![embed(
        "kindle",
        "https://read.amazon.com/kp/card?asin=B00EXAMPLE&preview=inline",
    )]);
    assert_eq!(
        out,
        "<div class=\"fp-embed fp-embed-frame\" data-provider=\"kindle\">\
         <iframe src=\"https://read.amazon.com/kp/card?asin=B00EXAMPLE&amp;preview=inline\" \
         width=\"336\" height=\"550\" style=\"max-width:100%;border:0\" \
         sandbox=\"allow-scripts allow-same-origin allow-popups\" loading=\"lazy\" \
         title=\"Kindle Instant Preview\"></iframe></div>"
    );
}

#[test]
fn a_kindle_card_shows_only_its_own_parameters() {
    // Imported before cards were named `kindle`, with an affiliate tag and an
    // attribute-breaking extra: the card shows, rebuilt from asin and preview alone.
    let out = html(vec![embed(
        "read.amazon.com",
        "https://read.amazon.com/kp/card?asin=B0X&tag=a-20&x=%22%3E%3Cscript%3E",
    )]);
    assert!(
        out.contains("src=\"https://read.amazon.com/kp/card?asin=B0X\""),
        "{out}"
    );
    assert!(!out.contains("tag=") && !out.contains("%3Cscript"), "{out}");
}

#[test]
fn a_look_alike_host_stays_a_link() {
    let url = "https://read.amazon.com.example.net/kp/card?asin=B0X";
    let out = html(vec![embed("kindle", url)]);
    assert!(!out.contains("<iframe"), "{out}");
    assert!(out.contains(&format!("<a href=\"{url}\"")), "{out}");
}

const VIDEO: &str = "<div class=\"fp-embed fp-embed-frame fp-embed-video\" data-provider=\"youtube\">\
     <iframe src=\"https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?start=90\" \
     width=\"560\" height=\"315\" \
     style=\"display:block;width:100%;height:auto;aspect-ratio:16/9;border:0\" \
     sandbox=\"allow-scripts allow-same-origin\" allow=\"fullscreen\" allowfullscreen \
     referrerpolicy=\"strict-origin-when-cross-origin\" loading=\"lazy\" \
     title=\"YouTube video\"></iframe></div>";

#[test]
fn a_youtube_video_is_its_no_cookie_player() {
    let out = html(vec![embed(
        "youtube",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s",
    )]);
    assert_eq!(out, VIDEO);
}

#[test]
fn a_youtube_frame_is_built_from_the_id_alone() {
    // Saved under its host's name (an autoembed, or a hand-made tree), with a playlist,
    // a tracking parameter, autoplay and an attribute-breaking extra: the same player,
    // from the id and the start time alone.
    let out = html(vec![embed(
        "youtu.be",
        "https://youtu.be/dQw4w9WgXcQ?t=90&list=PL1&si=x&autoplay=1&x=%22%3E%3Cscript%3E",
    )]);
    assert_eq!(out, VIDEO);
}

#[test]
fn a_youtube_url_that_does_not_parse_stays_a_link() {
    for url in [
        "https://www.youtube.com/watch?v=short",
        "https://www.youtube.com/embed/videoseries?list=PL1",
        "https://www.youtube.com.example.net/watch?v=dQw4w9WgXcQ",
        "https://www.youtube.com/@someone",
    ] {
        let out = html(vec![embed("youtube", url)]);
        assert!(!out.contains("<iframe"), "{out}");
        let href = url.replace('&', "&amp;");
        assert_eq!(
            out,
            format!(
                "<div class=\"fp-embed\" data-provider=\"youtube\">\
                 <a href=\"{href}\" rel=\"noopener\">{href}</a></div>"
            )
        );
    }
}

#[test]
fn a_feed_shows_every_embed_as_its_link() {
    let video = "https://youtu.be/dQw4w9WgXcQ";
    let card = "https://read.amazon.com/kp/card?asin=B0X";
    let out = feed_html(vec![embed("youtube", video), embed("kindle", card)]);
    assert_eq!(
        out,
        format!(
            "<div class=\"fp-embed\" data-provider=\"youtube\">\
             <a href=\"{video}\" rel=\"noopener\">{video}</a></div>\
             <div class=\"fp-embed\" data-provider=\"kindle\">\
             <a href=\"{card}\" rel=\"noopener\">{card}</a></div>"
        )
    );
}
