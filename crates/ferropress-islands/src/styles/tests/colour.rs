//! The colour values the island sheet uses, evaluated the way a browser does:
//! `currentColor`, `inherit`, `transparent`, hex, `color-mix(in srgb, …)`, and
//! the relative colour `color(from <colour> xyz-d65 <x> <y> <z> [/ <alpha>])`
//! whose channels are `calc()`-style sums, products and `clamp()` of numbers,
//! `infinity` and the origin's `x`, `y`, `z`. Anything else is an error, so a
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

    /// This colour painted over `below` (source-over). Over an opaque
    /// `below` the result is opaque.
    pub fn over(self, below: Rgba) -> Rgba {
        let a = self.a + below.a * (1.0 - self.a);
        if a == 0.0 {
            return Rgba::TRANSPARENT;
        }
        let mix = |top: f64, bottom: f64| (top * self.a + bottom * below.a * (1.0 - self.a)) / a;
        Rgba {
            r: mix(self.r, below.r),
            g: mix(self.g, below.g),
            b: mix(self.b, below.b),
            a,
        }
    }

    /// This colour with its alpha scaled by `opacity`.
    pub fn faded(self, opacity: f64) -> Rgba {
        Rgba {
            a: self.a * opacity,
            ..self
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

    /// The sRGB colour of CIE XYZ (D65), each channel clipped into gamut.
    fn from_xyz([x, y, z]: [f64; 3], a: f64) -> Rgba {
        let encode = |c: f64| {
            let c = if c <= 0.003_130_8 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            c.clamp(0.0, 1.0)
        };
        Rgba {
            r: encode(
                3.240_969_941_904_521_4 * x
                    - 1.537_383_177_570_093_5 * y
                    - 0.498_610_760_293_003_3 * z,
            ),
            g: encode(
                -0.969_243_636_280_879_8 * x
                    + 1.875_967_501_507_720_6 * y
                    + 0.041_555_057_407_175_6 * z,
            ),
            b: encode(
                0.055_630_079_696_993_6 * x - 0.203_976_958_888_976_6 * y
                    + 1.056_971_514_242_878_6 * z,
            ),
            a,
        }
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
    if let Some(args) = whole_call(value, "color(")? {
        return relative_xyz(&args, current, inherited);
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

/// `color(from <origin> xyz-d65 <x> <y> <z> [/ <alpha>])`. The origin may
/// itself be any colour this evaluates, `color-mix(…)` or `color(…)`
/// included, so the parts are split at the top level only.
fn relative_xyz(args: &str, current: Rgba, inherited: Rgba) -> Result<Rgba, String> {
    let args = args.split_whitespace().collect::<Vec<_>>().join(" ");
    let args = args.as_str();
    let rest = args
        .strip_prefix("from ")
        .ok_or_else(|| format!("`color({args})` is not a relative colour"))?;
    let (main, alpha) = match split_top_level(rest, '/').as_slice() {
        [main] => (main.clone(), None),
        [main, alpha] => (main.clone(), Some(alpha.clone())),
        _ => return Err(format!("`color({args})`: more than one `/`")),
    };
    let parts = split_top_level(&main, ' ');
    let [origin, space, cx, cy, cz] = parts.as_slice() else {
        return Err(format!(
            "`color({args})` needs an origin, a space and three channels"
        ));
    };
    if space != "xyz-d65" {
        return Err(format!("`color({args})`: only `xyz-d65` is evaluated"));
    }
    let origin = eval(origin, current, inherited)?;
    let [x, y, z] = origin.xyz();
    let vars = [('x', x), ('y', y), ('z', z)];
    let channel = |c: &str| calc(c, &vars);
    let alpha = match alpha {
        Some(a) => calc(&a, &[])?.clamp(0.0, 1.0),
        None => origin.a,
    };
    Ok(Rgba::from_xyz(
        [channel(cx)?, channel(cy)?, channel(cz)?],
        alpha,
    ))
}

/// A channel expression: a number, `infinity`, a channel keyword, `calc(…)`,
/// `clamp(…)`, or (inside those) `+ - *` of them with parentheses. A NaN
/// result is 0, as CSS censors it at the top of a math function.
fn calc(expr: &str, vars: &[(char, f64)]) -> Result<f64, String> {
    let tokens = tokenize(expr)?;
    let mut parser = Calc {
        tokens: &tokens,
        at: 0,
        vars,
    };
    let value = parser.sum()?;
    if parser.at != tokens.len() {
        return Err(format!("trailing tokens in `{expr}`"));
    }
    Ok(if value.is_nan() { 0.0 } else { value })
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Word(String),
    Op(char),
}

fn tokenize(expr: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = expr.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let n = text.parse().map_err(|e| format!("number `{text}`: {e}"))?;
            tokens.push(Token::Number(n));
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '-') {
                i += 1;
            }
            tokens.push(Token::Word(chars[start..i].iter().collect()));
        } else if "+-*(),".contains(c) {
            tokens.push(Token::Op(c));
            i += 1;
        } else {
            return Err(format!("`{c}` in `{expr}`"));
        }
    }
    Ok(tokens)
}

/// A recursive-descent reader of [`calc`]'s grammar.
struct Calc<'a> {
    tokens: &'a [Token],
    at: usize,
    vars: &'a [(char, f64)],
}

