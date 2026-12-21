//! # ferropress-render
//!
//! The ONE place a block tree becomes HTML. ARCHITECTURE INVARIANT: there is
//! exactly one `BlockKind -> HTML` dispatch in the entire workspace and it lives
//! here (in [`blocks`]). The editor preview and the public serve path both call
//! [`render`], guaranteeing what-you-see-is-what-you-publish. CI greps for the
//! dispatch marker (`FERROPRESS-RENDER-DISPATCH`) to forbid a second
//! implementation anywhere else — the three diverged match statements in rinch
//! are the cautionary tale this rule exists to prevent.
//!
//! Templates (MiniJinja, in `ferropress-theme`) receive the single pre-rendered
//! HTML string from here; they never see blocks.
//!
//! ## Escaping
//!
//! Every piece of user/author-supplied text is passed through `html-escape`
//! before it reaches the output buffer. The renderer never concatenates raw
//! author text into the HTML stream. The resulting [`Html`] newtype marks a
//! string as already-escaped, render-ready output so it cannot be confused with
//! a raw `String` further down the pipeline.
//!
//! ## What the renderer can't know
//!
//! The renderer is pure: no store, no plugin runtime. Two kinds of block need something
//! from outside, and each reaches it through a seam the caller fills in ([`Embeds`]):
//! a custom (plugin) block through [`CustomBlockRenderer`], and a form embed through
//! [`FormResolver`], which hands over the form an embed names, already read from the store.

pub mod blocks;
mod form;
mod form_fields;
mod layout;
pub mod texturize;

pub use form::{EmbeddedForm, FormFill, FormResolver, NoForms, render_form};
pub use texturize::Typography;

use ferropress_core::BlockTree;

/// Opaque rendered HTML. Newtype so a raw `String` can't be mistaken for
/// already-escaped, render-ready output.
#[derive(Debug, Clone, PartialEq)]
pub struct Html(pub String);

impl Html {
    /// An empty fragment.
    pub fn empty() -> Self {
        Html(String::new())
    }

    /// Borrow the inner HTML string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume into the inner `String`.
    pub fn into_string(self) -> String {
        self.0
    }
}

/// The id of the anchor a read-more break renders as on a post's own page
/// (`<span id="more" class="fp-more"></span>`), so a listing's "Continue reading" links to
/// `<post url>#more`. A body rendered with an [`Embeds::id_prefix`] puts that before it.
pub const MORE_ANCHOR: &str = "more";

/// Whether a render is for the public site ([`RenderMode::Publish`]) or the
/// authenticated draft preview ([`RenderMode::Preview`], served by the admin's
/// new-tab "preview draft in the real theme" path).
///
/// The block dispatch is deliberately **mode-invariant**: a preview must show exactly
/// what publishing will produce (the what-you-see-is-what-you-publish invariant this
/// crate exists to guarantee), so the "this is a preview" signal lives in the chrome
/// (a banner + forced `noindex`), never in the block HTML. `mode` is threaded through
/// the dispatch so a future *non-content* rendering-context difference has a seam, but
/// today no block consults it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    Publish,
    Preview,
}

/// Resolves a custom (plugin) block to HTML. The renderer itself is pure and has
/// no plugin runtime, so it delegates `BlockKind::Custom` through this seam:
/// `ferropress-plugin-host` implements it (running the plugin's `render_block`
/// export); the render crate gains no wasmtime/extism dependency.
///
/// Returning `None` falls back to the built-in typed placeholder (so a tree still
/// renders with the plugin absent). A returned [`Html`] is the plugin's FINAL
/// output and is emitted **raw** — plugins are operator-installed, trusted code
/// (output sanitization / trust tiers are a separate concern), exactly as a
/// WordPress shortcode emits arbitrary HTML.
///
/// `Send + Sync` so it can be shared as `Arc<dyn CustomBlockRenderer>` across the
/// async serve path + the regen loop (axum state must be `Send + Sync`).
pub trait CustomBlockRenderer: Send + Sync {
    /// Render the custom block identified by `(plugin, name)` with its opaque JSON
    /// `data`, or `None` to use the placeholder.
    fn render(&self, plugin: &str, name: &str, data: &serde_json::Value) -> Option<Html>;
}

