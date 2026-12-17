//! Divi 4 Builder content: a body of `[et_pb_section]` shortcodes → layouts, cells and
//! blocks.
//!
//! Divi stores a page it builds as nested shortcodes: sections hold rows, rows hold
//! columns, columns hold modules (`[et_pb_text]`, `[et_pb_image]`, `[et_pb_button]`…).
//! A body is Divi content when it opens an `[et_pb_section]` ([`is_divi`]); only then
//! are `et_pb_*` shortcodes read as the builder's, so a classic post's other shortcodes
//! are untouched. Text outside the builder's shortcodes, and every other shortcode
//! inside a module's text, converts as classic content does.
//!
//! - **A section** is a band of rows: its rows follow one another. A *specialty*
//!   section, whose columns sit beside one another with rows inside them, is a layout
//!   like a row; a *fullwidth* section's modules follow one another.
//! - **A row** (`et_pb_row`, `et_pb_row_inner`) → a layout with a cell per column, each
//!   cell sized from the row's `column_structure` (`1_2,1_4,1_4` → `2fr 1fr 1fr`; equal
//!   columns take equal shares) or the column's own `type`. A row of one column is its
//!   content, with no layout around it, unless its look becomes a style. What a layout
//!   can't hold (more than 12 columns, nesting past 4 layouts, modules outside the
//!   columns) flattens, its content in order (`layout_flattened`).
//! - **A boxed row or column** (a background colour or gradient, a border, a radius, a
//!   shadow) → the theme's `card` style ([`super::styles`]), when the theme declares
//!   one; otherwise the look is reported (`style_dropped`).
//! - **Modules** ([`modules`]): text, image, button, divider, code, blurb; a contact or
//!   sign-up form is reported `form_found`; any other module is reported by name
//!   (`divi_module_dropped`), its text kept.
//! - **Design settings** (colours, fonts, spacing, animation, custom CSS: anything that
//!   is neither content nor the builder's own bookkeeping) are the theme's to draw:
//!   dropped, and reported once per body (`divi_design_dropped`, [`design`]).
//! - **A module hidden on every device** (`disabled_on="on|on|on"`) was not shown, so it
//!   is removed (`divi_hidden_dropped`).
//! - **Block-editor markers** (`<!-- wp:… -->`) left in the builder's content from before
//!   the page was built with Divi are taken out ([`markers`]).

mod design;
mod markers;
mod modules;

use std::collections::BTreeSet;

use ferropress_core::{Block, BlockKind, SizeUse};

use super::shortcodes::{Closers, open_tag, parse_attrs, whole_shortcode};
use super::{Converter, block_with, container_style, gutenberg, layout::cell};
use crate::report::{Issue, Level};
use markers::Part;
pub(crate) use markers::{Page, page};

/// What a conversion has met of Divi content so far.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// Whether the body held Divi content.
    pub(crate) seen: bool,
    /// Whether the text in hand may hold a self-closing block marker left in a Divi page
    /// ([`markers`]), to be converted where it stands.
    pub(crate) blocks_in_text: bool,
    /// Whether the body held left-over markers that converter 11 and older read as blocks.
    pub(crate) markers_misread: bool,
    /// The design settings dropped, by name, each once.
    pub(crate) design: BTreeSet<String>,
}

/// Whether `content` is Divi Builder content: it opens an `[et_pb_section]`.
pub(crate) fn is_divi(content: &str) -> bool {
    content.match_indices("[et_pb_section").any(|(at, _)| {
        !content[..at].ends_with('[')
            && open_tag(content, at).is_some_and(|t| t.name == "et_pb_section")
    })
}

/// One of the builder's shortcodes, as written.
#[derive(Debug, Clone)]
pub(crate) struct Module {
    /// Its name, lowercased (`et_pb_text`).
    pub(crate) name: String,
    /// Its `key=value` settings, keys lowercased, Divi's escapes decoded.
    pub(crate) attrs: Vec<(String, String)>,
    /// What it encloses (empty when nothing).
    pub(crate) content: String,
    /// Its opening tag, for the report.
    pub(crate) opener: String,
    /// The whole shortcode.
    pub(crate) raw: String,
}

impl Module {
    /// A setting, trimmed; `None` when absent or blank.
    pub(crate) fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    }

    pub(crate) fn on(&self, key: &str) -> bool {
        self.attr(key) == Some("on")
    }

    /// Its name for people: `et_pb_fullwidth_header` → `fullwidth header`.
    pub(crate) fn label(&self) -> String {
        self.name.trim_start_matches("et_pb_").replace('_', " ")
    }

    fn is_column(&self) -> bool {
        matches!(self.name.as_str(), "et_pb_column" | "et_pb_column_inner")
    }
}

