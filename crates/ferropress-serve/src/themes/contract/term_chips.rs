//! [`Check::TermChips`]: a page's term chips surface somewhere on a single page and, unless the
//! theme declares that its listing rows show no terms, on a listing row, whatever markup the
//! theme gives them.
//!
//! The probe hands a category-like chip (`hierarchical: true`) and a tag-like one
//! (`hierarchical: false`), each shaped exactly like a real chip
//! ([`crate::content::sample_chip`]), and passes when at least one surfaces its name AND href:
//! a theme may show only one kind (the WordPress look files a post under its categories and
//! leaves tags off listings), but it must show the terms it filters for. The probe hrefs are
//! slash-free: MiniJinja escapes `/` in `.html` templates, and the check only cares that the
//! value passed through.
//!
//! Some WordPress themes show no terms on their listings at all. A theme reproducing one says
//! so in its manifest (`[listing] terms = false`), and its rows are then held to the opposite
//! rule, checked two ways, so a theme that does read its rows' terms (and may show them wrong)
//! cannot use the declaration to skip the check:
//! - statically, `home.html` and every template it reaches through a literal include or import
//!   must not name `terms` in template code at all ([`super::term_chips_scan`]), which covers
//!   branches no probe takes, such as one behind an option that defaults off;
//! - by rendering, the listing must render byte for byte the same with chips on its rows as
//!   with none, over shapes that take the branches a listing usually has: the first and a later
//!   page of the front page, a term, a date and an author archive, each with more rows than a
//!   theme usually shows in full, rows with a read-more break, an excerpt or neither, and one
//!   to three chips a row. That covers what the scan cannot follow, such as an include whose
//!   name is computed.
//!
//! The single page is checked either way: the declaration is about listing rows only.

use serde_json::{Value, json};

use super::checks::Findings;
use super::term_chips_scan::terms_mentions;
use super::{Check, Finding, ThemeUnderCheck, probes};
use crate::templates::{HOME_TEMPLATE, SINGLE_TEMPLATE};

/// The probe chips, `(name, href, taxonomy, hierarchical)`.
const PROBES: [(&str, &str, &str, bool); 2] = [
    (
        "Contract-Probe-Category-Name-k3n8x1",
        "contract-probe-category-href-k3n8x1",
        "category",
        true,
    ),
    (
        "Contract-Probe-Tag-Name-p5w2d7",
        "contract-probe-tag-href-p5w2d7",
        "tag",
        false,
    ),
];

/// The probe chips as a `terms` value.
fn chips() -> Value {
    Value::Array(
        PROBES
            .iter()
            .map(|&(name, href, taxonomy, hierarchical)| {
                crate::content::sample_chip(name, href, taxonomy, hierarchical)
            })
            .collect(),
    )
}

/// Whether `html` shows the name and href of at least one probe chip.
fn surfaced(html: &str) -> bool {
    PROBES
        .iter()
        .any(|(name, href, ..)| html.contains(name) && html.contains(href))
}

/// A listing row whose post has `terms`.
fn row_with(terms: Value) -> Value {
    let mut row = probes::row();
    row["terms"] = terms;
    row
}

pub(super) fn term_chips(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::TermChips);
    let mut single = probes::single_with_byline();
    single["terms"] = chips();
    if let Some(html) = f.render(SINGLE_TEMPLATE, "single", &single)
        && !surfaced(&html)
    {
        f.push(
            SINGLE_TEMPLATE,
            "single",
            "must surface the name AND href of at least one injected chip (a category-like or \
             a tag-like one) somewhere"
                .to_owned(),
            Some(&html),
        );
    }

    if theme.listing_terms {
        rows_show_chips(&mut f);
    } else {
        rows_show_no_terms(&mut f, theme);
    }
    f.into_vec()
}

/// A theme whose rows show terms: a front-page row surfaces a chip.
fn rows_show_chips(f: &mut Findings) {
    let home = probes::home(vec![row_with(chips())], 1);
    if let Some(html) = f.render(HOME_TEMPLATE, "listing row", &home)
        && !surfaced(&html)
    {
        f.push(
            HOME_TEMPLATE,
            "listing row",
            "a listing row must surface the name AND href of at least one injected chip (a \
             category-like or a tag-like one) somewhere; a theme whose rows show no terms \
             declares `[listing] terms = false`"
                .to_owned(),
            Some(&html),
        );
    }
}

