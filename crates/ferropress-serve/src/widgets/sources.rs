//! What widget renderers read, and how the board loads it.
//!
//! Every kind declares its [`Needs`] in the registry. The board takes the union over the
//! widgets actually placed in a rendering area, loads only that ([`load_sources`]), and
//! rebuilds whenever a change touches one of the store types those needs map to
//! ([`Needs::depends_on`]). So a site with only Text widgets never rescans posts, and a
//! Recent Posts widget is current the moment a post is published.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use ferropress_core::{
    COMMENT_TYPE, CommentStatus, MEDIA_TYPE, MENU_ITEM_TYPE, MENU_TYPE, PAGE_TYPE, POST_TYPE,
    SETTING_TYPE, TAXONOMY_TYPE, TERM_TYPE, USER_TYPE, is_media_token, media_url,
};
use ferropress_render_form::SiteSettings;

use crate::authors::{AuthorDirectory, load_author_directory};
use crate::content::{is_published, str_field};
use crate::content_index::{ContentIndex, href_from_fields, load_content_index};
use crate::menus::{MenuNode, load_menu_forest};
use crate::settings::load_site_settings;
use crate::taxonomies::{TaxonomySet, load_taxonomies};

/// The most items any list widget may show: the registry's `count` maximum for Recent
/// Posts / Recent Comments. The loader fetches this many once and each widget slices.
pub(crate) const MAX_LIST_ITEMS: usize = 20;

/// The store data a widget kind's renderer reads. A plain set of flags, unioned across the
/// widgets on the board.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Needs {
    /// The newest published posts ([`Sources::recent_posts`]).
    pub(crate) recent_posts: bool,
    /// The site settings (date format and time zone for a post's date).
    pub(crate) settings: bool,
    /// The newest approved comments on published content ([`Sources::comments`]).
    pub(crate) comments: bool,
    /// The published-content index (page list, comment and menu targets).
    pub(crate) content: bool,
    /// Taxonomies, their terms, and each term's published-post count.
    pub(crate) terms: bool,
    /// The menus a widget names, by id.
    pub(crate) menus: bool,
    /// The media a widget names, by id.
    pub(crate) media: bool,
}

impl Needs {
    pub(crate) const NONE: Needs = Needs {
        recent_posts: false,
        settings: false,
        comments: false,
        content: false,
        terms: false,
        menus: false,
        media: false,
    };
    pub(crate) const RECENT_POSTS: Needs = Needs {
        recent_posts: true,
        settings: true,
        ..Needs::NONE
    };
    pub(crate) const RECENT_COMMENTS: Needs = Needs {
        comments: true,
        content: true,
        ..Needs::NONE
    };
    pub(crate) const TERMS: Needs = Needs {
        terms: true,
        ..Needs::NONE
    };
    pub(crate) const CONTENT: Needs = Needs {
        content: true,
        ..Needs::NONE
    };
    pub(crate) const NAV_MENU: Needs = Needs {
        menus: true,
        content: true,
        terms: true,
        ..Needs::NONE
    };
    pub(crate) const MEDIA: Needs = Needs {
        media: true,
        ..Needs::NONE
    };

    pub(crate) fn union(self, other: Needs) -> Needs {
        Needs {
            recent_posts: self.recent_posts || other.recent_posts,
            settings: self.settings || other.settings,
            comments: self.comments || other.comments,
            content: self.content || other.content,
            terms: self.terms || other.terms,
            menus: self.menus || other.menus,
            media: self.media || other.media,
        }
    }

    /// Whether a change to a `type_name` row can change what these needs load. A post
    /// edit matters to the post list, the content index, and term counts; a user rename
    /// to comment bylines; and so on.
    pub(crate) fn depends_on(self, type_name: &str) -> bool {
        match type_name {
            POST_TYPE => self.recent_posts || self.content || self.terms || self.comments,
            PAGE_TYPE => self.content || self.comments,
            SETTING_TYPE => self.settings,
            COMMENT_TYPE => self.comments,
            USER_TYPE => self.comments,
            TAXONOMY_TYPE | TERM_TYPE => self.terms,
            MENU_TYPE | MENU_ITEM_TYPE => self.menus,
            MEDIA_TYPE => self.media,
            _ => false,
        }
    }
}

/// One published post in the newest-first list.
#[derive(Debug, Clone)]
pub(crate) struct PostItem {
    pub(crate) title: String,
    pub(crate) href: String,
    pub(crate) published_at: Option<i64>,
}

/// One approved comment on published content, resolved for display.
#[derive(Debug, Clone)]
pub(crate) struct CommentItem {
    /// The registered author's display name, else the guest name, else "Anonymous".
    pub(crate) author: String,
    pub(crate) target_title: String,
    pub(crate) target_href: String,
}

