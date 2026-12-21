//! WordPress ID links: which object a site's imports made from each WordPress post, page,
//! attachment and category ID, so `/?p=42` can be answered with that object's current URL
//! (`docs/import.md`, *ID links*).
//!
//! The answer comes from the import records (`ferropress_core::import_records`), which name
//! the object each WordPress item became, so a site imported before this existed needs
//! nothing new. The one exception is a category: its record is keyed by its slug, so an
//! import also records its ID apart ([`CATEGORY_ID_KIND`]), and a site imported before that
//! has no category IDs until the import is run again. An author is the same: its record is
//! keyed by its login, so its ID is recorded apart ([`AUTHOR_ID_KIND`]) for `/?author=2`.
//!
//! An author's old address, `/author/<nicename>/`, is answered from its login record:
//! WordPress makes a nicename from the login unless someone edits it, and an export does not
//! carry it, so [`ImportedLinks::author_by_nicename`] knows the default form
//! ([`ferropress_core::author_slug::wordpress_nicename`]) only.
//!
//! ## What is kept
//!
//! [`ImportedLinks`] maps an ID to what the records say it became. It holds only object ids,
//! never a URL or whether the object is public: the reader resolves those live, so a slug
//! change or an unpublish needs nothing here. WordPress numbers posts, pages and attachments
//! from one sequence, so they share one map; categories and authors have IDs of their own.
//!
//! The regen loop keeps it current. A record's create or update is applied in place off the
//! change's own fields, since an import writes a record per object and a reload per record
//! would be quadratic in it. Nothing deletes a record; if one goes anyway, the map is
//! reloaded whole. It needs no feed of its own (as the redirect table has): the content index
//! it is resolved through is kept by the same loop.
//!
//! ## Which source wins
//!
//! Two imports can hold the same ID (or nicename). Every lookup lists what each made of it,
//! best first: the source whose address is this site's own
//! (`site.url`), since links to this host with that ID were that site's, then the source
//! imported first. The reader takes the first that is public.

use std::collections::HashMap;
use std::sync::Arc;

use ferropress_core::author_slug::wordpress_nicename;
use ferropress_core::error::Result;
use ferropress_core::import_records::{AUTHOR_ID_KIND, CATEGORY_ID_KIND};
use ferropress_core::query::{Change, ChangeKind};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_core::{
    IMPORT_RECORD_TYPE, MEDIA_TYPE, PAGE_TYPE, POST_TYPE, SITE_FILE_TYPE, TERM_TYPE, USER_TYPE,
};
use parking_lot::RwLock;

/// What every WordPress import's source starts with (`wp:example.com`).
const WORDPRESS: &str = "wp:";

/// The kind of an author's own record, keyed by its login (`ferropress_http::import`).
const AUTHOR_KIND: &str = "author";

/// The Ferropress object an import made from a WordPress item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportedTarget {
    Post(u64),
    Page(u64),
    Media(u64),
    /// An attachment that is not an image.
    SiteFile(u64),
    Term(u64),
    User(u64),
}

impl ImportedTarget {
    fn new(type_name: &str, id: u64) -> Option<Self> {
        match type_name {
            POST_TYPE => Some(Self::Post(id)),
            PAGE_TYPE => Some(Self::Page(id)),
            MEDIA_TYPE => Some(Self::Media(id)),
            SITE_FILE_TYPE => Some(Self::SiteFile(id)),
            TERM_TYPE => Some(Self::Term(id)),
            USER_TYPE => Some(Self::User(id)),
            _ => None,
        }
    }
}

/// One source an import read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    /// `wp:<host and install path>`.
    key: String,
    /// Its lowest record row id: rows are never deleted, so a lower one is an earlier import.
    first_row: u64,
}

/// What one record says an ID became.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The record's row id.
    row: u64,
    /// Index into [`ImportedLinks::sources`].
    source: usize,
    target: ImportedTarget,
}

