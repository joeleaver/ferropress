//! A CSS colour value read as the exact colour it draws: `#rrggbb`, or `#rrggbbaa` when it
//! is partly transparent, in lowercase ([`super::is_hex_color`]). What the importer keeps
//! of an inline `color:`, and what the editor keeps of a colour pasted into it.
//!
//! Read: hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, any case), `rgb()`/`rgba()` and
//! `hsl()`/`hsla()` (comma or space syntax, numbers or percentages, alpha as a number or a
//! percentage), and the CSS named colours. Anything else (`var(…)`, `color-mix(…)`,
//! `currentcolor`, a typo) is not an exact colour.

/// The CSS named colours (CSS Color 4), each as its `#rrggbb`.
const NAMED: [(&str, &str); 148] = [
    ("aliceblue", "#f0f8ff"),
    ("antiquewhite", "#faebd7"),
    ("aqua", "#00ffff"),
    ("aquamarine", "#7fffd4"),
    ("azure", "#f0ffff"),
    ("beige", "#f5f5dc"),
    ("bisque", "#ffe4c4"),
    ("black", "#000000"),
    ("blanchedalmond", "#ffebcd"),
    ("blue", "#0000ff"),
    ("blueviolet", "#8a2be2"),
    ("brown", "#a52a2a"),
    ("burlywood", "#deb887"),
    ("cadetblue", "#5f9ea0"),
    ("chartreuse", "#7fff00"),
    ("chocolate", "#d2691e"),
    ("coral", "#ff7f50"),
    ("cornflowerblue", "#6495ed"),
    ("cornsilk", "#fff8dc"),
    ("crimson", "#dc143c"),
    ("cyan", "#00ffff"),
    ("darkblue", "#00008b"),
    ("darkcyan", "#008b8b"),
    ("darkgoldenrod", "#b8860b"),
    ("darkgray", "#a9a9a9"),
    ("darkgreen", "#006400"),
    ("darkgrey", "#a9a9a9"),
    ("darkkhaki", "#bdb76b"),
    ("darkmagenta", "#8b008b"),
    ("darkolivegreen", "#556b2f"),
    ("darkorange", "#ff8c00"),
    ("darkorchid", "#9932cc"),
    ("darkred", "#8b0000"),
    ("darksalmon", "#e9967a"),
    ("darkseagreen", "#8fbc8f"),
    ("darkslateblue", "#483d8b"),
    ("darkslategray", "#2f4f4f"),
    ("darkslategrey", "#2f4f4f"),
    ("darkturquoise", "#00ced1"),
    ("darkviolet", "#9400d3"),
    ("deeppink", "#ff1493"),
    ("deepskyblue", "#00bfff"),
    ("dimgray", "#696969"),
    ("dimgrey", "#696969"),
    ("dodgerblue", "#1e90ff"),
    ("firebrick", "#b22222"),
    ("floralwhite", "#fffaf0"),
    ("forestgreen", "#228b22"),
    ("fuchsia", "#ff00ff"),
    ("gainsboro", "#dcdcdc"),
    ("ghostwhite", "#f8f8ff"),
    ("gold", "#ffd700"),
    ("goldenrod", "#daa520"),
    ("gray", "#808080"),
    ("green", "#008000"),
    ("greenyellow", "#adff2f"),
    ("grey", "#808080"),
    ("honeydew", "#f0fff0"),
    ("hotpink", "#ff69b4"),
    ("indianred", "#cd5c5c"),
    ("indigo", "#4b0082"),
    ("ivory", "#fffff0"),
    ("khaki", "#f0e68c"),
    ("lavender", "#e6e6fa"),
    ("lavenderblush", "#fff0f5"),
    ("lawngreen", "#7cfc00"),
    ("lemonchiffon", "#fffacd"),
    ("lightblue", "#add8e6"),
    ("lightcoral", "#f08080"),
    ("lightcyan", "#e0ffff"),
    ("lightgoldenrodyellow", "#fafad2"),
    ("lightgray", "#d3d3d3"),
    ("lightgreen", "#90ee90"),
    ("lightgrey", "#d3d3d3"),
    ("lightpink", "#ffb6c1"),
    ("lightsalmon", "#ffa07a"),
    ("lightseagreen", "#20b2aa"),
    ("lightskyblue", "#87cefa"),
    ("lightslategray", "#778899"),
    ("lightslategrey", "#778899"),
    ("lightsteelblue", "#b0c4de"),
    ("lightyellow", "#ffffe0"),
    ("lime", "#00ff00"),
    ("limegreen", "#32cd32"),
    ("linen", "#faf0e6"),
    ("magenta", "#ff00ff"),
    ("maroon", "#800000"),
    ("mediumaquamarine", "#66cdaa"),
    ("mediumblue", "#0000cd"),
    ("mediumorchid", "#ba55d3"),
    ("mediumpurple", "#9370db"),
    ("mediumseagreen", "#3cb371"),
    ("mediumslateblue", "#7b68ee"),
    ("mediumspringgreen", "#00fa9a"),
    ("mediumturquoise", "#48d1cc"),
    ("mediumvioletred", "#c71585"),
    ("midnightblue", "#191970"),
    ("mintcream", "#f5fffa"),
    ("mistyrose", "#ffe4e1"),
    ("moccasin", "#ffe4b5"),
    ("navajowhite", "#ffdead"),
    ("navy", "#000080"),
    ("oldlace", "#fdf5e6"),
    ("olive", "#808000"),
    ("olivedrab", "#6b8e23"),
    ("orange", "#ffa500"),
    ("orangered", "#ff4500"),
    ("orchid", "#da70d6"),
    ("palegoldenrod", "#eee8aa"),
    ("palegreen", "#98fb98"),
    ("paleturquoise", "#afeeee"),
    ("palevioletred", "#db7093"),
    ("papayawhip", "#ffefd5"),
    ("peachpuff", "#ffdab9"),
    ("peru", "#cd853f"),
    ("pink", "#ffc0cb"),
    ("plum", "#dda0dd"),
    ("powderblue", "#b0e0e6"),
    ("purple", "#800080"),
    ("rebeccapurple", "#663399"),
    ("red", "#ff0000"),
    ("rosybrown", "#bc8f8f"),
    ("royalblue", "#4169e1"),
    ("saddlebrown", "#8b4513"),
    ("salmon", "#fa8072"),
    ("sandybrown", "#f4a460"),
    ("seagreen", "#2e8b57"),
    ("seashell", "#fff5ee"),
    ("sienna", "#a0522d"),
    ("silver", "#c0c0c0"),
    ("skyblue", "#87ceeb"),
    ("slateblue", "#6a5acd"),
    ("slategray", "#708090"),
    ("slategrey", "#708090"),
    ("snow", "#fffafa"),
    ("springgreen", "#00ff7f"),
    ("steelblue", "#4682b4"),
    ("tan", "#d2b48c"),
    ("teal", "#008080"),
    ("thistle", "#d8bfd8"),
    ("tomato", "#ff6347"),
    ("turquoise", "#40e0d0"),
    ("violet", "#ee82ee"),
    ("wheat", "#f5deb3"),
    ("white", "#ffffff"),
    ("whitesmoke", "#f5f5f5"),
    ("yellow", "#ffff00"),
    ("yellowgreen", "#9acd32"),
];