/// A [`CustomBlockRenderer`] that resolves nothing — every custom block falls back
/// to the placeholder. Used by [`render`] when no plugin host is wired (tests,
/// the editor before a host exists).
pub struct NoCustomBlocks;

impl CustomBlockRenderer for NoCustomBlocks {
    fn render(&self, _plugin: &str, _name: &str, _data: &serde_json::Value) -> Option<Html> {
        None
    }
}

/// What a render takes from outside the block tree: custom (plugin) blocks, form embeds,
/// the page the body is shown on, and how the site shows its authors' text.
pub struct Embeds<'a> {
    /// Renders custom (plugin) blocks.
    pub custom: &'a dyn CustomBlockRenderer,
    /// Hands over the form each `form_embed` names. An embed it doesn't resolve renders
    /// nothing, as one of a form in the trash does.
    pub forms: &'a dyn FormResolver,
    /// The path of the page this body is shown on, percent-encoded as the site links it
    /// (`/caf%C3%A9`): what a form posts as `fp_from`, for the result page's way back.
    /// `None` (or a path [`ferropress_core::forms::safe_from_path`] refuses) writes no
    /// `fp_from`.
    pub page_path: Option<&'a str>,
    /// Goes before the ids the body makes (an embed block's uid in the ids of its form, the
    /// read-more anchor [`MORE_ANCHOR`]), to tell this body from the others on the same
    /// page: uids are unique in one body only, and a listing shows several. Empty for a
    /// page's own body.
    pub id_prefix: &'a str,
    /// How the text an author wrote is shown: as typed, or curled as WordPress shows it
    /// ([`texturize`]). Only the text of blocks an author writes in is affected (see
    /// [`blocks`]); the stored tree never is.
    pub typography: Typography,
    /// Whether an embed of a provider Ferropress frames (a YouTube video, a Kindle card:
    /// [`ferropress_core::embed`]) shows as that frame, or as the link every other embed is.
    pub frames: EmbedFrames,
}

/// How an embed Ferropress can show as the provider's own frame is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedFrames {
    /// As its frame: a page of the site, and its preview.
    Shown,
    /// As a link to the embedded page, as every other embed is: a syndication feed, whose
    /// readers drop or refuse frames, and where a player is not the reader's to load.
    AsLinks,
}

impl Embeds<'static> {
    /// Nothing resolved: custom blocks render as placeholders, form embeds as nothing.
    pub fn none() -> Self {
        Embeds {
            custom: &NoCustomBlocks,
            forms: &NoForms,
            page_path: None,
            id_prefix: "",
            typography: Typography::AsTyped,
            frames: EmbedFrames::Shown,
        }
    }
}

/// What every block of one render reads besides itself: the mode, the seams, and, inside a
/// form's body, the form being rendered.
#[derive(Clone, Copy)]
pub(crate) struct Ctx<'a> {
    pub(crate) mode: RenderMode,
    pub(crate) embeds: &'a Embeds<'a>,
    /// Set while rendering a form's own body: its fields and submit button render only
    /// here, and a form embed never does (forms don't nest).
    pub(crate) form: Option<&'a form::FormScope<'a>>,
}

/// Render a whole block tree to HTML with no custom-block resolution (custom
/// blocks render as placeholders) and no form embeds (they render nothing). Equivalent
/// to [`render_embeds`] with [`Embeds::none`]. The single public entry point for the
/// pure path.
pub fn render(tree: &BlockTree, mode: RenderMode) -> Html {
    render_embeds(tree, mode, &Embeds::none())
}

/// Render a whole block tree to HTML, resolving custom (plugin) blocks through
/// `custom`; form embeds render nothing. [`render_embeds`] resolves them too.
pub fn render_with(tree: &BlockTree, mode: RenderMode, custom: &dyn CustomBlockRenderer) -> Html {
    render_shown(tree, mode, custom, Typography::AsTyped)
}

/// [`render_with`], showing the author's text as `typography` says: as typed, or
/// curled as WordPress shows it ([`texturize`]). Form embeds render nothing.
pub fn render_shown(
    tree: &BlockTree,
    mode: RenderMode,
    custom: &dyn CustomBlockRenderer,
    typography: Typography,
) -> Html {
    render_embeds(
        tree,
        mode,
        &Embeds {
            custom,
            typography,
            ..Embeds::none()
        },
    )
}

