//! `site.current_year`: the year it is now in the site's timezone, on every kind of page.
//! Cached pages turn with the clock and the timezone setting while their envelopes stay
//! byte-for-byte as they were: the year is composed live, never baked.

use super::live_site::LiveSite;
use super::page_kinds::{CACHED, every_page, probe_theme, seed};
use super::*;
use crate::{Clock, ManualTime};

/// 2027-01-01T00:00:00Z.
const NEW_YEAR_UTC: i64 = 1_798_761_600_000;
/// How much later the new year starts in New York.
const NEW_YORK: i64 = 5 * 60 * 60 * 1000;

async fn assert_year(site: &LiveSite, year: i32, when: &str) {
    for (kind, html) in every_page(site).await {
        assert!(
            html.contains(&format!("[year {year}]")),
            "{when}, the {kind} shows {year}:\n{html}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_page_turns_at_new_year_in_the_sites_timezone() {
    let time = ManualTime::at(NEW_YEAR_UTC + NEW_YORK - 1);
    let mut site = LiveSite::new()
        .with_theme(probe_theme())
        .with_clock(Clock::manual(&time));
    seed(&site.store).await;
    let zone = seed_setting(&site.store, "site.timezone", "\"America/New_York\"").await;
    site.start().await;

    assert_year(&site, 2026, "a millisecond before midnight in New York").await;
    let cached = site.cache_files();
    assert!(cached.len() > CACHED.len(), "the pages are cached");

    time.set(NEW_YEAR_UTC + NEW_YORK);
    assert_year(&site, 2027, "at midnight in New York").await;
    assert_eq!(cached, site.cache_files(), "no page was rebuilt");

    // Back before midnight in New York, when it is 2027 in Tokyo already.
    time.set(NEW_YEAR_UTC);
    assert_year(&site, 2026, "with New York's evening left").await;
    let tokyo = Value::String("\"Asia/Tokyo\"".to_owned());
    site.update(SETTING_TYPE, zone, vec![("value", tokyo)])
        .await;
    site.html_once("/one", "the timezone changes", |h| {
        h.contains("[year 2027]")
    })
    .await;
    assert_year(&site, 2027, "in Tokyo").await;
}

/// The example theme's copyright line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_themes_footer_shows_the_year() {
    let theme =
        crate::themes::ThemeRegistry::load_dir(&super::external_theme::example_themes_dir())
            .build("minimal")
            .expect("the example theme builds");
    let mut site = LiveSite::new()
        .with_theme(theme)
        .with_clock(Clock::manual(&ManualTime::at(NEW_YEAR_UTC)));
    seed(&site.store).await;
    site.start().await;
    for (kind, html) in every_page(&site).await {
        assert!(
            html.contains("<p>&copy; 2027 Ferropress</p>"),
            "the {kind}'s footer:\n{html}"
        );
    }
}
