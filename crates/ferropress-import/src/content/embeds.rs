//! Embeds: which provider a URL belongs to, and the page URL behind a player
//! frame.
//!
//! Ferropress's `Embed` block keeps a provider name and the URL of the page; a
//! theme decides how to show it. The names here are WordPress's own embed provider
//! slugs (`wp-block-embed-youtube` → `youtube`), so a block-editor embed and a
//! classic one agree.

/// Known providers: a host (or a parent domain of it) → the provider's name.
const PROVIDERS: [(&str, &str); 22] = [
    ("youtube.com", "youtube"),
    ("youtu.be", "youtube"),
    ("vimeo.com", "vimeo"),
    ("twitter.com", "twitter"),
    ("x.com", "twitter"),
    ("soundcloud.com", "soundcloud"),
    ("spotify.com", "spotify"),
    ("flickr.com", "flickr"),
    ("flic.kr", "flickr"),
    ("instagram.com", "instagram"),
    ("tiktok.com", "tiktok"),
    ("dailymotion.com", "dailymotion"),
    ("slideshare.net", "slideshare"),
    ("speakerdeck.com", "speaker-deck"),
    ("ted.com", "ted"),
    ("reddit.com", "reddit"),
    ("tumblr.com", "tumblr"),
    ("mixcloud.com", "mixcloud"),
    ("imgur.com", "imgur"),
    ("kickstarter.com", "kickstarter"),
    ("codepen.io", "codepen"),
    ("wordpress.tv", "wordpress-tv"),
];