/// A piece of Divi content: one of the builder's shortcodes, or text between them.
#[derive(Debug, Clone)]
pub(crate) enum Piece {
    Module(Module),
    Text(String),
}

impl Piece {
    fn is_blank(&self) -> bool {
        matches!(self, Piece::Text(t) if t.trim().is_empty())
    }
}

/// Divi's escapes in a setting's value: it writes `"`, `[` and `]` as `%22`, `%91`
/// and `%93` so that they can't end the value or the shortcode.
fn decode(value: &str) -> String {
    value
        .replace("%22", "\"")
        .replace("%91", "[")
        .replace("%93", "]")
}

/// `s` split into the builder's shortcodes (`[et_pb_…]`, each with what it encloses)
/// and the text between them. An escaped `[[et_pb_…]]` is text.
pub(crate) fn pieces(s: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut closers = Closers::default();
    let mut text_from = 0;
    let mut i = 0;
    while let Some(rel) = s[i..].find("[et_pb_") {
        let at = i + rel;
        i = at + 1;
        if s[..at].ends_with('[') {
            continue;
        }
        let Some((tag, end)) = whole_shortcode(s, at, &mut closers) else {
            continue;
        };
        if at > text_from {
            out.push(Piece::Text(s[text_from..at].to_owned()));
        }
        let closer = format!("[/{}]", tag.name);
        let content = if !tag.self_closing && s[..end].ends_with(&closer) && end > tag.after_open {
            &s[tag.after_open..end - closer.len()]
        } else {
            ""
        };
        let (attrs, _) = parse_attrs(tag.attr_text);
        out.push(Piece::Module(Module {
            name: tag.name.to_ascii_lowercase(),
            attrs: attrs.into_iter().map(|(k, v)| (k, decode(&v))).collect(),
            content: content.to_owned(),
            opener: s[at..tag.after_open].to_owned(),
            raw: s[at..end].to_owned(),
        }));
        text_from = end;
        i = end;
    }
    if text_from < s.len() {
        out.push(Piece::Text(s[text_from..].to_owned()));
    }
    out
}

/// The largest denominator a column's share may have. Divi's own are at most 6; past
/// 12 (a layout's most cells) a share is not one Divi writes, and is read as unknown,
/// which also bounds the arithmetic in [`cell_sizes`] (the lcm of 1..=12 is 27720).
const MAX_DENOMINATOR: u64 = 12;

