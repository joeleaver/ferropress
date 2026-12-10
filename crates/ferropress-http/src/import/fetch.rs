//! Downloading an attachment's file from the old site, for a server that fetches on
//! behalf of whoever started the import (`docs/import.md`, *Media downloads*).
//!
//! The URL comes from the export, which is the importing user's input, so a download
//! must not reach what the server can reach and they cannot: its own loopback, the
//! cloud metadata service at `169.254.169.254`, the private network behind it. Every
//! connection's addresses are resolved here and checked before it is made (a host
//! with any non-public address is refused, so a name that answers both cannot be
//! raced), and that holds for each redirect hop too, since every hop resolves through
//! the same check. An address written into the URL goes through it as well. No proxy
//! from the environment is used (it would do the resolving instead). Each download is
//! bounded in size, redirects and time.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use super::MediaSource;

/// How long a connection may take to open.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long one file's download may take, all told (the redirects included).
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// The most redirects one download follows.
pub const MAX_REDIRECTS: u32 = 5;

/// Which hosts a download may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostPolicy {
    /// Only hosts whose every address is public ([`is_public`]). What a server
    /// importing for a web or MCP user always uses.
    PublicOnly,
    /// Any host: for the command line, run by the server's operator, when the old
    /// site is on a private network (`--allow-private-hosts`).
    Any,
    /// Only these addresses: the tests' local servers.
    #[cfg(test)]
    Only(Vec<IpAddr>),
}

impl HostPolicy {
    fn allows(&self, ip: IpAddr) -> bool {
        match self {
            HostPolicy::PublicOnly => is_public(ip),
            HostPolicy::Any => true,
            #[cfg(test)]
            HostPolicy::Only(ips) => ips.contains(&ip),
        }
    }
}

/// Media from the attachments' URLs, under `policy`.
#[derive(Debug, Clone)]
pub struct WebFetch {
    pub policy: HostPolicy,
}

impl MediaSource for WebFetch {
    async fn fetch(&self, _file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        let url = url.to_owned();
        let policy = self.policy.clone();
        tokio::task::spawn_blocking(move || download(&url, limit, policy))
            .await
            .map_err(|e| e.to_string())?
    }
}

/// The resolver every connection of a download goes through: the system's, then the
/// policy over every address it answered.
#[derive(Debug)]
struct Guarded(HostPolicy);

impl Resolver for Guarded {
    fn resolve(
        &self,
        uri: &Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addrs = DefaultResolver::default().resolve(uri, config, timeout)?;
        if let Some(refused) = addrs.iter().find(|a| !self.0.allows(a.ip())) {
            let host = uri.host().unwrap_or_default();
            let ip = refused.ip().to_string();
            // An address given as an IP needs no "is at".
            let what = if host.trim_matches(['[', ']']) == ip {
                ip
            } else {
                format!("{host} is at {ip}, which")
            };
            return Err(ureq::Error::Other(
                format!("{what} is not a public address; the import does not fetch from it").into(),
            ));
        }
        Ok(addrs)
    }
}

/// A failed request in words: the refusal itself for one [`Guarded`] made, rather
/// than ureq's `other: …` wrapping of it.
fn describe(e: ureq::Error) -> String {
    match e {
        ureq::Error::Other(inner) => inner.to_string(),
        e => e.to_string(),
    }
}

/// GET `url` (HTTP or HTTPS only) under `policy`: at most `limit` bytes,
/// [`MAX_REDIRECTS`] redirects and [`DOWNLOAD_TIMEOUT`].
pub fn download(url: &str, limit: usize, policy: HostPolicy) -> Result<Vec<u8>, String> {
    download_within(url, limit, policy, DOWNLOAD_TIMEOUT)
}

fn download_within(
    url: &str,
    limit: usize,
    policy: HostPolicy,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let scheme = url.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err(format!("{url:?} is not an http(s) URL"));
    }
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(MAX_REDIRECTS)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(timeout))
        .user_agent("Ferropress-importer")
        .build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Guarded(policy));
    let response = agent
        .get(url)
        .call()
        .map_err(|e| format!("fetching {url}: {}", describe(e)))?;
    let declared = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    if declared.is_some_and(|n| n > limit as u64) {
        return Err(format!(
            "fetching {url}: larger than {} MiB",
            limit / (1024 * 1024)
        ));
    }
    let reader = response.into_body().into_reader();
    read_limited(reader, limit).map_err(|e| format!("fetching {url}: {e}"))
}

/// All of `reader`, refused past `limit` bytes.
pub fn read_limited(reader: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(format!("larger than {} MiB", limit / (1024 * 1024)));
    }
    Ok(bytes)
}

/// Whether `ip` is a public internet address: not loopback, private, shared (CGNAT),
/// link-local (the cloud metadata service), multicast, reserved, documentation or
/// benchmarking space, nor an IPv6 address outside global unicast or one that
/// embeds a non-public IPv4 address (mapped, 6to4).
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => public_v4(v4),
            None => public_v6(v6),
        },
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let special = a == 0 // "this network"
        || a == 10 // private
        || (a == 100 && (64..128).contains(&b)) // shared address space (CGNAT)
        || a == 127 // loopback
        || (a == 169 && b == 254) // link-local, the cloud metadata service
        || (a == 172 && (16..32).contains(&b)) // private
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 192 && b == 0 && c == 2) // documentation
        || (a == 192 && b == 88 && c == 99) // 6to4 relay anycast
        || (a == 192 && b == 168) // private
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || (a == 198 && b == 51 && c == 100) // documentation
        || (a == 203 && b == 0 && c == 113) // documentation
        || a >= 224; // multicast, reserved, broadcast
    !special
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Only global unicast (2000::/3) is public: that leaves out the unspecified and
    // loopback addresses, unique-local (fc00::/7), link-local (fe80::/10),
    // multicast (ff00::/8), NAT64 (64:ff9b::/96) and the rest.
    if s[0] & 0xe000 != 0x2000 {
        return false;
    }
    // IETF protocol assignments (2001::/23, Teredo among them) and documentation
    // (2001:db8::/32, 3fff::/20).
    if (s[0] == 0x2001 && (s[1] < 0x0200 || s[1] == 0x0db8)) || (s[0] == 0x3fff && s[1] < 0x1000) {
        return false;
    }
    // 6to4 (2002::/16) reaches the IPv4 address it embeds.
    if s[0] == 0x2002 {
        let [a, b] = s[1].to_be_bytes();
        let [c, d] = s[2].to_be_bytes();
        return public_v4(Ipv4Addr::new(a, b, c, d));
    }
    true
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
