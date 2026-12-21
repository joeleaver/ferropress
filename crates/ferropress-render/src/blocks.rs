//! The single `BlockKind -> HTML` dispatch. ARCHITECTURE INVARIANT: this match
//! is the ONLY place a block becomes HTML in the whole workspace (CI greps for
//! the `FERROPRESS-RENDER-DISPATCH` marker to forbid a second one). The editor
//! preview and the public serve path both reach HTML through here.
//!
//! The renderer is pure: it has no database access, so it never resolves a
//! media id to a URL or executes a plugin block. Those blocks emit a typed
//! placeholder carrying the data a later pass (serve layer / plugin host) needs.

use ferropress_core::{Block, BlockKind, InlineRun, TEXT_ALIGNMENTS, TextColor};

use crate::{Ctx, Html, MORE_ANCHOR};

/// A paragraph's or heading's alignment and font size as its class attribute
/// (`fp-text-center fp-size-large`), or nothing for the theme's defaults. Only a value
/// core allows becomes a class, so an unvalidated tree can't write markup through it.
/// Like a style ([`style_class`]), a size is written whether or not the theme declares it.
fn text_classes(align: &Option<String>, font_size: &Option<String>) -> String {
    let align = align.as_deref().filter(|a| TEXT_ALIGNMENTS.contains(a));
    let size = font_size
        .as_deref()
        .filter(|s| ferropress_core::is_font_size_name(s));
    match (align, size) {
        (None, None) => String::new(),
        (Some(a), None) => format!(" class=\"fp-text-{a}\""),
        (None, Some(s)) => format!(" class=\"fp-size-{s}\""),
        (Some(a), Some(s)) => format!(" class=\"fp-text-{a} fp-size-{s}\""),
    }
}

/// A block's style as a class to add to its outermost element (` fp-style-card`), or
/// nothing. Only a kind that takes a style and a name in the style grammar become a
/// class (both refused otherwise on save), so an unvalidated tree can't write markup
/// through it. The renderer never asks whether the theme declares the style: a body
/// is the same under every theme.
pub(crate) fn style_class(block: &Block) -> String {
    match block.style.as_deref() {
        Some(name)
            if ferropress_core::takes_style(block.kind.type_name())
                && ferropress_core::is_style_name(name) =>
        {
            format!(" fp-style-{name}")
        }
        _ => String::new(),
    }
}

