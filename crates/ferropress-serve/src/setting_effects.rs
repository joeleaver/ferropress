//! What a `Setting` change reshapes among the cached pages: each predicate reads the changed
//! row's `key` off the change's scalar snapshot and says whether one kind of cached page
//! must go. The regen loop ([`crate::regen`]) evicts by them; every other setting composes
//! live in the chrome and evicts nothing.

use ferropress_core::query::Change;

/// Whether a `Setting` change altered a key that reshapes the cached front page's CONTENT
/// (which and how many entries `/` lists, and whether it is a static page or the galley).
/// Only these three `reading.*` keys do; every other setting composes live in the chrome
/// and must not bust the home cache.
///
/// The changed row's `key` is read off the change's scalar `fields` (rhypedb publishes the
/// full merged scalar snapshot, so an update to a Setting row carries its `key`). If the key
/// is somehow absent, we treat the change as reshaping and evict conservatively — an eviction is
/// cheap and idempotent, and a stale front page is worse than a needless rebuild.
///
/// These key strings mirror the `reading.*` schema keys `SiteSettings::from_values` reads in
/// `ferropress-render-form`; keep them in sync.
pub(crate) fn setting_reshapes_front(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => matches!(
            key,
            "reading.posts_per_page" | "reading.show_on_front" | "reading.page_on_front"
        ),
        None => true,
    }
}

/// Whether a `Setting` change altered `reading.posts_per_page` specifically — the ONE key
/// that moves EVERY paginated listing's page boundaries (home page ≥2 AND every term
/// archive's own pages, both sliced from this same live value at build time), not just
/// what page 1 shows. Fails OPEN on an absent key (parity with [`setting_reshapes_front`]) —
/// under-eviction is the dangerous direction, and a needless archive rebuild is idempotent
/// and cheap.
pub(crate) fn setting_reshapes_pagination(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => key == "reading.posts_per_page",
        None => true,
    }
}

/// Whether a `Setting` change altered a key that reshapes every cached DATE archive: the page
/// size (`reading.posts_per_page`), the timezone whose calendar files posts into periods
/// (`site.timezone`), or the toggle itself (`reading.date_archives` — turned back on, it must
/// not serve pages cached before it was turned off). The heading's date format composes live.
/// Fails OPEN on an absent key, like [`setting_reshapes_pagination`].
pub(crate) fn setting_reshapes_date_archives(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => matches!(
            key,
            "reading.posts_per_page" | "site.timezone" | "reading.date_archives"
        ),
        None => true,
    }
}

/// Whether a `Setting` change altered a key that reshapes every cached AUTHOR archive and its
/// feed: the page size (`reading.posts_per_page`), the feed's length (`reading.feed_items`),
/// or the toggle itself (`reading.author_archives` — turned back on, it must not serve pages
/// cached before it was turned off). The heading and the bylines compose live. Fails OPEN on
/// an absent key, like [`setting_reshapes_pagination`].
pub(crate) fn setting_reshapes_author_archives(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => matches!(
            key,
            "reading.posts_per_page" | "reading.feed_items" | "reading.author_archives"
        ),
        None => true,
    }
}

/// Whether a `Setting` change altered the one key that reshapes the cached FEED's content —
/// `reading.feed_items` (how many entries the feed lists). The feed analogue of
/// [`setting_reshapes_front`]'s `reading.posts_per_page`. Every other setting composes live in the
/// feed (title/description/links) or does not apply (the feed uses fixed RFC date formats, so
/// `site.date_format`/`site.timezone` are irrelevant), and must not bust the feed cache.
///
/// Fails OPEN on an absent key (evict conservatively) — parity with [`setting_reshapes_front`];
/// under-eviction is the dangerous direction, and a needless feed rebuild is idempotent and cheap.
pub(crate) fn setting_reshapes_feed(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => key == "reading.feed_items",
        None => true,
    }
}

/// Whether a `Setting` change altered the typography setting
/// ([`TEXTURIZE_SETTING_KEY`](ferropress_core::typography::TEXTURIZE_SETTING_KEY)), which every
/// cached body is baked with. Fails OPEN on an absent key, like [`setting_reshapes_feed`].
pub(crate) fn setting_reshapes_typography(change: &Change) -> bool {
    match change
        .fields
        .as_ref()
        .and_then(|f| f.get("key"))
        .and_then(|v| v.as_str())
    {
        Some(key) => key == ferropress_core::typography::TEXTURIZE_SETTING_KEY,
        None => true,
    }
}

/// The plugin id a `Setting` change targets, if its key is a `plugin.{id}.*` config key.
///
/// Reads the changed row's `key` off the change's scalar snapshot (rhypedb publishes the
/// full merged fields, incl. on delete — the same field [`setting_reshapes_front`] reads)
/// and maps it to the owning plugin id via [`ferropress_core::plugin_id_from_setting_key`].
/// `None` for a core key (`site.*`, `reading.*`), a malformed key, or an absent one.
///
/// Note the DELIBERATE asymmetry with [`setting_reshapes_front`], which fails OPEN (an
/// absent key evicts `/` conservatively): this fails CLOSED. You cannot "regenerate the
/// pages using plugin ???", so an unparseable/non-plugin key must be a safe no-op — never
/// an over-eviction of all content. (Keep the two key-parses separate for this reason.)
pub(crate) fn setting_change_plugin_id(change: &Change) -> Option<String> {
    let key = change.fields.as_ref()?.get("key")?.as_str()?;
    ferropress_core::plugin_id_from_setting_key(key).map(str::to_owned)
}
