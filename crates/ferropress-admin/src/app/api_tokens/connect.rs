//! "Connect Claude to your site": the setup a site owner copies into Claude, built from
//! this site's address and (right after a token is made) the new token. Pure, so it
//! tests off the browser; the markup is in [`super::connect_view`].
//!
//! Three ways in, checked against the current docs on 2026-12-09:
//! - **Claude's own custom connector** (claude.ai, the desktop app and the phone app share
//!   it): Customize › Connectors › Add custom connector, sign-in method "API key", sent as
//!   `Authorization: Bearer`. Claude dials the site from Anthropic's servers, so it works
//!   only for a public `https://` address on the standard port ([`reach`]).
//! - **Claude Desktop's config file**, through the `mcp-remote` bridge (needs Node.js). The
//!   token sits in an env var and the header arg has no space, as mcp-remote's README
//!   advises for Claude Desktop on Windows, which mangles spaces inside `args`;
//!   `--no-oauth` keeps a refused token from opening a browser sign-in.
//! - **Claude Code**: `claude mcp add --transport http`, at user scope so every folder
//!   sees it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// What stands in for the token when it is no longer on screen.
pub(super) const TOKEN_PLACEHOLDER: &str = "PASTE_YOUR_TOKEN_HERE";

/// The env var the Desktop config passes the `Authorization` value through.
const AUTH_ENV: &str = "FERROPRESS_AUTH";

/// The MCP endpoint of the site at `origin` (`https://blog.example.com` →
/// `https://blog.example.com/mcp`).
pub(super) fn mcp_url(origin: &str) -> String {
    format!("{}/mcp", origin.trim().trim_end_matches('/'))
}

/// The name the site goes by in Claude's config: its host (and port), lower-case, with
/// every run of other characters turned into one `-` (`blog-example-com`). Claude Code
/// takes only letters, digits, `-` and `_` in a server name.
pub(super) fn server_name(origin: &str) -> String {
    let rest = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or_default();
    let mut name = String::new();
    for c in authority.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        "ferropress".to_owned()
    } else {
        name.to_owned()
    }
}

/// Why Claude's custom connector can't reach the site at this address.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Unreachable {
    /// `http://`: the connector needs `https://`.
    NotHttps,
    /// A port other than the standard one.
    Port,
    /// A name or address only this computer or network knows (`localhost`, `10.0.0.5`,
    /// `nas.local`).
    Private,
}

/// Whether Claude's custom connector, which dials from Anthropic's servers, can reach the
/// site at `origin`. `Ok` means only that nothing in the address rules it out.
pub(super) fn reach(origin: &str) -> Result<(), Unreachable> {
    let origin = origin.trim();
    let Some((scheme, rest)) = origin.split_once("://") else {
        return Err(Unreachable::Private);
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let (host, port) = split_host_port(authority);
    if is_private_host(host) {
        return Err(Unreachable::Private);
    }
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(Unreachable::NotHttps);
    }
    match port {
        None | Some("443") => Ok(()),
        Some(_) => Err(Unreachable::Port),
    }
}

/// An authority's host and port (`[::1]:8080` → `[::1]`, `8080`).
fn split_host_port(authority: &str) -> (&str, Option<&str>) {
    if authority.starts_with('[') {
        return match authority.split_once(']') {
            Some((host, rest)) => (
                host.trim_start_matches('['),
                rest.strip_prefix(':').filter(|p| !p.is_empty()),
            ),
            None => (authority, None),
        };
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port).filter(|p| !p.is_empty())),
        None => (authority, None),
    }
}

/// Whether `host` names only this machine or a private network.
fn is_private_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || (!host.contains('.') && host.parse::<IpAddr>().is_err()) {
        // `localhost`, `nas`: a bare name resolves only on a local network.
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => private_v4(ip),
        Ok(IpAddr::V6(ip)) => private_v6(ip),
        Err(_) => [
            ".localhost",
            ".local",
            ".internal",
            ".lan",
            ".home.arpa",
            ".test",
        ]
        .iter()
        .any(|suffix| host.ends_with(suffix)),
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        // Carrier-grade NAT, which Tailscale addresses also use.
        || a == 100 && (64..128).contains(&b)
}