/// Render one block (recursing into children) to HTML. Custom (plugin) blocks are
/// resolved through `ctx.embeds.custom` (see [`crate::CustomBlockRenderer`]) and form
/// embeds through `ctx.embeds.forms` (see [`crate::FormResolver`]); all other blocks are
/// pure.
///
/// `ctx.embeds.typography` says how the text an author wrote is shown: the inline text of a
/// paragraph, heading, quote, image caption and button label, and a form's own text (see
/// `form`). A code block's source,
/// an embed's URL and a plugin block's own output are always shown as they are, as
/// WordPress shows a shortcode's output and an embed (see [`crate::texturize`]).
///
/// FERROPRESS-RENDER-DISPATCH — the one and only `BlockKind -> HTML` match.
pub(crate) fn render_block(block: &Block, ctx: Ctx<'_>) -> Html {
    let typography = ctx.embeds.typography;
    let text = |runs: &[InlineRun]| typography.html(&render_runs(runs));
    let html = match &block.kind {
        BlockKind::Paragraph {
            runs,
            align,
            font_size,
        } => {
            format!("<p{}>{}</p>", text_classes(align, font_size), text(runs))
        }

        BlockKind::Heading {
            level,
            runs,
            align,
            font_size,
        } => {
            let lvl = (*level).clamp(1, 6);
            format!(
                "<h{lvl}{}>{}</h{lvl}>",
                text_classes(align, font_size),
                text(runs)
            )
        }

        BlockKind::Quote { runs } => {
            format!("<blockquote>{}</blockquote>", text(runs))
        }

        BlockKind::List { ordered } => {
            let tag = if *ordered { "ol" } else { "ul" };
            let mut items = String::new();
            for child in &block.children {
                items.push_str("<li>");
                items.push_str(render_block(child, ctx).as_str());
                items.push_str("</li>");
            }
            format!("<{tag}>{items}</{tag}>")
        }

        BlockKind::Image { .. } => {
            let (figure, enlarges) = image_block(block, ctx, false);
            if enlarges {
                format!("{figure}{}", enlarge_script())
            } else {
                figure
            }
        }

        BlockKind::Gallery { columns, enlarge } => {
            // Only images belong in a gallery (`BlockTree::validate` refuses anything
            // else on save); a stored tree that still holds something else renders
            // without it rather than breaking the grid. An empty gallery renders
            // nothing at all.
            let mut items = String::new();
            let mut any_enlarges = false;
            for child in &block.children {
                if matches!(child.kind, BlockKind::Image { .. }) {
                    let (figure, enlarges) = image_block(child, ctx, *enlarge);
                    items.push_str(&figure);
                    any_enlarges |= enlarges;
                }
            }
            if items.is_empty() {
                String::new()
            } else {
                let columns = columns
                    .filter(|c| ferropress_core::GALLERY_COLUMNS_RANGE.contains(c))
                    .map(|c| format!(" data-columns=\"{c}\""))
                    .unwrap_or_default();
                let style = style_class(block);
                // The script follows the whole grid, once, so the overlay finds every
                // picture of it.
                let script = if any_enlarges {
                    enlarge_script()
                } else {
                    String::new()
                };
                format!("<figure class=\"fp-gallery{style}\"{columns}>{items}</figure>{script}")
            }
        }

        BlockKind::Separator {} => "<hr>".to_owned(),

        // Nothing shows at the break on the post's own page but the anchor a listing's
        // "Continue reading" lands on (`#more`). In a listing's row the id carries the
        // row's prefix, so several rows shown in full don't repeat it.
        BlockKind::More { .. } => format!(
            "<span id=\"{}\" class=\"fp-more\"></span>",
            html_escape::encode_double_quoted_attribute(&format!(
                "{}{MORE_ANCHOR}",
                ctx.embeds.id_prefix
            ))
        ),

        BlockKind::Layout { .. } => crate::layout::layout(block, ctx),

        // A cell is drawn by its layout; one outside a layout (refused on save) is
        // just its content.
        BlockKind::Cell { .. } => crate::layout::content(block, ctx),

        BlockKind::Spacer { height } => crate::layout::spacer(height),

        BlockKind::Button {
            label,
            href,
            align,
            new_window,
        } => render_button(
            &typography.html(&html_escape::encode_text(label)),
            href,
            align.as_deref(),
            *new_window,
            &style_class(block),
        ),

        BlockKind::Code { language, source } => {
            let class = match language {
                Some(l) => format!(
                    " class=\"language-{}\"",
                    html_escape::encode_double_quoted_attribute(l)
                ),
                None => String::new(),
            };
            format!(
                "<pre><code{class}>{}</code></pre>",
                html_escape::encode_text(source)
            )
        }

        BlockKind::Embed { provider, url } => {
            // A click-to-load link that keeps the raw embed out of the static HTML
            // until an island hydrates it. Output is identical in Preview and Publish
            // (the WYSIWYP invariant — a preview must show exactly what will publish),
            // so `mode` is not consulted here. The embed `url` is
            // author/plugin/import-controlled, so it routes through the SAME gate as an
            // inline link (`is_renderable_href`): a `javascript:` (or other unsafe /
            // empty) URL renders as inert text, never a clickable anchor —
            // attribute-escaping alone does NOT neutralize a script scheme.
            let _ = ctx.mode;
            // The few providers shown as their own frame, each only for the hosts and
            // paths it frames from, the URL rebuilt from the parameters it needs
            // (`ferropress_core::embed`): whatever the stored URL holds besides is
            // never emitted. The provider name stored with it is not consulted, so a
            // card imported before it was named `kindle`, or a video under its host's
            // name, shows too. A feed shows every embed as its link
            // ([`crate::EmbedFrames`]).
            let framed = ctx.embeds.frames == crate::EmbedFrames::Shown;
            if let Some(card) = ferropress_core::embed::kindle_card(url).filter(|_| framed) {
                render_kindle_card(&card)
            } else if let Some(video) =
                ferropress_core::embed::youtube_video(url).filter(|_| framed)
            {
                render_youtube_video(&video)
            } else {
                let provider = html_escape::encode_double_quoted_attribute(provider);
                let label = html_escape::encode_text(url);
                let inner = if is_renderable_href(url) {
                    let href = html_escape::encode_double_quoted_attribute(url);
                    format!("<a href=\"{href}\" rel=\"noopener\">{label}</a>")
                } else {
                    format!("<span>{label}</span>")
                };
                format!("<div class=\"fp-embed\" data-provider=\"{provider}\">{inner}</div>")
            }
        }

        BlockKind::Custom { plugin, name, data } => {
            // Ask the plugin host to render it. A returned `Html` is the plugin's
            // FINAL, trusted output — emitted raw (see `CustomBlockRenderer`). With
            // no host (or an unresolved block) we fall back to a typed placeholder
            // so the tree still renders with the plugin absent.
            match ctx.embeds.custom.render(plugin, name, data) {
                Some(rendered) => rendered.into_string(),
                None => {
                    let plugin = html_escape::encode_double_quoted_attribute(plugin);
                    let name = html_escape::encode_double_quoted_attribute(name);
                    format!(
                        "<div class=\"fp-custom\" data-plugin=\"{plugin}\" data-block=\"{name}\"></div>"
                    )
                }
            }
        }

        // The form an embed names comes from the resolver (the renderer has no store); one
        // it doesn't resolve (gone, or in the trash) renders nothing. A form never holds
        // another (refused on save, and HTML forbids nested forms), so an embed met inside
        // a form's body renders nothing too.
        BlockKind::FormEmbed { form } => match (ctx.form, ctx.embeds.forms.form(form)) {
            (None, Some(form)) => crate::form::embed(form, &block.uid, ctx),
            _ => String::new(),
        },

        // A field or the submit button renders only inside the form being rendered; in a
        // post's or page's own body (refused on save) it would post nowhere.
        BlockKind::FormField {
            name,
            label,
            label_hidden,
            help,
            required,
            control,
        } => match ctx.form {
            Some(scope) => crate::form_fields::field(
                scope,
                &crate::form_fields::Field {
                    name,
                    label,
                    label_hidden: *label_hidden,
                    help,
                    required: *required,
                    control,
                },
            ),
            None => String::new(),
        },
        BlockKind::FormSubmit { label } => match ctx.form {
            Some(scope) => crate::form_fields::submit(scope, label),
            None => String::new(),
        },
    };
    Html(html)
}

