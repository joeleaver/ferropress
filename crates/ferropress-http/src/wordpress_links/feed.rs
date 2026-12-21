//! WordPress's plain feed addresses: `/?feed=rss2`, `/?feed=comments-rss2`,
//! `/?feed=rss2&cat=3` and the like (`docs/import.md`, *Feed links*).
//!
//! Which feed one means follows WordPress: a post's or page's is its comments feed, and
//! `withcomments` turns the site's feed into its comments feed. What WordPress has and this
//! site doesn't is answered two ways. An item, category or author without a feed here, and a
//! date (there are no date feeds), is the 404 an ID link gives. A feed narrowed by something
//! ID links don't read (a search, a tag) is no feed link at all: a 301 to the whole site's
//! feed would move that subscriber for good to posts they never asked for.

use std::borrow::Cow;

use ferropress_core::error::Result;
use ferropress_core::{PAGE_TYPE, POST_TYPE, encode_path};
use ferropress_serve::{
    FeedFormat, ImportedTarget, author_archive_url, is_author_archive, resolve_published_entity,
};

use super::{Named, TYPE_PARAM, candidates};
use crate::AppState;

const FEED_PARAM: &str = "feed";
/// Asks for the comments feed of whatever the query names.
const WITH_COMMENTS_PARAM: &str = "withcomments";
/// Asks for a post's feed holding the post itself, not its comments. There is no such feed
/// here, so it changes nothing.
const WITHOUT_COMMENTS_PARAM: &str = "withoutcomments";
/// WordPress's other ways to narrow a feed to some of the posts.
const NARROWING_PARAMS: [&str; 14] = [
    "tag",
    "tag_id",
    "category_name",
    "author_name",
    "name",
    "pagename",
    "attachment",
    "year",
    "monthnum",
    "w",
    "day",
    "hour",
    "taxonomy",
    "term",
];

/// The feed a query asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Feed {
    format: FeedFormat,
    /// Comments rather than posts. Always so for a post's or page's feed, whatever this says.
    comments: bool,
}

/// What a query says about a feed. A parameter given twice counts by its last value.
#[derive(Default)]
pub(super) struct Params<'a> {
    feed: Cow<'a, [u8]>,
    with_comments: bool,
    /// The query narrows the feed in a way ID links don't read.
    pub(super) narrowed: bool,
}

impl<'a> Params<'a> {
    /// Take in one decoded parameter.
    pub(super) fn read(&mut self, name: &[u8], value: Cow<'a, [u8]>) {
        let is = |param: &str| param.as_bytes() == name;
        // `tag[]=a&tag[]=b` narrows as `tag=a` does.
        let list_of = name.split(|&b| b == b'[').next().unwrap_or(name);
        if is(FEED_PARAM) {
            self.feed = value;
        } else if is(WITH_COMMENTS_PARAM) {
            // What PHP takes for empty.
            self.with_comments = !matches!(&*value, b"" | b"0");
        } else if list_of == TYPE_PARAM.as_bytes() {
            self.narrowed |= !matches!(&*value, b"" | b"post");
        } else if NARROWING_PARAMS.iter().any(|p| p.as_bytes() == list_of) {
            self.narrowed |= !value.is_empty();
        }
    }

    /// The feed asked for; `None` without `feed`, and for a name WordPress has no feed of.
    pub(super) fn feed(&self) -> Option<Feed> {
        let (format, comments) = match &*self.feed {
            b"rss2" | b"feed" => (FeedFormat::Rss, self.with_comments),
            // WordPress's older formats never list comments.
            b"rss" | b"rdf" => (FeedFormat::Rss, false),
            b"atom" => (FeedFormat::Atom, self.with_comments),
            b"comments-rss2" | b"comments-feed" => (FeedFormat::Rss, true),
            b"comments-atom" => (FeedFormat::Atom, true),
            _ => return None,
        };
        Some(Feed { format, comments })
    }

    /// Whether the parameter `name` (decoded) is about the feed, so not carried to it.
    pub(super) fn owns(name: &[u8]) -> bool {
        [FEED_PARAM, WITH_COMMENTS_PARAM, WITHOUT_COMMENTS_PARAM]
            .iter()
            .any(|param| param.as_bytes() == name)
    }
}

impl Feed {
    /// The address of this feed of what the link names, or of the site when it names nothing.
    /// `None` when there is no such feed. It is the feed's own address, never one that
    /// redirects again.
    pub(super) async fn target_url(
        self,
        state: &AppState,
        named: Option<&Named>,
    ) -> Result<Option<String>> {
        let Some(named) = named else {
            return Ok(Some(self.of_site().to_owned()));
        };
        for target in candidates(state, named) {
            let url = match target {
                ImportedTarget::Post(id) => self.of_entry(state, POST_TYPE, id).await?,
                ImportedTarget::Page(id) => {
                    // The posts page is the site's listing, and in WordPress its feed is the
                    // site's.
                    let posts_page = state.chrome().chrome().posts_page().map(|p| p.id);
                    if posts_page == Some(id) {
                        Some(self.of_site().to_owned())
                    } else {
                        self.of_entry(state, PAGE_TYPE, id).await?
                    }
                }
                ImportedTarget::Term(id) => {
                    let href = state.taxonomies.current().archive_href(id);
                    href.map(|href| encode_path(&self.format.below(&href)))
                }
                ImportedTarget::User(id) => self.of_author(state, id).await?,
                // An image or a file has no comments here.
                ImportedTarget::Media(_) | ImportedTarget::SiteFile(_) => None,
            };
            if url.is_some() {
                return Ok(url);
            }
        }
        Ok(None)
    }