/// The fields of one import record this table reads.
struct Row<'a> {
    id: u64,
    key: &'a str,
    source: &'a str,
    kind: &'a str,
    target_type: &'a str,
    target_id: u64,
}

/// WordPress ID → what the imports made of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportedLinks {
    sources: Vec<Source>,
    /// Posts, pages and attachments.
    items: HashMap<u64, Vec<Entry>>,
    categories: HashMap<u64, Vec<Entry>>,
    authors: HashMap<u64, Vec<Entry>>,
    /// An author's default WordPress nicename, made from its login.
    nicenames: HashMap<String, Vec<Entry>>,
}

impl ImportedLinks {
    /// Whether this site holds nothing imported from WordPress.
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// What the post, page or attachment `id` became, best first. `site_url` is the
    /// `site.url` setting.
    pub fn item(&self, id: u64, site_url: &str) -> Vec<ImportedTarget> {
        self.ranked(self.items.get(&id), site_url)
    }

    /// What the category `id` became, best first.
    pub fn category(&self, id: u64, site_url: &str) -> Vec<ImportedTarget> {
        self.ranked(self.categories.get(&id), site_url)
    }

    /// What the author `id` became, best first.
    pub fn author(&self, id: u64, site_url: &str) -> Vec<ImportedTarget> {
        self.ranked(self.authors.get(&id), site_url)
    }

    /// What the author whose default nicename is `nicename` became, best first.
    pub fn author_by_nicename(&self, nicename: &str, site_url: &str) -> Vec<ImportedTarget> {
        self.ranked(self.nicenames.get(nicename), site_url)
    }

    fn ranked(&self, entries: Option<&Vec<Entry>>, site_url: &str) -> Vec<ImportedTarget> {
        let own = own_source(site_url);
        let mut entries: Vec<&Entry> = entries.into_iter().flatten().collect();
        entries.sort_by_key(|e| {
            let source = &self.sources[e.source];
            (
                own.as_deref() != Some(source.key.as_str()),
                source.first_row,
                e.row,
            )
        });
        entries.into_iter().map(|e| e.target).collect()
    }

    /// Take in one record, replacing what its row said before.
    fn put(&mut self, row: &Row<'_>) {
        if !row.source.starts_with(WORDPRESS) {
            return;
        }
        let source = match self.sources.iter().position(|s| s.key == row.source) {
            Some(i) => {
                let first = &mut self.sources[i].first_row;
                *first = row.id.min(*first);
                i
            }
            None => {
                self.sources.push(Source {
                    key: row.source.to_owned(),
                    first_row: row.id,
                });
                self.sources.len() - 1
            }
        };
        // `<source>:<kind>:<id>`. An image from another site is keyed by its URL instead.
        let Some(id) = row
            .key
            .strip_prefix(row.source)
            .and_then(|rest| rest.strip_prefix(':'))
            .and_then(|rest| rest.strip_prefix(row.kind))
            .and_then(|rest| rest.strip_prefix(':'))
        else {
            return;
        };
        let Some(target) = ImportedTarget::new(row.target_type, row.target_id) else {
            return;
        };
        let entry = Entry {
            row: row.id,
            source,
            target,
        };
        match row.kind {
            "post" | "page" | "media" => put_entry(&mut self.items, id.parse().ok(), entry),
            CATEGORY_ID_KIND => put_entry(&mut self.categories, id.parse().ok(), entry),
            AUTHOR_ID_KIND => put_entry(&mut self.authors, id.parse().ok(), entry),
            AUTHOR_KIND => put_entry(&mut self.nicenames, wordpress_nicename(id), entry),
            _ => {}
        }
    }
}

/// File `entry` under `key` (when the record's key gave one), replacing what its row said.
fn put_entry<K: std::hash::Hash + Eq>(
    map: &mut HashMap<K, Vec<Entry>>,
    key: Option<K>,
    entry: Entry,
) {
    let Some(key) = key else {
        return;
    };
    let entries = map.entry(key).or_default();
    entries.retain(|e| e.row != entry.row);
    entries.push(entry);
}

