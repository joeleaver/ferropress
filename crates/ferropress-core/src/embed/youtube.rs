//! YouTube videos, played in the page from `youtube-nocookie.com`.
//!
//! A video's page URL, in any of the forms YouTube shares (`watch?v=`, `youtu.be/`,
//! `/embed/`, `/shorts/`, `/live/`), gives the video's id and, when it has one, the
//! time to start at. The frame is built from those two alone: whatever else the stored
//! URL holds (a playlist, a tracking `si`, a `feature`, an attribute-breaking extra) is
//! never emitted.
//!
//! The frame is served from `www.youtube-nocookie.com`, YouTube's privacy-enhanced
//! mode: the player sets no cookies on a visitor who only loads the page, and does
//! once they press play.

use super::http_url;

/// The provider name the importer gives a YouTube video, and the one the renderer
/// writes on its frame.
pub const YOUTUBE_PROVIDER: &str = "youtube";

/// The size YouTube's own embed code gives a frame, in CSS pixels: 16:9. The renderer
/// writes it as the frame's `width` and `height`, and lets the frame take its column's
/// width at that ratio.
pub const YOUTUBE_FRAME_SIZE: (u32, u32) = (560, 315);

/// The `sandbox` a YouTube frame gets: what playback needs, and no more. The player is
/// a script (`allow-scripts`) that reads its own origin's storage and talks to its own
/// servers as that origin (`allow-same-origin`); without the second it shows an error
/// in place of the video. No popups, forms, top navigation or downloads: the player's
/// links out to youtube.com (its title, the logo, "Watch on YouTube") do nothing.
pub const YOUTUBE_SANDBOX: &str = "allow-scripts allow-same-origin";

/// The `allow` (permissions policy) a YouTube frame gets: full screen, which the
/// player's own button asks for. Nothing else (no autoplay, camera, clipboard…).
pub const YOUTUBE_ALLOW: &str = "fullscreen";

/// Where the frame is served from: YouTube's privacy-enhanced (no-cookie) mode.
const FRAME_ORIGIN: &str = "https://www.youtube-nocookie.com";

/// The hosts a video's page is on. `youtu.be` is handled apart: its path is the id.
const PAGE_HOSTS: [&str; 3] = ["youtube.com", "www.youtube.com", "m.youtube.com"];

/// The hosts of the no-cookie player itself, whose `/embed/` URLs are videos too.
const NOCOOKIE_HOSTS: [&str; 2] = ["youtube-nocookie.com", "www.youtube-nocookie.com"];

/// The path prefixes whose next segment is the video's id.
const ID_PATHS: [&str; 3] = ["/embed/", "/shorts/", "/live/"];

/// Every YouTube video id is this long.
const ID_LEN: usize = 11;

/// Words in the id's place of an `/embed/` URL that are not videos, though they have an
/// id's length and letters: a playlist's player and a channel's live stream. Each needs
/// a parameter the frame never carries, so each stays a link.
const NOT_IDS: [&str; 2] = ["videoseries", "live_stream"];

/// A YouTube video an embed's URL names: its id and the second to start at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YouTubeVideo {
    id: String,
    start: Option<u32>,
}

impl YouTubeVideo {
    /// The video's id: eleven of `A`–`Z`, `a`–`z`, `0`–`9`, `-` and `_`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The second the video starts at, when the URL gave a time past the start.
    pub fn start(&self) -> Option<u32> {
        self.start
    }

    /// The URL to frame: `https://www.youtube-nocookie.com/embed/{id}`, with
    /// `?start={seconds}` when the video has a start time. Nothing else: the id and the
    /// number are the only parts that came from the stored URL, and both are checked,
    /// so the result needs no escaping beyond what an attribute always gets.
    pub fn frame_src(&self) -> String {
        match self.start {
            Some(start) => format!("{FRAME_ORIGIN}/embed/{}?start={start}", self.id),
            None => format!("{FRAME_ORIGIN}/embed/{}", self.id),
        }
    }
}