/// A media original a widget shows.
#[derive(Debug, Clone)]
pub(crate) struct MediaItem {
    pub(crate) url: String,
    pub(crate) alt: String,
}

/// Everything the renderers read, loaded once per board build. Fields a board's needs do
/// not cover stay at their empty defaults.
pub(crate) struct Sources {
    pub(crate) settings: SiteSettings,
    pub(crate) recent_posts: Vec<PostItem>,
    pub(crate) comments: Vec<CommentItem>,
    pub(crate) index: ContentIndex,
    pub(crate) taxonomies: TaxonomySet,
    /// Published posts directly in each term (no roll-up to parents), by term id.
    pub(crate) term_counts: HashMap<u64, usize>,
    /// Distinct published posts in each ROOT term of a hierarchical taxonomy or any of its
    /// descendants, by term id: what the term's archive lists (an archive rolls its subterms
    /// up). Other terms have no entry.
    pub(crate) term_rollup_counts: HashMap<u64, usize>,
    /// Each named menu's item forest, by menu id. A missing id is a deleted menu.
    pub(crate) menus: HashMap<u64, Vec<MenuNode>>,
    /// Each named media original, by media id. A missing id is deleted media.
    pub(crate) media: HashMap<u64, MediaItem>,
    /// Whether the store answers semantic search ([`RhypeStore::semantic_search`]); the
    /// Search widget renders nothing without it.
    pub(crate) search: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            settings: SiteSettings::defaults(),
            recent_posts: Vec::new(),
            comments: Vec::new(),
            index: ContentIndex::default(),
            taxonomies: TaxonomySet::default(),
            term_counts: HashMap::new(),
            term_rollup_counts: HashMap::new(),
            menus: HashMap::new(),
            media: HashMap::new(),
            search: false,
        }
    }
}

/// The ids the placed widgets name in their config: menus (Navigation Menu) and media
/// (Image). Only these are loaded.
#[derive(Debug, Default)]
pub(crate) struct Referenced {
    pub(crate) menus: BTreeSet<u64>,
    pub(crate) media: BTreeSet<u64>,
}

/// Load what `needs` covers from the store.
pub(crate) async fn load_sources(
    store: &Arc<dyn RhypeStore>,
    needs: Needs,
    referenced: &Referenced,
) -> Result<Sources> {
    let mut sources = Sources {
        search: store.semantic_search(),
        ..Sources::default()
    };
    if needs.settings {
        sources.settings = load_site_settings(store).await?;
    }
    if needs.content {
        sources.index = load_content_index(store).await?;
    }
    if needs.terms {
        sources.taxonomies = load_taxonomies(store).await?;
    }

    // One post scan serves both the newest-first list and the term counts.
    if needs.recent_posts || needs.terms {
        let mut published: Vec<Object> = store
            .scan(&TypeName::from(POST_TYPE))
            .await?
            .into_iter()
            .filter(is_published)
            .collect();
        if needs.terms {
            let ids: HashSet<ObjectId> = published.iter().map(|o| o.id).collect();
            (sources.term_counts, sources.term_rollup_counts) =
                load_term_counts(store, &sources.taxonomies, &ids).await?;
        }
        if needs.recent_posts {
            crate::content::sort_newest_first(&mut published);
            // The same href rule the content index uses; a post with no slug has no
            // public URL, so it is left out rather than linked to the home page.
            sources.recent_posts = published
                .iter()
                .filter_map(|obj| {
                    let href = href_from_fields(POST_TYPE, |f| Some(str_field(obj, f)))?;
                    Some(PostItem {
                        title: str_field(obj, "title"),
                        href,
                        published_at: obj.get("published_at").and_then(Value::as_datetime),
                    })
                })
                .take(MAX_LIST_ITEMS)
                .collect();
        }
    }

    if needs.comments {
        let authors = load_author_directory(store).await?;
        sources.comments = load_recent_comments(store, &sources.index, &authors).await?;
    }
    if needs.menus {
        for &id in &referenced.menus {
            // A deleted menu has no row; its widget renders nothing. Any other read
            // failure fails the rebuild (so the change is retried), never a silent drop.
            match store.get(&TypeName::from(MENU_TYPE), ObjectId(id)).await {
                Ok(_) => {
                    let forest = load_menu_forest(store, ObjectId(id)).await?;
                    sources.menus.insert(id, forest);
                }
                Err(CoreError::NotFound { .. }) => {}
                Err(e) => return Err(e),
            }
        }
    }
    if needs.media && !referenced.media.is_empty() {
        let ids: Vec<ObjectId> = referenced.media.iter().map(|&id| ObjectId(id)).collect();
        for obj in store.get_many(&TypeName::from(MEDIA_TYPE), &ids).await? {
            let uuid = str_field(&obj, "uuid");
            if is_media_token(&uuid) {
                sources.media.insert(
                    obj.id.0,
                    MediaItem {
                        url: media_url(&uuid),
                        alt: str_field(&obj, "alt_text"),
                    },
                );
            }
        }
    }
    Ok(sources)
}