/// `value` (trimmed, any case) as the exact colour it draws, or `None`.
pub fn exact_css_color(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(hex) = value.strip_prefix('#') {
        return from_hex(hex);
    }
    if let Some((_, hex)) = NAMED.iter().find(|(n, _)| *n == value) {
        return Some((*hex).to_owned());
    }
    let (func, args) = value.strip_suffix(')')?.split_once('(')?;
    let parts = arguments(args)?;
    let (rgb, alpha) = match func.trim() {
        "rgb" | "rgba" => (rgb_of(&parts[..3])?, parts.get(3)),
        "hsl" | "hsla" => (hsl_of(&parts[..3])?, parts.get(3)),
        _ => return None,
    };
    let alpha = match alpha {
        Some(a) => unit(a, 1.0)?,
        None => 1.0,
    };
    Some(hex_of(rgb, alpha))
}

/// The exact colour's alpha is zero: it draws nothing.
pub fn is_invisible(hex: &str) -> bool {
    hex.len() == 9 && hex.ends_with("00")
}

fn from_hex(hex: &str) -> Option<String> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let long: String = match hex.len() {
        3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_owned(),
        _ => return None,
    };
    let long = long
        .strip_suffix("ff")
        .filter(|_| long.len() == 8)
        .unwrap_or(&long);
    Some(format!("#{long}"))
}

