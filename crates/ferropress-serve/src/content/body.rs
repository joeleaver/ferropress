//! The block body render and its media `src` / `srcset` rewrite.

use super::*;

/// How the site shows its text ([`SiteSettings::texturize`]): what bodies are baked with, and
/// what the compose step shows titles and excerpts with. A change of it rebuilds every cached
/// page (the regen loop's typography gate), since the bodies it baked no longer match.
pub(crate) fn typography(settings: &SiteSettings) -> Typography {
    Typography::texturized_if(settings.texturize)
}

/// What a page's body is baked with besides its own content. Unlike the settings the compose
/// step reads live, these are in the cached HTML.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Bake {
    pub(crate) typography: Typography,
    /// Show every form closed: this server can't take their posts
    /// ([`SiteSettings::forms_unavailable`]). Fixed while the server runs, and such a
    /// server has a page cache of its own ([`crate::PrerenderCache`]).
    pub(crate) forms_unavailable: bool,
}

impl Bake {
    pub(crate) fn of(settings: &SiteSettings) -> Self {
        Self {
            typography: typography(settings),
            forms_unavailable: settings.forms_unavailable,
        }
    }

    /// The forms `trees` embed ([`crate::forms::embedded_forms`]), as this server shows them.
    pub(super) async fn forms<'a>(
        self,
        store: &Arc<dyn RhypeStore>,
        trees: impl IntoIterator<Item = &'a BlockTree>,
    ) -> Result<BTreeMap<String, EmbeddedForm>, CoreError> {
        let mut forms = crate::forms::embedded_forms(store.as_ref(), trees).await?;
        if self.forms_unavailable {
            forms.values_mut().for_each(|form| form.open = false);
        }
        Ok(forms)
    }
}

/// Render a block tree to its final, media-rewritten HTML body, without `srcset`s: the
/// syndication feed's body ([`crate::feed::build_feed`]). A feed reader resolves an
/// image's `src` against the feed's link, but not every one resolves a `srcset`, and a
/// reader shows one picture at one size anyway, so the feed lists only the original.
///
/// The same two steps as [`render_body_responsive`] (block dispatch solely through
/// [`render_embeds`], then [`rewrite_media_srcs`]), so the one-shared-renderer invariant holds
/// for every surface that bakes body HTML. `mode` threads to the renderer (the feed always
/// publishes), and so does `typography` (the site's [`typography`] setting).
/// Form embeds render nothing: a feed reader runs no forms, and a submission form is not
/// syndicated content. An embed Ferropress shows on the page as the provider's frame (a
/// YouTube video, a Kindle card) is its link here ([`EmbedFrames::AsLinks`]): readers drop
/// or refuse frames, and a player is not the feed's to load.
pub(crate) fn render_body(
    tree: &BlockTree,
    mode: RenderMode,
    custom: &dyn CustomBlockRenderer,
    typography: Typography,
) -> String {
    let embeds = Embeds {
        custom,
        typography,
        frames: EmbedFrames::AsLinks,
        ..Embeds::none()
    };
    rewrite_media_srcs(
        render_embeds(tree, mode, &embeds).as_str(),
        &MediaSizes::default(),
    )
}

/// Render a block tree to its final HTML body for a page: each image gets its `src` and,
/// when its media item has responsive variants, a `srcset` and `sizes`
/// ([`rewrite_media_srcs`]). The permalink envelope ([`cached_page_from_object`]) bakes this.
/// The media rows are read best-effort ([`MediaSizes::of_bodies`]): a read fault costs the
/// `srcset`, never the page.
///
/// The forms the body embeds are read for it ([`Bake::forms`]) and posted
/// with `page_path` as `fp_from`. Unlike the media rows, a fault reading them fails the
/// render: a page cached without its form would stay that way until the next edit.
pub(crate) async fn render_body_responsive(
    store: &Arc<dyn RhypeStore>,
    tree: &BlockTree,
    mode: RenderMode,
    custom: &dyn CustomBlockRenderer,
    bake: Bake,
    page_path: Option<&str>,
) -> Result<String, CoreError> {
    let forms = bake.forms(store, [tree]).await?;
    let raw = render_embeds(
        tree,
        mode,
        &Embeds {
            custom,
            forms: &forms,
            page_path,
            id_prefix: "",
            typography: bake.typography,
            frames: EmbedFrames::Shown,
        },
    )
    .into_string();
    Ok(with_media_urls(store, &raw).await)
}

