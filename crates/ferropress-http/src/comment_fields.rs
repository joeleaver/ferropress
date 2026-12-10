//! The rules every stored comment's fields obey, whoever writes it: the public comments
//! island (a visitor's form) and the admin's comment create and edit (a moderator, or an
//! import). One set of rules, so a comment that came in through one door can be shown
//! and edited through the other. Messages are client-safe and name the field.

/// Defensive field-length caps.
pub(crate) const MAX_BODY_LEN: usize = 10_000;
pub(crate) const MAX_NAME_LEN: usize = 100;
/// RFC 5321 max email length.
pub(crate) const MAX_EMAIL_LEN: usize = 254;
pub(crate) const MAX_URL_LEN: usize = 2_048;
/// An IPv6 address with a zone is at most 45 characters; leave room, refuse junk.
pub(crate) const MAX_IP_LEN: usize = 64;

/// A required author name: trimmed, non-empty, at most [`MAX_NAME_LEN`] characters, no
/// control characters (a CR/LF in a stored name could inject a mail header downstream).
pub(crate) fn author_name(raw: &str) -> Result<&str, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("`author_name` is required".to_owned());
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(format!("`author_name` exceeds {MAX_NAME_LEN} characters"));
    }
    if has_control(name) {
        return Err("`author_name` contains control characters".to_owned());
    }
    Ok(name)
}

/// A required plain-text body: trimmed, non-empty, at most [`MAX_BODY_LEN`] characters.
pub(crate) fn body(raw: &str) -> Result<&str, String> {
    let body = raw.trim();
    if body.is_empty() {
        return Err("`body` is required".to_owned());
    }
    if body.chars().count() > MAX_BODY_LEN {
        return Err(format!("`body` exceeds {MAX_BODY_LEN} characters"));
    }
    Ok(body)
}

/// An optional email: absent or blank is `None`; otherwise it must look like an email.
pub(crate) fn author_email(raw: Option<&str>) -> Result<Option<&str>, String> {
    match trimmed(raw) {
        Some(email) if email.chars().count() > MAX_EMAIL_LEN || !looks_like_email(email) => {
            Err("`author_email` is not a valid email".to_owned())
        }
        other => Ok(other),
    }
}

/// An optional website: absent or blank is `None`; otherwise an http(s) URL with no
/// whitespace or control characters. The scheme guard is a stored-XSS defense:
/// `author_url` is echoed in public output, so a `javascript:` URL must never be stored.
pub(crate) fn author_url(raw: Option<&str>) -> Result<Option<&str>, String> {
    match trimmed(raw) {
        Some(url)
            if url.chars().count() > MAX_URL_LEN
                || has_control_or_space(url)
                || !(url.starts_with("http://") || url.starts_with("https://")) =>
        {
            Err("`author_url` must be an http(s) URL".to_owned())
        }
        other => Ok(other),
    }
}

/// An optional IP address: absent or blank is `None`; otherwise it must parse as an
/// IPv4 or IPv6 address.
pub(crate) fn author_ip(raw: Option<&str>) -> Result<Option<&str>, String> {
    match trimmed(raw) {
        Some(ip) if ip.len() > MAX_IP_LEN || ip.parse::<std::net::IpAddr>().is_err() => {
            Err("`author_ip` is not an IP address".to_owned())
        }
        other => Ok(other),
    }
}

/// Trim an optional string and drop it if it is empty after trimming.
fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

/// Whether `s` contains any control character (incl. CR/LF).
fn has_control(s: &str) -> bool {
    s.chars().any(char::is_control)
}

/// Whether `s` contains any control character OR whitespace. Used for fields that
/// must be a single unbroken token (email, URL).
fn has_control_or_space(s: &str) -> bool {
    s.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Minimal email sanity check: exactly one `@`, a non-empty local part, a domain
/// that contains a dot and is not dot-bounded, and NO control/whitespace anywhere
/// (so a CR/LF can't smuggle into the stored PII). Deliberately permissive on the
/// structural side — full RFC 5322 validation is neither possible with a simple
/// check nor useful here; the goal is to reject obvious garbage and unsafe bytes,
/// not to guarantee deliverability.
pub(crate) fn looks_like_email(s: &str) -> bool {
    if has_control_or_space(s) {
        return false;
    }
    let mut parts = s.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(local), Some(domain), None) => {
            !local.is_empty()
                && !domain.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_required_bounded_and_single_line() {
        assert_eq!(author_name("  Ann "), Ok("Ann"));
        assert!(author_name("   ").is_err());
        assert!(author_name("a\r\nBcc: x").is_err());
        assert!(author_name(&"x".repeat(MAX_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn optional_fields_drop_blanks_and_refuse_junk() {
        assert_eq!(author_email(Some("  ")), Ok(None));
        assert_eq!(author_email(Some("a@b.co")), Ok(Some("a@b.co")));
        assert!(author_email(Some("not an email")).is_err());
        assert_eq!(author_url(None), Ok(None));
        assert!(author_url(Some("javascript:alert(1)")).is_err());
        assert_eq!(author_url(Some("https://x.y")), Ok(Some("https://x.y")));
        assert_eq!(author_ip(Some("::1")), Ok(Some("::1")));
        assert_eq!(author_ip(Some("10.0.0.1")), Ok(Some("10.0.0.1")));
        assert!(author_ip(Some("10.0.0")).is_err());
    }

    #[test]
    fn bodies_are_required_and_bounded() {
        assert_eq!(body(" hi "), Ok("hi"));
        assert!(body("").is_err());
        assert!(body(&"x".repeat(MAX_BODY_LEN + 1)).is_err());
    }
}