/// A Kindle Instant Preview card's frame, for its card URL as
/// [`ferropress_core::embed::kindle_card`] rebuilt it: at the size Amazon serves it,
/// never wider than its column, with the card's own sandbox.
fn render_kindle_card(card: &str) -> String {
    use ferropress_core::embed::{KINDLE_CARD_SIZE, KINDLE_PROVIDER, KINDLE_SANDBOX};
    let (w, h) = KINDLE_CARD_SIZE;
    let src = html_escape::encode_double_quoted_attribute(card);
    format!(
        "<div class=\"fp-embed fp-embed-frame\" data-provider=\"{KINDLE_PROVIDER}\">\
         <iframe src=\"{src}\" width=\"{w}\" height=\"{h}\" style=\"max-width:100%;border:0\" \
         sandbox=\"{KINDLE_SANDBOX}\" loading=\"lazy\" title=\"Kindle Instant Preview\">\
         </iframe></div>"
    )
}

/// A YouTube video as its frame: 16:9 at its column's full width, lazy-loaded, from
/// `youtube-nocookie.com`, its `src` built from the video's id and start time alone
/// ([`ferropress_core::embed::YouTubeVideo::frame_src`]). `referrerpolicy` sends the
/// player this site's origin (never the page's path) even where the page asks browsers
/// to send no referrer at all: YouTube refuses to play an embed it gets none for.
fn render_youtube_video(video: &ferropress_core::embed::YouTubeVideo) -> String {
    use ferropress_core::embed::{
        YOUTUBE_ALLOW, YOUTUBE_FRAME_SIZE, YOUTUBE_PROVIDER, YOUTUBE_SANDBOX,
    };
    let (w, h) = YOUTUBE_FRAME_SIZE;
    let src = html_escape::encode_double_quoted_attribute(&video.frame_src()).into_owned();
    format!(
        "<div class=\"fp-embed fp-embed-frame fp-embed-video\" data-provider=\"{YOUTUBE_PROVIDER}\">\
         <iframe src=\"{src}\" width=\"{w}\" height=\"{h}\" \
         style=\"display:block;width:100%;height:auto;aspect-ratio:16/9;border:0\" \
         sandbox=\"{YOUTUBE_SANDBOX}\" allow=\"{YOUTUBE_ALLOW}\" allowfullscreen \
         referrerpolicy=\"strict-origin-when-cross-origin\" loading=\"lazy\" \
         title=\"YouTube video\"></iframe></div>"
    )
}