impl Calc<'_> {
    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn expect(&mut self, op: char) -> Result<(), String> {
        match self.next() {
            Some(Token::Op(c)) if c == op => Ok(()),
            other => Err(format!("expected `{op}`, found {other:?}")),
        }
    }

    fn peek_op(&self) -> Option<char> {
        match self.tokens.get(self.at) {
            Some(Token::Op(c)) => Some(*c),
            _ => None,
        }
    }

    fn sum(&mut self) -> Result<f64, String> {
        let mut value = self.product()?;
        while let Some(op @ ('+' | '-')) = self.peek_op() {
            self.at += 1;
            let rhs = self.product()?;
            value = if op == '+' { value + rhs } else { value - rhs };
        }
        Ok(value)
    }

    fn product(&mut self) -> Result<f64, String> {
        let mut value = self.term()?;
        while self.peek_op() == Some('*') {
            self.at += 1;
            value *= self.term()?;
        }
        Ok(value)
    }

    fn term(&mut self) -> Result<f64, String> {
        match self.next() {
            Some(Token::Number(n)) => Ok(n),
            Some(Token::Op('-')) => Ok(-self.term()?),
            Some(Token::Op('(')) => {
                let value = self.sum()?;
                self.expect(')')?;
                Ok(value)
            }
            Some(Token::Word(word)) => self.word(&word),
            other => Err(format!("unexpected {other:?}")),
        }
    }

    fn word(&mut self, word: &str) -> Result<f64, String> {
        match word {
            "infinity" => return Ok(f64::INFINITY),
            "calc" => {
                self.expect('(')?;
                let value = self.sum()?;
                self.expect(')')?;
                return Ok(value);
            }
            "clamp" => {
                self.expect('(')?;
                let low = self.sum()?;
                self.expect(',')?;
                let value = self.sum()?;
                self.expect(',')?;
                let high = self.sum()?;
                self.expect(')')?;
                // CSS: NaN in, NaN out; and `max(low, min(value, high))`.
                if [low, value, high].iter().any(|v| v.is_nan()) {
                    return Ok(f64::NAN);
                }
                return Ok(low.max(value.min(high)));
            }
            _ => {}
        }
        let mut chars = word.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some((_, v)) = self.vars.iter().find(|(name, _)| *name == c)
        {
            return Ok(*v);
        }
        Err(format!("unknown word `{word}`"))
    }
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

/// The relative colour round-trips XYZ, and picks by its `y`.
#[test]
fn evaluates_relative_xyz_colours() {
    let fg = Rgba::rgb(0, 0, 0);
    let close = |a: Rgba, b: Rgba| {
        (a.r - b.r).abs() < 1e-6 && (a.g - b.g).abs() < 1e-6 && (a.b - b.b).abs() < 1e-6
    };
    let accent = Rgba::rgb(0x2a, 0x6f, 0xdb);
    let same = eval("color(from #2a6fdb xyz-d65 x y z)", fg, fg).unwrap();
    assert!(close(same, accent), "{same:?}");
    let pick = |hex: &str| {
        eval(
            &format!(
                "color(from {hex} xyz-d65 clamp(0, (0.5 - y) * infinity, 0.950456) \
                 calc(clamp(0, (0.5 - y) * infinity, 1)) clamp(0, (0.5 - y) * infinity, 1.089058) / 1)"
            ),
            fg,
            fg,
        )
        .unwrap()
    };
    assert!(close(pick("#000"), Rgba::rgb(255, 255, 255)), "dark origin");
    assert!(close(pick("#fff"), fg), "light origin");
    // A nested origin: its own `xyz-d65` and `/` don't split the outer call.
    let nested = eval(
        "color(from color-mix(in srgb, #000 50%, color(from #fff xyz-d65 x y z / 1)) \
         xyz-d65 x y z / 1)",
        fg,
        fg,
    )
    .unwrap();
    let grey = Rgba {
        r: 0.5,
        g: 0.5,
        b: 0.5,
        a: 1.0,
    };
    assert!(close(nested, grey), "{nested:?}");
    // 0 * infinity is NaN, which CSS makes 0.
    assert_eq!(calc("(1 - 1) * infinity", &[]).unwrap(), 0.0);
    assert_eq!(calc("calc(2 * (1 + 2) - -1)", &[]).unwrap(), 7.0);
    assert!(calc("1 / 2", &[]).is_err());
}

#[test]
fn composites_over_translucent_colours() {
    let half_black = Rgba {
        a: 0.5,
        ..Rgba::rgb(0, 0, 0)
    };
    let white = Rgba::rgb(255, 255, 255);
    // Opaque over anything is itself; translucent over transparent is itself.
    assert_eq!(white.over(half_black), white);
    assert_eq!(half_black.over(Rgba::TRANSPARENT), half_black);
    // Two halves stack to three quarters, then over white to a quarter grey.
    let stacked = half_black.over(half_black);
    assert!((stacked.a - 0.75).abs() < 1e-12);
    let grey = stacked.over(white);
    assert!((grey.r - 0.25).abs() < 1e-12 && grey.a == 1.0);
    assert!((white.faded(0.54).a - 0.54).abs() < 1e-12);
}