/// The host of an `http(s)` URL, lowercased, without `www.` or a port.
fn host(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("//"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = authority
        .split(':')
        .next()
        .unwrap_or(authority)
        .to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// The known provider a URL's host belongs to.
fn known_provider(url: &str) -> Option<&'static str> {
    let host = host(url)?;
    PROVIDERS.iter().find_map(|(domain, name)| {
        (host == *domain || host.ends_with(&format!(".{domain}"))).then_some(*name)
    })
}

/// A provider name for any embed URL: a known provider, else the site's host
/// (`example.com`), else `link`.
pub(crate) fn provider_from_url(url: &str) -> String {
    known_provider(url).map(str::to_owned).unwrap_or_else(|| {
        host(url)
            .map(|h| h.strip_prefix("www.").map(str::to_owned).unwrap_or(h))
            .unwrap_or_else(|| "link".to_owned())
    })
}

/// The provider a block-editor embed names in its classes (`wp-block-embed-vimeo`
/// or `is-provider-vimeo`).
pub(crate) fn provider_from_classes(classes: &str) -> Option<String> {
    classes.split_whitespace().find_map(|c| {
        c.strip_prefix("is-provider-")
            .or_else(|| c.strip_prefix("wp-block-embed-"))
            .filter(|p| !p.is_empty() && *p != "_wrapper")
            .map(str::to_owned)
    })
}

/// WordPress's autoembed: a paragraph that is only a URL of a known provider
/// becomes that provider's embed.
pub(crate) fn autoembed_provider(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    if !(text.starts_with("https://") || text.starts_with("http://")) {
        return None;
    }
    known_provider(text).map(str::to_owned)
}

/// The provider and page URL for an `<iframe src>`: a YouTube or Vimeo player
/// becomes the video's own page, a Kindle Instant Preview card the `kindle` embed of
/// its card URL (only its `asin` and `preview` kept: [`ferropress_core::embed`]),
/// anything else keeps its source URL.
pub(crate) fn from_iframe(src: &str) -> (String, String) {
    let src = src.trim();
    if let Some(card) = ferropress_core::embed::kindle_card(src) {
        return (ferropress_core::embed::KINDLE_PROVIDER.to_owned(), card);
    }
    let src = if src.starts_with("//") {
        format!("https:{src}")
    } else {
        src.to_owned()
    };
    if let Some(host) = host(&src) {
        let after_scheme = src.split_once("//").map_or("", |(_, rest)| rest);
        let path = after_scheme
            .find('/')
            .map_or("", |i| &after_scheme[i..])
            .split(['?', '#'])
            .next()
            .unwrap_or_default();
        let id = |prefix: &str| {
            path.strip_prefix(prefix)
                .map(|rest| rest.split('/').next().unwrap_or_default())
                .filter(|id| {
                    !id.is_empty()
                        && id
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                })
                .map(str::to_owned)
        };
        let host = host.strip_prefix("www.").unwrap_or(&host);
        if matches!(host, "youtube.com" | "youtube-nocookie.com")
            && let Some(id) = id("/embed/")
        {
            return (
                "youtube".to_owned(),
                format!("https://www.youtube.com/watch?v={id}"),
            );
        }
        if host == "player.vimeo.com"
            && let Some(id) = id("/video/")
        {
            return ("vimeo".to_owned(), format!("https://vimeo.com/{id}"));
        }
    }
    let provider = provider_from_url(&src);
    (provider, src)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_by_host() {
        assert_eq!(
            provider_from_url("https://www.youtube.com/watch?v=x"),
            "youtube"
        );
        assert_eq!(provider_from_url("https://youtu.be/x"), "youtube");
        assert_eq!(
            provider_from_url("https://m.youtube.com/watch?v=x"),
            "youtube"
        );
        assert_eq!(
            provider_from_url("https://www.example.net/a"),
            "example.net"
        );
        assert_eq!(provider_from_url("not a url"), "link");
        // A look-alike host is not the provider.
        assert_eq!(
            provider_from_url("https://notyoutube.com/x"),
            "notyoutube.com"
        );
    }

    #[test]
    fn autoembed_needs_a_lone_known_url() {
        assert_eq!(
            autoembed_provider(" https://vimeo.com/123 ").as_deref(),
            Some("vimeo")
        );
        assert_eq!(autoembed_provider("https://example.net/a"), None);
        assert_eq!(autoembed_provider("see https://vimeo.com/123"), None);
        assert_eq!(autoembed_provider("vimeo.com/123"), None);
    }

    #[test]
    fn iframes_become_pages() {
        assert_eq!(
            from_iframe("//www.youtube.com/embed/abc_D-1?rel=0"),
            (
                "youtube".to_owned(),
                "https://www.youtube.com/watch?v=abc_D-1".to_owned()
            )
        );
        assert_eq!(
            from_iframe("https://WWW.YouTube.com/embed/x1").1,
            "https://www.youtube.com/watch?v=x1"
        );
        assert_eq!(
            from_iframe("https://player.vimeo.com/video/42?title=0"),
            ("vimeo".to_owned(), "https://vimeo.com/42".to_owned())
        );
        assert_eq!(
            from_iframe(
                "https://read.amazon.com/kp/card?asin=B00EXAMPLE&preview=inline&linkCode=kpe&tag=x-20"
            ),
            (
                "kindle".to_owned(),
                "https://read.amazon.com/kp/card?asin=B00EXAMPLE&preview=inline".to_owned()
            )
        );
        // A look-alike host is not a Kindle card: it stays its own URL.
        assert_eq!(
            from_iframe("https://read.amazon.com.example.net/kp/card?asin=B0X"),
            (
                "read.amazon.com.example.net".to_owned(),
                "https://read.amazon.com.example.net/kp/card?asin=B0X".to_owned()
            )
        );
        assert_eq!(
            from_iframe("https://maps.example.net/embed?pb=1"),
            (
                "maps.example.net".to_owned(),
                "https://maps.example.net/embed?pb=1".to_owned()
            )
        );
    }

    #[test]
    fn classes_name_the_provider() {
        assert_eq!(
            provider_from_classes(
                "wp-block-embed is-type-video is-provider-youtube wp-block-embed-youtube"
            )
            .as_deref(),
            Some("youtube")
        );
        assert_eq!(provider_from_classes("wp-block-embed"), None);
    }
}