/// The no-terms shapes' extra chip, so a row can carry one, two or three.
const THIRD_CHIP: (&str, &str, &str, bool) = (
    "Contract-Probe-Tag-Two-Name-v6h3s9",
    "contract-probe-tag-two-href-v6h3s9",
    "tag",
    false,
);

/// How many rows each no-terms shape lists: more than a theme usually shows in full (the
/// example theme's `home_full_posts` goes up to 10), so the rows past that count render too.
const NO_TERMS_ROWS: usize = 12;

/// The rows of a no-terms shape. Row `k` varies the fields a theme commonly branches on (a
/// read-more break, an excerpt, a featured image), and, `with_chips`, carries `k % 3 + 1`
/// chips; without, none.
fn varied_rows(with_chips: bool) -> Vec<Value> {
    let all: Vec<Value> = PROBES
        .iter()
        .chain(std::iter::once(&THIRD_CHIP))
        .map(|&(name, href, taxonomy, hierarchical)| {
            crate::content::sample_chip(name, href, taxonomy, hierarchical)
        })
        .collect();
    (0..NO_TERMS_ROWS)
        .map(|k| {
            let mut row = probes::row();
            match k % 4 {
                1 => {
                    row["has_more"] = true.into();
                    row["lead"] = "<p>A lead.</p>".into();
                    row["more_text"] = "Keep reading".into();
                }
                2 => row["excerpt"] = "An excerpt.".into(),
                3 => row["featured_image"] = "/media/a.jpg".into(),
                _ => {}
            }
            let chips = if with_chips {
                all[..k % 3 + 1].to_vec()
            } else {
                Vec::new()
            };
            row["terms"] = Value::Array(chips);
            row
        })
        .collect()
}

/// A no-terms shape: the listing context for its rows.
type Shape = fn(Vec<Value>) -> Value;

/// The no-terms shapes, `(subject, shape)`.
const NO_TERMS_SHAPES: [(&str, Shape); 5] = [
    ("front page", |rows| {
        let mut ctx = probes::home(rows, 2 * NO_TERMS_ROWS);
        ctx["pager"] = probes::first_of_two_pager();
        ctx
    }),
    ("front page 2", |rows| {
        let mut ctx = probes::home(rows, 2 * NO_TERMS_ROWS);
        ctx["pager"] = json!({"older": null, "newer": "/", "page": 2, "total_pages": 2});
        ctx
    }),
    ("term archive", |rows| {
        probes::archive(
            "Sample Term",
            None,
            rows,
            3 * NO_TERMS_ROWS,
            probes::archive_pager(),
        )
    }),
    ("date archive", |rows| {
        let mut ctx = probes::home(rows, NO_TERMS_ROWS);
        ctx["is_home"] = false.into();
        ctx["archive"] = probes::date_archive_heading("March 2024", NO_TERMS_ROWS);
        ctx
    }),
    ("author archive", |rows| {
        let mut ctx = probes::home(rows, NO_TERMS_ROWS);
        ctx["is_home"] = false.into();
        ctx["archive"] = probes::author_archive_heading("A. Writer", NO_TERMS_ROWS);
        ctx
    }),
];

/// A theme declaring `[listing] terms = false`: its listing templates name no `terms`, and
/// every no-terms shape renders the same with chips on its rows as with none.
fn rows_show_no_terms(f: &mut Findings, theme: &ThemeUnderCheck) {
    for mention in terms_mentions(&theme.templates, HOME_TEMPLATE) {
        f.push(
            &mention.template,
            "row terms in template code",
            format!(
                "the theme declares `[listing] terms = false`, but line {} reads `terms`, which \
                 on a listing is a row's terms: show none of them, or remove the declaration \
                 so the row's chips are checked",
                mention.line
            ),
            None,
        );
    }
    for (subject, shape) in NO_TERMS_SHAPES {
        let without = f.render(
            HOME_TEMPLATE,
            &format!("{subject} without terms"),
            &shape(varied_rows(false)),
        );
        let with = f.render(HOME_TEMPLATE, subject, &shape(varied_rows(true)));
        if let (Some(without), Some(with)) = (without, with)
            && with != without
        {
            f.push(
                HOME_TEMPLATE,
                subject,
                "the theme declares `[listing] terms = false`, but the listing's output \
                 changes with its rows' terms: show none of them, or remove the declaration \
                 so the row's chips are checked"
                    .to_owned(),
                Some(&with),
            );
        }
    }
}
