//! Embeds Ferropress shows as the provider's own frame, rather than as a link.
//!
//! An `Embed` block keeps a provider name and a URL, and renders as a link to it
//! (`ferropress-render`). A few providers are shown as their frame instead, each only
//! for the one host and path it serves its frames from, and only with the query
//! parameters the frame needs: the URL is rebuilt from those, so nothing else an
//! export (or a hand-made tree) put in it reaches the page. The importer and the
//! renderer both go through here, so what one accepts the other shows.

// The `url` crate, as ammonia (already a dependency here) re-exports it.
use ammonia::Url;

/// The provider name the importer gives a Kindle Instant Preview card.
pub const KINDLE_PROVIDER: &str = "kindle";

/// The size Amazon serves a Kindle Instant Preview card at, in CSS pixels.
pub const KINDLE_CARD_SIZE: (u32, u32) = (336, 550);

/// The `sandbox` a Kindle Instant Preview card's frame gets: what Amazon's own embed
/// code gives it (the card runs a script, reads its own origin's storage, and opens
/// the book in a new tab), and no more.
pub const KINDLE_SANDBOX: &str = "allow-scripts allow-same-origin allow-popups";

/// The one host and path a Kindle Instant Preview card is served from.
const KINDLE_HOST: &str = "read.amazon.com";
const KINDLE_PATH: &str = "/kp/card";

/// The longest ASIN accepted. Amazon's are ten characters; a little slack, no more.
const MAX_ASIN: usize = 20;

/// The Kindle Instant Preview card `url` points at, as the URL to frame:
/// `https://read.amazon.com/kp/card?asin=…` with `preview=inline` or `newtab` when
/// `url` gave one. `None` for anything else: another host (a look-alike such as
/// `read.amazon.com.example.net` included), another path, a URL with credentials or a
/// port, or one with no usable `asin`. Every other query parameter is dropped.
pub fn kindle_card(url: &str) -> Option<String> {
    let url = url.trim();
    let parsed = if url.starts_with("//") {
        Url::parse(&format!("https:{url}"))
    } else {
        Url::parse(url)
    }
    .ok()?;
    if !matches!(parsed.scheme(), "https" | "http")
        || parsed.host_str() != Some(KINDLE_HOST)
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path().trim_end_matches('/') != KINDLE_PATH
    {
        return None;
    }
    let mut asin = None;
    let mut preview = None;
    for (key, value) in parsed.query_pairs() {
        match &*key {
            "asin" if asin.is_none() => asin = Some(value.into_owned()),
            "preview" if preview.is_none() => preview = Some(value.into_owned()),
            _ => {}
        }
    }
    let asin = asin.filter(|a| {
        !a.is_empty() && a.len() <= MAX_ASIN && a.chars().all(|c| c.is_ascii_alphanumeric())
    })?;
    let mut out = format!("https://{KINDLE_HOST}{KINDLE_PATH}?asin={asin}");
    if let Some(p) = preview.filter(|p| matches!(p.as_str(), "inline" | "newtab")) {
        out.push_str("&preview=");
        out.push_str(&p);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_keeps_only_its_asin_and_preview() {
        assert_eq!(
            kindle_card(
                "https://read.amazon.com/kp/card?asin=B00EXAMPLE&preview=inline&linkCode=kpe&ref_=cm_sw_r_kb_dp_X&tag=someone-20"
            )
            .as_deref(),
            Some("https://read.amazon.com/kp/card?asin=B00EXAMPLE&preview=inline")
        );
        assert_eq!(
            kindle_card("//read.amazon.com/kp/card/?preview=newtab&asin=1234567890").as_deref(),
            Some("https://read.amazon.com/kp/card?asin=1234567890&preview=newtab")
        );
        assert_eq!(
            kindle_card("http://read.amazon.com/kp/card?asin=B0X").as_deref(),
            Some("https://read.amazon.com/kp/card?asin=B0X")
        );
        // An unknown preview mode is dropped, the card kept.
        assert_eq!(
            kindle_card("https://read.amazon.com/kp/card?asin=B0X&preview=popup").as_deref(),
            Some("https://read.amazon.com/kp/card?asin=B0X")
        );
    }

    #[test]
    fn only_that_host_and_path() {
        for url in [
            "https://read.amazon.com.example.net/kp/card?asin=B0X",
            "https://evilread.amazon.com/kp/card?asin=B0X",
            "https://read.amazon.co.uk/kp/card?asin=B0X",
            "https://www.amazon.com/kp/card?asin=B0X",
            "https://read.amazon.com/kp/embed?asin=B0X",
            "https://read.amazon.com/kp/card/../x?asin=B0X",
            "https://read.amazon.com:8443/kp/card?asin=B0X",
            "https://user@read.amazon.com/kp/card?asin=B0X",
            "javascript:alert(1)//read.amazon.com/kp/card?asin=B0X",
            "ftp://read.amazon.com/kp/card?asin=B0X",
            "read.amazon.com/kp/card?asin=B0X",
        ] {
            assert_eq!(kindle_card(url), None, "{url}");
        }
    }

    #[test]
    fn an_asin_is_required_and_plain() {
        assert_eq!(kindle_card("https://read.amazon.com/kp/card"), None);
        assert_eq!(kindle_card("https://read.amazon.com/kp/card?asin="), None);
        assert_eq!(
            kindle_card("https://read.amazon.com/kp/card?asin=B0%22%3E%3Cscript%3E"),
            None
        );
        assert_eq!(
            kindle_card("https://read.amazon.com/kp/card?asin=B0X&asin=EVIL").as_deref(),
            Some("https://read.amazon.com/kp/card?asin=B0X")
        );
    }
}
