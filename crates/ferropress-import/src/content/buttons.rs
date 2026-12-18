//! Buttons: `core/buttons` and its `core/button`s, and the same markup met in HTML
//! (`div.wp-block-buttons`, `div.wp-block-button` holding `a.wp-block-button__link`)
//! → Ferropress button blocks.
//!
//! A button is its label and link; opening in a new window (`target="_blank"`) is
//! kept. A group's justification becomes a lone button's alignment, or, for several
//! buttons side by side, a layout of `auto`-sized cells (one button each) that
//! wraps, never stacks, and spreads its cells as the group did. A vertical group is
//! its buttons one above another, each aligned as the group was. A button's block
//! style (`is-style-outline`) becomes the theme's style of that name when the theme
//! declares one for buttons ([`super::styles`]); what the theme draws otherwise (a
//! button's colours and width, a block style it lacks) is not kept, and reported
//! (`style_dropped`); a button with no usable link becomes its label as text
//! (`button_unlinked`).
//!
//! [`Converter::button`] is the one place a button block is made, so every source
//! that has buttons (a page builder's, say) maps onto it the same way.

use ferropress_core::{BUTTON_ALIGNMENTS, Block, BlockKind, InlineRun};
use scraper::{CaseSensitivity, ElementRef};
use serde_json::Value;

use super::gutenberg::GBlock;
use super::html::{Flow, Mode};
use super::parse::Parsed;
use super::{Converter, block, block_with};
use crate::report::{Issue, Level};

/// The code of a look a page's content set that the theme now decides.
pub(crate) const STYLE_DROPPED: &str = "style_dropped";

/// How a group of buttons lines up: WordPress's `justifyContent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Justify {
    Left,
    Center,
    Right,
    SpaceBetween,
}

impl Justify {
    pub(crate) fn parse(value: &str) -> Option<Justify> {
        match value {
            "left" | "start" | "flex-start" => Some(Justify::Left),
            "center" => Some(Justify::Center),
            "right" | "end" | "flex-end" => Some(Justify::Right),
            "space-between" => Some(Justify::SpaceBetween),
            _ => None,
        }
    }

    /// A lone button's alignment (`None`: the theme's default, the start).
    fn align(self) -> Option<&'static str> {
        match self {
            Justify::Left | Justify::SpaceBetween => None,
            Justify::Center => Some("center"),
            Justify::Right => Some("right"),
        }
    }

    /// A layout's `justify`.
    fn layout(self) -> &'static str {
        match self {
            Justify::Left => "start",
            Justify::Center => "center",
            Justify::Right => "end",
            Justify::SpaceBetween => "space-between",
        }
    }
}

/// A group of buttons' settings, from its block attributes or its classes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Group {
    pub(crate) justify: Option<Justify>,
    pub(crate) vertical: bool,
}

impl Converter<'_, '_> {
    /// A button saying `label` (whitespace collapsed) that goes to `href` (rewritten
    /// like any link to the old site), aligned `align` (one of
    /// [`BUTTON_ALIGNMENTS`], anything else the theme's default), wearing the block
    /// style of `look`, the `core/button` block it came from (when it came from one).
    /// Without a usable link the label is kept as a paragraph and the loss reported; a
    /// blank label leaves nothing. Either way `look`'s look is reported lost.
    pub(crate) fn button(
        &mut self,
        label: &str,
        href: Option<&str>,
        new_window: bool,
        align: Option<&str>,
        look: Option<&GBlock>,
    ) -> Option<Block> {
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        let href = if label.is_empty() {
            None
        } else {
            href.and_then(|h| self.link(h))
        };
        if href.is_none()
            && let Some(b) = look
        {
            self.look_not_kept(b, "button");
        }
        if label.is_empty() {
            return None;
        }
        let Some(href) = href else {
            self.issue(
                Issue::new(
                    Level::Warning,
                    "button_unlinked",
                    "a button with no usable link was kept as its label, as text",
                )
                .with_detail(&label),
            );
            return Some(block(BlockKind::Paragraph {
                runs: vec![InlineRun {
                    text: label,
                    marks: Vec::new(),
                    href: None,
                    new_window: false,
                    color: None,
                }],
                align: None,
                font_size: None,
            }));
        };
        let align = align.and_then(|a| BUTTON_ALIGNMENTS.iter().find(|k| **k == a));
        let mut button = block(BlockKind::Button {
            label,
            href,
            align: align.map(|a| (*a).to_owned()),
            new_window,
        });
        button.style = look.and_then(|b| self.block_style(b, "button"));
        Some(button)
    }

