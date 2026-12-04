//! The colour values the island sheet uses, evaluated the way a browser does:
//! `currentColor`, `inherit`, `transparent`, hex and `color-mix(in srgb, …)`.
//! Anything else is an error, so a
//! new kind of colour in the sheet fails the tests instead of going unchecked.
//! Custom properties are resolved before this runs (see `contrast.rs`).

use super::reader::split_top_level;

/// An sRGB colour, channels and alpha in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    pub fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba {
            r: f64::from(r) / 255.0,
            g: f64::from(g) / 255.0,
            b: f64::from(b) / 255.0,
            a: 1.0,
        }
    }

    /// This colour painted over an opaque `below`.
    pub fn over(self, below: Rgba) -> Rgba {
        let mix = |top: f64, bottom: f64| top * self.a + bottom * (1.0 - self.a);
        Rgba {
            r: mix(self.r, below.r),
            g: mix(self.g, below.g),
            b: mix(self.b, below.b),
            a: 1.0,
        }
    }

    /// The linear-light channels.
    fn linear(self) -> [f64; 3] {
        let lin = |c: f64| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        [lin(self.r), lin(self.g), lin(self.b)]
    }

    /// WCAG relative luminance of an opaque colour (CIE Y, which is also the
    /// `y` of `xyz-d65`).
    pub fn luminance(self) -> f64 {
        self.xyz()[1]
    }

    /// CIE XYZ (D65), the matrix CSS Color 4 uses.
    fn xyz(self) -> [f64; 3] {
        let [r, g, b] = self.linear();
        [
            0.412_390_799_265_959_34 * r + 0.357_584_339_383_878 * g + 0.180_480_788_401_834_3 * b,
            0.212_639_005_871_510_27 * r + 0.715_168_678_767_756 * g + 0.072_192_315_360_733_71 * b,
            0.019_330_818_715_591_82 * r
                + 0.119_194_779_794_625_98 * g
                + 0.950_532_152_249_660_7 * b,
        ]
    }
}

/// WCAG contrast ratio of two opaque colours.
pub fn contrast(a: Rgba, b: Rgba) -> f64 {
    let (la, lb) = (a.luminance(), b.luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The text between `open` (just after a `(`) and its matching `)`, and the
/// index just past that `)`.
pub fn call_args(text: &str, open: usize) -> Result<(String, usize), String> {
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

/// The arguments of `value` if it is exactly one call of `name(…)`.
fn whole_call(value: &str, name: &str) -> Result<Option<String>, String> {
    if !value.to_ascii_lowercase().starts_with(name) {
        return Ok(None);
    }
    let (args, end) = call_args(value, name.len())?;
    if end != value.len() {
        return Err(format!("trailing text after `{value}`"));
    }
    Ok(Some(args))
}

/// A colour value with no custom properties left in it, on an element whose
/// `color` is `current` and whose parent's is `inherited`.
pub fn eval(value: &str, current: Rgba, inherited: Rgba) -> Result<Rgba, String> {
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
    if let Some(args) = whole_call(value, "color-mix(")? {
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

/// The evaluator itself, against values worked by hand.
#[test]
fn evaluates_the_sheets_colour_syntax() {
    let fg = Rgba::rgb(0, 0, 0);
    let mixed = eval("color-mix(in srgb, currentColor 85%, transparent)", fg, fg).unwrap();
    assert_eq!(mixed, Rgba { a: 0.85, ..fg });
    assert_eq!(eval("#fff", fg, fg).unwrap(), Rgba::rgb(255, 255, 255));
    let white = Rgba::rgb(255, 255, 255);
    assert!((contrast(fg, white) - 21.0).abs() < 1e-9);
    assert_eq!(Rgba { a: 0.5, ..fg }.over(white).r, 0.5);
    assert!(eval("rgb(0 0 0)", fg, fg).is_err());
}
