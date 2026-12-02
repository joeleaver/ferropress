//! The block body render and its media `src` rewrite.

use super::*;

/// Render a block tree to its final, media-rewritten HTML body.
///
/// The SINGLE code path BOTH the permalink envelope ([`cached_page_from_object`]) and the
/// syndication feed ([`crate::feed::build_feed`]) funnel a body through, so the
/// one-shared-renderer invariant holds for every surface that bakes body HTML: block dispatch
/// is solely [`render_with`] and the media rewrite is applied identically. `mode` threads to
/// the renderer (public serve/regen pass [`RenderMode::Publish`]; the feed always publishes).
pub(crate) fn render_body(
    tree: &BlockTree,
    mode: RenderMode,
    custom: &dyn CustomBlockRenderer,
) -> String {
    rewrite_media_srcs(render_with(tree, mode, custom).as_str())
}

/// Rewrite the renderer's `src`-less media placeholder into a real media URL.
///
/// `ferropress-render` is pure (no DB), so `BlockKind::Image` emits
/// `<img data-media-id="N" …>` with no `src`. Here in the serve layer — which DOES
/// front the store — we add `src="/media/N"` ([`ferropress_core::media_url`]) so the
/// browser fetches the bytes from the media route. Deliberately kept OUT of the
/// renderer to preserve the one-shared-renderer invariant AND to keep the editor
/// preview (which reuses `render`) DB-free.
///
/// This is a **pure string transform**: the id is already in the HTML, so it needs no
/// store lookup and stays off the page-render data path. It runs exactly once per
/// (re)render, and — because [`render_object`] is the single point BOTH the on-demand
/// write-through ([`serve_path`]) and the regen loop
/// ([`ServeEngine::render_page`](crate::ServeEngine::render_page)) funnel through — it
/// runs BEFORE the HTML is cached, so cached pages always carry final URLs. The
/// leading fast-path check makes the common (image-less) page free.
///
/// Robustness: the needle anchors on the renderer's exact opener `<img data-media-id="`
/// (the token is the FIRST attribute). This literal cannot appear inside an attribute
/// VALUE — any `"` there is escaped to `&quot;` — so the match only ever lands on a
/// real image tag. The value is only rewritten if it passes
/// [`ferropress_core::is_media_token`] (a uuid-shaped token); a hand-crafted non-token
/// value (which the renderer already attribute-escaped) is copied through with NO `src`,
/// so it can neither be fetched nor inject markup.
pub(super) fn rewrite_media_srcs(html: &str) -> String {
    let needle = MEDIA_IMG_NEEDLE.as_str();
    if !html.contains(needle) {
        return html.to_owned();
    }
    let mut out = String::with_capacity(html.len() + 32);
    let mut rest = html;
    while let Some(pos) = rest.find(needle) {
        let after = pos + needle.len();
        let tail = &rest[after..];
        // The token runs to the closing quote. A valid token is uuid-shaped, so it is
        // unaffected by attribute-escaping (it equals its raw form here).
        match tail.find('"') {
            Some(q) if ferropress_core::is_media_token(&tail[..q]) => {
                // The token already sits in the HTML, so reuse it verbatim:
                // `MEDIA_URL_PREFIX + token` == `media_url(token)` with no allocation.
                let token = &tail[..q];
                out.push_str(&rest[..pos]);
                out.push_str("<img src=\"");
                out.push_str(ferropress_core::MEDIA_URL_PREFIX);
                out.push_str(token);
                out.push_str("\" ");
                out.push_str(ferropress_core::MEDIA_ID_ATTR);
                out.push_str("=\"");
                out.push_str(token);
                out.push('"');
                rest = &tail[q + 1..];
            }
            _ => {
                // Not a valid media token — copy through and advance past the needle so
                // the loop always makes progress (no `src` added; escaping already
                // neutralized any crafted value).
                out.push_str(&rest[..after]);
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The renderer's exact `<img data-media-id="` opener, derived ONCE from the shared
/// [`ferropress_core::MEDIA_ID_ATTR`] const (still single-source). A `LazyLock` so the
/// invariant needle isn't re-allocated on every page render, image-free ones included.
static MEDIA_IMG_NEEDLE: LazyLock<String> =
    LazyLock::new(|| format!("<img {}=\"", ferropress_core::MEDIA_ID_ATTR));

#[cfg(test)]
mod media_rewrite_tests {
    use super::rewrite_media_srcs;
    use ferropress_core::{Block, BlockKind, BlockTree};
    use ferropress_render::{NoCustomBlocks, RenderMode, render_with};

    fn image(media: &str, alt: &str) -> Block {
        Block {
            uid: media.to_owned(),
            kind: BlockKind::Image {
                media: media.to_owned(),
                alt: alt.to_owned(),
            },
            children: vec![],
        }
    }

    #[test]
    fn adds_src_to_the_renderers_image_output() {
        // Drive the REAL renderer so the rewrite is tested against its actual markup,
        // not a hand-written string that could drift from the emitter.
        let token = "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90";
        let tree = BlockTree::from_blocks(vec![image(token, "a proof")]);
        let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
        assert!(!html.contains("src="), "sanity: renderer emits no src");

        let out = rewrite_media_srcs(&html);
        assert!(
            out.contains(&format!("src=\"/media/{token}\"")),
            "got: {out}"
        );
        assert!(
            out.contains(&format!("data-media-id=\"{token}\"")),
            "token attr is preserved: {out}"
        );
        assert!(out.contains("alt=\"a proof\""));
    }

    #[test]
    fn rewrites_multiple_images() {
        let tree = BlockTree::from_blocks(vec![image("aa11", ""), image("bb22", "")]);
        let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
        let out = rewrite_media_srcs(&html);
        assert!(out.contains("src=\"/media/aa11\""), "got: {out}");
        assert!(out.contains("src=\"/media/bb22\""), "got: {out}");
    }

    #[test]
    fn passes_image_free_html_through_untouched() {
        let html = "<p>no images here — data-media-id is just text</p>";
        assert_eq!(rewrite_media_srcs(html), html);
    }

    #[test]
    fn a_crafted_non_token_media_value_is_escaped_and_never_gets_a_src() {
        // A hand-crafted block_tree with a markup payload where the uuid should be: the
        // renderer must attribute-escape it (no raw tag reaches the page) AND the rewrite
        // must refuse to give it a src (it isn't a valid media token).
        let tree = BlockTree::from_blocks(vec![image("\"><script>alert(1)</script>", "x")]);
        let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
        let out = rewrite_media_srcs(&html);
        assert!(
            !out.contains("<script>"),
            "payload must be escaped, not live: {out}"
        );
        assert!(
            !out.contains("src="),
            "a non-token value must not get a src: {out}"
        );
    }
}
