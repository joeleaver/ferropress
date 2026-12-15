//! The webhook's SSRF guard (`docs/design/forms.md`, 4.4).
//!
//! A webhook's URL is set by an Administrator, but the request leaves from the server,
//! inside whatever network it sits in. So before anything is sent:
//!
//! - **The URL** ([`check_url`]) must be `https`, or plain `http` to a host the operator
//!   allows ([`WebhookPolicy::http_hosts`]); it may not carry credentials.
//! - **Every address** the host resolves to ([`resolve`]) is checked: one that is
//!   loopback, private, shared (carrier NAT), unique-local, link-local, a cloud metadata
//!   address, or not a unicast address at all refuses the whole request, so a name that
//!   mixes a public address with a private one can't slip through. IPv6 addresses that
//!   carry an IPv4 one (mapped, NAT64, 6to4) are judged by the IPv4 address inside.
//! - **The connection goes to a checked address**, never through a second lookup, so DNS
//!   rebinding (a name that answers a public address to the check and a private one to the
//!   connection) can't swap it. Redirects are never followed, so a receiver can't bounce
//!   the request somewhere else either.
//!
//! An operator with an intranet receiver may allow private targets
//! ([`WebhookPolicy::allow_private`]): loopback, private, shared and unique-local
//! addresses then pass. Link-local addresses, the metadata addresses, and everything that
//! isn't unicast stay refused whatever the policy: nothing legitimate receives a webhook
//! there, and they are where a cloud host keeps its credentials.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use url::{Host, Url};

/// What the operator allows webhooks to reach.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebhookPolicy {
    /// Loopback, private, shared and unique-local targets are allowed
    /// (`--form-webhook-allow-private`).
    pub allow_private: bool,
    /// Hosts plain `http` may be used for (`--form-webhook-http-host`), lower case.
    pub http_hosts: Vec<String>,
}

/// Why a webhook's target was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuardError {
    /// Not a URL a webhook can be sent to.
    #[error("{0}")]
    Url(String),
    /// The host resolves to an address webhooks may not reach.
    #[error("{host} resolves to {addr}, a {why} address, which webhooks may not reach")]
    Blocked {
        host: String,
        addr: IpAddr,
        why: &'static str,
    },
    /// The host could not be resolved (worth trying again later).
    #[error("{host} could not be resolved: {detail}")]
    Resolve { host: String, detail: String },
}

/// A checked target: where to connect, and what to say when there.
#[derive(Debug, Clone)]
pub struct Target {
    pub url: Url,
    /// The host as the URL names it (a name, or an address), for SNI and `Host`.
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// The checked addresses, in the resolver's order.
    pub addrs: Vec<SocketAddr>,
}

/// Check `url` before anything is resolved: what saving a webhook's config checks too.
pub fn check_url(policy: &WebhookPolicy, url: &str) -> Result<Url, GuardError> {
    let parsed = Url::parse(url).map_err(|e| GuardError::Url(format!("not a URL: {e}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(GuardError::Url(
            "a webhook URL can't carry a user name or password".to_owned(),
        ));
    }
    let host = match parsed.host() {
        Some(Host::Domain(d)) => d.to_ascii_lowercase(),
        Some(Host::Ipv4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) => ip.to_string(),
        None => return Err(GuardError::Url("a webhook URL needs a host".to_owned())),
    };
    match parsed.scheme() {
        "https" => {}
        "http"
            if policy
                .http_hosts
                .iter()
                .any(|h| h.eq_ignore_ascii_case(&host)) => {}
        "http" => {
            return Err(GuardError::Url(format!(
                "plain http is allowed only to hosts the operator lists; use https for {host}"
            )));
        }
        other => {
            return Err(GuardError::Url(format!(
                "a webhook URL must be https, not {other}"
            )));
        }
    }
    Ok(parsed)
}

/// Check `url`, resolve its host, and check every address it resolves to.
pub async fn resolve(policy: &WebhookPolicy, url: &str) -> Result<Target, GuardError> {
    let url = check_url(policy, url)?;
    let tls = url.scheme() == "https";
    let port = url
        .port_or_known_default()
        .ok_or_else(|| GuardError::Url("a webhook URL needs a port".to_owned()))?;
    let (host, ips): (String, Vec<IpAddr>) = match url.host() {
        Some(Host::Ipv4(ip)) => (ip.to_string(), vec![IpAddr::V4(ip)]),
        Some(Host::Ipv6(ip)) => (ip.to_string(), vec![IpAddr::V6(ip)]),
        Some(Host::Domain(name)) => {
            let found =
                tokio::net::lookup_host((name, port))
                    .await
                    .map_err(|e| GuardError::Resolve {
                        host: name.to_owned(),
                        detail: e.to_string(),
                    })?;
            let mut ips: Vec<IpAddr> = Vec::new();
            for addr in found {
                if !ips.contains(&addr.ip()) {
                    ips.push(addr.ip());
                }
            }
            (name.to_owned(), ips)
        }
        None => return Err(GuardError::Url("a webhook URL needs a host".to_owned())),
    };
    if ips.is_empty() {
        return Err(GuardError::Resolve {
            host,
            detail: "no addresses".to_owned(),
        });
    }
    for ip in &ips {
        if let Some(why) = refused(*ip, policy.allow_private) {
            return Err(GuardError::Blocked {
                host,
                addr: *ip,
                why,
            });
        }
    }
    Ok(Target {
        addrs: ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect(),
        url,
        host,
        port,
        tls,
    })
}