fn private_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || first & 0xfe00 == 0xfc00 // unique local
        || first & 0xffc0 == 0xfe80 // link local
        || ip.to_ipv4_mapped().is_some_and(private_v4)
}

/// A JSON string literal for `s`, escaped.
fn json_str(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

/// The `claude_desktop_config.json` that connects Claude Desktop to the site at `url` as
/// `name`, sending `token`. Every value is JSON-escaped.
pub(super) fn desktop_config(name: &str, url: &str, token: &str) -> String {
    let args = [
        "-y",
        "mcp-remote",
        url,
        "--header",
        &format!("Authorization:${{{AUTH_ENV}}}"),
        "--no-oauth",
    ]
    .iter()
    .map(|a| format!("        {}", json_str(a)))
    .collect::<Vec<_>>()
    .join(",\n");
    // Laid out as Claude Desktop's own docs show it, one arg a line, so a narrow box
    // never wraps an arg in two.
    format!(
        "{{\n  \"mcpServers\": {{\n    {name}: {{\n      \"command\": \"npx\",\n      \
         \"args\": [\n{args}\n      ],\n      \"env\": {{\n        {env}: {auth}\n      }}\n    }}\n  }}\n}}",
        name = json_str(name),
        env = json_str(AUTH_ENV),
        auth = json_str(&format!("Bearer {token}")),
    )
}

/// Whether `s` can sit inside double quotes on any shell a site owner might use (bash,
/// zsh, PowerShell, cmd) and come through as itself.
fn shell_safe(s: &str) -> bool {
    s.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-' | '_' | '[' | ']' | ' ')
    })
}

/// The Claude Code command that adds the site at `url` as `name`, sending `token`; `None`
/// if a value holds a character some shell would read as its own. A site address and a
/// token never do (an origin is a scheme, host and port; a token is `fpat_` and
/// URL-safe base64), so `None` means something is wrong, not something to quote harder.
pub(super) fn claude_code_command(name: &str, url: &str, token: &str) -> Option<String> {
    (shell_safe(name) && shell_safe(url) && shell_safe(token) && !name.contains(' ')).then(|| {
        format!(
            "claude mcp add --transport http --scope user {name} \"{url}\" \
                 --header \"Authorization: Bearer {token}\""
        )
    })
}

/// Things to try asking Claude once it is connected (each one a tool the site serves).
pub(super) const EXAMPLE_ASKS: [&str; 4] = [
    "List my drafts",
    "Draft a post about \u{2026}",
    "Fix the typos in my latest post",
    "Show me comments waiting for approval",
];

