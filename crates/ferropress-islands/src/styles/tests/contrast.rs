//! The islands' text stays readable on a theme that sets none of the `--fp-*`
//! properties, as core's built-in theme doesn't: every element the island
//! sheet styles keeps its text at WCAG AA contrast (4.5:1) against what is
//! behind it (the page, or a fill the sheet paints), on a light and a dark
//! page. And a theme that sets only `--fp-accent` still gets a readable
//! button label.
//!
//! Each checked element is given as its path from the island root, so colour
//! inheritance and stacked fills are worked out the way a browser does.
//! Colour values are evaluated by `colour.rs`; custom properties (the
//! theme's `--fp-*` and the sheet's own) are substituted here, and a value
//! that names an unset property with no fallback is invalid at computed-value
//! time, as in CSS: `color` then inherits, a fill is transparent, and a custom
//! property is unset.

use std::collections::HashMap;

use super::colour::{Rgba, call_args, contrast, eval};
use super::reader::{Rule, declarations, rules};
use crate::styles::ISLAND_CSS;

/// WCAG AA for normal-size text. Every island text is normal size.
const AA: f64 = 4.5;

/// A page: its text colour (which the island inherits) and its background.
struct Page {
    name: &'static str,
    fg: Rgba,
    bg: Rgba,
}

/// The built-in theme's body (measured in a browser), and a dark theme.
fn pages() -> [Page; 2] {
    [
        Page {
            name: "built-in (light)",
            fg: Rgba::rgb(56, 59, 64),
            bg: Rgba::rgb(238, 239, 234),
        },
        Page {
            name: "dark",
            fg: Rgba::rgb(214, 214, 200),
            bg: Rgba::rgb(16, 24, 47),
        },
    ]
}

/// One element: the selectors whose rules apply to it, in cascade order.
type Element = &'static [&'static str];

const ISLAND: Element = &[".fp-island"];
const THREAD: Element = &[".fp-thread"];
const COMMENT: Element = &[".fp-comment"];
const REPLY: Element = &[".fp-comment", ".fp-reply"];
const HEAD: Element = &[".fp-comment-head"];
const FORM: Element = &[".fp-form"];
const ROW: Element = &[".fp-row"];
const FIELD: Element = &[".fp-field"];
const SEARCH_BAR: Element = &[".fp-search-bar"];
const RESULT: Element = &[".fp-result"];
const BUTTON: Element = &[".fp-btn"];
const BUTTON_HOVER: Element = &[".fp-btn", ".fp-btn:hover"];

/// Every text-bearing element the islands render (`comments.rs`,
/// `search.rs`), in each state the sheet styles, as its path from the island
/// root. `every_rule_is_checked` keeps this list complete.
const TEXT: &[&[Element]] = &[
    &[ISLAND, &[".fp-h2"]],
    &[ISLAND, &[".fp-h2"], &[".fp-count"]],
    &[ISLAND, &[".fp-state"]],
    &[ISLAND, &[".fp-state", ".fp-state.err"]],
    &[ISLAND, THREAD, COMMENT, HEAD, &[".fp-author"]],
    &[ISLAND, THREAD, COMMENT, HEAD, &[".fp-time"]],
    &[ISLAND, THREAD, COMMENT, &[".fp-body"]],
    &[ISLAND, THREAD, COMMENT, REPLY, HEAD, &[".fp-time"]],
    &[ISLAND, THREAD, COMMENT, REPLY, &[".fp-body"]],
    &[ISLAND, &[".fp-confirm"]],
    &[ISLAND, &[".fp-confirm"], &[".fp-confirm strong"]],
    &[ISLAND, FORM, &[".fp-form-title"]],
    &[ISLAND, FORM, ROW, FIELD, &["label", ".fp-field label"]],
    &[ISLAND, FORM, ROW, FIELD, &[".fp-input"]],
    &[ISLAND, FORM, ROW, FIELD, &[".fp-input", ".fp-input:focus"]],
    &[ISLAND, FORM, FIELD, &[".fp-textarea"]],
    &[ISLAND, FORM, FIELD, &[".fp-textarea", ".fp-textarea:focus"]],
    &[ISLAND, FORM, &[".fp-state", ".fp-state.err"]],
    &[ISLAND, FORM, BUTTON],
    &[ISLAND, FORM, BUTTON_HOVER],
    &[
        ISLAND,
        SEARCH_BAR,
        &[".fp-input", ".fp-search-bar .fp-input"],
    ],
    &[
        ISLAND,
        SEARCH_BAR,
        &[".fp-input", ".fp-search-bar .fp-input", ".fp-input:focus"],
    ],
    &[ISLAND, SEARCH_BAR, BUTTON],
    &[ISLAND, SEARCH_BAR, BUTTON_HOVER],
    &[ISLAND, &[".fp-results"], RESULT, &["a", ".fp-result a"]],
    &[ISLAND, &[".fp-results"], RESULT, &[".fp-excerpt"]],
];

