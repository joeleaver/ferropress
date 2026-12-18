//! [`Check::LayoutBlocks`]: layouts and spacers reach the page, and the theme styles them.
//!
//! Two halves. **Rendered**: a single page and a wide page whose body holds a layout (sized
//! cells, a gap, no stacking) and a spacer, rendered by core's own renderer, must show that
//! markup exactly as core wrote it (`| safe`): a theme that escapes or rewrites it shows the
//! reader markup as text, or loses the sizes. **Styled**: core's layout markup is plain
//! `<div>`s whose arrangement lives entirely in the theme's CSS, so a theme whose
//! stylesheets never use the layout hooks shows every author's columns stacked, whatever
//! sizes they chose. The scan reads every `.css` asset and the `<style>` elements of every
//! template (a theme may inline its CSS), CSS comments aside, for each hook in [`HOOKS`]; a
//! template's markup outside `<style>` doesn't count, so a `data-stack` attribute of its own
//! isn't taken for a rule. Whether
//! the rules *look* right is the theme's own business; only their presence is checked.

use ferropress_core::{Block, BlockKind, BlockTree};
use ferropress_render::{RenderMode, render};

use super::checks::Findings;
use super::{Check, Finding, ThemeUnderCheck, probes};
use crate::templates::{PAGE_WIDE_TEMPLATE, SINGLE_TEMPLATE};

/// The hooks a theme's stylesheets must use: the classes, the stacking attribute, and every
/// custom property that carries an author's choice (`docs/themes.md`, "Layouts").
pub(super) const HOOKS: [&str; 9] = [
    ".fp-layout",
    ".fp-cell",
    "data-stack",
    "--fp-gap",
    "--fp-row-gap",
    "--fp-cell-flex",
    "--fp-cell-flex-medium",
    "--fp-cell-flex-narrow",
    "--fp-spacer-height",
];

/// The probe body: a layout of a fixed-share cell, a percentage cell and an `auto` cell,
/// with a gap and every option set, then a spacer, as core renders them.
pub(super) fn probe_body() -> String {
    let block = |kind, children| Block {
        uid: String::new(),
        kind,
        children,
        style: None,
    };
    let para = |text: &str| {
        block(
            BlockKind::Paragraph {
                runs: vec![ferropress_core::InlineRun {
                    text: text.to_owned(),
                    marks: Vec::new(),
                    href: None,
                    new_window: false,
                    color: None,
                }],
                align: None,
                font_size: None,
            },
            Vec::new(),
        )
    };
    let cell = |size: &str, narrow: Option<&str>, text: &str| {
        block(
            BlockKind::Cell {
                size: Some(size.to_owned()),
                size_medium: Some("50%".to_owned()),
                size_narrow: narrow.map(str::to_owned),
                align: Some("center".to_owned()),
            },
            vec![para(text)],
        )
    };
    let tree = BlockTree::from_blocks(vec![
        block(
            BlockKind::Layout {
                gap: Some("2rem".to_owned()),
                row_gap: Some("1rem".to_owned()),
                justify: Some("space-between".to_owned()),
                align: Some("start".to_owned()),
                wrap: true,
                stack: Some("never".to_owned()),
                width: Some("wide".to_owned()),
            },
            vec![
                cell("2fr", None, "Layout probe one"),
                cell("33.33%", Some("100%"), "Layout probe two"),
                cell("auto", None, "Layout probe three"),
            ],
        ),
        block(
            BlockKind::Spacer {
                height: "3rem".to_owned(),
            },
            Vec::new(),
        ),
    ]);
    render(&tree, RenderMode::Publish).into_string()
}

pub(super) fn layout_blocks(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::LayoutBlocks);
    let body = probe_body();
    let mut ctx = probes::single();
    ctx["body"] = body.clone().into();
    for (template, subject) in [
        (SINGLE_TEMPLATE, "single"),
        (PAGE_WIDE_TEMPLATE, "page-wide"),
    ] {
        if let Some(html) = f.render(template, subject, &ctx)
            && !html.contains(&body)
        {
            f.push(
                template,
                subject,
                "doesn't show a layout in `body` as core rendered it; write `body` with \
                 `| safe` and leave its markup as it is"
                    .to_owned(),
                Some(&html),
            );
        }
    }

    let css = theme_css(theme);
    let missing: Vec<&str> = HOOKS
        .iter()
        .copied()
        .filter(|hook| !mentions(&css, hook))
        .collect();
    if !missing.is_empty() {
        f.push(
            "stylesheets",
            "layout hooks",
            format!(
                "no stylesheet uses {}; layouts would show their cells stacked whatever sizes \
                 the author chose (docs/themes.md, \"Layouts\", has rules to start from)",
                missing.join(", ")
            ),
            None,
        );
    }
    f.into_vec()
}

