//! What a page of search results reads from the store: each listed entry's author, terms and
//! featured image, the relations a listing row carries that the keyword index cannot hold (a
//! link is in no change's snapshot).
//!
//! Read once per results page, batched like a listing page's rows ([`batch_row_links`]): one
//! link read per relation and kind (a post's `author`, `terms` and `featured_media`, a page's
//! `author` and `featured_media`) and one `get_many` over the media they name, so a page makes
//! at most six store calls however many results it lists, and none for a kind it lists none of.
//! Only the results on the page asked for are read, never the whole ranked list.
//!
//! The embedded store answers a batched link read in one go. The remote store has no query
//! that keeps targets grouped by source, so there each costs one round trip per listed entry,
//! as it does for a listing page. A listing is cached and a results page is not, so the caller
//! holds a [`SearchIndexHandle::read_turn`](crate::SearchIndexHandle::read_turn) while reading.
//!
//! The byline name and the chips are resolved live at compose time from these ids, as a
//! listing row's are (the author directory, the taxonomy set), so a rename shows at once.

use super::*;
use crate::search::{EntryKey, EntryKind, Hit, Ranked};

/// One result's relations.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EntryLinks {
    /// Its author (a `User` id); `None` when it has none.
    pub(super) author: Option<u64>,
    /// Its directly assigned terms; always empty for a page, which has none.
    pub(super) term_ids: Vec<u64>,
    /// Its featured image, if set and the media still exists.
    pub(super) featured: Option<FeaturedImage>,
}

/// The relations of one page of results, by entry. See the module docs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResultLinks {
    entries: HashMap<EntryKey, EntryLinks>,
}

impl ResultLinks {
    /// No relations: every result shows without author, terms or featured image. What the
    /// theme checks render with, and what a page falls back to when the store cannot be read.
    pub fn none() -> Self {
        Self::default()
    }

    /// Read the relations of the results page `page` of `ranked` lists (see the module docs).
    pub async fn read(
        store: &Arc<dyn RhypeStore>,
        settings: &SiteSettings,
        ranked: &Ranked,
        page: usize,
    ) -> Result<Self, CoreError> {
        let hits = page_hits(ranked, settings, page);
        let ids_of = |kind: EntryKind| -> Vec<ObjectId> {
            hits.iter()
                .filter(|hit| hit.key.kind == kind)
                .map(|hit| ObjectId(hit.key.id))
                .collect()
        };
        let mut entries = HashMap::with_capacity(hits.len());
        let mut media_of: Vec<(EntryKey, ObjectId)> = Vec::new();
        for (kind, type_name, has_terms) in [
            (EntryKind::Post, POST_TYPE, true),
            (EntryKind::Page, PAGE_TYPE, false),
        ] {
            let ids = ids_of(kind);
            if ids.is_empty() {
                continue;
            }
            let type_name = TypeName::from(type_name);
            let authors = store.get_links_many(&type_name, &ids, "author").await?;
            let terms = if has_terms {
                store.get_links_many(&type_name, &ids, "terms").await?
            } else {
                vec![Vec::new(); ids.len()]
            };
            let media = store
                .get_links_many(&type_name, &ids, "featured_media")
                .await?;
            for (((id, authors), terms), media) in ids.iter().zip(authors).zip(terms).zip(media) {
                let key = EntryKey { kind, id: id.0 };
                if let Some(&media) = media.first() {
                    media_of.push((key, media));
                }
                entries.insert(
                    key,
                    EntryLinks {
                        author: authors.first().map(|a| a.0),
                        term_ids: terms.iter().map(|t| t.0).collect(),
                        featured: None,
                    },
                );
            }
        }
        if !media_of.is_empty() {
            let ids: Vec<ObjectId> = media_of.iter().map(|&(_, id)| id).collect();
            let images: HashMap<ObjectId, FeaturedImage> = store
                .get_many(&TypeName::from(MEDIA_TYPE), &ids)
                .await?
                .into_iter()
                .filter_map(|media| Some((media.id, FeaturedImage::of_media(&media)?)))
                .collect();
            for (key, media) in media_of {
                if let Some(entry) = entries.get_mut(&key) {
                    entry.featured = images.get(&media).cloned();
                }
            }
        }
        Ok(Self { entries })
    }

    /// The relations of `key`, if read.
    pub(crate) fn of(&self, key: EntryKey) -> Option<&EntryLinks> {
        self.entries.get(&key)
    }

    /// `self` with `key`'s relations set, for tests and probes.
    #[cfg(test)]
    pub(super) fn with(mut self, key: EntryKey, links: EntryLinks) -> Self {
        self.entries.insert(key, links);
        self
    }
}

/// The results page `page` (from 1) of `ranked` lists: the site's posts-per-page of them.
pub(crate) fn page_hits<'a>(ranked: &'a Ranked, settings: &SiteSettings, page: usize) -> &'a [Hit] {
    let per_page = search_per_page(settings);
    let start = (page.max(1) - 1)
        .saturating_mul(per_page)
        .min(ranked.hits.len());
    let end = start.saturating_add(per_page).min(ranked.hits.len());
    &ranked.hits[start..end]
}