/// The source key an import of this very site has: `site_url`'s host and path, as
/// `ferropress_http::import::source_key` writes an export's.
fn own_source(site_url: &str) -> Option<String> {
    let rest = site_url.trim().split_once("://")?.1;
    let rest = rest.split(['?', '#']).next()?.trim_end_matches('/');
    let (host, path) = match rest.split_once('/') {
        Some((host, path)) => (host, format!("/{path}")),
        None => (rest, String::new()),
    };
    Some(format!("{WORDPRESS}{}{path}", host.to_ascii_lowercase()))
}

/// Read every import record (one scan).
pub async fn load_imported_links(store: &Arc<dyn RhypeStore>) -> Result<ImportedLinks> {
    let mut links = ImportedLinks::default();
    for obj in store.scan(&TypeName::from(IMPORT_RECORD_TYPE)).await? {
        let text = |field: &str| match obj.get(field) {
            Some(Value::String(s)) => s.as_str(),
            _ => "",
        };
        let Some(Value::U64(target_id)) = obj.get("target_id") else {
            continue;
        };
        links.put(&Row {
            id: obj.id.0,
            key: text("key"),
            source: text("source"),
            kind: text("kind"),
            target_type: text("target_type"),
            target_id: *target_id,
        });
    }
    Ok(links)
}

/// A shared handle on the live [`ImportedLinks`]: the HTTP read path looks IDs up in it and
/// the regen loop keeps it current. Cloning shares the same table.
#[derive(Clone, Default)]
pub struct ImportedLinksHandle(Arc<RwLock<ImportedLinks>>);

impl ImportedLinksHandle {
    /// Replace the whole table.
    pub fn set(&self, next: ImportedLinks) {
        *self.0.write() = next;
    }

    /// [`ImportedLinks::is_empty`] on the current table.
    pub fn is_empty(&self) -> bool {
        self.0.read().is_empty()
    }

    /// [`ImportedLinks::item`] on the current table.
    pub fn item(&self, id: u64, site_url: &str) -> Vec<ImportedTarget> {
        self.0.read().item(id, site_url)
    }

    /// [`ImportedLinks::category`] on the current table.
    pub fn category(&self, id: u64, site_url: &str) -> Vec<ImportedTarget> {
        self.0.read().category(id, site_url)
    }

    /// [`ImportedLinks::author`] on the current table.
    pub fn author(&self, id: u64, site_url: &str) -> Vec<ImportedTarget> {
        self.0.read().author(id, site_url)
    }

    /// [`ImportedLinks::author_by_nicename`] on the current table.
    pub fn author_by_nicename(&self, nicename: &str, site_url: &str) -> Vec<ImportedTarget> {
        self.0.read().author_by_nicename(nicename, site_url)
    }

