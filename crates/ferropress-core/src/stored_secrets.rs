//! Secrets kept in the store (`docs/design/forms.md`, 4.6): where each lives and the
//! environment variable that overrides it.
//!
//! A plugin's `secret` settings (an API key an owner pastes into the admin) are stored as
//! [`STORED_SECRET_TYPE`] rows, one per slot, each sealed under a key derived from the
//! server secret (`ferropress_auth::sealed`). The type is never a `Setting`, so nothing
//! that reads settings sees it, and the change-feed hook bridge skips it. Reading and
//! writing them is `ferropress_serve::secrets`; this module only names things.

/// The store type of a sealed secret: `slot`, `sealed`, `updated_at`.
pub const STORED_SECRET_TYPE: &str = "StoredSecret";

/// The longest a secret may be, in bytes (an API key, a token, a password).
pub const SECRET_MAX_BYTES: usize = 4_096;

/// The slot of plugin `plugin`'s secret setting `key`: `plugin:<id>:<key>`. It is also
/// the associated data the value is sealed with, so a value moved to another slot does
/// not open.
pub fn plugin_secret_slot(plugin: &str, key: &str) -> String {
    format!("plugin:{plugin}:{key}")
}

/// The environment variable that overrides plugin `plugin`'s secret setting `key`, for
/// operators who keep secrets out of the database: `FERROPRESS_PLUGIN_<ID>__<KEY>`, upper
/// case, the id's `-` written `_` (`list-sync` + `api_key` →
/// `FERROPRESS_PLUGIN_LIST_SYNC__API_KEY`).
///
/// The name must lead back to one secret only, or a plugin could pick a key whose name is
/// another plugin's and read that one's value. So only a lower-case kebab id (`list-sync`)
/// and a lower-case snake key (`api_key`), without a doubled, leading or trailing
/// separator, have an override; for any other pair this answers `None` and the stored
/// value is the only one. The id then holds no `_`, its words are joined by single `_`, as
/// are the key's, and only the `__` between them is doubled.
pub fn plugin_secret_env(plugin: &str, key: &str) -> Option<String> {
    fn words(s: &str, sep: u8) -> bool {
        !s.is_empty()
            && s.split(sep as char).all(|w| {
                !w.is_empty()
                    && w.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
    }
    if !words(plugin, b'-') || !words(key, b'_') {
        return None;
    }
    Some(format!(
        "FERROPRESS_PLUGIN_{}__{}",
        plugin.replace('-', "_").to_ascii_uppercase(),
        key.to_ascii_uppercase()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_and_env_names() {
        assert_eq!(
            plugin_secret_slot("list-sync", "api_key"),
            "plugin:list-sync:api_key"
        );
        assert_eq!(
            plugin_secret_env("list-sync", "api_key").as_deref(),
            Some("FERROPRESS_PLUGIN_LIST_SYNC__API_KEY")
        );
        assert_eq!(
            plugin_secret_env("mailer2", "token").as_deref(),
            Some("FERROPRESS_PLUGIN_MAILER2__TOKEN")
        );
    }

    #[test]
    fn env_names_never_collide_so_none_is_offered_where_they_could() {
        // These pairs would all be LIST_SYNC_API_KEY under a looser spelling.
        assert_eq!(
            plugin_secret_env("list", "sync_api_key").as_deref(),
            Some("FERROPRESS_PLUGIN_LIST__SYNC_API_KEY")
        );
        for (plugin, key) in [
            ("list_sync", "api_key"),
            ("list-sync", "api-key"),
            ("List-sync", "api_key"),
            ("list-sync", "API_KEY"),
            ("list--sync", "key"),
            ("list-", "key"),
            ("-list", "key"),
            ("list", "_key"),
            ("list", "key_"),
            ("list", "a__b"),
            ("", "key"),
            ("list", ""),
        ] {
            assert_eq!(plugin_secret_env(plugin, key), None, "{plugin} {key}");
        }
    }
}