/// Whether `href` should be emitted as a live `<a href>` target: it must be
/// present (non-empty) AND carry a script-safe scheme (see
/// [`ferropress_core::is_safe_href`]). A failing href — empty, or a `javascript:` /
/// `data:` / `vbscript:` scheme — renders as inert escaped text with no anchor.
///
/// This is the SINGLE place author/plugin/import URLs are gated before becoming
/// links: both inline link marks and embed blocks route through here, so no content
/// producer can route around the policy (attribute-escaping alone does not
/// neutralize a script scheme).
fn is_renderable_href(href: &str) -> bool {
    !href.is_empty() && ferropress_core::is_safe_href(href)
}

/// What a link's `<a>` says of the window it opens in: a new one, which then can't reach
/// back into this page (`noopener`), or nothing.
fn window_attrs(new_window: bool) -> &'static str {
    if new_window {
        " target=\"_blank\" rel=\"noopener\""
    } else {
        ""
    }
}

/// An image block's figure ([`render_image`]), and whether its picture enlarges on
/// click: it asks to (`enlarge`), or the gallery it is in does (`gallery_enlarges`), and it
/// has no link of its own. A picture in an enlarging gallery that links somewhere keeps its
/// link and doesn't enlarge. `block` is an image block.
fn image_block(block: &Block, ctx: Ctx<'_>, gallery_enlarges: bool) -> (String, bool) {
    let BlockKind::Image {
        media,
        alt,
        caption,
        align,
        href,
        width,
        enlarge,
    } = &block.kind
    else {
        return (String::new(), false);
    };
    let typography = ctx.embeds.typography;
    let caption = (!caption.is_empty()).then(|| typography.html(&render_runs(caption)));
    let link = match href.as_deref().filter(|h| is_renderable_href(h)) {
        Some(href) => Link::To(href),
        // Only a real media token has a full-size file to open; a hand-stored tree with
        // anything else renders the plain picture.
        None if (*enlarge || gallery_enlarges) && ferropress_core::is_media_token(media) => {
            Link::Enlarge
        }
        None => Link::None,
    };
    let enlarges = link == Link::Enlarge;
    let figure = render_image(
        media,
        alt,
        caption,
        align.as_deref(),
        link,
        *width,
        &style_class(block),
    );
    (figure, enlarges)
}

