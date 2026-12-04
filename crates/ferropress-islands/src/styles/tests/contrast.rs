//! The islands stay readable on a theme that sets none of the `--fp-*`
//! properties, as core's built-in theme doesn't: every fill the island sheet
//! paints (a button in each of its states, an input, the confirmation box)
//! keeps its text at WCAG AA contrast (4.5:1) on light and dark pages.
//!
//! The island sheet's colours are `var(--fp-*, fallback)`, `currentColor`,
//! `inherit`, `transparent`, hex and `color-mix(in srgb, …)`, so this module
//! evaluates exactly those, with every `--fp-*` unset.

use super::reader::{declarations, rules, split_top_level};
use crate::styles::ISLAND_CSS;

/// An sRGB colour, channels and alpha in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

impl Rgba {
    const TRANSPARENT: Rgba = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba {
            r: f64::from(r) / 255.0,
            g: f64::from(g) / 255.0,
            b: f64::from(b) / 255.0,
            a: 1.0,
        }
    }

    /// This colour painted over an opaque `below`.
    fn over(self, below: Rgba) -> Rgba {
        let mix = |top: f64, bottom: f64| top * self.a + bottom * (1.0 - self.a);
        Rgba {
            r: mix(self.r, below.r),
            g: mix(self.g, below.g),
            b: mix(self.b, below.b),
            a: 1.0,
        }
    }

    /// WCAG relative luminance of an opaque colour.
    fn luminance(self) -> f64 {
        let lin = |c: f64| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }
}

/// WCAG contrast ratio of two opaque colours.
fn contrast(a: Rgba, b: Rgba) -> f64 {
    let (la, lb) = (a.luminance(), b.luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `value` with every `var(--x, fallback)` replaced by its fallback: no
/// custom property is set. A `var()` with no fallback is an error.
fn unset_vars(value: &str) -> Result<String, String> {
    let mut value = value.to_owned();
    while let Some(start) = value.find("var(") {
        let (args, end) = call_args(&value, start + "var(".len())?;
        let fallback = args
            .split_once(',')
            .map(|(_, f)| f.trim().to_owned())
            .ok_or_else(|| format!("`var({args})` has no fallback"))?;
        value.replace_range(start..end, &fallback);
    }
    Ok(value)
}

/// The text between `open` (just after a `(`) and its matching `)`, and the
/// index just past that `)`.
fn call_args(text: &str, open: usize) -> Result<(String, usize), String> {
    let mut depth = 1usize;
    for (i, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((text[open..open + i].to_owned(), open + i + 1));
                }
            }
            _ => {}
        }
    }
    Err(format!("unclosed call in `{text}`"))
}

/// A colour value with no custom properties left in it, on an element whose
/// `color` is `current` and whose parent's is `inherited`.
fn eval(value: &str, current: Rgba, inherited: Rgba) -> Result<Rgba, String> {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "inherit" => return Ok(inherited),
        "currentcolor" => return Ok(current),
        "transparent" => return Ok(Rgba::TRANSPARENT),
        _ => {}
    }
    if let Some(hex) = lower.strip_prefix('#') {
        let digits: Vec<u8> = match hex.len() {
            3 => hex
                .chars()
                .map(|c| u8::from_str_radix(&format!("{c}{c}"), 16))
                .collect::<Result<_, _>>(),
            6 => (0..3)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16))
                .collect::<Result<_, _>>(),
            _ => return Err(format!("hex colour `{value}`")),
        }
        .map_err(|e| format!("hex colour `{value}`: {e}"))?;
        return Ok(Rgba::rgb(digits[0], digits[1], digits[2]));
    }
    if lower.starts_with("color-mix(") {
        let (args, end) = call_args(value, "color-mix(".len())?;
        if end != value.len() {
            return Err(format!("trailing text after `{value}`"));
        }
        return color_mix(&args, current, inherited);
    }
    Err(format!("colour value this test can't evaluate: `{value}`"))
}

