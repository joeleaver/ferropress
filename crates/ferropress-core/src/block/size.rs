//! The size grammar of the layout blocks: the only CSS values content may carry.
//!
//! A [`Layout`](super::BlockKind::Layout)'s gaps, a [`Cell`](super::BlockKind::Cell)'s
//! sizes and a [`Spacer`](super::BlockKind::Spacer)'s height are strings on the wire
//! (`"2fr"`, `"33.33%"`, `"240px"`, `"1.5rem"`, `"auto"`), because that is how an author,
//! an agent and a WordPress export all say them. They are never copied into a page as
//! they were written: each is parsed into a [`CssSize`] here, checked against the
//! allow-list of units and the bounds of its use, and the renderer writes the value back
//! out from the parsed form ([`CssSize`]'s `Display`). So nothing but a number and one
//! of a few fixed units can reach a page's CSS, whatever the stored string held.
//!
//! The grammar, whole: `auto`, or a non-negative decimal of at most 5 integer and 4
//! fraction digits followed by one unit — `fr`, `%`, `px`, `rem`, `em`, `ch`, `vw` or
//! `vh` — or a bare `0`. No signs, exponents, spaces, `calc()`, variables or keywords
//! other than `auto`. Which units, and which range, each use allows is
//! [`SizeUse`]'s table.

use std::fmt;

/// Fraction digits a [`Number`] keeps.
const FRACTION_DIGITS: u32 = 4;
/// `10^FRACTION_DIGITS`: a [`Number`] is its value times this.
const SCALE: u64 = 10_u64.pow(FRACTION_DIGITS);
/// Integer digits a number may have.
const INTEGER_DIGITS: usize = 5;

/// A non-negative decimal with at most four fraction digits, held exactly (as its
/// value times 10 000), so a size reads back exactly as it was parsed and compares
/// without float error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Number(u64);

impl Number {
    /// The whole number `n`.
    pub const fn whole(n: u64) -> Number {
        Number(n * SCALE)
    }

    /// Whether it is zero.
    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Its value in ten-thousandths (`33.33` is `333_300`): exact, for arithmetic the
    /// renderer does in CSS terms.
    pub const fn ten_thousandths(self) -> u64 {
        self.0
    }

    fn parse(s: &str) -> Option<Number> {
        let (int, frac) = match s.split_once('.') {
            Some((int, frac)) => (int, Some(frac)),
            None => (s, None),
        };
        if int.is_empty() || int.len() > INTEGER_DIGITS || !int.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let mut value = int.parse::<u64>().ok()? * SCALE;
        if let Some(frac) = frac {
            if frac.is_empty()
                || frac.len() > FRACTION_DIGITS as usize
                || !frac.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let digits = frac.parse::<u64>().ok()?;
            value += digits * 10_u64.pow(FRACTION_DIGITS - frac.len() as u32);
        }
        Some(Number(value))
    }
}

impl fmt::Display for Number {
    /// The shortest exact spelling: `2`, `33.33`, `0.5`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let int = self.0 / SCALE;
        let frac = self.0 % SCALE;
        if frac == 0 {
            return write!(f, "{int}");
        }
        let digits = format!("{frac:0width$}", width = FRACTION_DIGITS as usize);
        write!(f, "{int}.{}", digits.trim_end_matches('0'))
    }
}

/// A unit a [`CssSize`] may carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A share of the free space (`fr`).
    Fr,
    /// A percentage of the containing box (`%`).
    Percent,
    Px,
    Rem,
    Em,
    Ch,
    Vw,
    Vh,
}

impl Unit {
    /// Every unit, longest suffix first so `rem` is tried before `em`.
    const ALL: [Unit; 8] = [
        Unit::Rem,
        Unit::Fr,
        Unit::Percent,
        Unit::Px,
        Unit::Em,
        Unit::Ch,
        Unit::Vw,
        Unit::Vh,
    ];

