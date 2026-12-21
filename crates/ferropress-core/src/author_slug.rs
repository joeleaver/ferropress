//! A user's **author slug**: the public name in their author archive's address,
//! `/author/<author_slug>` (`docs/themes.md`, *Author archives*).
//!
//! It is its own field, `User.author_slug`, never the login name (`User.slug`): an
//! address is public, and a login name is half of what signs someone in. It is made from
//! the display name, which every byline already shows, so the address tells a visitor
//! nothing the site did not. That holds for imported accounts too: WordPress addressed its
//! author archives by a nicename made from the login ([`wordpress_nicename`]), and many sites
//! hid them for that reason, so an import does not reuse it; the old address forwards to the
//! new one instead (`ferropress_serve::imported_links`).
//!
//! It is set once, when the account is made, and kept: renaming someone changes their
//! byline and their archive's heading, never the address, so links to it keep working (as
//! WordPress keeps a user's nicename). Accounts made before the field existed get one at
//! start-up ([`backfill_author_slugs`]).
//!
//! One exception keeps the login out of addresses. An account made without a display name
//! is given its username as one, so its first slug is the login's slug form. That tells a
//! visitor nothing while the byline shows the same name, but kept after a rename it would
//! publish the login for good. So a rename re-makes a slug that is the login's slug form,
//! or the bare fallback a name with no letters gets ([`slug_after_rename`]).
//!
//! Unique (`@unique` in the schema): the first of `base`, `base-2`, `base-3`… no other
//! account holds ([`free_author_slug`]).

use crate::USER_TYPE;
use crate::error::{CoreError, Result};
use crate::slugify;
use crate::store::RhypeStore;
use crate::users::find_user_by;
use crate::value::{FieldMap, Object, ObjectId, TypeName, Value};

/// The `User` field holding the author slug.
pub const AUTHOR_SLUG_FIELD: &str = "author_slug";

/// The longest author slug, before a `-2`… suffix (WordPress's nicename limit).
pub const MAX_AUTHOR_SLUG_CHARS: usize = 50;

/// What an author slug is made from when nothing usable is left of the name.
const FALLBACK: &str = "author";

/// How many suffixes [`free_author_slug`] tries before giving up: far more accounts than
/// share any one name.
const MAX_SUFFIX: u32 = 10_000;

/// The author slug a display name gives, before it is made unique: its slug form
/// ([`slugify`], the one every slug shares), at most [`MAX_AUTHOR_SLUG_CHARS`] characters,
/// or `author` when the name has no letters or digits.
pub fn author_slug_base(display_name: &str) -> String {
    let Some(slug) = slugify(display_name) else {
        return FALLBACK.to_owned();
    };
    let cut: String = slug.chars().take(MAX_AUTHOR_SLUG_CHARS).collect();
    let cut = cut.trim_end_matches('-');
    if cut.is_empty() {
        FALLBACK.to_owned()
    } else {
        cut.to_owned()
    }
}

/// WordPress's default nicename for a login, which its author archive is addressed by
/// (`/author/<nicename>/`): what `wp_insert_user` writes when nobody chose one. The login is
/// lowercased, a `.` becomes `-`, and everything but letters, digits, `_` and `-` goes, with
/// runs of `-` and spaces made one `-`; accented Latin letters lose their accents
/// ([`slugify`] does that part, keeping `_` apart). At most 50 characters.
///
/// A site whose nicenames were changed by hand (a plugin) served other addresses; the export
/// does not carry them, so those are not known.
pub fn wordpress_nicename(login: &str) -> Option<String> {
    // `slugify` treats `_` as a separator; WordPress keeps it. Slug each run between them.
    let parts: Vec<String> = login
        .trim()
        .split('_')
        .map(|part| {
            // `@` goes (sanitize_title strips it) without separating, as `.` does not.
            let part: String = part.chars().filter(|&c| c != '@').collect();
            slugify(&part).unwrap_or_default()
        })
        .collect();
    let joined = parts.join("_");
    let nicename: String = joined
        .trim_matches(|c| c == '_' || c == '-')
        .chars()
        .take(MAX_AUTHOR_SLUG_CHARS)
        .collect();
    let nicename = nicename.trim_end_matches('-');
    (!nicename.is_empty()).then(|| nicename.to_owned())
}

/// The author slug a stored user holds, when it has one.
pub fn author_slug_of(user: &Object) -> Option<&str> {
    match user.get(AUTHOR_SLUG_FIELD) {
        Some(Value::String(slug)) if !slug.is_empty() => Some(slug),
        _ => None,
    }
}

/// The first of `base`, `base-2`, `base-3`… that no account other than `except` holds.
/// Callers that may race another writer still meet the schema's `@unique` on write.
pub async fn free_author_slug(
    store: &dyn RhypeStore,
    base: &str,
    except: Option<ObjectId>,
) -> Result<String> {
    for n in 1..=MAX_SUFFIX {
        let candidate = if n == 1 {
            base.to_owned()
        } else {
            format!("{base}-{n}")
        };
        match find_user_by(store, AUTHOR_SLUG_FIELD, &candidate).await? {
            Some(holder) if Some(holder.id) != except => continue,
            _ => return Ok(candidate),
        }
    }
    Err(CoreError::Store(format!(
        "no free author slug from {base:?} after {MAX_SUFFIX} tries"
    )))
}