/// A column's share of its row, from Divi's `a_b` (`1_3`): `(a, b)`.
fn fraction(value: &str) -> Option<(u64, u64)> {
    let (a, b) = value.trim().split_once('_')?;
    let (a, b) = (a.parse::<u64>().ok()?, b.parse::<u64>().ok()?);
    (a > 0 && b > 0 && a <= b && b <= MAX_DENOMINATOR).then_some((a, b))
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The cells' sizes for columns of these shares: `None` each when they are equal (or
/// any is unknown), else each a share of the row in `fr` (`1_2,1_4,1_4` → `2fr`,
/// `1fr`, `1fr`).
fn cell_sizes(shares: &[Option<(u64, u64)>]) -> Vec<Option<String>> {
    let known: Option<Vec<(u64, u64)>> = shares.iter().copied().collect();
    let Some(known) = known else {
        return vec![None; shares.len()];
    };
    let lcm = known.iter().fold(1, |l, (_, b)| l / gcd(l, *b) * b);
    let parts: Vec<u64> = known.iter().map(|(a, b)| a * (lcm / b)).collect();
    let common = parts.iter().fold(0, |g, p| gcd(g, *p)).max(1);
    if parts.iter().all(|p| *p == parts[0]) {
        return vec![None; shares.len()];
    }
    parts
        .iter()
        .map(|p| {
            let size = format!("{}fr", p / common);
            SizeUse::Track.parse(&size).ok().map(|s| s.to_string())
        })
        .collect()
}

impl Converter<'_, '_> {
    /// A Divi body: its sections, and whatever text stands outside them.
    pub(crate) fn divi_body(&mut self, content: &str) -> Vec<Block> {
        self.divi.seen = true;
        let mut out = Vec::new();
        self.divi_content(content, &mut out);
        out
    }

    /// A Divi page that holds block markers: its Divi content, and the blocks between.
    pub(crate) fn divi_page(&mut self, page: &Page) -> Vec<Block> {
        self.divi.seen = true;
        self.divi.markers_misread |= page.misread;
        if page.tangled {
            self.issue(Issue::new(
                Level::Warning,
                "divi_markers_tangled",
                "a Divi page's block-editor markers were too tangled to read in full: some of \
                 the builder's shortcodes inside them were converted as blocks, and may show \
                 as text",
            ));
        }
        let mut out = Vec::new();
        for part in &page.parts {
            match part {
                Part::Divi(content) => {
                    let outer = std::mem::replace(&mut self.divi.blocks_in_text, true);
                    self.divi_content(content, &mut out);
                    self.divi.blocks_in_text = outer;
                }
                Part::Blocks(blocks) => self.blocks_into(blocks, &mut out),
            }
        }
        out
    }

    /// A self-closing block (`raw`, its marker) left in the builder's text.
    pub(crate) fn block_in_text(&mut self, raw: &str, out: &mut Vec<Block>) {
        let outer = std::mem::replace(&mut self.divi.blocks_in_text, false);
        self.blocks_into(raw, out);
        self.divi.blocks_in_text = outer;
    }

    /// Block-editor markup, mapped block by block.
    pub(crate) fn blocks_into(&mut self, content: &str, out: &mut Vec<Block>) {
        for block in &gutenberg::parse(content) {
            self.map_block(block, out);
        }
    }

    /// Divi content (a body, or what a section, column or module encloses), in order.
    fn divi_content(&mut self, content: &str, out: &mut Vec<Block>) {
        if !self.enter() {
            // Past the nesting limit (reported): kept as written, as any shortcode is.
            out.extend(self.plain_classic(content));
            return;
        }
        for piece in pieces(content) {
            self.divi_piece(&piece, out);
        }
        self.leave();
    }

    fn divi_piece(&mut self, piece: &Piece, out: &mut Vec<Block>) {
        match piece {
            Piece::Text(t) if t.trim().is_empty() => {}
            Piece::Text(t) => out.extend(self.plain_classic(t)),
            Piece::Module(m) => self.divi_node(m, out),
        }
    }

    /// One of the builder's shortcodes.
    fn divi_node(&mut self, m: &Module, out: &mut Vec<Block>) {
        if self.divi_hidden(m) {
            return;
        }
        match m.name.as_str() {
            "et_pb_section" if m.on("specialty") => self.divi_row(m, out),
            "et_pb_section" => {
                self.divi_settings(m, &["fullwidth", "specialty"]);
                self.divi_content(&m.content, out);
            }
            "et_pb_row" | "et_pb_row_inner" => self.divi_row(m, out),
            // A column outside a row: its content.
            _ if m.is_column() => {
                self.divi_settings(m, &["type", "specialty_columns"]);
                self.divi_content(&m.content, out);
            }
            _ => self.divi_module(m, out),
        }
    }

    /// A module hidden on every device (or disabled): removed and reported. `true`
    /// when it was.
    fn divi_hidden(&mut self, m: &Module) -> bool {
        let everywhere = m
            .attr("disabled_on")
            .is_some_and(|d| d.split('|').all(|p| p == "on"));
        if !(m.on("disabled") || everywhere) {
            return false;
        }
        self.issue(
            Issue::new(
                Level::Note,
                "divi_hidden_dropped",
                format!(
                    "a Divi {} hidden on every device was removed (the old site did not show it)",
                    m.label()
                ),
            )
            .with_detail(&m.opener),
        );
        true
    }

    /// A row (or a specialty section): a layout with a cell per column.
    fn divi_row(&mut self, m: &Module, out: &mut Vec<Block>) {
        let mut pieces: Vec<Piece> = pieces(&m.content)
            .into_iter()
            .filter(|p| !p.is_blank())
            .collect();
        // A hidden column or module is gone before the row's shape is judged.
        pieces.retain(|p| !matches!(p, Piece::Module(c) if self.divi_hidden(c)));
        if pieces.is_empty() {
            self.divi_settings(m, ROW_SETTINGS);
            return;
        }
        let columns: Vec<&Module> = pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Module(c) if c.is_column() => Some(c),
                _ => None,
            })
            .collect();
        let strays = pieces
            .iter()
            .any(|p| !matches!(p, Piece::Module(c) if c.is_column()));
        let why = if strays {
            Some("it holds modules outside its columns".to_owned())
        } else {
            self.cannot_lay_out(columns.len(), "columns")
        };
        let row_look = design::decorations(m);
        let column_looks: Vec<_> = columns.iter().map(|c| design::decorations(c)).collect();
        let styles = self.ctx.styles;
        let row_style = container_style(styles, "layout", &row_look);
        let column_styles: Vec<_> = column_looks
            .iter()
            .map(|s| container_style(styles, "cell", s))
            .collect();
        let lone =
            columns.len() == 1 && row_style.is_none() && column_styles.iter().all(Option::is_none);
        self.divi_settings(m, ROW_SETTINGS);
        if why.is_some() || lone {
            if let Some(why) = &why {
                self.issue(
                    Issue::new(
                        Level::Note,
                        "layout_flattened",
                        format!(
                            "a Divi {}'s layout was not kept ({why}); its content follows in order",
                            m.label()
                        ),
                    )
                    .with_detail(&m.opener),
                );
            }
            // Nothing was made of the row or its columns that could wear a style.
            let unstyled = why.is_none();
            self.divi_look(m, "layout", &row_look, None, unstyled);
            for piece in &pieces {
                match piece {
                    Piece::Module(c) if c.is_column() => {
                        self.divi_look(c, "cell", &design::decorations(c), None, unstyled);
                        self.divi_settings(c, COLUMN_SETTINGS);
                        self.divi_content(&c.content, out);
                    }
                    other => self.divi_piece(other, out),
                }
            }
            return;
        }
        let structure: Vec<Option<(u64, u64)>> = m
            .attr("column_structure")
            .map(|s| s.split(',').map(fraction).collect())
            .filter(|s: &Vec<_>| s.len() == columns.len())
            .unwrap_or_else(|| {
                columns
                    .iter()
                    .map(|c| c.attr("type").and_then(fraction))
                    .collect()
            });
        let sizes = cell_sizes(&structure);
        let n = columns.len();
        let mut cells = Vec::with_capacity(n);
        for (k, column) in columns.into_iter().enumerate() {
            let (look, style) = (&column_looks[k], column_styles[k].as_ref());
            let content = self.inside(&format!("column {} of {n}", k + 1), |conv| {
                conv.divi_look(column, "cell", look, style, true);
                conv.divi_settings(column, COLUMN_SETTINGS);
                let mut content = Vec::new();
                conv.divi_content(&column.content, &mut content);
                content
            });
            let mut cell = cell(sizes[k].clone(), None, content);
            cell.style = column_styles[k].clone();
            cells.push(cell);
        }
        self.divi_look(m, "layout", &row_look, row_style.as_ref(), true);
        // Divi's columns are as tall as their content unless the row makes them equal.
        let align = (!m.on("make_equal")).then(|| "start".to_owned());
        let mut layout = block_with(
            BlockKind::Layout {
                gap: None,
                row_gap: None,
                justify: None,
                align,
                wrap: false,
                stack: None,
                width: None,
            },
            cells,
        );
        layout.style = row_style;
        out.push(layout);
    }
}