/// Published posts in each term, in one batched link read over every term: directly (no
/// roll-up), and, for each root term of a hierarchical taxonomy, rolled up over its
/// descendants (distinct posts), by term id.
async fn load_term_counts(
    store: &Arc<dyn RhypeStore>,
    taxonomies: &TaxonomySet,
    published: &HashSet<ObjectId>,
) -> Result<(HashMap<u64, usize>, HashMap<u64, usize>)> {
    let term_ids: Vec<ObjectId> = taxonomies
        .taxonomy_keys()
        .flat_map(|key| taxonomies.terms_of(key).iter().map(|&id| ObjectId(id)))
        .collect();
    if term_ids.is_empty() {
        return Ok((HashMap::new(), HashMap::new()));
    }
    let members = store
        .get_links_many(&TypeName::from(TERM_TYPE), &term_ids, "objects")
        .await?;
    let direct: HashMap<u64, HashSet<ObjectId>> = term_ids
        .iter()
        .zip(members)
        .map(|(term, posts)| {
            let posts = posts
                .into_iter()
                .filter(|id| published.contains(id))
                .collect();
            (term.0, posts)
        })
        .collect();
    // Only a root of a hierarchical taxonomy is ever shown rolled up (the Categories widget's
    // "Top level only"), so only those are counted: one walk of each root's subtree.
    let rollup = direct
        .iter()
        .filter(|&(&term, _)| {
            taxonomies.term(term).is_some_and(|entry| {
                entry.parent.is_none()
                    && taxonomies
                        .taxonomy(&entry.taxonomy_key)
                        .is_some_and(|t| t.hierarchical)
            })
        })
        .map(|(&term, own)| {
            let mut posts: HashSet<ObjectId> = own.clone();
            for descendant in taxonomies.descendants(term) {
                if let Some(theirs) = direct.get(&descendant) {
                    posts.extend(theirs);
                }
            }
            (term, posts.len())
        })
        .collect();
    let direct = direct
        .into_iter()
        .map(|(term, posts)| (term, posts.len()))
        .collect();
    Ok((direct, rollup))
}

/// How many approved comments to resolve per batch while looking for
/// [`MAX_LIST_ITEMS`] on published content.
const COMMENT_BATCH: usize = 50;

/// The newest approved comments whose post or page is published, at most
/// [`MAX_LIST_ITEMS`]. Approved-ness is filtered BEFORE the cap, and a comment on an
/// unpublished target is skipped (never shown, never counted), so pending spam or a
/// drafted post can never crowd real comments out of the list.
async fn load_recent_comments(
    store: &Arc<dyn RhypeStore>,
    index: &ContentIndex,
    authors: &AuthorDirectory,
) -> Result<Vec<CommentItem>> {
    let comment_type = TypeName::from(COMMENT_TYPE);
    let mut approved: Vec<Object> = store
        .scan(&comment_type)
        .await?
        .into_iter()
        .filter(|c| str_field(c, "status") == CommentStatus::Approved.as_str())
        .collect();
    approved.sort_by(|a, b| {
        let key = |o: &Object| {
            (
                o.get("created_at")
                    .and_then(Value::as_datetime)
                    .unwrap_or(i64::MIN),
                o.id,
            )
        };
        key(b).cmp(&key(a))
    });

    let mut out = Vec::new();
    for batch in approved.chunks(COMMENT_BATCH) {
        let ids: Vec<ObjectId> = batch.iter().map(|c| c.id).collect();
        let posts = store.get_links_many(&comment_type, &ids, "post").await?;
        let pages = store.get_links_many(&comment_type, &ids, "page").await?;
        let users = store.get_links_many(&comment_type, &ids, "author").await?;
        for (((comment, post), page), user) in batch.iter().zip(posts).zip(pages).zip(users) {
            let target = match (post.first(), page.first()) {
                (Some(id), _) => index.post(id.0),
                (None, Some(id)) => index.page(id.0),
                (None, None) => None,
            };
            let Some(target) = target else { continue };
            let author = user
                .first()
                .and_then(|id| authors.name(id.0))
                .map(str::to_owned)
                .or_else(|| {
                    Some(str_field(comment, "author_name")).filter(|n| !n.trim().is_empty())
                })
                .unwrap_or_else(|| "Anonymous".to_owned());
            out.push(CommentItem {
                author,
                target_title: target.title.clone(),
                target_href: target.href.clone(),
            });
            if out.len() == MAX_LIST_ITEMS {
                return Ok(out);
            }
        }
    }
    Ok(out)
}