/// Give the new account `fields` (as [`crate::users::new_user_fields`] made them) its author
/// slug: the first free one from its display name ([`author_slug_base`]).
pub async fn add_author_slug(store: &dyn RhypeStore, fields: &mut FieldMap) -> Result<()> {
    let display_name = match fields.get("display_name") {
        Some(Value::String(name)) => name.clone(),
        _ => String::new(),
    };
    let slug = free_author_slug(store, &author_slug_base(&display_name), None).await?;
    fields.insert(AUTHOR_SLUG_FIELD.to_owned(), Value::String(slug));
    Ok(())
}

/// The author slug the account `user` takes when renamed to `display_name`, if it changes:
/// only when its slug is still a placeholder, the slug form of its login (`User.slug`,
/// given while the display name defaulted to the username) or the fallback (`author`), each
/// with or without a `-N` suffix. Every other slug is kept, so links to it keep working.
/// `None` when the slug stays.
pub async fn slug_after_rename(
    store: &dyn RhypeStore,
    user: &Object,
    display_name: &str,
) -> Result<Option<String>> {
    let current = author_slug_of(user);
    let login_base = match user.get("slug") {
        Some(Value::String(login)) => Some(author_slug_base(login)),
        _ => None,
    };
    let placeholder = current.is_none_or(|slug| {
        [Some(FALLBACK.to_owned()), login_base]
            .into_iter()
            .flatten()
            .any(|base| is_from_base(slug, &base))
    });
    if !placeholder {
        return Ok(None);
    }
    let base = author_slug_base(display_name);
    if current.is_some_and(|slug| is_from_base(slug, &base)) {
        return Ok(None);
    }
    free_author_slug(store, &base, Some(user.id))
        .await
        .map(Some)
}

/// Whether `slug` is `base` or `base-N`, as [`free_author_slug`] makes them.
fn is_from_base(slug: &str, base: &str) -> bool {
    slug == base
        || slug
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What [`backfill_author_slugs`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlugBackfill {
    /// Accounts given an author slug.
    pub assigned: usize,
}

/// Give every account without an author slug one, from its display name as a new account
/// gets ([`add_author_slug`]; never from the login name, which a byline does not show):
/// oldest account first, so two people of one name keep the order they joined in. Writes nothing
/// once every account has one, so it is cheap at every start-up.
///
/// Another instance starting at the same time may take a slug first: the write then fails
/// on the schema's `@unique`, and the account is read again and given the next free one,
/// unless that instance already gave it its own.
pub async fn backfill_author_slugs(store: &dyn RhypeStore) -> Result<SlugBackfill> {
    let user_type = TypeName::from(USER_TYPE);
    let mut users = store.scan(&user_type).await?;
    users.sort_by_key(|u| u.id.0);
    let mut report = SlugBackfill::default();
    for user in users {
        if author_slug_of(&user).is_some() {
            continue;
        }
        let name = match user.get("display_name") {
            Some(Value::String(name)) => name.as_str(),
            _ => "",
        };
        let base = author_slug_base(name);
        let mut attempts = 0;
        loop {
            let slug = free_author_slug(store, &base, Some(user.id)).await?;
            let patch = FieldMap::from([(AUTHOR_SLUG_FIELD.to_owned(), Value::String(slug))]);
            match store.update(&user_type, user.id, patch).await {
                Ok(()) => {
                    report.assigned += 1;
                    break;
                }
                Err(CoreError::UniqueViolation { .. }) if attempts < 3 => {
                    attempts += 1;
                    let current = store.get(&user_type, user.id).await?;
                    if author_slug_of(&current).is_some() {
                        break;
                    }
                }
                Err(CoreError::NotFound { .. }) => break,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slug_is_from_its_base_with_or_without_a_number() {
        assert!(is_from_base("joe", "joe"));
        assert!(is_from_base("joe-2", "joe"));
        assert!(is_from_base("joe-12", "joe"));
        assert!(!is_from_base("joe-", "joe"));
        assert!(!is_from_base("joe-leaver", "joe"));
        assert!(!is_from_base("joel", "joe"));
        assert!(!is_from_base("jo", "joe"));
    }

    #[test]
    fn the_base_is_the_display_names_slug_form() {
        assert_eq!(author_slug_base("Ada Lovelace"), "ada-lovelace");
        assert_eq!(author_slug_base("  José Ñúñez "), "jose-nunez");
        assert_eq!(author_slug_base("!!!"), "author");
        assert_eq!(author_slug_base(""), "author");
        let long = "a".repeat(49) + " b";
        assert_eq!(
            author_slug_base(&long),
            "a".repeat(49),
            "no dash left at the cut"
        );
        assert_eq!(author_slug_base(&"x".repeat(80)).chars().count(), 50);
    }

    #[test]
    fn wordpress_nicenames_follow_its_default() {
        assert_eq!(wordpress_nicename("admin").as_deref(), Some("admin"));
        assert_eq!(wordpress_nicename("Jane Doe").as_deref(), Some("jane-doe"));
        assert_eq!(wordpress_nicename("jane.doe").as_deref(), Some("jane-doe"));
        assert_eq!(wordpress_nicename("jane_doe").as_deref(), Some("jane_doe"));
        assert_eq!(
            wordpress_nicename("jane@example.com").as_deref(),
            Some("janeexample-com")
        );
        assert_eq!(wordpress_nicename("José").as_deref(), Some("jose"));
        assert_eq!(wordpress_nicename("@@@"), None);
        assert_eq!(wordpress_nicename(""), None);
    }
}