/// What an image's picture links to.
#[derive(Clone, Copy, PartialEq)]
enum Link<'a> {
    None,
    /// The block's own link, already checked with [`is_renderable_href`].
    To(&'a str),
    /// Its own full-size file, opened in the enlarge overlay (the plain link without
    /// JavaScript).
    Enlarge,
}

/// The enlarge overlay's script, which a page loads after each picture that enlarges: a
/// module script runs once per page however many tags name it, and a page without such a
/// picture never loads it.
fn enlarge_script() -> String {
    format!(
        "<script type=\"module\" src=\"{}\"></script>",
        ferropress_core::ENLARGE_SCRIPT_PATH
    )
}

/// An image block as a `<figure class="fp-image …">`: the `<img>` (wrapped in an
/// `<a>` when it links somewhere), then its `<figcaption>` (`caption`, already
/// rendered, or `None` for none). Every optional part is
/// left out when absent, and a value the renderer can't trust — an alignment it
/// doesn't know, an unsafe link, a width out of range (all refused on save by
/// `BlockTree::validate`, so only a hand-stored tree has one) — is left out too.
///
/// A picture that enlarges links to its own full-size file (`/media/<token>`) as
/// `<a class="fp-enlarge" href="/media/<token>" data-fp-enlarge>`: without JavaScript that
/// is a plain link to the picture, and the enlarge script opens it in its overlay instead.
/// A picture with no alt text gets `aria-label="Enlarge image"` there, so the link is never
/// nameless.
fn render_image(
    media: &str,
    alt: &str,
    caption: Option<String>,
    align: Option<&str>,
    link: Link<'_>,
    width: Option<u32>,
    style: &str,
) -> String {
    // No DB access here (the renderer is pure): the image ships `src`-less,
    // carrying only its media-reference token in `data-media-id`; the serve
    // layer rewrites that into a real `src` (see `ferropress_core::MEDIA_ID_ATTR`
    // + the `ferropress-serve` rewrite). Both `media` and `alt` come from
    // author-controlled content → attribute-escaped so a hand-crafted token can
    // never inject markup (the rewrite additionally ignores non-token values).
    // `loading="lazy"` (and `width`) are emitted here and ride through the
    // serve-layer `src` rewrite untouched — the rewrite only reconstructs the
    // `<img … data-media-id="TOKEN"` opener and copies the rest of the tag
    // through verbatim. `data-media-id` MUST stay the first attribute so the
    // rewrite needle still matches.
    let attr = ferropress_core::MEDIA_ID_ATTR;
    let nameless = alt.trim().is_empty();
    let escaped_media = html_escape::encode_double_quoted_attribute(media);
    let alt = html_escape::encode_double_quoted_attribute(alt);
    let width = width
        .filter(|w| ferropress_core::IMAGE_WIDTH_RANGE.contains(w))
        .map(|w| format!(" width=\"{w}\""))
        .unwrap_or_default();
    let mut img = format!("<img {attr}=\"{escaped_media}\" alt=\"{alt}\" loading=\"lazy\"{width}>");
    match link {
        Link::To(href) => {
            let href = html_escape::encode_double_quoted_attribute(href);
            img = format!("<a href=\"{href}\">{img}</a>");
        }
        Link::Enlarge => {
            // `media` is a media token here (checked by the caller), so it needs no
            // escaping in the URL.
            let full = ferropress_core::media_url(media);
            let label = if nameless {
                " aria-label=\"Enlarge image\""
            } else {
                ""
            };
            img =
                format!("<a class=\"fp-enlarge\" href=\"{full}\" data-fp-enlarge{label}>{img}</a>");
        }
        Link::None => {}
    }
    // The class names come from the fixed list, never the stored string.
    let class =
        match align.and_then(|a| ferropress_core::IMAGE_ALIGNMENTS.iter().find(|k| **k == a)) {
            Some(a) => format!("fp-image fp-align-{a}"),
            None => "fp-image".to_owned(),
        };
    let caption = caption
        .map(|c| format!("<figcaption>{c}</figcaption>"))
        .unwrap_or_default();
    format!("<figure class=\"{class}{style}\">{img}{caption}</figure>")
}

