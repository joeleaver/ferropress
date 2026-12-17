//! What a rendered form posts and where (`docs/design/forms.md`, 2.1): the endpoint, the
//! enhancer script's path, and the reserved `fp_*` keys a form posts besides its fields.
//! The renderer writes them and intake reads them, so both take them from here.

/// The path every form posts to is this prefix followed by the form's uuid.
pub const FORM_ENDPOINT_PREFIX: &str = "/_fp/forms/";

/// Where core serves the forms enhancer, the small script that submits a form with `fetch`
/// and shows the answer in place (`docs/design/forms.md`, 2.6).
pub const FORMS_SCRIPT_PATH: &str = "/_fp/forms.js";

/// The key holding the path of the page the form was on.
pub const FROM_KEY: &str = "fp_from";
/// The longest `fp_from` is written or read, in bytes (a longer path is not written).
pub const FROM_MAX: usize = 2_048;
/// The key holding the definition version the page was rendered with.
pub const VERSION_KEY: &str = "fp_v";
/// The prefix of a form's honeypot key ([`honeypot_name`]).
pub const HONEYPOT_PREFIX: &str = "fp_hp_";
/// The honeypot input's `maxlength`, which the size budget assumes (`FORM_RESERVED_MAX`).
pub const HONEYPOT_MAX_LEN: u32 = 1_000;
/// The key the enhancer posts the time-to-submit ticket under.
pub const TICKET_KEY: &str = "fp_ticket";

/// The URL form `uuid` posts to.
pub fn form_endpoint(uuid: &str) -> String {
    format!("{FORM_ENDPOINT_PREFIX}{uuid}")
}

/// The name of form `uuid`'s honeypot input: [`HONEYPOT_PREFIX`] and eight hex digits
/// derived from the uuid, so every form has its own and a bot can't special-case one global
/// name. Not a secret: the name is in the page.
pub fn honeypot_name(uuid: &str) -> String {
    // FNV-1a, 64-bit: stable across builds and platforms, which the name must be (a page
    // rendered by one release is posted to the next).
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in uuid.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{HONEYPOT_PREFIX}{:08x}", hash >> 32)
}

/// `path` if it may be posted as `fp_from`: a path on this site (it starts with a single
/// `/`, not `//` or `/\`, which browsers read as another host), with no whitespace or
/// control characters, at most [`FROM_MAX`] bytes. Anything else is dropped, by the renderer
/// (which then writes no `fp_from`) and by intake alike. `fp_from` is context for the result
/// page's back link and the submission's source, never a security decision.
pub fn safe_from_path(path: &str) -> Option<&str> {
    let rest = path.strip_prefix('/')?;
    if rest.starts_with('/') || rest.starts_with('\\') || path.len() > FROM_MAX {
        return None;
    }
    if path.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honeypot_names_are_per_form_and_stable() {
        let a = honeypot_name("0193a4b2-0000-7000-8000-000000000001");
        let b = honeypot_name("0193a4b2-0000-7000-8000-000000000002");
        assert_ne!(a, b);
        assert!(a.starts_with(HONEYPOT_PREFIX));
        assert_eq!(a.len(), HONEYPOT_PREFIX.len() + 8);
        // Pinned: a page rendered by one release is posted to the next, which must derive
        // the same name.
        assert_eq!(honeypot_name("abc"), "fp_hp_e71fa219");
    }

    #[test]
    fn only_a_path_on_this_site_is_a_from_path() {
        for ok in ["/", "/about", "/caf%C3%A9/x?y=1"] {
            assert_eq!(safe_from_path(ok), Some(ok), "{ok}");
        }
        let long = format!("/{}", "a".repeat(FROM_MAX));
        for bad in [
            "",
            "about",
            "//evil.example/x",
            "/\\evil.example",
            "https://evil.example/",
            "/a b",
            "/a\nb",
            long.as_str(),
        ] {
            assert_eq!(safe_from_path(bad), None, "{bad:?}");
        }
    }
}