/// Selectors no path above covers, and why. A disabled button is an inactive
/// control, which WCAG 1.4.3 exempts; its `opacity` is the only thing its
/// rule changes.
const EXEMPT: &[&str] = &[".fp-btn[disabled]"];

/// The muted-text elements: they must read, and still read as muted.
const MUTED: &[&[Element]] = &[
    &[ISLAND, &[".fp-h2"], &[".fp-count"]],
    &[ISLAND, &[".fp-state"]],
    &[ISLAND, THREAD, COMMENT, HEAD, &[".fp-time"]],
    &[ISLAND, FORM, ROW, FIELD, &["label", ".fp-field label"]],
    &[ISLAND, &[".fp-results"], RESULT, &[".fp-excerpt"]],
];

/// The custom properties in effect: name to value, already substituted.
type Env = HashMap<String, String>;

/// `value` with every `var()` substituted from `env`, or `None` if it is
/// invalid at computed-value time (an unset property with no fallback).
fn substitute(value: &str, env: &Env) -> Result<Option<String>, String> {
    let mut value = value.to_owned();
    while let Some(start) = value.find("var(") {
        let (args, end) = call_args(&value, start + "var(".len())?;
        let (name, fallback) = match args.split_once(',') {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (args.trim(), None),
        };
        let replacement = match (env.get(name), fallback) {
            (Some(set), _) => set.clone(),
            (None, Some(fallback)) => match substitute(fallback, env)? {
                Some(f) => f,
                None => return Ok(None),
            },
            (None, None) => return Ok(None),
        };
        value.replace_range(start..end, &replacement);
    }
    Ok(Some(value))
}

/// What an element shows: its text colour and what is behind the text, both
/// opaque.
struct Look {
    text: Rgba,
    backdrop: Rgba,
}

/// The look of the last element of `path` on `page`, with the theme setting
/// the custom properties in `theme` on the island's parent.
fn look(
    sheet: &[Rule],
    path: &[Element],
    page: &Page,
    theme: &[(&str, &str)],
) -> Result<Look, String> {
    let mut env: Env = theme
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    let mut inherited = page.fg;
    let mut backdrop = page.bg;
    for element in path {
        let mut declared: Vec<(String, String)> = Vec::new();
        for selector in *element {
            let matched: Vec<_> = sheet
                .iter()
                .filter(|(selectors, _)| selectors.iter().any(|s| s == selector))
                .collect();
            if matched.is_empty() && selector.starts_with(".fp-") {
                return Err(format!("no rule has the selector `{selector}`"));
            }
            for (_, body) in matched {
                declared.extend(declarations(body));
            }
        }
        // Custom properties first: `color` and fills read them.
        for (property, value) in &declared {
            if property.starts_with("--") {
                match substitute(value, &env)? {
                    Some(v) => env.insert(property.clone(), v),
                    None => env.remove(property),
                };
            }
        }
        let last = |name: &str| {
            declared
                .iter()
                .rev()
                .find(|(p, _)| p == name)
                .map(|(_, v)| v.clone())
        };
        if last("opacity").is_some() {
            return Err(format!("`{}` sets opacity", element.join(" + ")));
        }
        let color = match last("color") {
            Some(v) => substitute(&v, &env)?.unwrap_or_else(|| "inherit".to_owned()),
            None => "inherit".to_owned(),
        };
        // In `color`, `currentColor` is the inherited colour.
        let text = eval(&color, inherited, inherited)?;
        let fill = match last("background").or_else(|| last("background-color")) {
            Some(v) => substitute(&v, &env)?.unwrap_or_else(|| "transparent".to_owned()),
            None => "transparent".to_owned(),
        };
        backdrop = eval(&fill, text, inherited)?.over(backdrop);
        inherited = text;
    }
    Ok(Look {
        text: inherited.over(backdrop),
        backdrop,
    })
}