/// The YouTube video `url` is the page of, or `None`.
///
/// Recognised, on `youtube.com` with or without `www.` or `m.`, over `https` or `http`
/// (or scheme-relative `//`):
/// - `/watch?v={id}` (the first `v`);
/// - `/embed/{id}`, `/shorts/{id}` and `/live/{id}`, also on `youtube-nocookie.com` for
///   `/embed/`;
/// - `youtu.be/{id}`.
///
/// Each may end in one `/`. The start time is the first `t` or `start` query parameter,
/// else a `#t=` fragment, as whole seconds (`90`, `90s`) or hours, minutes and seconds
/// (`1h2m3s`, `1m30s`, `2m`); a time that doesn't read as one is dropped and the video
/// kept, and so is `0`.
///
/// `None` for anything else: a look-alike host (`youtube.com.example.net`), a port or
/// credentials, another path (a channel, a playlist, `/embed/videoseries`), or an id that
/// is not exactly [eleven characters of YouTube's alphabet](YouTubeVideo::id).
pub fn youtube_video(url: &str) -> Option<YouTubeVideo> {
    let parsed = http_url(url)?;
    let host = parsed.host_str()?;
    let path = parsed.path();
    let id = if host == "youtu.be" {
        Some(single_segment(path.strip_prefix('/')?)?.to_owned())
    } else if PAGE_HOSTS.contains(&host) {
        if path == "/watch" {
            parsed
                .query_pairs()
                .find(|(key, _)| key == "v")
                .map(|(_, id)| id.into_owned())
        } else {
            ID_PATHS
                .iter()
                .find_map(|prefix| path.strip_prefix(prefix))
                .and_then(single_segment)
                .map(str::to_owned)
        }
    } else if NOCOOKIE_HOSTS.contains(&host) {
        path.strip_prefix("/embed/")
            .and_then(single_segment)
            .map(str::to_owned)
    } else {
        None
    };
    let id = id.filter(|id| is_video_id(id))?;
    let start = parsed
        .query_pairs()
        .find(|(key, _)| key == "t" || key == "start")
        .map(|(_, value)| value.into_owned())
        .or_else(|| {
            parsed
                .fragment()
                .and_then(|f| f.strip_prefix("t="))
                .map(str::to_owned)
        })
        .and_then(|t| seconds(&t))
        .filter(|&s| s > 0);
    Some(YouTubeVideo { id, start })
}

/// `rest` (what follows a path prefix) when it is one segment, allowing one trailing
/// `/`: `abc` and `abc/`, not `abc/def` or an empty one.
fn single_segment(rest: &str) -> Option<&str> {
    let segment = rest.strip_suffix('/').unwrap_or(rest);
    (!segment.is_empty() && !segment.contains('/')).then_some(segment)
}

/// Whether `id` is a video id: exactly [`ID_LEN`] characters of YouTube's URL-safe
/// base-64 alphabet, and not one of [`NOT_IDS`].
fn is_video_id(id: &str) -> bool {
    id.len() == ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !NOT_IDS.contains(&id)
}

/// A start time as seconds: all digits (`90`), or an hours, minutes, seconds count in
/// that order, each at most once (`1h2m3s`, `1m30s`, `2m`, `90s`). `None` for anything
/// else, an empty value, or a time past what a `u32` holds.
fn seconds(value: &str) -> Option<u32> {
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return value.parse().ok();
    }
    let mut total: u32 = 0;
    let mut rest = value;
    // The units still allowed, largest first: each may appear once, in this order.
    let mut units: &[(u8, u32)] = &[(b'h', 3600), (b'm', 60), (b's', 1)];
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let count: u32 = rest[..digits].parse().ok()?;
        let unit = *rest.as_bytes().get(digits)?;
        let at = units.iter().position(|&(u, _)| u == unit)?;
        total = total.checked_add(count.checked_mul(units[at].1)?)?;
        units = &units[at + 1..];
        rest = &rest[digits + 1..];
    }
    Some(total)
}

#[cfg(test)]
#[path = "youtube_tests.rs"]
mod tests;