/// A function's arguments: 3 or 4, split on commas, or on spaces with the alpha after `/`.
fn arguments(args: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = if args.contains(',') {
        args.split(',').map(str::trim).collect()
    } else {
        let (colour, alpha) = match args.split_once('/') {
            Some((c, a)) => (c, Some(a.trim())),
            None => (args, None),
        };
        colour.split_whitespace().chain(alpha).collect()
    };
    (matches!(parts.len(), 3 | 4) && parts.iter().all(|p| !p.is_empty())).then_some(parts)
}

/// A number, or a percentage of `full`, clamped to `0..=full`.
fn unit(part: &str, full: f64) -> Option<f64> {
    let n: f64 = match part.strip_suffix('%') {
        Some(p) => p.trim().parse::<f64>().ok()? / 100.0 * full,
        None => part.parse().ok()?,
    };
    n.is_finite().then(|| n.clamp(0.0, full))
}

fn rgb_of(parts: &[&str]) -> Option<[f64; 3]> {
    Some([
        unit(parts[0], 255.0)?,
        unit(parts[1], 255.0)?,
        unit(parts[2], 255.0)?,
    ])
}

fn hsl_of(parts: &[&str]) -> Option<[f64; 3]> {
    let hue = parts[0]
        .strip_suffix("deg")
        .unwrap_or(parts[0])
        .parse::<f64>()
        .ok()?;
    if !hue.is_finite() {
        return None;
    }
    let s = unit(parts[1].strip_suffix('%')?, 100.0)? / 100.0;
    let l = unit(parts[2].strip_suffix('%')?, 100.0)? / 100.0;
    let h = hue.rem_euclid(360.0) / 30.0;
    let a = s * l.min(1.0 - l);
    let f = |n: f64| {
        let k = (n + h) % 12.0;
        (l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0
    };
    Some([f(0.0), f(8.0), f(4.0)])
}

fn hex_of(rgb: [f64; 3], alpha: f64) -> String {
    let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    let mut out = format!(
        "#{:02x}{:02x}{:02x}",
        byte(rgb[0]),
        byte(rgb[1]),
        byte(rgb[2])
    );
    let a = byte(alpha * 255.0);
    if a != 255 {
        out.push_str(&format!("{a:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_reads_as_its_hex() {
        for (css, hex) in [
            ("#F00", "#ff0000"),
            ("#f008", "#ff000088"),
            ("#33CCCC", "#33cccc"),
            ("#33ccccff", "#33cccc"),
            ("#33cccc80", "#33cccc80"),
            ("Red", "#ff0000"),
            ("rebeccapurple", "#663399"),
            ("rgb(51, 204, 204)", "#33cccc"),
            ("rgba(255,0,0,0.5)", "#ff000080"),
            ("rgb(255 0 0 / 50%)", "#ff000080"),
            ("rgb(100%, 0%, 0%)", "#ff0000"),
            ("rgba(0, 0, 0, 0)", "#00000000"),
            ("hsl(0, 100%, 50%)", "#ff0000"),
            ("hsl(120deg 100% 25%)", "#008000"),
            ("hsla(240, 100%, 50%, 1)", "#0000ff"),
            (" #abc ", "#aabbcc"),
        ] {
            assert_eq!(exact_css_color(css).as_deref(), Some(hex), "{css}");
        }
    }

    #[test]
    fn anything_else_is_not_an_exact_colour() {
        for css in [
            "",
            "#ff00f",
            "#gggggg",
            "var(--wp--preset--color--vivid-red)",
            "currentcolor",
            "inherit",
            "rgb(1, 2)",
            "rgb(1, 2, 3, 4, 5)",
            "rgb(a, b, c)",
            "hsl(0, 100, 50)",
            "rgb(nan, 0, 0)",
            "color-mix(in srgb, red, blue)",
            "redd",
            "rgb(1,2,3);background:url(x)",
        ] {
            assert_eq!(exact_css_color(css), None, "{css}");
        }
        assert!(is_invisible("#00000000"));
        assert!(!is_invisible("#000000"));
    }
}