/// Every path in `paths` below AA on either page, with `theme` set.
fn failures(sheet: &[Rule], paths: &[&[Element]], theme: &[(&str, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for page in pages() {
        for path in paths {
            let shown = look(sheet, path, &page, theme).expect("the element evaluates");
            let ratio = contrast(shown.text, shown.backdrop);
            if ratio < AA {
                let element = path.last().expect("a path names its element").join(" + ");
                out.push(format!("{element} on {}: {ratio:.2}:1", page.name));
            }
        }
    }
    out
}

fn sheet() -> Vec<Rule> {
    rules(ISLAND_CSS).expect("the island sheet reads")
}

#[test]
fn every_text_reads_with_no_fp_properties() {
    let failures = failures(&sheet(), TEXT, &[]);
    assert!(failures.is_empty(), "text below 4.5:1: {failures:?}");
}

/// Every selector in the sheet is on some checked path, so a new rule, or a
/// new colour on an old one, can't go unchecked.
#[test]
fn every_rule_is_checked() {
    let checked: Vec<&str> = TEXT
        .iter()
        .flat_map(|path| path.iter().flat_map(|element| element.iter().copied()))
        .chain(EXEMPT.iter().copied())
        .collect();
    let unchecked: Vec<String> = sheet()
        .into_iter()
        .flat_map(|(selectors, _)| selectors)
        .filter(|s| !checked.contains(&s.as_str()))
        .collect();
    assert!(
        unchecked.is_empty(),
        "rules with no contrast check: {unchecked:?}"
    );
}

/// Muted text reads at AA (above), and is still visibly lighter than the
/// body text beside it: well under its contrast.
#[test]
fn muted_text_stays_muted() {
    let sheet = sheet();
    for page in pages() {
        let body = look(&sheet, &[ISLAND, &[".fp-h2"]], &page, &[]).unwrap();
        let body = contrast(body.text, body.backdrop);
        for path in MUTED {
            let muted = look(&sheet, path, &page, &[]).unwrap();
            let muted = contrast(muted.text, muted.backdrop);
            assert!(
                muted < 0.8 * body,
                "{path:?} on {}: {muted:.2}:1 against body {body:.2}:1",
                page.name
            );
        }
    }
}

/// The button paths, at rest and hovered.
const BUTTONS: &[&[Element]] = &[&[ISLAND, FORM, BUTTON], &[ISLAND, FORM, BUTTON_HOVER]];

/// A theme that sets `--fp-accent` and not `--fp-on-accent` gets a label that
/// reads on the fill, at rest and hovered, for any opaque accent: a sweep of
/// the sRGB cube, plus the colours nearest the black/white crossover.
#[test]
fn an_accent_alone_keeps_the_button_label_readable() {
    let sheet = sheet();
    let steps: Vec<u8> = (0..=255).step_by(15).collect();
    let mut accents: Vec<String> = Vec::new();
    for &r in &steps {
        for &g in &steps {
            for &b in &steps {
                accents.push(format!("#{r:02x}{g:02x}{b:02x}"));
            }
        }
    }
    // Luminance close to 0.1791 (where black and white tie at 4.58:1).
    accents.extend(["#3a6eff", "#e60000", "#757575", "#767676", "#2f8f2f"].map(String::from));
    let mut failed = Vec::new();
    for accent in &accents {
        let found = failures(&sheet, BUTTONS, &[("--fp-accent", accent)]);
        failed.extend(found.into_iter().map(|f| format!("{accent}: {f}")));
    }
    assert!(
        failed.is_empty(),
        "{} failures: {:?}",
        failed.len(),
        &failed[..failed.len().min(10)]
    );
}

/// A theme's own `--fp-on-accent` (and hover pair) wins over the automatic
/// label.
#[test]
fn a_set_on_accent_wins() {
    let sheet = sheet();
    let page = &pages()[1];
    let theme = [("--fp-accent", "#f0b45a"), ("--fp-on-accent", "#10182f")];
    for path in BUTTONS {
        let shown = look(&sheet, path, page, &theme).unwrap();
        assert_eq!(shown.text, Rgba::rgb(0x10, 0x18, 0x2f), "{path:?}");
    }
    let theme = [
        ("--fp-accent", "#f0b45a"),
        ("--fp-accent-hover", "#ffffff"),
        ("--fp-on-accent-hover", "#000000"),
    ];
    let hovered = look(&sheet, BUTTONS[1], page, &theme).unwrap();
    assert_eq!(hovered.text, Rgba::rgb(0, 0, 0));
    assert_eq!(hovered.backdrop, Rgba::rgb(255, 255, 255));
}

/// Substitution: set, fallback, and invalid at computed-value time.
#[test]
fn substitutes_custom_properties() {
    let env: Env = [("--a".to_owned(), "#fff".to_owned())].into();
    let sub = |v: &str| substitute(v, &env).unwrap();
    assert_eq!(sub("var(--a, #000)").as_deref(), Some("#fff"));
    assert_eq!(sub("var(--b, var(--a))").as_deref(), Some("#fff"));
    assert_eq!(sub("var(--b, var(--c, red))").as_deref(), Some("red"));
    assert_eq!(sub("color-mix(in srgb, var(--b) 50%, red)"), None);
    assert_eq!(sub("var(--b, var(--c))"), None);
}