    /// Apply one `ImportRecord` change from the feed (module docs).
    pub(crate) async fn apply_change(
        &self,
        store: &Arc<dyn RhypeStore>,
        change: &Change,
    ) -> Result<()> {
        let fields = match (&change.kind, &change.fields) {
            (ChangeKind::Create | ChangeKind::Update, Some(fields)) => fields,
            _ => {
                self.set(load_imported_links(store).await?);
                return Ok(());
            }
        };
        let text = |field: &str| fields.get(field).and_then(|v| v.as_str()).unwrap_or("");
        if let Some(target_id) = fields.get("target_id").and_then(|v| v.as_u64()) {
            self.0.write().put(&Row {
                id: change.object_id.0,
                key: text("key"),
                source: text("source"),
                kind: text("kind"),
                target_type: text("target_type"),
                target_id,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(rows: &[(u64, &str, &str, &str, &str, u64)]) -> ImportedLinks {
        let mut links = ImportedLinks::default();
        for &(id, source, kind, wp_id, target_type, target_id) in rows {
            links.put(&Row {
                id,
                key: &format!("{source}:{kind}:{wp_id}"),
                source,
                kind,
                target_type,
                target_id,
            });
        }
        links
    }

    #[test]
    fn posts_pages_and_attachments_share_ids_and_categories_have_their_own() {
        let links = links(&[
            (1, "wp:a.test", "post", "5", POST_TYPE, 50),
            (2, "wp:a.test", "page", "6", PAGE_TYPE, 60),
            (3, "wp:a.test", "media", "7", MEDIA_TYPE, 70),
            (8, "wp:a.test", "media", "10", SITE_FILE_TYPE, 90),
            (4, "wp:a.test", CATEGORY_ID_KIND, "5", TERM_TYPE, 80),
            (5, "wp:a.test", "term", "category:news", TERM_TYPE, 80),
            (6, "wp:a.test", "comment", "9", "Comment", 90),
            (7, "wp:a.test", "media", "url:8", MEDIA_TYPE, 71),
        ]);
        assert_eq!(links.item(5, ""), [ImportedTarget::Post(50)]);
        assert_eq!(links.item(6, ""), [ImportedTarget::Page(60)]);
        assert_eq!(links.item(7, ""), [ImportedTarget::Media(70)]);
        assert_eq!(links.item(10, ""), [ImportedTarget::SiteFile(90)]);
        assert_eq!(links.category(5, ""), [ImportedTarget::Term(80)]);
        for id in [8, 9] {
            assert!(links.item(id, "").is_empty(), "{id}");
        }
        assert!(links.category(6, "").is_empty());
    }

    #[test]
    fn authors_are_found_by_id_and_by_their_logins_default_nicename() {
        let links = links(&[
            (1, "wp:a.test", "author", "Jane.Doe", USER_TYPE, 7),
            (2, "wp:a.test", AUTHOR_ID_KIND, "3", USER_TYPE, 7),
            (3, "wp:a.test", "author", "@@@", USER_TYPE, 8),
        ]);
        assert_eq!(links.author(3, ""), [ImportedTarget::User(7)]);
        assert_eq!(
            links.author_by_nicename("jane-doe", ""),
            [ImportedTarget::User(7)]
        );
        // A login with no nicename form, and an ID nothing recorded, find nothing.
        assert!(links.author(4, "").is_empty());
        assert!(links.author_by_nicename("Jane.Doe", "").is_empty());
        assert!(links.item(3, "").is_empty());
        assert!(links.category(3, "").is_empty());
    }

    #[test]
    fn this_sites_own_source_wins_then_the_first_imported() {
        // b.test was imported first, though its record of 5 is the later row.
        let links = links(&[
            (1, "wp:b.test", "author", "1", "User", 1),
            (2, "wp:a.test", "post", "5", POST_TYPE, 50),
            (3, "wp:b.test", "post", "5", POST_TYPE, 51),
            (4, "wp:c.test/blog", "post", "5", POST_TYPE, 52),
        ]);
        let ids = |site: &str| -> Vec<u64> {
            links
                .item(5, site)
                .into_iter()
                .map(|t| match t {
                    ImportedTarget::Post(id) => id,
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(ids(""), [51, 50, 52]);
        assert_eq!(ids("https://elsewhere.test"), [51, 50, 52]);
        assert_eq!(ids("https://A.test/"), [50, 51, 52]);
        assert_eq!(ids("https://c.test/blog/"), [52, 51, 50]);
        assert_eq!(ids("https://c.test"), [51, 50, 52]);
    }

    #[test]
    fn a_records_row_replaces_what_it_said_and_other_importers_are_ignored() {
        let mut links = links(&[
            (1, "wp:a.test", "post", "5", POST_TYPE, 50),
            (1, "wp:a.test", "post", "5", POST_TYPE, 51),
        ]);
        assert_eq!(links.item(5, ""), [ImportedTarget::Post(51)]);
        links = ImportedLinks::default();
        links.put(&Row {
            id: 1,
            key: "ghost:a.test:post:5",
            source: "ghost:a.test",
            kind: "post",
            target_type: POST_TYPE,
            target_id: 50,
        });
        assert!(links.is_empty());
    }
}
