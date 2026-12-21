# Keyword search: site search on every store

Status: **built** (2026-12-21). Issue: joeleaver/ferropress#265.

Search used to be semantic only (`RhypeStore::vector_search`), and the embedded store refuses
it: embedding in-process can hang without the ONNX runtime (rhypedb#70). So a site on the
embedded store had no search at all, and `features.search` was false. A migrated WordPress
theme with a search field in its menu bar couldn't keep it. Keyword search needs no model, so
it works on every store.

## Decisions

| Question | Decision |
| --- | --- |
| What is searched | Published posts and published pages, by the words of their title and their plain text (`plaintext`, the same server-derived text semantic search embeds). Nothing else: no drafts, pending, private, scheduled or trashed entries, and no comments. |
| Where the index lives | In the server's memory, built from the store at boot and kept current off the change stream the regen loop already follows, exactly as the content index is. Nothing is stored, so there is no schema change. See [below](#where-the-index-lives). |
| How words are cut | Unicode NFKD, combining marks dropped, lowercased (`Café` and `CAFE` are both `cafe`). A word is a run of letters and digits; an apostrophe inside a word is dropped (`don't` is `dont`). Each Han, Hiragana or Katakana character is a word of its own, since those scripts don't put spaces between words. A word longer than 40 characters is cut to 40. Known limit: other scripts written without spaces (Thai, Lao, Khmer, Myanmar) index each run as one word cut at 40 characters, so a word inside a phrase isn't found, and dropping combining marks merges words that differ only by a vowel sign in scripts such as Thai and Devanagari. Doing those right needs dictionary segmentation per script (ICU4X's segmenter), a separate piece of work. |
| Stemming | None: stemming is per language, and a site's language isn't known. Instead a query word of three or more characters also matches the words it begins (`garden` finds `gardens` and `gardening`), which covers plurals and most inflections in English and many other languages. A prefix match scores lower than the exact word. `gardening` does not find `garden`. |
| How words combine | Every query word must match (AND), in the title or the text, as in WordPress. At most 8 distinct words count; the rest of the query is ignored. No phrases or `-exclusions` yet. |
| Ranking | Entries matching more query words in their **title** first. Then a score: for each word, its rarity across the site (IDF) times a title bonus plus a saturating count of its uses in the text, scaled down for long texts (BM25-like). Then newest first, then by id, so the order is always the same. |
| The results page | `/?s=<words>`, WordPress's own address, so a migrated theme's form (`<form action="/" method="get"><input name="s">`) and old search links keep working with no change. Page 2 on is `&paged=2`. It renders through the theme's optional `search.html`, with the shared chrome and a `search` context; a theme without one gets core's small page, as a theme without `404.html` does. A plain GET form, so it works without JavaScript. |
| Caching | Not pre-rendered or put in the page cache: queries are unbounded, so caching them would let anyone fill the cache. Each response is rendered on request and sent `Cache-Control: no-store` with `noindex`, so no proxy holds a list that a later unpublish should have changed. |
| Bounds on the public endpoint | The query is cut to 200 characters and 8 words; a prefix expands to at most 64 index words, the first 64 in sort order (so with more than 64 words beginning `run`, an entry holding only a later one, say `running`, is not found by `run`; the exact word always counts); at most 100 results are ranked and kept (10 pages of 10); a later `paged` shows the last page's address as not found. Ranking reads only memory, never the store. At most 4 searches are ranked at once in one server; a search that can't start within 2 seconds is answered 503 with `Retry-After`. Per-client rate limits are left to the proxy, as for every other public page. |
| Unpublished content | The index holds only published entries; an entry that leaves `published` leaves the index on its own change. A result is shown from what the index holds (title, address, summary, date), and the relations read from the store are the listed (published) entries' own, so a search never shows an unpublished object. |
| The search island and `/api/search` | Kept. `/api/search` answers semantic results where the store offers them (a remote `rhypedb-server`), and keyword results otherwise, saying which in a `mode` field. So the island works on every store too. |
| `features.search` | Always true now: every store has search. The new `features.semantic_search` says whether the island's answers are semantic. A theme that mounted `#fp-search` under `{% if features.search %}` keeps working and now shows it on every store. |
| The Search widget | A plain GET form to `/?s=` (WordPress's search widget is one), rendered on every store. |
| MCP | A `search_content` tool: the same keyword search over published content, with the same ranking, for an agent that wants to find what a visitor would find. The admin's own content lists already filter by title for every status. |
| Contract check | A new step, `search`: the results page must show the query and every probe result's title and address, whether from the theme's `search.html` or core's page; and every form a theme renders with an `s` field must send it to `/` by GET. A theme that renders no search form and has no `search.html` passes, so **no existing theme breaks**. |

## Where the index lives

Three choices were open: a stored index (new types in the store), a store query per search
(`plaintext` matched in the store), or an index in the server's memory.

- **A store query** would scan every post's text per request: the cost of one visitor's search
  would grow with the site, and the store has no text index to make it cheap.
- **A stored index** would put a schema change, a migration and write amplification (every edit
  rewriting postings) on the store, for a structure any server can rebuild from what the store
  already holds. It would also need the conformance suite to cover it on both stores.
- **In memory** is what the content index, authors, menus, taxonomies and widgets already do:
  load once, then apply each change from the feed. A search costs only memory reads.

**Memory on a large site.** The index keeps no text: per entry its title, address, the
author's excerpt or else the start of its prose (at most 1,001 characters, the most a theme's
`[listing] excerpt_chars` can cut; 155 before the release after 0.15.0, so up to about 10 MB
more on a site of ten thousand entries), its publish date and whether it takes comments, and per distinct word a list of (entry, count in
title, count in text). Ten thousand posts of a thousand words each, about 300 distinct words
each, is about 3 million postings at about 12 bytes, so 40 to 60 MB. A site of a few hundred
posts uses a few megabytes. The words are interned, so a common word is stored once.

**Startup.** One scan of `Post` and one of `Page` at boot, the same scans the content index
makes. Cutting the words is linear in the text; a site of ten thousand posts indexes in well
under a second.

**Several servers on one store.** Each server builds its own index from the store and follows
its own change subscription, as it does for every other live index. They agree once each has
applied a change, a few milliseconds apart; a search can't show a stale unpublished entry
longer than the server takes to apply that change. A server that falls behind its feed and
reseeds (the resync path) reseeds this index too.

**Applying a change.** The change carries the entry's full scalar snapshot (title, status,
`plaintext`, body, excerpt, slug or path, publish date), so the index updates with no store read. An
entry's old words are removed and its new ones added, under a write lock held only for that
entry, so a large site doesn't copy its whole index per edit (unlike the content index, whose
maps are small enough to copy).

