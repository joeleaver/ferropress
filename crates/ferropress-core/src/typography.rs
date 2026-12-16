//! The site's typography setting: whether pages show quotes, apostrophes and dashes
//! curled, as WordPress's `wptexturize` shows them (`ferropress_render::texturize` does the
//! curling, when a page is baked; what is stored stays as typed).
//!
//! The setting is the [`TEXTURIZE_SETTING_KEY`] row, a JSON boolean. Its schema default is
//! off, so a site made in Ferropress shows its text exactly as typed. A site that came from
//! WordPress was showing curled text there, so it is switched on for it, once:
//! [`curl_for_wordpress_import`] stores `true` when the key has never been stored and the
//! site holds an import record from a WordPress source. The importer calls it after an
//! import that wrote something, and the server calls it on start (which covers a site
//! imported before the setting existed). Once the row exists, from either path or from the
//! owner's own save, nothing here changes it again: turning it off sticks.

use crate::error::{CoreError, Result};
use crate::query::{Compare, FilterSpec};
use crate::store::RhypeStore;
use crate::value::{FieldMap, TypeName, Value};
use crate::{IMPORT_RECORD_TYPE, SETTING_TYPE};

/// The setting's key: a JSON boolean, `true` to curl.
pub const TEXTURIZE_SETTING_KEY: &str = "formatting.texturize";

/// The prefix of a WordPress import's `source` (`wp:example.com`).
const WORDPRESS_SOURCE_PREFIX: &str = "wp:";

/// What [`curl_for_wordpress_import`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defaulted {
    /// The key was unset and the site has a WordPress import record: `true` was stored.
    TurnedOn,
    /// The key is already stored (by anyone): left as it is.
    AlreadySet,
    /// The key is unset and nothing came from WordPress: left unset (off).
    NotImported,
}

/// Store `true` under [`TEXTURIZE_SETTING_KEY`] when it was never stored and the site has
/// an import record from WordPress. Safe to call any number of times, and alongside a
/// concurrent writer of the key: a create that loses the race to another row of the key
/// reports [`Defaulted::AlreadySet`].
pub async fn curl_for_wordpress_import(store: &dyn RhypeStore) -> Result<Defaulted> {
    if is_stored(store).await? {
        return Ok(Defaulted::AlreadySet);
    }
    if !has_wordpress_import(store).await? {
        return Ok(Defaulted::NotImported);
    }
    let mut fields = FieldMap::new();
    fields.insert(
        "key".to_owned(),
        Value::String(TEXTURIZE_SETTING_KEY.to_owned()),
    );
    fields.insert("value".to_owned(), Value::String("true".to_owned()));
    fields.insert("autoload".to_owned(), Value::Bool(true));
    match store.create(&TypeName::from(SETTING_TYPE), fields).await {
        Ok(_) => Ok(Defaulted::TurnedOn),
        Err(CoreError::UniqueViolation { .. }) => Ok(Defaulted::AlreadySet),
        Err(e) => Err(e),
    }
}

/// Whether [`TEXTURIZE_SETTING_KEY`] has a row (whatever its value): once it has, the
/// default no longer applies.
pub async fn is_stored(store: &dyn RhypeStore) -> Result<bool> {
    let rows = store
        .filter(FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: Value::String(TEXTURIZE_SETTING_KEY.to_owned()),
            limit: Some(1),
        })
        .await?;
    Ok(!rows.is_empty())
}

/// Whether any import record names a WordPress source. A store has no prefix query on
/// a string field, so this reads the records; it runs once per import and once per start.
async fn has_wordpress_import(store: &dyn RhypeStore) -> Result<bool> {
    let records = store.scan(&TypeName::from(IMPORT_RECORD_TYPE)).await?;
    Ok(records.iter().any(|record| {
        matches!(record.get("source"), Some(Value::String(s)) if s.starts_with(WORDPRESS_SOURCE_PREFIX))
    }))
}
