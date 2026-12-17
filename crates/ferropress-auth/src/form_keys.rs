//! What form intake signs and hashes (`docs/design/forms.md`, 2.3), each under a key
//! derived from the server secret for that purpose alone ([`SigningKey::for_purpose`]):
//!
//! - the **time-to-submit ticket** the forms script fetches when a page with a form loads
//!   and posts with the form: when it was issued, and a MAC over the form's uuid and that
//!   time. It is a signal, not a wall: it says how long the visitor had the form, and
//!   nothing is stored for it, so one may be used again until it expires;
//! - the **client hash** the rate limiter keys on: an address is hashed as soon as it is
//!   read, so no address is kept even in memory.

use std::net::{IpAddr, Ipv6Addr};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::SigningKey;

type HmacSha256 = Hmac<Sha256>;

/// The purpose tickets are signed for.
const TICKET_PURPOSE: &str = "form-ticket";
/// The purpose client addresses are hashed for.
const CLIENT_PURPOSE: &str = "form-client";

/// How old a ticket may be: 24 hours.
pub const TICKET_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// The longest a ticket may be, in bytes (the form size budget counts it).
pub const TICKET_MAX: usize = 256;

/// What is wrong with a ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TicketError {
    /// Not a ticket this server made for this form.
    #[error("not a ticket for this form")]
    Invalid,
    /// Issued less than the form's `min_seconds` ago.
    #[error("the ticket is too new")]
    Early,
    /// Issued more than [`TICKET_TTL_MS`] ago.
    #[error("the ticket has expired")]
    Expired,
}

/// A ticket for form `form_uuid`, issued at `now_ms` (epoch milliseconds).
pub fn mint_ticket(key: &SigningKey, form_uuid: &str, now_ms: i64) -> String {
    let mac = ticket_mac(key, form_uuid, now_ms).finalize().into_bytes();
    format!("{now_ms}.{}", URL_SAFE_NO_PAD.encode(mac))
}

/// Check `ticket` for form `form_uuid` at `now_ms`, when the form asks for at least
/// `min_ms` between opening and sending it. The MAC is checked first, in constant time.
pub fn check_ticket(
    key: &SigningKey,
    form_uuid: &str,
    ticket: &str,
    now_ms: i64,
    min_ms: i64,
) -> Result<(), TicketError> {
    if ticket.len() > TICKET_MAX {
        return Err(TicketError::Invalid);
    }
    let (issued, mac) = ticket.split_once('.').ok_or(TicketError::Invalid)?;
    let issued: i64 = issued.parse().map_err(|_| TicketError::Invalid)?;
    let mac = URL_SAFE_NO_PAD
        .decode(mac)
        .map_err(|_| TicketError::Invalid)?;
    ticket_mac(key, form_uuid, issued)
        .verify_slice(&mac)
        .map_err(|_| TicketError::Invalid)?;
    let age = now_ms.saturating_sub(issued);
    if age < min_ms {
        Err(TicketError::Early)
    } else if age > TICKET_TTL_MS {
        Err(TicketError::Expired)
    } else {
        Ok(())
    }
}

fn ticket_mac(key: &SigningKey, form_uuid: &str, issued_ms: i64) -> HmacSha256 {
    let mut mac = keyed(key, TICKET_PURPOSE);
    // The time comes first: it holds no `.`, so no other uuid and time read the same.
    mac.update(format!("{issued_ms}.{form_uuid}").as_bytes());
    mac
}

/// A client as the rate limiter knows it: the first 128 bits of a keyed hash of its
/// address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientHash([u8; 16]);

/// Hash `ip`. An IPv6 address counts by its /64, the smallest block one customer gets
/// (hashing it whole would give one visitor 2^64 identities); an IPv4 address written as
/// IPv6 is the IPv4 address.
pub fn client_hash(key: &SigningKey, ip: IpAddr) -> ClientHash {
    let counted = match ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
    };
    let mut mac = keyed(key, CLIENT_PURPOSE);
    mac.update(counted.to_string().as_bytes());
    let full = mac.finalize().into_bytes();
    let mut short = [0; 16];
    short.copy_from_slice(&full[..16]);
    ClientHash(short)
}

fn keyed(key: &SigningKey, purpose: &str) -> HmacSha256 {
    HmacSha256::new_from_slice(key.for_purpose(purpose).bytes())
        .expect("HMAC accepts a 32-byte key")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORM: &str = "0193a4b2-0000-7000-8000-000000000001";
    const OTHER: &str = "0193a4b2-0000-7000-8000-000000000002";

    fn key() -> SigningKey {
        SigningKey::derive_from_secret("test-secret")
    }

    #[test]
    fn a_ticket_is_good_from_the_minimum_to_a_day() {
        let ticket = mint_ticket(&key(), FORM, 1_000);
        assert!(ticket.len() <= TICKET_MAX);
        let check = |now| check_ticket(&key(), FORM, &ticket, now, 3_000);
        assert_eq!(check(3_999), Err(TicketError::Early));
        assert_eq!(check(4_000), Ok(()));
        assert_eq!(check(1_000 + TICKET_TTL_MS), Ok(()));
        assert_eq!(check(1_001 + TICKET_TTL_MS), Err(TicketError::Expired));
        // From a clock ahead of this one.
        assert_eq!(check(0), Err(TicketError::Early));
    }

    #[test]
    fn a_ticket_is_for_one_form_one_time_and_one_server() {
        let ticket = mint_ticket(&key(), FORM, 1_000);
        let bad = |key: &SigningKey, form: &str, ticket: &str| {
            assert_eq!(
                check_ticket(key, form, ticket, 10_000, 0),
                Err(TicketError::Invalid),
                "{form} {ticket}"
            );
        };
        bad(&key(), OTHER, &ticket);
        bad(&SigningKey::derive_from_secret("another"), FORM, &ticket);
        // The time moved back, under the same MAC.
        bad(&key(), FORM, &ticket.replacen("1000", "999", 1));
        for junk in ["", ".", "1000", "1000.", "x.y", &"1".repeat(300)] {
            bad(&key(), FORM, junk);
        }
    }

    #[test]
    fn clients_are_told_apart_by_ipv4_address_and_ipv6_block() {
        let hash = |ip: &str| client_hash(&key(), ip.parse().unwrap());
        assert_eq!(hash("192.0.2.1"), hash("192.0.2.1"));
        assert_ne!(hash("192.0.2.1"), hash("192.0.2.2"));
        assert_eq!(hash("::ffff:192.0.2.1"), hash("192.0.2.1"));
        assert_eq!(hash("2001:db8:1:2::1"), hash("2001:db8:1:2:ffff::9"));
        assert_ne!(hash("2001:db8:1:2::1"), hash("2001:db8:1:3::1"));
        // Keyed: another server's hash of the same address is another hash.
        assert_ne!(
            client_hash(
                &SigningKey::derive_from_secret("another"),
                "192.0.2.1".parse().unwrap()
            ),
            hash("192.0.2.1")
        );
    }
}