    /// Its CSS spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Unit::Fr => "fr",
            Unit::Percent => "%",
            Unit::Px => "px",
            Unit::Rem => "rem",
            Unit::Em => "em",
            Unit::Ch => "ch",
            Unit::Vw => "vw",
            Unit::Vh => "vh",
        }
    }
}

/// A parsed, bounded size: `auto`, or a [`Number`] with a [`Unit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CssSize {
    /// As wide as its content (`auto`).
    Auto,
    /// A number and its unit. A zero written bare (`"0"`) is held as `0px`.
    Value(Number, Unit),
}

impl fmt::Display for CssSize {
    /// The normalised CSS spelling: `auto`, `2fr`, `33.33%`, `0px`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CssSize::Auto => f.write_str("auto"),
            CssSize::Value(n, unit) => write!(f, "{n}{}", unit.as_str()),
        }
    }
}

/// Where a size is used, which decides what it may be.
///
/// | Use | Allowed | Range |
/// |---|---|---|
/// | [`Track`](SizeUse::Track) (a cell's size) | `auto`, `fr`, `%`, `px`, `rem`, `em`, `ch`, `vw` | above 0; `fr` ≤ 100, `%` and `vw` ≤ 100, `px` ≤ 10 000, `rem`/`em`/`ch` ≤ 1 000 |
/// | [`Gap`](SizeUse::Gap) (a layout's gaps) | `0`, `px`, `rem`, `em`, `ch`, `%` | 0 and up; `px` ≤ 1 000, `rem`/`em`/`ch` ≤ 100, `%` ≤ 50 |
/// | [`Height`](SizeUse::Height) (a spacer's height) | `px`, `rem`, `em`, `vh` | above 0; `px` ≤ 4 000, `rem`/`em` ≤ 250, `vh` ≤ 100 |
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeUse {
    Track,
    Gap,
    Height,
}

impl SizeUse {
    /// The largest value `unit` may take in this use, or `None` if the use doesn't
    /// allow the unit at all.
    fn max(self, unit: Unit) -> Option<u64> {
        use Unit::*;
        match (self, unit) {
            (SizeUse::Track, Fr | Percent | Vw) => Some(100),
            (SizeUse::Track, Px) => Some(10_000),
            (SizeUse::Track, Rem | Em | Ch) => Some(1_000),
            (SizeUse::Gap, Px) => Some(1_000),
            (SizeUse::Gap, Rem | Em | Ch) => Some(100),
            (SizeUse::Gap, Percent) => Some(50),
            (SizeUse::Height, Px) => Some(4_000),
            (SizeUse::Height, Rem | Em) => Some(250),
            (SizeUse::Height, Vh) => Some(100),
            _ => None,
        }
    }

    fn allows_auto(self) -> bool {
        self == SizeUse::Track
    }

    fn allows_zero(self) -> bool {
        self == SizeUse::Gap
    }

    /// The units this use allows, for error messages.
    fn units(self) -> String {
        let mut units: Vec<&str> = Vec::new();
        if self.allows_auto() {
            units.push("auto");
        }
        for unit in Unit::ALL {
            if self.max(unit).is_some() {
                units.push(unit.as_str());
            }
        }
        units.join(", ")
    }