    /// `core/buttons`: its buttons, lined up as the group says.
    pub(crate) fn buttons_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        let html = b.html();
        let classes = match self.parse_html(&html) {
            Parsed::Tree(doc) => doc
                .root_element()
                .child_elements()
                .next()
                .map(|e| e.value().classes().map(str::to_owned).collect::<Vec<_>>())
                .unwrap_or_default(),
            Parsed::Text(text) => {
                self.sizes_inside(b);
                return out.extend(text);
            }
        };
        let group = group_of(b, &classes);
        let mut buttons = Vec::new();
        for inner in b.blocks() {
            if inner.name == "core/button" {
                self.under_block(inner, |conv| conv.button_block(inner, &mut buttons));
            } else {
                self.map_block(inner, &mut buttons);
            }
        }
        out.extend(self.line_up(buttons, group));
    }

    /// `core/button`: the button its saved `div.wp-block-button` makes, wearing the
    /// block's style, and anything else its HTML holds, as blocks.
    fn button_block(&mut self, b: &GBlock, out: &mut Vec<Block>) {
        self.button_style(b);
        let whole = self.html_of(b);
        let (html, codes) = self.expand_shortcodes(&whole);
        let mut f = Flow::new(Mode::Html, &codes);
        f.size = self.block_size(b);
        // The look goes to the first button markup; once taken, it is worn or reported.
        let mut look = Some(b);
        let outer = std::mem::replace(&mut self.in_button_block, true);
        let read = self.read_html(&html, |conv, doc| {
            for node in doc.root_element().children() {
                match ElementRef::wrap(node) {
                    Some(el) if look.is_some() && has(el, "wp-block-button") => {
                        conv.flush(&mut f);
                        conv.button_element(el, None, look.take(), &mut f);
                    }
                    _ => conv.block_node(node, &mut f),
                }
            }
            conv.flush(&mut f);
        });
        self.in_button_block = outer;
        if let Some(b) = look {
            self.look_not_kept(b, "button");
        }
        out.extend(read.map_or_else(|text| text, |()| f.out));
    }

    /// A `core/button` block's own colours and width, which the theme now decides. (Its
    /// block style, `is-style-<name>`, maps to a theme style: [`Self::button`].)
    fn button_style(&mut self, b: &GBlock) {
        let styled = ["backgroundColor", "textColor", "gradient", "style", "width"]
            .iter()
            .any(|k| b.attrs.get(*k).is_some_and(|v| !v.is_null()));
        if styled {
            self.issue(
                Issue::new(
                    Level::Note,
                    STYLE_DROPPED,
                    "a button's own colours or width were not kept; the theme draws every button",
                )
                .with_detail(b.opener()),
            );
        }
    }

    /// Convert `el` if it is block-editor button markup (`div.wp-block-buttons`, or a
    /// `div.wp-block-button` on its own) and say whether it was. Never inlined: the
    /// HTML walk calls it at every level of nesting, and its frame stays out of the
    /// walk's.
    #[inline(never)]
    pub(super) fn buttons_markup(&mut self, el: ElementRef, f: &mut Flow) -> bool {
        if has(el, "wp-block-buttons") {
            self.flush(f);
            self.buttons_element(el, f);
        } else if has(el, "wp-block-button") {
            self.flush(f);
            self.button_element(el, None, None, f);
        } else {
            return false;
        }
        true
    }

    /// `div.wp-block-buttons` met in HTML: the buttons it holds, lined up as its
    /// classes say.
    pub(crate) fn buttons_element(&mut self, el: ElementRef, f: &mut Flow) {
        let classes: Vec<String> = el.value().classes().map(str::to_owned).collect();
        let group = group_from_classes(&classes);
        let mut buttons = Vec::new();
        for item in el.child_elements() {
            if has(item, "wp-block-button") {
                let mut inner = f.nested();
                self.button_element(item, None, None, &mut inner);
                buttons.extend(inner.out);
            } else {
                let mut inner = f.nested();
                self.block_node(*item, &mut inner);
                self.flush(&mut inner);
                buttons.extend(inner.out);
            }
        }
        let lined = self.line_up(buttons, group);
        f.out.extend(lined);
    }

    /// `div.wp-block-button` met in HTML: the button its link makes. `align` is the
    /// group's; a lone button's own `aligncenter` (and so on) class, from before
    /// buttons came in groups, counts when there is none. `look` is the `core/button`
    /// block it was saved by, if any ([`Self::button`]).
    pub(crate) fn button_element(
        &mut self,
        el: ElementRef,
        align: Option<&str>,
        look: Option<&GBlock>,
        f: &mut Flow,
    ) {
        let size = self.size_in(*el, f);
        self.sized_button(el, align, look, f);
        self.size_out(size, f);
    }

    /// [`Self::button_element`], `f` under the element's font size (which only a label
    /// kept as a paragraph wears).
    fn sized_button(
        &mut self,
        el: ElementRef,
        align: Option<&str>,
        look: Option<&GBlock>,
        f: &mut Flow,
    ) {
        let link = el
            .descendent_elements()
            .find(|e| has(*e, "wp-block-button__link"))
            .or_else(|| el.descendent_elements().find(|e| e.value().name() == "a"));
        let Some(link) = link else {
            // No button inside: whatever it holds, as blocks.
            if let Some(b) = look {
                self.look_not_kept(b, "button");
            }
            self.block_children(*el, f);
            return;
        };
        let own = ["left", "center", "right"]
            .into_iter()
            .find(|a| has(el, &format!("align{a}")));
        let label: String = link.text().collect();
        let href = link.value().attr("href");
        if let Some(mut b) = self.button(&label, href, false, align.or(own), look) {
            match &mut b.kind {
                // Only a button that was made keeps a link, and can lose some of it.
                BlockKind::Button { new_window, .. } => {
                    *new_window = self.opens_new_window(link);
                }
                BlockKind::Paragraph { font_size, .. } => *font_size = self.wear_label(link, f),
                _ => {}
            }
            f.out.push(b);
        }
    }

    /// Buttons lined up as `group` says: a lone one aligned, several side by side in
    /// a layout of `auto` cells (one above another when the group is vertical, or
    /// when there are more than a layout holds). Anything else in the group stays
    /// where it was, between them.
    fn line_up(&mut self, mut items: Vec<Block>, group: Group) -> Vec<Block> {
        let count = items
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Button { .. }))
            .count();
        let only_buttons = count == items.len();
        let mut side_by_side = !group.vertical && only_buttons && count > 1;
        // A row a layout can't hold here (more than a layout's cells, or nested
        // past the layout depth): the buttons stack, as a flattened layout does.
        if side_by_side && let Some(why) = self.cannot_lay_out(count, "buttons") {
            self.issue(Issue::new(
                Level::Note,
                "layout_flattened",
                format!(
                    "a buttons group's row was not kept ({why}); its buttons follow one \
                     above another"
                ),
            ));
            side_by_side = false;
        }
        if !side_by_side {
            let align = group.justify.and_then(Justify::align);
            for item in &mut items {
                if let BlockKind::Button { align: a, .. } = &mut item.kind
                    && a.is_none()
                {
                    *a = align.map(str::to_owned);
                }
            }
            return items;
        }
        let cells = items
            .into_iter()
            .map(|b| {
                block_with(
                    BlockKind::Cell {
                        size: Some("auto".to_owned()),
                        size_medium: None,
                        size_narrow: None,
                        align: None,
                    },
                    vec![b],
                )
            })
            .collect();
        let layout = BlockKind::Layout {
            gap: None,
            row_gap: None,
            justify: group.justify.map(|j| j.layout().to_owned()),
            align: Some("center".to_owned()),
            wrap: true,
            stack: Some("never".to_owned()),
            width: None,
        };
        vec![block_with(layout, cells)]
    }
}