## The results page

`search.html` is rendered with the shared chrome fields (`site`, `nav`, `features`, `widgets`,
`page_title`, …) and:

```
search.query        the words as typed (trimmed, cut to 200 characters)
search.total        how many entries match
search.listed       how many of them the pages list (at most 100)
search.results[]    title, url, excerpt, dateline, kind ("post" or "page"), and since the
                    release after 0.15.0 a listing row's author, author_url, terms,
                    featured_image (and its srcset, width, height), comments_open and
                    comment_count
search.pager        page, total_pages, newer, older; absent on a single page
```

A result's excerpt is cut to the theme's `[listing] excerpt_chars`, as a listing row's is.
Words are matched in `plaintext`, which holds pictures' alt texts and captions, but the excerpt
is derived from the body without them, as a listing row's is (`BlockTree::summary_text`): in the
middle of the prose they read as noise. So an entry found only by a picture's words shows its
ordinary excerpt, there and in `/api/search` and `search_content`. The index parses the body for
this only when the author wrote no excerpt; nothing about it is stored.
Its byline, terms and featured image are links, which no change snapshot carries, so the page
reads them for the results it lists only: one batched read per relation and kind (a post's
author, terms and featured image, a page's author and featured image) and one for the media,
at most six store calls a page however many results it lists, the batching a listing page uses.
The embedded store answers each call in one read. The remote store has no query that keeps link
targets grouped by source, so there a link call is one round trip per listed entry (up to 150 for
a page of 50 posts, 30 for a page of 10), one after another. A listing page pays the same, but is
cached; a results page is not, so at most 4 pages read the store at once in one server, apart
from the 4 rankings, and one that can't start within 2 seconds is answered 503. Names
and chips are resolved live from those ids, as on a listing. A store fault shows the results
without them rather than failing the page. A result carries no rendered body: rendering one per
result on a page that is never cached would cost a full render each.

The page is `noindex`, has no canonical address, and reads `search.query` back so a theme can
fill its box with it. An empty `s` shows the page with no results and no query. Core's fallback
page lists the results in the same order, escaped, with the site's title.

## Semantic search alongside

A store that answers semantic search keeps the island's semantic answers: those find entries by
meaning, which keyword search can't. The results page is keyword only, so it gives the same
answer on every store and can be linked to. Merging the two lists is left for a later change if
it is ever wanted.