    /// The site's own feed.
    fn of_site(self) -> &'static str {
        if self.comments {
            self.format.comments_path()
        } else {
            self.format.path()
        }
    }

    /// The comments feed of a published post or page. It sits below the entry's own address,
    /// the static front page's too.
    async fn of_entry(self, state: &AppState, type_name: &str, id: u64) -> Result<Option<String>> {
        let Some(href) = state.content_index.current().href_of(type_name, id) else {
            return Ok(None);
        };
        let path = self.format.below(&href);
        let found = crate::feed::entry_with_feed_at(state, &path).await?;
        Ok(found.map(|_| encode_path(&path)))
    }

    /// The feed of an author's archive, while the archive is what its address shows. A
    /// redirect recorded at the feed's address comes before the feed, so its target is the
    /// answer; a post or page there comes before it too, and is no feed.
    async fn of_author(self, state: &AppState, id: u64) -> Result<Option<String>> {
        let settings = state.settings.current();
        let authors = state.authors.current();
        let index = state.content_index.current();
        let Some(url) = author_archive_url(&settings, &authors, &index, id) else {
            return Ok(None);
        };
        let Some(slug) = authors.slug(id) else {
            return Ok(None);
        };
        let key = format!("author/{slug}");
        let live = is_author_archive(&state.store, &index, &authors, &settings, &key).await?;
        if !live {
            return Ok(None);
        }
        // The archive's address is already encoded for sending.
        let feed = self.format.below(&url);
        if let Some(moved) = state.redirects.lookup(&feed) {
            return Ok(Some(moved.to));
        }
        let taken = resolve_published_entity(&state.store, &self.format.below(&key)).await?;
        Ok(taken.is_none().then_some(feed))
    }
}

#[cfg(test)]
mod tests {
    use ferropress_serve::FeedFormat::{Atom, Rss};

    use super::super::{Link, Wanted, parse};
    use super::*;

    const POSTS: Feed = Feed {
        format: Rss,
        comments: false,
    };
    const COMMENTS: Feed = Feed {
        format: Rss,
        comments: true,
    };

    fn feed_link(feed: Feed, named: Option<Named>, rest: &str) -> Option<Link> {
        Some(Link {
            wanted: Wanted::Feed(feed, named),
            rest: rest.to_owned(),
        })
    }

    #[test]
    fn each_feed_name_is_its_feed() {
        for (query, format, comments) in [
            ("feed=rss2", Rss, false),
            ("feed=rss", Rss, false),
            ("feed=rdf", Rss, false),
            ("feed=feed", Rss, false),
            ("feed=atom", Atom, false),
            ("feed=comments-rss2", Rss, true),
            ("feed=comments-feed", Rss, true),
            ("feed=comments-atom", Atom, true),
            ("feed=rss2&withcomments=1", Rss, true),
            ("withcomments=1&feed=atom", Atom, true),
            ("feed=rss2&withcomments=0", Rss, false),
            ("feed=rss2&withcomments=", Rss, false),
            ("feed=rss2&withcomments=1&withoutcomments=1", Rss, true),
            ("feed=rss&withcomments=1", Rss, false),
            ("feed=rdf&withcomments=1", Rss, false),
            ("f%65ed=rss%32", Rss, false),
            ("feed=x&feed=atom", Atom, false),
            // As good as no ID or date at all.
            ("feed=rss2&p=abc&cat=0&m=0", Rss, false),
            ("feed=rss2&post_type=post", Rss, false),
        ] {
            let feed = Feed { format, comments };
            assert_eq!(parse(query), feed_link(feed, None, ""), "{query}");
        }
        assert_eq!(parse("feed=rss2&tag="), feed_link(POSTS, None, "tag="));
    }

    #[test]
    fn what_names_no_feed_reads_as_it_did_without() {
        for query in [
            "feed",
            "feed=",
            "feed=xml",
            "feed=RSS2",
            "feed=rss2&feed=",
            "feed[]=rss2",
            "withcomments=1",
        ] {
            assert_eq!(parse(query), None, "{query}");
            let item = Some(Link {
                wanted: Wanted::Page(Named::Item(Some(1))),
                rest: query.to_owned(),
            });
            assert_eq!(parse(&format!("p=1&{query}")), item, "{query}");
        }
    }

    #[test]
    fn a_feed_of_what_an_id_link_names() {
        let item = Some(Named::Item(Some(1)));
        assert_eq!(
            parse("feed=rss2&p=1&withoutcomments=1&x=1&post_type=page"),
            feed_link(POSTS, item, "x=1")
        );
        let category = Some(Named::Category(Some(3)));
        assert_eq!(
            parse("cat=3&feed=comments-rss2&s=x"),
            feed_link(COMMENTS, category, "s=x")
        );
        let date = Some(Named::Date(Some("2016/01".to_owned())));
        assert_eq!(parse("m=201601&feed=rss2"), feed_link(POSTS, date, ""));
    }

    #[test]
    fn a_feed_narrowed_some_other_way_is_not_the_sites() {
        for narrowing in [
            "s=x",
            "s=x&m=2016",
            "tag=trains",
            "tag[]=trains",
            "w=5",
            "post_type[]=page",
            "category_name=travel",
            "author_name=ada",
            "year=2016",
            "post_type=page",
            "cat=3,4",
            "cat=-3",
            "author=1,2",
        ] {
            assert_eq!(
                parse(&format!("feed=rss2&{narrowing}")),
                None,
                "{narrowing}"
            );
        }
    }
}