/// What a row's (or a specialty section's) settings say that the layout keeps.
const ROW_SETTINGS: &[&str] = &["column_structure", "make_equal", "specialty"];

/// What a column's settings say that the cell keeps.
const COLUMN_SETTINGS: &[&str] = &["type", "specialty_columns"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divi_content_is_told_by_its_section() {
        assert!(is_divi("x [et_pb_section fb_built=\"1\"][/et_pb_section]"));
        assert!(is_divi(
            "[et_pb_section][et_pb_row][/et_pb_row][/et_pb_section]"
        ));
        assert!(!is_divi("[[et_pb_section]] is how Divi starts a page"));
        assert!(!is_divi("[et_pb_sections] [et_pb_text]x[/et_pb_text]"));
        assert!(!is_divi("[gallery ids=\"1,2\"]"));
    }

    #[test]
    fn pieces_split_modules_from_text() {
        let s = "a [et_pb_text text_orientation=\"center\" title=\"%22Hi%22 %91x%93\"]<p>t</p>[/et_pb_text] b [[et_pb_x]]";
        let p = pieces(s);
        assert_eq!(p.len(), 3, "{p:?}");
        let Piece::Module(m) = &p[1] else {
            panic!("{p:?}")
        };
        assert_eq!(m.name, "et_pb_text");
        assert_eq!(m.attr("text_orientation"), Some("center"));
        assert_eq!(m.attr("title"), Some("\"Hi\" [x]"));
        assert_eq!(m.content, "<p>t</p>");
        assert!(matches!(&p[2], Piece::Text(t) if t == " b [[et_pb_x]]"));
    }

    #[test]
    fn column_shares_become_fr_sizes() {
        let f = |s: &str| s.split(',').map(fraction).collect::<Vec<_>>();
        assert_eq!(cell_sizes(&f("1_3,1_3,1_3")), vec![None, None, None]);
        assert_eq!(
            cell_sizes(&f("1_2,1_4,1_4")),
            vec![Some("2fr".into()), Some("1fr".into()), Some("1fr".into())]
        );
        assert_eq!(
            cell_sizes(&f("2_5,3_5")),
            vec![Some("2fr".into()), Some("3fr".into())]
        );
        assert_eq!(
            cell_sizes(&f("1_3,2_3")),
            vec![Some("1fr".into()), Some("2fr".into())]
        );
        // An unknown share: equal shares.
        assert_eq!(cell_sizes(&f("1_2,x")), vec![None, None]);
        // Shares Divi never writes, whose arithmetic would overflow: unknown too.
        assert_eq!(
            cell_sizes(&f("1_10000000019,1_10000000033")),
            vec![None, None]
        );
        assert_eq!(fraction("1_13"), None);
    }
}