    /// Parse `s` as a size for this use (see the module docs and the table above).
    /// The error says what was wrong, for the validation message.
    pub fn parse(self, s: &str) -> Result<CssSize, String> {
        if s == "auto" {
            return if self.allows_auto() {
                Ok(CssSize::Auto)
            } else {
                Err(format!(
                    "\"auto\" is not allowed here (use {})",
                    self.units()
                ))
            };
        }
        if s == "0" {
            return if self.allows_zero() {
                Ok(CssSize::Value(Number(0), Unit::Px))
            } else {
                Err("must be above 0".to_owned())
            };
        }
        let Some((num, unit)) = Unit::ALL
            .iter()
            .find_map(|u| s.strip_suffix(u.as_str()).map(|n| (n, *u)))
        else {
            return Err(format!(
                "{s:?} is not a size: write a number and one of {}",
                self.units()
            ));
        };
        let Some(number) = Number::parse(num) else {
            return Err(format!(
                "{s:?} is not a size: the number must be digits, with at most \
                 {INTEGER_DIGITS} before and {FRACTION_DIGITS} after the point"
            ));
        };
        let Some(max) = self.max(unit) else {
            return Err(format!(
                "the unit {} is not allowed here (use {})",
                unit.as_str(),
                self.units()
            ));
        };
        if number.is_zero() && !self.allows_zero() {
            return Err(format!("{s:?} must be above 0"));
        }
        if number > Number::whole(max) {
            return Err(format!(
                "{s:?} is too large (at most {max}{})",
                unit.as_str()
            ));
        }
        Ok(CssSize::Value(number, unit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_back_exactly_in_their_shortest_spelling() {
        for (input, shown) in [
            ("2", "2"),
            ("33.33", "33.33"),
            ("33.3300", "33.33"),
            ("0.5", "0.5"),
            ("007", "7"),
            ("99999.9999", "99999.9999"),
        ] {
            assert_eq!(Number::parse(input).unwrap().to_string(), shown, "{input}");
        }
        for bad in [
            "", ".5", "5.", "1.23456", "123456", "-1", "+1", "1e2", " 1", "1 ", "1,5",
        ] {
            assert!(Number::parse(bad).is_none(), "{bad:?} parsed");
        }
    }

    #[test]
    fn track_sizes_take_auto_fr_percent_and_lengths() {
        for (input, shown) in [
            ("auto", "auto"),
            ("1fr", "1fr"),
            ("2.5fr", "2.5fr"),
            ("33.33%", "33.33%"),
            ("100%", "100%"),
            ("240px", "240px"),
            ("15rem", "15rem"),
            ("20em", "20em"),
            ("40ch", "40ch"),
            ("50vw", "50vw"),
        ] {
            assert_eq!(SizeUse::Track.parse(input).unwrap().to_string(), shown);
        }
    }

    #[test]
    fn a_size_outside_its_use_is_refused_with_why() {
        let cases = [
            (SizeUse::Track, "0fr", "above 0"),
            (SizeUse::Track, "0", "above 0"),
            (SizeUse::Track, "101%", "too large"),
            (SizeUse::Track, "100.0001fr", "too large"),
            (SizeUse::Track, "10001px", "too large"),
            (SizeUse::Track, "10vh", "not allowed"),
            (SizeUse::Track, "calc(1px + 2px)", "not a size"),
            (SizeUse::Track, "var(--x)", "not a size"),
            (SizeUse::Track, "1px;color:red", "not a size"),
            (SizeUse::Track, "1PX", "not a size"),
            (SizeUse::Track, "-1px", "not a size"),
            (SizeUse::Track, "1 px", "not a size"),
            (SizeUse::Track, "px", "not a size"),
            (SizeUse::Track, "", "not a size"),
            (SizeUse::Gap, "auto", "not allowed"),
            (SizeUse::Gap, "1fr", "not allowed"),
            (SizeUse::Gap, "51%", "too large"),
            (SizeUse::Height, "50%", "not allowed"),
            (SizeUse::Height, "0px", "above 0"),
            (SizeUse::Height, "4001px", "too large"),
        ];
        for (use_, input, why) in cases {
            let err = use_.parse(input).unwrap_err();
            assert!(err.contains(why), "{use_:?} {input:?}: {err}");
        }
    }

    #[test]
    fn gaps_take_zero_and_heights_take_vh() {
        assert_eq!(SizeUse::Gap.parse("0").unwrap().to_string(), "0px");
        assert_eq!(SizeUse::Gap.parse("0rem").unwrap().to_string(), "0rem");
        assert_eq!(SizeUse::Gap.parse("2%").unwrap().to_string(), "2%");
        assert_eq!(SizeUse::Height.parse("50vh").unwrap().to_string(), "50vh");
        assert_eq!(SizeUse::Height.parse("100px").unwrap().to_string(), "100px");
    }
}