/// Render a whole block tree to HTML, resolving custom (plugin) blocks and form embeds
/// through `embeds`. The serve/publish path passes the plugin host and the forms the body
/// embeds here, so both get their real HTML.
///
/// Walks `tree.blocks` in order, dispatches each top-level block through the
/// single [`blocks::render_block`] match (which recurses into children), and
/// concatenates the fragments. Returns ready-to-embed [`Html`].
pub fn render_embeds(tree: &BlockTree, mode: RenderMode, embeds: &Embeds<'_>) -> Html {
    let ctx = Ctx {
        mode,
        embeds,
        form: None,
    };
    Html(render_blocks(&tree.blocks, ctx))
}

/// `blocks` rendered in order and concatenated.
pub(crate) fn render_blocks(blocks: &[ferropress_core::Block], ctx: Ctx<'_>) -> String {
    let mut out = String::new();
    for block in blocks {
        out.push_str(blocks::render_block(block, ctx).as_str());
    }
    out
}

#[cfg(test)]
mod block_tests;
#[cfg(test)]
mod button_tests;
#[cfg(test)]
mod color_tests;
#[cfg(test)]
mod embed_tests;
#[cfg(test)]
mod enlarge_tests;
#[cfg(test)]
mod form_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod more_tests;
#[cfg(test)]
mod style_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_core::{Block, BlockKind, InlineRun};

    fn run(text: &str) -> InlineRun {
        InlineRun {
            text: text.to_owned(),
            marks: Vec::new(),
            href: None,
            new_window: false,
            color: None,
        }
    }

    fn linked(text: &str, href: &str) -> InlineRun {
        InlineRun {
            text: text.to_owned(),
            marks: Vec::new(),
            href: Some(href.to_owned()),
            new_window: false,
            color: None,
        }
    }

    #[test]
    fn a_link_opens_a_new_window_only_when_it_says_so() {
        let mut runs = vec![linked("here", "/a"), linked("there", "/b"), run("nowhere")];
        runs[1].new_window = true;
        // Not a link: the flag says nothing.
        runs[2].new_window = true;
        assert_eq!(
            render(&para(runs), RenderMode::Publish).as_str(),
            "<p><a href=\"/a\">here</a>\
             <a href=\"/b\" target=\"_blank\" rel=\"noopener\">there</a>nowhere</p>"
        );
    }

    fn para(runs: Vec<InlineRun>) -> BlockTree {
        BlockTree::from_blocks(vec![block(BlockKind::Paragraph {
            runs,
            align: None,
            font_size: None,
        })])
    }

    fn block(kind: BlockKind) -> Block {
        Block {
            uid: "test-uid".to_owned(),
            kind,
            children: Vec::new(),
            style: None,
        }
    }

    #[test]
    fn renders_paragraph_and_escapes_text() {
        let tree = BlockTree::from_blocks(vec![block(BlockKind::Paragraph {
            runs: vec![run("hello <b> & 'world'")],
            align: None,
            font_size: None,
        })]);
        let html = render(&tree, RenderMode::Publish);
        // The angle brackets and ampersand must be escaped; the <p> wrapper is
        // emitted by the renderer (not author text), so it stays literal.
        assert!(html.as_str().starts_with("<p>"));
        assert!(html.as_str().contains("&lt;b&gt;"));
        assert!(html.as_str().contains("&amp;"));
        assert!(!html.as_str().contains("<b>"));
    }

    #[test]
    fn renders_heading_with_clamped_level() {
        let tree = BlockTree::from_blocks(vec![block(BlockKind::Heading {
            level: 9, // out of range; renderer clamps into 1..=6
            runs: vec![run("Title")],
            align: None,
            font_size: None,
        })]);
        let html = render(&tree, RenderMode::Publish);
        assert!(html.as_str().contains("<h6>Title</h6>"));
    }

    #[test]
    fn renders_ordered_list_from_children() {
        let item = |t: &str| Block {
            uid: "li".to_owned(),
            kind: BlockKind::Paragraph {
                runs: vec![run(t)],
                align: None,
                font_size: None,
            },
            children: Vec::new(),
            style: None,
        };
        let list = Block {
            uid: "list".to_owned(),
            kind: BlockKind::List { ordered: true },
            children: vec![item("one"), item("two")],
            style: None,
        };
        let tree = BlockTree::from_blocks(vec![list]);
        let html = render(&tree, RenderMode::Publish);
        assert!(html.as_str().starts_with("<ol>"));
        assert!(html.as_str().contains("<li>"));
        assert!(html.as_str().contains("one"));
        assert!(html.as_str().contains("two"));
        assert!(html.as_str().trim_end().ends_with("</ol>"));
    }

    #[test]
    fn renders_safe_link_as_anchor() {
        let html = render(
            &para(vec![linked("docs", "https://example.com/a?b=c")]),
            RenderMode::Publish,
        );
        assert_eq!(
            html.as_str(),
            "<p><a href=\"https://example.com/a?b=c\">docs</a></p>"
        );
    }

    #[test]
    fn renders_relative_and_mailto_links() {
        let rel = render(
            &para(vec![linked("about", "/about#team")]),
            RenderMode::Publish,
        );
        assert!(rel.as_str().contains("<a href=\"/about#team\">about</a>"));
        let mail = render(
            &para(vec![linked("mail", "mailto:hi@example.com")]),
            RenderMode::Publish,
        );
        assert!(
            mail.as_str()
                .contains("<a href=\"mailto:hi@example.com\">mail</a>")
        );
    }

    #[test]
    fn drops_script_scheme_link_but_keeps_text() {
        // A `javascript:` href must NOT become an executable anchor; the visible
        // (escaped) text survives so no content is lost. This is the stored-XSS
        // guard the link toolbar directly exposes.
        for href in [
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:x",
        ] {
            let html = render(&para(vec![linked("click me", href)]), RenderMode::Publish);
            assert!(
                !html.as_str().contains("<a "),
                "{href} must not produce an anchor: {}",
                html.as_str()
            );
            assert!(
                !html.as_str().contains("javascript:"),
                "scheme must not appear: {}",
                html.as_str()
            );
            assert!(
                html.as_str().contains("click me"),
                "link text must survive: {}",
                html.as_str()
            );
        }
    }

    #[test]
    fn drops_empty_href_link() {
        // An empty href is not a link — render the text plain, no degenerate
        // `<a href="">` (which would reload the current page on click).
        let html = render(&para(vec![linked("x", "")]), RenderMode::Publish);
        assert_eq!(html.as_str(), "<p>x</p>");
    }

    #[test]
    fn embed_safe_url_renders_anchor() {
        let tree = BlockTree::from_blocks(vec![block(BlockKind::Embed {
            provider: "youtube".to_owned(),
            url: "https://youtu.be/abc".to_owned(),
        })]);
        let html = render(&tree, RenderMode::Publish);
        assert!(
            html.as_str()
                .contains("<a href=\"https://youtu.be/abc\" rel=\"noopener\">")
        );
    }

    #[test]
    fn embed_script_or_empty_url_is_inert() {
        // The embed url is author/plugin/import-controlled and flows through the same
        // link guard: a script scheme (or empty url) must NOT become a clickable
        // anchor, but the label text is preserved.
        for url in ["javascript:alert(1)", "data:text/html,x", ""] {
            let tree = BlockTree::from_blocks(vec![block(BlockKind::Embed {
                provider: "p".to_owned(),
                url: url.to_owned(),
            })]);
            let html = render(&tree, RenderMode::Publish);
            // No anchor at all, and specifically no executable href. The url may
            // still appear as inert escaped label text — that's harmless.
            assert!(
                !html.as_str().contains("<a "),
                "{url:?} must not produce an anchor: {}",
                html.as_str()
            );
            assert!(
                !html.as_str().contains("href="),
                "{url:?} must not emit an href: {}",
                html.as_str()
            );
        }
    }

    #[test]
    fn link_href_is_attribute_escaped() {
        // A safe scheme whose href carries attribute-breaking characters (but no
        // whitespace, which would reject it) stays inert: the double-quote and
        // angle brackets are escaped so the payload can't close the attribute and
        // inject a tag.
        let html = render(
            &para(vec![linked(
                "x",
                "https://example.com/\"><script>alert(1)</script>",
            )]),
            RenderMode::Publish,
        );
        assert!(
            !html.as_str().contains("<script"),
            "must not break out of href: {}",
            html.as_str()
        );
        assert!(
            html.as_str().contains("&quot;"),
            "quote must be escaped: {}",
            html.as_str()
        );
    }
}