/// All of the theme's CSS, comments aside: every `.css` asset, then the `<style>` elements
/// of every template (a theme may inline its CSS). The scan the hook checks read.
pub(super) fn theme_css(theme: &ThemeUnderCheck) -> String {
    let mut css = String::new();
    let inline: Vec<String> = theme
        .templates
        .iter()
        .flat_map(|(_, html)| style_elements(html))
        .collect();
    let stylesheets = theme.stylesheets.iter().map(|(_, t)| t.as_str());
    for text in stylesheets.chain(inline.iter().map(String::as_str)) {
        css.push_str(&strip_css_comments(text));
        css.push('\n');
    }
    css
}

/// Whether `text` holds `token` as a whole name: not followed by another name character, so
/// `--fp-cell-flex` isn't found in `--fp-cell-flex-medium` alone.
pub(super) fn mentions(text: &str, token: &str) -> bool {
    text.match_indices(token).any(|(at, _)| {
        !text[at + token.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

/// The contents of `html`'s `<style>` elements (an unclosed one runs to the end), the tag
/// names in any case, read as a browser would after the template engine: `{# … #}`
/// template comments are gone first, then an `<!-- … -->` comment outside a `<style>` hides
/// what it holds, while inside one (raw text to HTML) it is part of the CSS.
fn style_elements(html: &str) -> Vec<String> {
    let text = blank_template_comments(html);
    // ASCII lowercasing keeps every byte offset, so they index `text` too.
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let comment = lower[at..].find("<!--").map(|c| at + c);
        let Some(open) = lower[at..].find("<style").map(|o| at + o) else {
            break;
        };
        if let Some(c) = comment.filter(|&c| c < open) {
            match lower[c + 4..].find("-->") {
                Some(end) => at = c + 4 + end + 3,
                None => break,
            }
            continue;
        }
        let tag = open + "<style".len();
        // `<style>` or `<style …>`, not `<styles>`.
        if !lower[tag..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace()) {
            at = tag;
            continue;
        }
        let Some(gt) = lower[tag..].find('>') else {
            break;
        };
        let start = tag + gt + 1;
        let end = lower[start..]
            .find("</style")
            .map_or(text.len(), |e| start + e);
        out.push(text[start..end].to_owned());
        at = end;
    }
    out
}

/// `html` with its `{# … #}` template comments blanked out (ASCII spaces, so every
/// offset is kept); an unclosed one runs to the end.
fn blank_template_comments(html: &str) -> String {
    let mut bytes = html.as_bytes().to_vec();
    let mut at = 0;
    while let Some(start) = html[at..].find("{#").map(|s| at + s) {
        let end = html[start + 2..]
            .find("#}")
            .map_or(html.len(), |e| start + 2 + e + 2);
        bytes[start..end].fill(b' ');
        at = end;
    }
    String::from_utf8(bytes).expect("only whole comments, ASCII-delimited, were blanked")
}

/// `text` without its `/* … */` comments (an unclosed one runs to the end).
fn strip_css_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("*/") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_only_whole_and_outside_comments() {
        assert!(mentions("flex: var(--fp-cell-flex);", "--fp-cell-flex"));
        assert!(mentions("var(--fp-cell-flex, 1 1 0%)", "--fp-cell-flex"));
        assert!(!mentions("var(--fp-cell-flex-medium)", "--fp-cell-flex"));
        assert!(mentions(".fp-layout{}", ".fp-layout"));
        assert!(!mentions(".fp-layouts{}", ".fp-layout"));
        let css = strip_css_comments("a{} /* .fp-cell */ b{} /* open");
        assert_eq!(css, "a{}  b{} ");
    }

    #[test]
    fn only_a_templates_style_elements_count_as_css() {
        let html = "<div data-stack=\"x\"><STYLE media=\"all\">.fp-cell{}</STYLE>\
                    <styles>.fp-gap</styles><style>.fp-layout{}";
        assert_eq!(style_elements(html), [".fp-cell{}", ".fp-layout{}"]);
        assert!(style_elements("<p data-stack>no css</p>").is_empty());
        let commented = "<!-- <style>.fp-cell{}</style> -->{# <style>.fp-gap{}</style> #}\
                         <style>é.fp-layout{}</style>";
        assert_eq!(style_elements(commented), ["é.fp-layout{}"]);
        // Inside a `<style>`, `<!--` is CSS text (legacy wrapping), not a comment;
        // a template comment is gone before HTML sees it, `<!--` in it included.
        let legacy = "<style><!-- .fp-layout{} --></style>";
        assert_eq!(style_elements(legacy), ["<!-- .fp-layout{} -->"]);
        let jinja_first = "{# old <!-- #}<style>.fp-cell{}</style><!-- note -->";
        assert_eq!(style_elements(jinja_first), [".fp-cell{}"]);
    }

    #[test]
    fn the_probe_body_is_core_markup_with_every_hook() {
        let body = probe_body();
        for needle in [
            "class=\"fp-layout\"",
            "data-stack=\"never\"",
            "--fp-gap:2rem",
            "--fp-cell-flex-medium:",
            "--fp-cell-flex-narrow:",
            "class=\"fp-spacer\"",
        ] {
            assert!(body.contains(needle), "{needle}: {body}");
        }
    }
}