/// Whether `el` has the class `class`.
fn has(el: ElementRef, class: &str) -> bool {
    el.value()
        .has_class(class, CaseSensitivity::AsciiCaseInsensitive)
}

/// A `core/buttons` block's settings: its `layout` attribute (WordPress 5.9 on),
/// else its older `contentJustification` / `orientation`, else its classes.
fn group_of(b: &GBlock, classes: &[String]) -> Group {
    let layout = b.attrs.get("layout");
    let setting = |key: &str| layout.and_then(|l| l.get(key)).and_then(Value::as_str);
    let from_classes = group_from_classes(classes);
    Group {
        justify: setting("justifyContent")
            .or_else(|| b.attr_str("contentJustification"))
            .and_then(Justify::parse)
            .or(from_classes.justify),
        vertical: setting("orientation")
            .or_else(|| b.attr_str("orientation"))
            .map(|o| o == "vertical")
            .unwrap_or(from_classes.vertical),
    }
}

/// A group's settings from the classes WordPress writes on `div.wp-block-buttons`
/// (`is-content-justification-center`, `is-vertical`).
pub(crate) fn group_from_classes(classes: &[String]) -> Group {
    Group {
        justify: classes
            .iter()
            .find_map(|c| c.strip_prefix("is-content-justification-"))
            .and_then(Justify::parse),
        vertical: classes.iter().any(|c| c == "is-vertical"),
    }
}