/// One rendered body with its images' `src`s and `srcset`s filled in.
pub(crate) async fn with_media_urls(store: &Arc<dyn RhypeStore>, raw: &str) -> String {
    let sizes = MediaSizes::of_bodies(store, [raw]).await;
    rewrite_media_srcs(raw, &sizes)
}

/// Rewrite the renderer's `src`-less media placeholder into a real media URL, plus a
/// `srcset` and `sizes` for an item `sizes` knows has variants.
///
/// `ferropress-render` is pure (no DB), so `BlockKind::Image` emits
/// `<img data-media-id="N" …>` with no `src`. Here in the serve layer — which DOES
/// front the store — we add `src="/media/N"` ([`ferropress_core::media_url`]) so the
/// browser fetches the bytes from the media route. Deliberately kept OUT of the
/// renderer to preserve the one-shared-renderer invariant AND to keep the editor
/// preview (which reuses `render`) DB-free.
///
/// The `srcset` lists the item's variants and its original
/// ([`ferropress_core::media_srcset`]). Its `sizes` is `(max-width: Wpx) 100vw, Wpx`,
/// WordPress's rule for content images: shown at most at its own width and at most as wide
/// as the viewport, where `W` is the block's chosen display width if it has one, else the
/// original's. An image shown narrower than that (a gallery cell) then costs the browser a
/// larger candidate than it needed, never a blurry one.
///
/// It never starts with `auto`. Browsers give an image whose `sizes` starts with `auto`
/// `contain: size` with a 300×150 fallback intrinsic size (the HTML spec's UA style), so
/// unless the tag carries both `width` and `height` it lays out 150 px tall whatever its
/// shape. The renderer writes at most a display `width`, and adding a `height` here would
/// distort the image in any theme that narrows it with `max-width` but doesn't set
/// `height: auto`: the body is baked theme-agnostic, so core can't know which.
///
/// This is a **pure string transform** over what the caller looked up: it runs exactly once
/// per (re)render, BEFORE the HTML is cached, so cached pages always carry final URLs.
/// The leading fast-path check makes the common (image-less) page free.
///
/// Robustness: the needle anchors on the renderer's exact opener `<img data-media-id="`
/// (the token is the FIRST attribute). This literal cannot appear inside an attribute
/// VALUE — any `"` there is escaped to `&quot;` (and `>` to `&gt;`, so the first `>` after
/// the opener closes the tag) — so the match only ever lands on a real image tag. The value
/// is only rewritten if it passes [`ferropress_core::is_media_token`] (a uuid-shaped
/// token); a hand-crafted non-token value (which the renderer already attribute-escaped)
/// is copied through with NO `src`, so it can neither be fetched nor inject markup.
pub(super) fn rewrite_media_srcs(html: &str, sizes: &MediaSizes) -> String {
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
                if let Some(source) = sizes.get(token)
                    && let Some(srcset) = ferropress_core::media_srcset(token, source)
                {
                    let shown = display_width(rest).map_or(source.width, |w| w.min(source.width));
                    out.push_str(&format!(
                        " srcset=\"{srcset}\" sizes=\"(max-width: {shown}px) 100vw, {shown}px\""
                    ));
                }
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

/// The renderer's `width="N"` display width among the rest of an image tag's attributes
/// (`attrs` starts right after the token attribute and runs on past the tag's `>`), if it
/// set one.
fn display_width(attrs: &str) -> Option<u32> {
    let tag = &attrs[..attrs.find('>')?];
    let value = tag.split_once(" width=\"")?.1;
    value[..value.find('"')?].parse().ok()
}

/// Every media token the renderer's image placeholders in `html` carry (valid tokens only,
/// in order, repeats included): what [`MediaSizes::of_bodies`] looks up.
pub(super) fn media_tokens(html: &str) -> impl Iterator<Item = &str> {
    html.match_indices(MEDIA_IMG_NEEDLE.as_str())
        .filter_map(move |(pos, needle)| {
            let tail = &html[pos + needle.len()..];
            let token = &tail[..tail.find('"')?];
            ferropress_core::is_media_token(token).then_some(token)
        })
}

/// The renderer's exact `<img data-media-id="` opener, derived ONCE from the shared
/// [`ferropress_core::MEDIA_ID_ATTR`] const (still single-source). A `LazyLock` so the
/// invariant needle isn't re-allocated on every page render, image-free ones included.
static MEDIA_IMG_NEEDLE: LazyLock<String> =
    LazyLock::new(|| format!("<img {}=\"", ferropress_core::MEDIA_ID_ATTR));

#[cfg(test)]
mod media_rewrite_tests {
    use super::{MediaSizes, media_tokens, rewrite_media_srcs};
    use ferropress_core::VariantSource;
    use ferropress_core::{Block, BlockKind, BlockTree};
    use ferropress_render::{NoCustomBlocks, RenderMode, render_with};

    fn image(media: &str, alt: &str) -> Block {
        Block {
            uid: media.to_owned(),
            kind: BlockKind::image(media.to_owned(), alt.to_owned()),
            children: vec![],
            style: None,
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

        let out = rewrite_media_srcs(&html, &MediaSizes::default());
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
        let out = rewrite_media_srcs(&html, &MediaSizes::default());
        assert!(out.contains("src=\"/media/aa11\""), "got: {out}");
        assert!(out.contains("src=\"/media/bb22\""), "got: {out}");
    }

    #[test]
    fn passes_image_free_html_through_untouched() {
        let html = "<p>no images here — data-media-id is just text</p>";
        assert_eq!(rewrite_media_srcs(html, &MediaSizes::default()), html);
    }

    #[test]
    fn a_crafted_non_token_media_value_is_escaped_and_never_gets_a_src() {
        // A hand-crafted block_tree with a markup payload where the uuid should be: the
        // renderer must attribute-escape it (no raw tag reaches the page) AND the rewrite
        // must refuse to give it a src (it isn't a valid media token).
        let tree = BlockTree::from_blocks(vec![image("\"><script>alert(1)</script>", "x")]);
        let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
        let out = rewrite_media_srcs(&html, &MediaSizes::default());
        assert!(
            !out.contains("<script>"),
            "payload must be escaped, not live: {out}"
        );
        assert!(
            !out.contains("src="),
            "a non-token value must not get a src: {out}"
        );
    }

    const TOKEN: &str = "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90";

    fn sized(width: u32, height: u32) -> MediaSizes {
        MediaSizes::from_sources([(
            TOKEN.to_owned(),
            VariantSource {
                width,
                height,
                original_displayable: true,
            },
        )])
    }

    #[test]
    fn an_image_with_variants_gets_a_srcset_and_sizes() {
        let tree = BlockTree::from_blocks(vec![image(TOKEN, "a proof")]);
        let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
        let out = rewrite_media_srcs(&html, &sized(1200, 900));
        assert!(
            out.contains(&format!(
                "srcset=\"/media/{TOKEN}.320w 320w, /media/{TOKEN}.640w 640w, \
                 /media/{TOKEN}.1024w 1024w, /media/{TOKEN} 1200w\" \
                 sizes=\"(max-width: 1200px) 100vw, 1200px\""
            )),
            "got: {out}"
        );
        assert!(
            out.contains(&format!("src=\"/media/{TOKEN}\"")),
            "got: {out}"
        );
        assert!(
            out.contains("alt=\"a proof\""),
            "the rest of the tag is kept: {out}"
        );
    }

    /// Regression (0.11.0): `sizes="auto, …"` on a lazy image with a `width` and no
    /// `height` makes browsers lay it out 150 px tall (UA `contain: size`,
    /// `contain-intrinsic-size: 300px 150px`), squashing every body image.
    #[test]
    fn sizes_never_starts_with_auto() {
        let sized_block = Block {
            uid: "b".to_owned(),
            kind: BlockKind::Image {
                media: TOKEN.to_owned(),
                alt: String::new(),
                caption: Vec::new(),
                align: None,
                href: None,
                width: Some(250),
                enlarge: false,
            },
            children: vec![],
            style: None,
        };
        for tree in [
            BlockTree::from_blocks(vec![image(TOKEN, "no width")]),
            BlockTree::from_blocks(vec![sized_block]),
        ] {
            let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
            let out = rewrite_media_srcs(&html, &sized(1200, 1880));
            assert!(out.contains("srcset="), "has variants: {out}");
            assert!(
                out.contains("loading=\"lazy\""),
                "the renderer's images are lazy: {out}"
            );
            assert!(!out.contains("sizes=\"auto"), "no `auto` in sizes: {out}");
        }
    }

    #[test]
    fn sizes_follows_the_blocks_display_width_but_never_past_the_original() {
        let narrow = Block {
            uid: "b".to_owned(),
            kind: BlockKind::Image {
                media: TOKEN.to_owned(),
                alt: String::new(),
                caption: Vec::new(),
                align: None,
                href: None,
                width: Some(300),
                enlarge: false,
            },
            children: vec![],
            style: None,
        };
        let html = render_with(
            &BlockTree::from_blocks(vec![narrow]),
            RenderMode::Publish,
            &NoCustomBlocks,
        )
        .into_string();
        let out = rewrite_media_srcs(&html, &sized(1200, 900));
        assert!(
            out.contains("sizes=\"(max-width: 300px) 100vw, 300px\""),
            "got: {out}"
        );
        let out = rewrite_media_srcs(&html, &sized(250, 900));
        assert!(
            !out.contains("srcset="),
            "a 250 px original has no variants: {out}"
        );
    }

    #[test]
    fn an_image_without_variants_keeps_a_plain_src() {
        let tree = BlockTree::from_blocks(vec![image(TOKEN, "")]);
        let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
        let out = rewrite_media_srcs(&html, &MediaSizes::default());
        assert!(
            out.contains(&format!("src=\"/media/{TOKEN}\"")),
            "got: {out}"
        );
        assert!(!out.contains("srcset="), "got: {out}");
    }

    #[test]
    fn tokens_are_read_from_every_placeholder_and_only_valid_ones() {
        let tree = BlockTree::from_blocks(vec![
            image("aa11", ""),
            image("\"><b>", ""),
            image("bb22", ""),
        ]);
        let html = render_with(&tree, RenderMode::Publish, &NoCustomBlocks).into_string();
        assert_eq!(
            media_tokens(&html).collect::<Vec<_>>(),
            vec!["aa11", "bb22"]
        );
    }
}

#[cfg(test)]
mod feed_body_tests {
    use ferropress_core::{Block, BlockKind, BlockTree};
    use ferropress_render::{NoCustomBlocks, RenderMode, Typography};

    #[test]
    fn a_feed_body_shows_a_video_as_its_link_where_a_page_plays_it() {
        let url = "https://youtu.be/dQw4w9WgXcQ";
        let tree = BlockTree::from_blocks(vec![Block {
            uid: "v".to_owned(),
            kind: BlockKind::Embed {
                provider: "youtube".to_owned(),
                url: url.to_owned(),
            },
            children: vec![],
            style: None,
        }]);
        let feed = super::render_body(
            &tree,
            RenderMode::Publish,
            &NoCustomBlocks,
            Typography::AsTyped,
        );
        assert!(!feed.contains("<iframe"), "{feed}");
        assert!(feed.contains(&format!("<a href=\"{url}\"")), "{feed}");
        // The page's own render plays it.
        let page = ferropress_render::render(&tree, RenderMode::Publish).into_string();
        assert!(
            page.contains("src=\"https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ\""),
            "{page}"
        );
    }
}
