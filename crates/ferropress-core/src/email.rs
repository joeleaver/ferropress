//! The one check of an address a visitor typed: a comment's author and a form's `email`
//! field share it, so the two can't disagree on what an email address is.

/// Whether `s` looks like an email address: exactly one `@`, a non-empty local part, a
/// domain that contains a dot and is not dot-bounded, and no control character or
/// whitespace anywhere (so a CR/LF can't smuggle into the stored address). Deliberately
/// permissive on the structural side: full RFC 5322 validation is neither possible with a
/// simple check nor useful here. The goal is to refuse obvious garbage and unsafe bytes,
/// not to guarantee deliverability.
pub fn looks_like_email(s: &str) -> bool {
    if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let mut parts = s.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(local), Some(domain), None) => {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::looks_like_email;

    #[test]
    fn plausible_addresses_pass_and_garbage_does_not() {
        for ok in ["a@b.co", "first.last+tag@mail.example.org", "é@exämple.org"] {
            assert!(looks_like_email(ok), "{ok}");
        }
        for bad in [
            "",
            "a",
            "@b.co",
            "a@",
            "a@b",
            "a@.co",
            "a@b.",
            "a@b@c.co",
            "a b@c.co",
            "a@b.co\r\nBcc: x@y.zz",
        ] {
            assert!(!looks_like_email(bad), "{bad:?}");
        }
    }
}