/// A button block as `<div class="fp-button-wrap …"><a class="fp-button" …>`: the
/// wrapper carries the alignment (`fp-button-left` / `-center` / `-right`, from the
/// fixed list, never the stored string), the link opens a new window when asked
/// (`target="_blank"`, `rel="noopener"`). A link the renderer can't trust (refused on
/// save, so only a hand-stored tree has one) leaves the label as inert text in a
/// `<span class="fp-button">`, never an `<a>`; a blank label renders nothing. `label`
/// is the label's HTML, escaped and shown as the render's typography says.
fn render_button(
    label: &str,
    href: &str,
    align: Option<&str>,
    new_window: bool,
    style: &str,
) -> String {
    if label.trim().is_empty() {
        return String::new();
    }
    let class =
        match align.and_then(|a| ferropress_core::BUTTON_ALIGNMENTS.iter().find(|k| **k == a)) {
            Some(a) => format!("fp-button-wrap fp-button-{a}"),
            None => "fp-button-wrap".to_owned(),
        };
    let inner = if is_renderable_href(href) {
        let href = html_escape::encode_double_quoted_attribute(href);
        let target = window_attrs(new_window);
        format!("<a class=\"fp-button\" href=\"{href}\"{target}>{label}</a>")
    } else {
        format!("<span class=\"fp-button\">{label}</span>")
    };
    format!("<div class=\"{class}{style}\">{inner}</div>")
}

/// Render a sequence of inline runs (escaping text, applying marks, colours and links).
///
/// Unknown marks are dropped rather than emitted, so a hostile or unrecognized
/// mark name can never inject a tag. A colour is checked again here ([`TextColor`]): a
/// theme colour becomes the class `fp-color-<name>`, an exact one an inline
/// `color:#…`, and any other value nothing.
fn render_runs(runs: &[InlineRun]) -> String {
    let mut out = String::new();
    for run in runs {
        // Escape first, THEN turn each line break (a `\n`, see `InlineRun`) into
        // `<br>`: the `<br>` is ours, never the author's text.
        let mut piece = html_escape::encode_text(&run.text).replace('\n', "<br>");
        for mark in &run.marks {
            piece = match mark.as_str() {
                "bold" | "strong" => format!("<strong>{piece}</strong>"),
                "italic" | "em" => format!("<em>{piece}</em>"),
                "code" => format!("<code>{piece}</code>"),
                "strikethrough" | "strike" => format!("<s>{piece}</s>"),
                "underline" => format!("<u>{piece}</u>"),
                _ => piece,
            };
        }
        // Inside the link, so the author's colour wins over the theme's link colour.
        piece = match run.color.as_deref().and_then(TextColor::parse) {
            // The name is lowercase letters only, so it can't leave the class.
            Some(TextColor::Theme(name)) => {
                format!("<span class=\"fp-color-{name}\">{piece}</span>")
            }
            // `#` and hex digits only, so it can't leave the declaration.
            Some(TextColor::Exact(hex)) => format!("<span style=\"color:{hex}\">{piece}</span>"),
            // Not a colour (a tree saved without validation): the theme's own colour.
            None => piece,
        };
        if let Some(href) = &run.href {
            // Only a present, script-safe URL becomes a live link (see
            // `is_renderable_href`). A rejected href — empty, or a `javascript:` /
            // `data:` scheme — renders as the plain escaped text with no `<a>` wrap,
            // losing nothing and leaking nothing.
            if is_renderable_href(href) {
                let href = html_escape::encode_double_quoted_attribute(href);
                let target = window_attrs(run.new_window);
                piece = format!("<a href=\"{href}\"{target}>{piece}</a>");
            }
        }
        out.push_str(&piece);
    }
    out
}
