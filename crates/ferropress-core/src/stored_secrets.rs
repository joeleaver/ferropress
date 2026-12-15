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
/// operators who keep secrets out of the database: `FERROPRESS_PLUGIN_<ID>_<KEY>`, upper
/// case, with every character that isn't a letter or a digit written `_`
/// (`list-sync` + `api_key` → `FERROPRESS_PLUGIN_LIST_SYNC_API_KEY`).
pub fn plugin_secret_env(plugin: &str, key: &str) -> String {
    let part = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect()
    };
    format!("FERROPRESS_PLUGIN_{}_{}", part(plugin), part(key))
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
            plugin_secret_env("list-sync", "api_key"),
            "FERROPRESS_PLUGIN_LIST_SYNC_API_KEY"
        );
        assert_eq!(plugin_secret_env("a.b", "k-1"), "FERROPRESS_PLUGIN_A_B_K_1");
    }
}
