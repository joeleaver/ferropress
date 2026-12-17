//! Who sent a request, as far as the rate limiter cares: the address of the socket's other
//! end, or, when that is a proxy the operator trusts (`--trusted-proxy`), the address the
//! proxy says it answers for.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::str::FromStr;

use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap};
use ipnet::IpNet;

/// A proxy in front of the server whose `X-Forwarded-For` and `X-Forwarded-Host` are
/// believed: an address, or a block of them (`10.0.0.0/8`). Anyone else can write those
/// headers too, so from anyone else they mean nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedProxy(IpNet);

impl FromStr for TrustedProxy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        s.parse::<IpNet>()
            .or_else(|_| s.parse::<IpAddr>().map(IpNet::from))
            .map(Self)
            .map_err(|_| format!("`{s}` is not an IP address or a CIDR block like 10.0.0.0/8"))
    }
}

/// The address at the other end of the request's socket. The server always knows it
/// (`serve_listener`); a request fed to the router without a socket counts as from 0.0.0.0,
/// so all of them share one allowance.
pub(super) fn peer(extensions: &Extensions) -> IpAddr {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |ConnectInfo(addr)| {
            addr.ip().to_canonical()
        })
}

/// Whether `ip` is one of `proxies`.
pub(super) fn is_trusted(proxies: &[TrustedProxy], ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    proxies.iter().any(|TrustedProxy(net)| net.contains(&ip))
}

/// The client's address: `peer`, unless it is a trusted proxy. Then `X-Forwarded-For` is
/// read from its right end, where each proxy adds the address it was called from, past
/// every trusted proxy to the first address that isn't one. What is left of that was
/// written by the client and is never read.
pub(super) fn client_ip(peer: IpAddr, headers: &HeaderMap, proxies: &[TrustedProxy]) -> IpAddr {
    let mut client = peer;
    let hops: Vec<&str> = headers
        .get_all("x-forwarded-for")
        .iter()
        // One unreadable line and what came before it can't be told apart: an empty entry
        // stops the walk there.
        .flat_map(|v| v.to_str().unwrap_or("").split(','))
        .collect();
    for hop in hops.into_iter().rev() {
        if !is_trusted(proxies, client) {
            break;
        }
        match address(hop.trim()) {
            Some(ip) => client = ip,
            None => break,
        }
    }
    client
}

/// One `X-Forwarded-For` entry: an address, which some proxies write with a port.
fn address(hop: &str) -> Option<IpAddr> {
    hop.parse::<IpAddr>()
        .or_else(|_| hop.parse::<SocketAddr>().map(|s| s.ip()))
        .or_else(|_| hop.trim_matches(['[', ']']).parse())
        .ok()
        .map(|ip: IpAddr| ip.to_canonical())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn proxies(list: &[&str]) -> Vec<TrustedProxy> {
        list.iter().map(|s| s.parse().unwrap()).collect()
    }

    fn client(peer: &str, forwarded: &[&str], trusted: &[&str]) -> String {
        let mut headers = HeaderMap::new();
        for line in forwarded {
            headers.append("x-forwarded-for", HeaderValue::from_str(line).unwrap());
        }
        client_ip(peer.parse().unwrap(), &headers, &proxies(trusted)).to_string()
    }

    #[test]
    fn a_forwarded_address_counts_only_from_a_trusted_proxy() {
        assert_eq!(client("192.0.2.1", &["198.51.100.7"], &[]), "192.0.2.1");
        assert_eq!(
            client("192.0.2.1", &["198.51.100.7"], &["10.0.0.0/8"]),
            "192.0.2.1"
        );
        assert_eq!(
            client("10.1.2.3", &["198.51.100.7"], &["10.0.0.0/8"]),
            "198.51.100.7"
        );
        assert_eq!(client("10.1.2.3", &[], &["10.0.0.0/8"]), "10.1.2.3");
    }

    #[test]
    fn what_the_client_wrote_itself_is_never_believed() {
        let trusted = ["10.0.0.0/8", "203.0.113.5"];
        // The client sent "1.1.1.1"; the proxies added what they saw.
        assert_eq!(
            client(
                "10.1.2.3",
                &["1.1.1.1, 198.51.100.7, 203.0.113.5"],
                &trusted
            ),
            "198.51.100.7"
        );
        // The same over two header lines.
        assert_eq!(
            client("10.1.2.3", &["1.1.1.1", "198.51.100.7"], &trusted),
            "198.51.100.7"
        );
        // Nonsense stops the walk at the last hop known.
        assert_eq!(
            client("10.1.2.3", &["1.1.1.1, nonsense"], &trusted),
            "10.1.2.3"
        );
        assert_eq!(
            client("10.1.2.3", &["1.1.1.1, , 203.0.113.5"], &trusted),
            "203.0.113.5"
        );
    }

    #[test]
    fn addresses_are_read_in_every_form_proxies_write() {
        for (hop, ip) in [
            ("198.51.100.7:4711", "198.51.100.7"),
            ("2001:db8::1", "2001:db8::1"),
            ("[2001:db8::1]", "2001:db8::1"),
            ("[2001:db8::1]:4711", "2001:db8::1"),
            ("::ffff:198.51.100.7", "198.51.100.7"),
        ] {
            assert_eq!(client("10.0.0.1", &[hop], &["10.0.0.1"]), ip, "{hop}");
        }
        // A dual-stack socket reports an IPv4 proxy as IPv6.
        assert_eq!(
            client("::ffff:10.0.0.1", &["198.51.100.7"], &["10.0.0.1"]),
            "198.51.100.7"
        );
    }

    #[test]
    fn a_trusted_proxy_is_an_address_or_a_block() {
        for ok in ["10.0.0.0/8", "127.0.0.1", "::1", " fd00::/8 "] {
            assert!(ok.parse::<TrustedProxy>().is_ok(), "{ok}");
        }
        for bad in ["", "proxy.example", "10.0.0.0/33", "10.0.0"] {
            assert!(bad.parse::<TrustedProxy>().is_err(), "{bad}");
        }
    }
}