/// `color-mix(in srgb, A [p%], B [q%])`, interpolated premultiplied as CSS
/// Color 5 says.
fn color_mix(args: &str, current: Rgba, inherited: Rgba) -> Result<Rgba, String> {
    let parts = split_top_level(args, ',');
    let [space, a, b] = parts.as_slice() else {
        return Err(format!("color-mix arguments `{args}`"));
    };
    if space != "in srgb" {
        return Err(format!("color-mix space `{space}`"));
    }
    let side = |part: &str| -> Result<(Rgba, Option<f64>), String> {
        let part = part.trim();
        match part.rsplit_once(' ') {
            Some((colour, pct)) if pct.ends_with('%') => {
                let p: f64 = pct
                    .trim_end_matches('%')
                    .parse()
                    .map_err(|e| format!("percentage `{pct}`: {e}"))?;
                Ok((eval(colour, current, inherited)?, Some(p / 100.0)))
            }
            _ => Ok((eval(part, current, inherited)?, None)),
        }
    };
    let ((c1, p1), (c2, p2)) = (side(a)?, side(b)?);
    let (p1, p2) = match (p1, p2) {
        (None, None) => (0.5, 0.5),
        (Some(p), None) => (p, 1.0 - p),
        (None, Some(q)) => (1.0 - q, q),
        (Some(p), Some(q)) => (p, q),
    };
    let sum = p1 + p2;
    if sum <= 0.0 {
        return Err(format!("color-mix percentages sum to zero: `{args}`"));
    }
    let (w1, w2) = (p1 / sum, p2 / sum);
    let alpha = c1.a * w1 + c2.a * w2;
    let channel = |x1: f64, x2: f64| {
        if alpha == 0.0 {
            0.0
        } else {
            (x1 * c1.a * w1 + x2 * c2.a * w2) / alpha
        }
    };
    Ok(Rgba {
        r: channel(c1.r, c2.r),
        g: channel(c1.g, c2.g),
        b: channel(c1.b, c2.b),
        a: alpha * sum.min(1.0),
    })
}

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

/// The island element states that paint a fill, each as the selectors whose
/// rules apply to it, in cascade order.
const FILLED_STATES: &[&[&str]] = &[
    &[".fp-btn"],
    &[".fp-btn", ".fp-btn:hover"],
    &[".fp-input"],
    &[".fp-input", ".fp-input:focus"],
    &[".fp-textarea"],
    &[".fp-textarea", ".fp-textarea:focus"],
    &[".fp-confirm"],
];

/// The text colour and fill an element in `state` shows on `page`, both
/// composited over the page, with no `--fp-*` set: its rules' declarations
/// (later rules win), `color` evaluated first, since `currentColor` in the
/// fill is the element's own colour.
fn look(state: &[&str], page: &Page) -> Result<(Rgba, Rgba), String> {
    let all = rules(ISLAND_CSS)?;
    let mut color = "inherit".to_owned();
    let mut fill = "transparent".to_owned();
    for selector in state {
        for (selectors, body) in &all {
            if !selectors.iter().any(|s| s == selector) {
                continue;
            }
            for (property, value) in declarations(body) {
                match property.as_str() {
                    "color" => color = value,
                    "background" | "background-color" => fill = value,
                    _ => {}
                }
            }
        }
    }
    let text = eval(&unset_vars(&color)?, page.fg, page.fg)?;
    let fill = eval(&unset_vars(&fill)?, text, page.fg)?;
    Ok((text.over(page.bg), fill.over(page.bg)))
}

#[test]
fn every_fill_keeps_its_text_readable_with_no_fp_properties() {
    let mut failures = Vec::new();
    for page in pages() {
        for state in FILLED_STATES {
            let (text, fill) = look(state, &page).expect("the state evaluates");
            let ratio = contrast(text, fill);
            if ratio < 4.5 {
                failures.push(format!(
                    "{} on {}: {ratio:.2}:1",
                    state.join(" + "),
                    page.name
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "text below 4.5:1 on its fill: {failures:?}"
    );
}

/// Every rule that paints a fill is one of the states checked above, so a new
/// filled state can't go unchecked.
#[test]
fn every_filled_rule_is_checked() {
    let checked: Vec<&str> = FILLED_STATES
        .iter()
        .flat_map(|s| s.iter().copied())
        .collect();
    let unchecked: Vec<String> = rules(ISLAND_CSS)
        .expect("the island sheet reads")
        .into_iter()
        .filter(|(_, body)| {
            declarations(body)
                .iter()
                .any(|(p, _)| p == "background" || p == "background-color")
        })
        .flat_map(|(selectors, _)| selectors)
        .filter(|s| !checked.contains(&s.as_str()))
        .collect();
    assert!(
        unchecked.is_empty(),
        "fills with no contrast check: {unchecked:?}"
    );
}

/// The evaluator itself, against values worked by hand.
#[test]
fn evaluates_the_sheets_colour_syntax() {
    let fg = Rgba::rgb(0, 0, 0);
    let mixed = eval("color-mix(in srgb, currentColor 85%, transparent)", fg, fg).unwrap();
    assert_eq!(mixed, Rgba { a: 0.85, ..fg });
    let nested = eval(
        &unset_vars("var(--fp-x, color-mix(in srgb, var(--fp-y, color-mix(in srgb, currentColor 10%, transparent)) 85%, transparent))").unwrap(),
        fg,
        fg,
    )
    .unwrap();
    assert!((nested.a - 0.085).abs() < 1e-9, "{nested:?}");
    assert_eq!(eval("#fff", fg, fg).unwrap(), Rgba::rgb(255, 255, 255));
    assert!(unset_vars("var(--fp-x)").is_err());
    let white = Rgba::rgb(255, 255, 255);
    assert!((contrast(fg, white) - 21.0).abs() < 1e-9);
    assert_eq!(Rgba { a: 0.5, ..fg }.over(white).r, 0.5);
}
