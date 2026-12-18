//! Embeds Ferropress shows as the provider's own frame, rather than as a link.
//!
//! An `Embed` block keeps a provider name and a URL, and renders as a link to it
//! (`ferropress-render`). A few providers are shown as their frame instead, each only
//! for the hosts and paths it serves its pages from, and only with the parameters the
//! frame needs: the frame's URL is rebuilt from those, so nothing else an export (or a
//! hand-made tree) put in the stored URL reaches the page. The importer and the
//! renderer both go through here, so what one accepts the other shows.
//!
//! - [`kindle_card`]: a Kindle Instant Preview card ([`kindle`]).
//! - [`youtube_video`]: a YouTube video, played from `youtube-nocookie.com`
//!   ([`youtube`]).

// The `url` crate, as ammonia (already a dependency here) re-exports it.
use ammonia::Url;

pub mod kindle;
pub mod youtube;

pub use kindle::{KINDLE_CARD_SIZE, KINDLE_PROVIDER, KINDLE_SANDBOX, kindle_card};
pub use youtube::{
    YOUTUBE_ALLOW, YOUTUBE_FRAME_SIZE, YOUTUBE_PROVIDER, YOUTUBE_SANDBOX, YouTubeVideo,
    youtube_video,
};

/// `url` parsed as an absolute `http` or `https` URL with no port and no credentials,
/// the way an embed's page is written: a scheme-relative `//host/…` is read as `https`.
/// `None` for anything else (a relative path, another scheme, `user@host`, `host:8443`).
/// The host comes back lowercased and the path with its dot segments resolved, as the
/// URL standard parses them, so a caller compares both as plain strings.
fn http_url(url: &str) -> Option<Url> {
    let url = url.trim();
    let parsed = if url.starts_with("//") {
        Url::parse(&format!("https:{url}"))
    } else {
        Url::parse(url)
    }
    .ok()?;
    let plain = matches!(parsed.scheme(), "https" | "http")
        && parsed.port().is_none()
        && parsed.username().is_empty()
        && parsed.password().is_none();
    plain.then_some(parsed)
}