/// What the connector tab says when the address rules it out.
pub(super) fn unreachable_note(why: Unreachable, origin: &str) -> String {
    let what = match why {
        Unreachable::NotHttps => "an https:// address",
        Unreachable::Port => "the standard https port (no :port in the address)",
        Unreachable::Private => "a public address on the internet",
    };
    format!(
        "Claude\u{2019}s connector reaches your site from Anthropic\u{2019}s servers, so it \
         needs {what}. This admin is open at {origin}. Use Claude Desktop\u{2019}s config \
         file or Claude Code instead; they connect from this computer."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_endpoint_and_the_name_come_from_the_address() {
        assert_eq!(
            mcp_url("https://blog.example.com"),
            "https://blog.example.com/mcp"
        );
        assert_eq!(
            mcp_url("https://blog.example.com/"),
            "https://blog.example.com/mcp"
        );
        assert_eq!(server_name("https://Blog.Example.com"), "blog-example-com");
        assert_eq!(server_name("http://localhost:8080"), "localhost-8080");
        assert_eq!(server_name("http://[::1]:8080"), "1-8080");
        assert_eq!(server_name("https://"), "ferropress");
    }

    #[test]
    fn only_a_public_https_address_on_the_standard_port_is_reachable() {
        assert_eq!(reach("https://blog.example.com"), Ok(()));
        assert_eq!(reach("https://blog.example.com:443"), Ok(()));
        assert_eq!(reach("https://93.184.216.34"), Ok(()));
        assert_eq!(reach("http://blog.example.com"), Err(Unreachable::NotHttps));
        assert_eq!(
            reach("https://blog.example.com:8443"),
            Err(Unreachable::Port)
        );
        for private in [
            "http://localhost:8080",
            "https://localhost",
            "https://admin.localhost",
            "https://nas.local",
            "https://nas",
            "https://10.0.0.5",
            "https://192.168.1.20",
            "https://172.20.0.2",
            "https://100.101.2.3",
            "https://127.0.0.1",
            "https://[::1]",
            "https://[fd12::1]:8443",
            "https://[::ffff:192.168.1.2]",
        ] {
            assert_eq!(reach(private), Err(Unreachable::Private), "{private}");
        }
        assert_eq!(reach("https://[2606:4700::1111]"), Ok(()));
    }

    #[test]
    fn the_desktop_config_is_valid_json_with_the_token_in_the_env() {
        let config = desktop_config(
            "blog-example-com",
            "https://blog.example.com/mcp",
            "fpat_abc-_9",
        );
        let v: serde_json::Value = serde_json::from_str(&config).expect("valid JSON");
        let server = &v["mcpServers"]["blog-example-com"];
        assert_eq!(server["command"], "npx");
        assert_eq!(
            server["args"],
            serde_json::json!([
                "-y",
                "mcp-remote",
                "https://blog.example.com/mcp",
                "--header",
                "Authorization:${FERROPRESS_AUTH}",
                "--no-oauth"
            ])
        );
        assert_eq!(server["env"]["FERROPRESS_AUTH"], "Bearer fpat_abc-_9");
        assert!(
            config.contains("\n        \"--header\",\n"),
            "one arg a line"
        );
        // No arg holds a space (Claude Desktop on Windows splits them).
        for arg in server["args"].as_array().unwrap() {
            let arg = arg.as_str().unwrap();
            assert!(!arg.contains(' '), "{arg}");
            assert!(
                !arg.contains("fpat_"),
                "the token is in the env, never in args"
            );
        }
    }

    #[test]
    fn the_desktop_config_escapes_what_it_is_given() {
        let token = "fp\"at\\x\n</script>";
        let name = "we\"ird";
        let config = desktop_config(name, "https://x.example/mcp", token);
        let v: serde_json::Value = serde_json::from_str(&config).expect("still valid JSON");
        assert_eq!(
            v["mcpServers"][name]["env"]["FERROPRESS_AUTH"],
            format!("Bearer {token}")
        );
    }

    #[test]
    fn the_claude_code_command_adds_the_site_for_every_folder() {
        assert_eq!(
            claude_code_command(
                "blog-example-com",
                "https://blog.example.com/mcp",
                "fpat_ab-_9"
            )
            .as_deref(),
            Some(
                "claude mcp add --transport http --scope user blog-example-com \
                 \"https://blog.example.com/mcp\" --header \"Authorization: Bearer fpat_ab-_9\""
            )
        );
        assert!(
            claude_code_command("x", "http://[::1]:8080/mcp", TOKEN_PLACEHOLDER).is_some(),
            "brackets are quoted, so zsh doesn't glob them"
        );
        for bad in [
            "fpat_$(rm)",
            "fpat_\"x",
            "fpat_`x`",
            "fpat_!x",
            "fpat_%PATH%",
        ] {
            assert_eq!(
                claude_code_command("x", "https://x.example/mcp", bad),
                None,
                "{bad}"
            );
        }
        assert_eq!(
            claude_code_command("a b", "https://x.example/mcp", "t"),
            None
        );
    }

    #[test]
    fn the_note_says_why_and_offers_the_other_ways() {
        let note = unreachable_note(Unreachable::Private, "http://localhost:8080");
        assert!(note.contains("public address"));
        assert!(note.contains("http://localhost:8080"));
        assert!(note.contains("Claude Code"));
        assert!(
            unreachable_note(Unreachable::Port, "https://x:8443").contains("standard https port")
        );
        assert!(unreachable_note(Unreachable::NotHttps, "http://x.example").contains("https://"));
    }
}
