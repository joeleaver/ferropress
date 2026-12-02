//! Publish dates as the editor sees them: a wall-clock time in the site's time zone.
//!
//! A publish date is stored as an instant (`Value::DateTime`, epoch millis, UTC), and
//! the public site prints it in `site.timezone` (see [`crate::datefmt`]). An author
//! picks it the same way, WordPress-style: "Dec 2, 2026 at 15:30" means 15:30 on the
//! site's clock, whatever zone the author's browser is in. So the editor sends and
//! receives a zone-less `YYYY-MM-DDTHH:MM[:SS]` and the server owns the conversion,
//! with the same bundled zone database and the same fallback as the render: an empty
//! or unknown zone name is UTC.
//!
//! DST: a wall-clock time inside a spring-forward gap does not exist on the site's
//! clock and is refused; one inside a fall-back overlap happens twice and resolves to
//! the EARLIER instant.

use time::macros::format_description;
use time::{OffsetDateTime, PrimitiveDateTime};
use time_tz::{OffsetDateTimeExt, OffsetResult, PrimitiveDateTimeExt, timezones};

use crate::datefmt::millis_to_utc;

/// The earliest and latest years a publish date may name: four-digit years, so
/// every stored date formats and sorts sanely.
const YEARS: std::ops::RangeInclusive<i32> = 1000..=9999;

/// Why a wall-clock publish date was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallClockError {
    /// Not `YYYY-MM-DDTHH:MM` or `YYYY-MM-DDTHH:MM:SS`, or not a real calendar date.
    Malformed(String),
    /// A year outside 1000–9999.
    OutOfRange(String),
    /// The time falls in a daylight-saving gap: the site's clock skips it.
    Skipped { local: String, zone: String },
}

impl std::fmt::Display for WallClockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(s) => write!(
                f,
                "{s:?} is not a date and time (expected YYYY-MM-DDTHH:MM)"
            ),
            Self::OutOfRange(s) => write!(f, "{s:?} is outside the years 1000 to 9999"),
            Self::Skipped { local, zone } => write!(
                f,
                "{local} doesn't exist in {zone}: the clocks skip it for daylight saving"
            ),
        }
    }
}

/// The site zone's display name: the configured one when it resolves, else `UTC`
/// (the same fallback the render uses).
pub fn zone_name(tz_name: &str) -> &str {
    if timezones::get_by_name(tz_name).is_some() {
        tz_name
    } else {
        "UTC"
    }
}

/// Parse a wall-clock `YYYY-MM-DDTHH:MM[:SS]` on the `tz_name` clock into epoch millis.
pub fn parse_local(raw: &str, tz_name: &str) -> Result<i64, WallClockError> {
    let text = raw.trim();
    let with_seconds = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
    let minutes_only = format_description!("[year]-[month]-[day]T[hour]:[minute]");
    let local = PrimitiveDateTime::parse(text, with_seconds)
        .or_else(|_| PrimitiveDateTime::parse(text, minutes_only))
        .map_err(|_| WallClockError::Malformed(text.to_owned()))?;
    if !YEARS.contains(&local.year()) {
        return Err(WallClockError::OutOfRange(text.to_owned()));
    }
    let instant = match timezones::get_by_name(tz_name) {
        None => local.assume_utc(),
        Some(tz) => match local.assume_timezone(tz) {
            OffsetResult::Some(at) => at,
            OffsetResult::Ambiguous(a, b) => a.min(b),
            OffsetResult::None => {
                return Err(WallClockError::Skipped {
                    local: text.to_owned(),
                    zone: tz_name.to_owned(),
                });
            }
        },
    };
    Ok(to_millis(instant))
}

/// Format epoch millis as the `YYYY-MM-DDTHH:MM:SS` wall-clock on the `tz_name` clock
/// (the inverse of [`parse_local`], to the second).
pub fn format_local(millis: i64, tz_name: &str) -> String {
    let utc = millis_to_utc(millis);
    let zoned = match timezones::get_by_name(tz_name) {
        Some(tz) => utc.to_timezone(tz),
        None => utc,
    };
    let fmt = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
    zoned.format(fmt).unwrap_or_default()
}

fn to_millis(at: OffsetDateTime) -> i64 {
    (at.unix_timestamp_nanos() / 1_000_000) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-07-01T12:00:00Z.
    const JULY_NOON_UTC: i64 = 1_782_907_200_000;

    #[test]
    fn a_site_zone_wall_clock_is_that_zones_instant() {
        // Denver is UTC-6 in July (MDT): 06:00 there is noon UTC.
        assert_eq!(
            parse_local("2026-07-01T06:00", "America/Denver"),
            Ok(JULY_NOON_UTC)
        );
        assert_eq!(parse_local("2026-07-01T12:00:00", "UTC"), Ok(JULY_NOON_UTC));
        assert_eq!(
            format_local(JULY_NOON_UTC, "America/Denver"),
            "2026-07-01T06:00:00"
        );
    }

    #[test]
    fn an_unknown_zone_is_utc_like_the_render() {
        assert_eq!(
            parse_local("2026-07-01T12:00", "Mars/Olympus"),
            Ok(JULY_NOON_UTC)
        );
        assert_eq!(format_local(JULY_NOON_UTC, ""), "2026-07-01T12:00:00");
        assert_eq!(zone_name("Mars/Olympus"), "UTC");
        assert_eq!(zone_name("Europe/London"), "Europe/London");
    }

    #[test]
    fn the_wall_clock_round_trips_to_the_second() {
        let at = parse_local("2019-03-04T05:06:07", "Asia/Tokyo").unwrap();
        assert_eq!(format_local(at, "Asia/Tokyo"), "2019-03-04T05:06:07");
    }

    #[test]
    fn a_dst_gap_is_refused_and_an_overlap_takes_the_earlier_instant() {
        // US spring-forward 2026-03-08: 02:00–03:00 doesn't happen in Denver.
        assert!(matches!(
            parse_local("2026-03-08T02:30", "America/Denver"),
            Err(WallClockError::Skipped { .. })
        ));
        // Fall-back 2026-11-01: 01:30 happens twice; the first is MDT (UTC-6).
        let first = parse_local("2026-11-01T01:30", "America/Denver").unwrap();
        assert_eq!(first, parse_local("2026-11-01T07:30", "UTC").unwrap());
    }

    #[test]
    fn junk_and_out_of_range_years_are_refused() {
        for bad in [
            "",
            "yesterday",
            "2026-02-30T10:00",
            "2026-07-01 10:00",
            "2026-07-01",
        ] {
            assert!(
                matches!(parse_local(bad, "UTC"), Err(WallClockError::Malformed(_))),
                "{bad:?} must be refused"
            );
        }
        assert!(matches!(
            parse_local("0999-12-31T23:59", "UTC"),
            Err(WallClockError::OutOfRange(_))
        ));
    }
}