/// What kind of address `ip` is, for the guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// A public unicast address.
    Public,
    /// Inside a private network: reachable only when the operator allows private targets.
    Private(&'static str),
    /// Never reachable.
    Never(&'static str),
}

/// Why `ip` may not be reached under `allow_private`, or `None` if it may.
pub fn refused(ip: IpAddr, allow_private: bool) -> Option<&'static str> {
    match classify(ip) {
        Class::Public => None,
        Class::Private(_) if allow_private => None,
        Class::Private(why) | Class::Never(why) => Some(why),
    }
}

fn classify(ip: IpAddr) -> Class {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => classify_v6(v6),
    }
}

fn in_v4(ip: Ipv4Addr, net: [u8; 4], len: u32) -> bool {
    let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
    u32::from(ip) & mask == u32::from(Ipv4Addr::from(net)) & mask
}

fn classify_v4(ip: Ipv4Addr) -> Class {
    // Metadata services first: some sit inside ranges an operator may allow.
    if ip == Ipv4Addr::new(169, 254, 169, 254)
        || ip == Ipv4Addr::new(100, 100, 100, 200)
        || ip == Ipv4Addr::new(192, 0, 0, 192)
        || ip == Ipv4Addr::new(168, 63, 129, 16)
    {
        return Class::Never("cloud metadata");
    }
    const NEVER: &[([u8; 4], u32, &str)] = &[
        ([0, 0, 0, 0], 8, "\"this network\""),
        ([169, 254, 0, 0], 16, "link-local"),
        ([192, 0, 0, 0], 24, "protocol-assignment"),
        ([192, 0, 2, 0], 24, "documentation"),
        ([198, 51, 100, 0], 24, "documentation"),
        ([203, 0, 113, 0], 24, "documentation"),
        ([198, 18, 0, 0], 15, "benchmarking"),
        ([192, 88, 99, 0], 24, "6to4 relay"),
        ([224, 0, 0, 0], 4, "multicast"),
        ([240, 0, 0, 0], 4, "reserved"),
    ];
    const PRIVATE: &[([u8; 4], u32, &str)] = &[
        ([127, 0, 0, 0], 8, "loopback"),
        ([10, 0, 0, 0], 8, "private"),
        ([172, 16, 0, 0], 12, "private"),
        ([192, 168, 0, 0], 16, "private"),
        ([100, 64, 0, 0], 10, "shared (carrier NAT)"),
    ];
    for (net, len, why) in NEVER {
        if in_v4(ip, *net, *len) {
            return Class::Never(why);
        }
    }
    for (net, len, why) in PRIVATE {
        if in_v4(ip, *net, *len) {
            return Class::Private(why);
        }
    }
    Class::Public
}

fn classify_v6(ip: Ipv6Addr) -> Class {
    let s = ip.segments();
    let embedded = |hi: u16, lo: u16| Ipv4Addr::from(((hi as u32) << 16) | lo as u32);
    // IPv4 inside IPv6: judged by the IPv4 address. Mapped (::ffff:a.b.c.d) and
    // compatible (::a.b.c.d), NAT64 (64:ff9b::/96) and 6to4 (2002:AABB:CCDD::/48). The
    // local-use NAT64 prefix (64:ff9b:1::/48) puts the IPv4 address wherever its
    // network's prefix length says, which can't be known from here: never reached.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return classify_v4(v4);
    }
    if s[..6] == [0; 6] && !(s[6] == 0 && s[7] <= 1) {
        return classify_v4(embedded(s[6], s[7]));
    }
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0; 4] {
        return classify_v4(embedded(s[6], s[7]));
    }
    if s[0] == 0x64 && s[1] == 0xff9b && s[2] == 1 {
        return Class::Never("local-use NAT64");
    }
    if s[0] == 0x2002 {
        return classify_v4(embedded(s[1], s[2]));
    }
    if ip == Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254) {
        return Class::Never("cloud metadata");
    }
    if ip.is_unspecified() {
        return Class::Never("unspecified");
    }
    if ip.is_loopback() {
        return Class::Private("loopback");
    }
    match s[0] {
        x if x & 0xff00 == 0xff00 => Class::Never("multicast"),
        x if x & 0xffc0 == 0xfe80 => Class::Never("link-local"),
        x if x & 0xffc0 == 0xfec0 => Class::Never("site-local"),
        x if x & 0xfe00 == 0xfc00 => Class::Private("unique-local"),
        0x2001 if s[1] == 0 => Class::Never("Teredo"),
        0x2001 if s[1] == 0xdb8 => Class::Never("documentation"),
        0x0100 if s[1..4] == [0; 3] => Class::Never("discard"),
        _ => Class::Public,
    }
}
