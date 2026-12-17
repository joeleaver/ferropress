//! Whether a form post comes from a page of this site (`docs/design/forms.md`, 2.4). It
//! stops another site from submitting a form through its visitors' browsers, which can't
//! be made to lie about these headers. It stops no bot, which writes its own.

use axum::http::{HeaderMap, HeaderName, header};

/// The origins that are this site: "Site address"'s, and whatever host the request was
/// sent to.
pub(super) struct SiteOrigins {
    /// The origin of "Site address", when one is set.
    site: Option<String>,
    /// The host (and port) the request was sent to.
    hosts: Vec<String>,
}

impl SiteOrigins {
    /// For a request with `headers`, on a site whose "Site address" is `site_url`.
    /// `X-Forwarded-Host` counts only when a trusted proxy sent it (`from_proxy`).
    pub(super) fn of(headers: &HeaderMap, site_url: &str, from_proxy: bool) -> Self {
        let forwarded = from_proxy
            .then(|| text(headers, "x-forwarded-host"))
            .flatten();
        let hosts = [text(headers, header::HOST), forwarded]
            .into_iter()
            .flatten()
            .flat_map(|hosts| hosts.split(','))
            .map(|host| host.trim().to_ascii_lowercase())
            .filter(|host| !host.is_empty())
            .collect();
        Self {
            site: split_origin(site_url.trim()).map(|o| o.serialized()),
            hosts,
        }
    }

    /// Whether `url` (an origin, or a URL on it) is on this site. The scheme isn't compared
    /// for a host: behind a proxy that ends TLS the server doesn't know its own.
    fn includes(&self, url: &str) -> bool {
        let Some(origin) = split_origin(url) else {
            return false;
        };
        self.site.as_deref() == Some(origin.serialized().as_str())
            || self
                .hosts
                .iter()
                .any(|host| without_default_port(origin.scheme, host) == origin.authority)
    }

    /// Whether a post with `headers` was sent by a page of this site: by its `Origin`; for
    /// a browser that sent none, or `null`, by `Sec-Fetch-Site`; for one that sends neither,
    /// by its `Referer`. With none of them it was not, as far as anyone can tell.
    pub(super) fn sent(&self, headers: &HeaderMap) -> bool {
        if headers.contains_key(header::ORIGIN) {
            match text(headers, header::ORIGIN) {
                Some("null") => {}
                Some(origin) => return self.includes(origin),
                None => return false,
            }
        }
        if headers.contains_key("sec-fetch-site") {
            return text(headers, "sec-fetch-site") == Some("same-origin");
        }
        text(headers, header::REFERER).is_some_and(|referer| self.includes(referer))
    }

    /// The path (and query) of the page of this site `headers` name as the `Referer`.
    pub(super) fn referring_path<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        let referer = text(headers, header::REFERER).filter(|r| self.includes(r))?;
        let after_scheme = referer.find("://")? + 3;
        let path = after_scheme + referer[after_scheme..].find('/')?;
        let path = &referer[path..];
        Some(path.split('#').next().unwrap_or(path))
    }
}

/// An origin's parts, in lowercase, the authority without the scheme's default port.
struct Origin {
    scheme: &'static str,
    authority: String,
}

impl Origin {
    fn serialized(&self) -> String {
        format!("{}://{}", self.scheme, self.authority)
    }
}

/// The origin of an `http` or `https` URL; `None` for anything else.
fn split_origin(url: &str) -> Option<Origin> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" => "http",
        "https" => "https",
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    // A user name could make one host look like another, and no browser sends one here.
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let authority = authority.to_ascii_lowercase();
    Some(Origin {
        scheme,
        authority: without_default_port(scheme, &authority).to_owned(),
    })
}

fn without_default_port<'a>(scheme: &str, authority: &'a str) -> &'a str {
    let port = if scheme == "https" { ":443" } else { ":80" };
    authority.strip_suffix(port).unwrap_or(authority)
}

/// The header `name` as text; `None` when it is absent, repeated or not ASCII.
fn text<N: TryInto<HeaderName>>(headers: &HeaderMap, name: N) -> Option<&str> {
    let name = name.try_into().ok()?;
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    const SITE: &str = "https://blog.example/";

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(*name, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn sent(pairs: &[(&'static str, &str)]) -> bool {
        let headers = headers(pairs);
        SiteOrigins::of(&headers, SITE, false).sent(&headers)
    }

    #[test]
    fn the_origin_must_be_this_site() {
        let host = ("host", "www.blog.example:8080");
        for ok in [
            "https://blog.example",
            "https://BLOG.example:443",
            "http://www.blog.example:8080",
            "https://www.blog.example:8080",
        ] {
            assert!(sent(&[host, ("origin", ok)]), "{ok}");
        }
        for bad in [
            "https://evil.example",
            "http://blog.example",
            "https://blog.example:444",
            "https://blog.example.evil.example",
            "https://www.blog.example",
            "https://blog.example@evil.example",
            "https://evil.example/https://blog.example",
            "file://",
            "blog.example",
            "",
        ] {
            // Nothing else the request says makes up for it.
            let rest = [
                ("sec-fetch-site", "same-origin"),
                ("referer", "https://blog.example/x"),
            ];
            assert!(!sent(&[host, ("origin", bad), rest[0], rest[1]]), "{bad}");
        }
        // Two origins are no origin.
        assert!(!sent(&[
            host,
            ("origin", "https://blog.example"),
            ("origin", "https://evil.example")
        ]));
    }

    #[test]
    fn without_an_origin_the_browsers_own_word_decides_then_the_referer() {
        let referer = ("referer", "https://blog.example/contact");
        for origin in [None, Some(("origin", "null"))] {
            let sent = |more: &[(&'static str, &str)]| {
                let mut all: Vec<_> = origin.into_iter().collect();
                all.extend_from_slice(more);
                sent(&all)
            };
            assert!(sent(&[("sec-fetch-site", "same-origin")]));
            for other in ["same-site", "cross-site", "none", "x"] {
                assert!(!sent(&[("sec-fetch-site", other), referer]), "{other}");
            }
            assert!(sent(&[referer]));
            assert!(!sent(&[("referer", "https://evil.example/blog.example")]));
            assert!(!sent(&[]));
        }
    }

    #[test]
    fn a_forwarded_host_counts_only_from_a_trusted_proxy() {
        let headers = headers(&[
            ("host", "backend:3000"),
            ("x-forwarded-host", "other.example"),
            ("origin", "https://other.example"),
        ]);
        assert!(!SiteOrigins::of(&headers, SITE, false).sent(&headers));
        assert!(SiteOrigins::of(&headers, SITE, true).sent(&headers));
    }

    #[test]
    fn the_referring_path_is_this_sites_only() {
        let path = |referer: &str| {
            let headers = headers(&[("host", "blog.example"), ("referer", referer)]);
            SiteOrigins::of(&headers, "", false)
                .referring_path(&headers)
                .map(str::to_owned)
        };
        assert_eq!(
            path("https://blog.example/a/b?c=1#d").as_deref(),
            Some("/a/b?c=1")
        );
        assert_eq!(path("https://blog.example"), None);
        assert_eq!(path("https://evil.example/a"), None);
    }
}
