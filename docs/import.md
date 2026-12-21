# Importing from WordPress

Ferropress imports a WordPress site from its export file (WordPress admin →
**Tools → Export → All content**, a WXR file). This note is the design: what is
read, what each WordPress thing becomes, and what happens to whatever has no
Ferropress counterpart. Nothing is dropped silently: every loss or change is a line
in the import report.

Status: the conversion layer (`crates/ferropress-import`) and the apply layer with
its command, `ferropress-server import wordpress <export.xml>`
(`crates/ferropress-http/src/import`), are in place, as are the admin's
Tools › Import and MCP's tools, which call the same apply layer.

## Pipeline

```
export.xml ──wxr::parse──▶ Export ──┬─ media::AttachmentFiles   (every file name an upload had)
                                    ├─ urls::UrlIndex            (old URL → post / page / upload)
                                    ├─ content::convert          (body → BlockTree + issues)
                                    └─ report::Report            (findings per item)
                                              │
                         apply (ferropress-http admin services) ─▶ store
```

- **`ferropress-import` is pure**: no store, no network, no clock. It reads the
  XML, decodes PHP-serialized meta (`phpser`, which refuses PHP objects), works out
  old URLs, converts bodies, and collects findings. That keeps the mapping fully
  testable from fixtures and lets every front end (CLI, MCP, admin) share it.
- **Writing goes through the admin services** (`crates/ferropress-http/src/admin/*`),
  the same ones the admin API and MCP use, with the same validation and capability
  checks. There is no back door into the store. Where a service lacks something the
  import needs (setting a post's author, creating a comment from the admin side, a
  user with no password), the service grows that function, gated by a capability.
- Further input adapters (the WordPress REST API, a database dump) would produce the
  same `wxr::Export` model and reuse everything after it.

## Input

WXR 1.0–1.2 (`http://wordpress.org/export/1.x/`, or the same over `https`). The XML is read with DTDs
refused, so entity-expansion bombs are rejected rather than expanded. An item's
malformed number or date fails the parse with the item named; a `0000-00-00`
date (an unscheduled draft) is "no date".

## Mapping

| WordPress | Ferropress | Notes |
|---|---|---|
| post, page | Post, Page | title, slug, excerpt (as plain text), body, dates, terms, featured image |
| `publish` / `future` / `draft` / `pending` / `private` / `trash` | Published / Scheduled / Draft / Pending / Private / Trashed | `auto-draft` and `inherit` revisions are skipped |
| password-protected post | Private | Ferropress has no per-post passwords; reported |
| sticky | — | reported (no sticky flag yet) |
| `comment_status` | comments open or closed | `open` opens them, any other value closes them, as WordPress reads it; an export without it leaves them as they are (open on a new entry). See *Closed comments* |
| `post_date_gmt` | publish date in the site's time zone | an unscheduled draft (zero GMT date) uses `post_date` as site wall-clock |
| author | User | see *Authors* |
| category (with parents), tag | Term (category hierarchy kept), Term | archive paths `/category/parent/child` and `/tag/slug` match WordPress's defaults |
| comment | Comment | threading (`parent`), status (approved / pending / spam / trash), author name, email, URL, IP, date; body converted like classic content |
| pingback, trackback | — | skipped, counted in the report |
| nav menu + items | Menu + MenuItems | order, nesting, target; items pointing at imported posts / pages / terms link to their new paths. Menu *locations* are theme settings, not in the export: reported |
| attachment (image) | Media | the file comes from `--uploads-dir` or an [uploads archive](#an-uploads-archive), or is downloaded from its URL; alt text kept, caption carried into the image blocks that show it |
| attachment (PDF, text, CSV) | [Site file](site-files.md) | served at its old address, so old links go on working; its bytes come from where an image's do. See [Files](#files) |
| attachment (any other type) | — | reported; links to it keep pointing at the old site, unless a site file holds its address. See [Files](#files) |
| `_thumbnail_id` | featured image | |
| `_wp_old_slug`, the old permalink | Redirect | see *Old URLs* |
| other post meta | — | only meta with a Ferropress field is read; the rest is listed (key names, once per key) in the report |
| reusable block (`wp_block`) | inlined where used | a reusable block that shows itself (directly or through others) is shown once, as WordPress does |
| custom post types | — | reported per type with a count |

### Authors

Each export author becomes a Ferropress user — matched first to an existing user
by email, then by login, so a re-run or a site that already has the person does not
create a duplicate. A matched user is *adopted*: the import links content to them and
never changes their account. WordPress password hashes are **never** imported: they
are not in the export, and a hash from another system would be a login nobody chose.
An imported user has no password and cannot sign in until an administrator sets one
or sends a reset. The role is `author` by default (`--author-role` to choose
another); WordPress roles are not in the export.

A login Ferropress does not accept as a username (WordPress allows spaces, `@` and
dots) becomes its slug form (`Jane Doe` → `jane-doe`, `José` → `jose`; a username is
ASCII, so letters of other scripts are dropped, and a login with none left is `author`), reported as
`author_renamed`; when another author of the same export already took that form, it
gets the first free `-2`, `-3`… suffix. An account matched by username alone whose
email is not the export's is still adopted, with `author_matched_by_login`, as it
may be someone else's. An author with no usable email gets `<username>@import.invalid`
(the `.invalid` name can never deliver mail), reported as `author_email_missing`, so
an administrator can set the real one.

An account the import makes gets its author address (its archive, `/author/<address>`) from
its display name, as every new account does: `Ada Example` → `/author/ada-example`, with a
`-2`, `-3`… suffix when another account has it. WordPress's own address (`/author/<nicename>`)
is made from the login, and a site that hid its author archives may never have shown it, so it
is not reused; it redirects instead (*Old URLs*). An adopted account keeps the address it has.

### Idempotency

Every object the import creates or adopts is recorded in an `ImportRecord` keyed by
the source and the WordPress id (`wp:<site>:<kind>:<id>`, where `<site>` is the old
site's host and install path, `example.com/blog`), with a fingerprint of the source
data and a stamp of the Ferropress object as the import left it:

```
type ImportRecord {
    key: String @unique       # wp:example.com:post:42
    source: String @indexed   # wp:example.com
    kind: String              # author, author_id, term, category_id, media, post, page, comment, menu, redirect
    target_type: String       # the Ferropress type written (User, Term, Media, Post, …)
    target_id: u64
    fingerprint: String       # SHA-256 of the source fields the object is made from
    stamp: String             # SHA-256 of the object's fields as the import wrote them
    adopted: Bool             # an existing object the import matched, never changed
    imported_at: DateTime
    converter: u64            # posts and pages: the converter version that made the body
    lossy_codes: String       # posts and pages: the codes that conversion reported, comma-separated
}
```

A re-run:

- skips an object whose source is unchanged (a second run of the same file writes
  nothing), and keeps the stamp it recorded, so an edit made in Ferropress meanwhile
  is still an edit when the source later changes,
- updates one whose source changed, unless the Ferropress copy was edited since the
  import (its stamp no longer matches), which is reported as `edited_locally` and
  left alone (`--overwrite` to replace it),
- does not bring back an object deleted in Ferropress since the import
  (`deleted_locally`; `--overwrite` imports it again),
- leaves alone a post or page whose author's account was deleted in Ferropress
  since the import (`author_deleted`): deleting the account gave its entries to
  someone, and rewriting them would take that back. A new entry of theirs is the
  importing user's, with the same code. `--overwrite` imports the author again, and
  their entries with them,
- never changes an adopted object, nor a user the import created (an account is its
  person's to edit); a media item's file is not fetched again, only its alt text
  and old upload paths are updated.

A post's or page's fingerprint also covers what its references resolved to on this
site: its author, featured image, terms and parent page, each attachment its body
names, and the path of each entry it links to. A re-run whose source is unchanged
still writes the entry again when one of those now resolves differently, such as an
image that failed to download last time, a linked post that failed and was
imported now, or a linked [file](#files) this site now serves, with the same `edited_locally` rule.

Block uids are fresh on every conversion, so the fingerprint is of the source,
not of the converted tree. Each field is fed to the hash length-prefixed, so it is
stable across Ferropress versions: a newer converter does not change the fingerprint,
and whether it rewrites posts imported by an older one is decided apart (*Re-running
after an upgrade* below). The editor's bookkeeping meta (`_edit_lock`, `_edit_last`,
`_pingme`, `_encloseme`, `_wp_trash_meta_*`, `_wp_desired_post_slug`,
`_wp_old_date`) and the oEmbed caches (`_oembed_*`) are not part of the fingerprint
and are not listed in the report: they record who had the editor open and when, or
cache what an embed's provider answered, not content. A Scheduled post that has gone
live since the import still counts as unchanged.

### Closed comments

An entry's `<wp:comment_status>` says whether it takes comments, and the import sets the
entry's setting from it: closed for anything but `open`. WordPress exports most pages
closed, so most imported pages are too; open one in its editor (Discussion) to let visitors
comment on it. WordPress's *Automatically close comments on posts older than N days* is a
site setting, not in the export, so a post it closed by age arrives open.

Ferropress 0.13.0 and older imported every entry open. A re-run follows the rules above:
only a closed entry's fingerprint takes in its status, so the entries WordPress closed count
as changed and every other entry stays unchanged. A closed one that is as the import left
it is updated, and its comments closed. One edited in Ferropress since is left as it is
(`edited_locally`), and when its comments are open here the report says so too
(`comments_left_open`): close them in its editor, or re-run with `--overwrite` to take the
export's version of the whole entry. Closing or reopening comments here is itself an edit,
so a later re-run never undoes it.

### Re-running after an upgrade

A newer Ferropress may convert a body better than the one that imported it: 0.9.0
made columns, rows and spacers into layouts where 0.8.0 flattened them. A post's or
page's record says which converter made its body (`converter`, a version this build
names as `CONVERTER_VERSION`) and the codes that conversion reported (`lossy_codes`).
A record written before these were kept (0.9.0 and older) counts as version 0, the
oldest converter.

A re-run converts every body again anyway (the fingerprint needs what its references
resolve to), so it can compare. An entry whose source is unchanged is **converted
again** when its last conversion reported a code this one no longer does for the same
body: something the last converter lost that this one carries over. A code this converter
reports under another name, for the same loss, does not count: converter 2
reports forms as `form_found` ([Forms](#forms)). A code this converter reports for
something it now carries over better does count, even where the old code is still
reported for something else in the body: converter 4 removes tracking pixels
(`tracking_pixel_dropped`), which converters before it made links and reported as
`external_image`, so an entry with one is converted again (`reported external_image
(for a tracking pixel)`). Converter 5 makes buttons where
converter 4 left their links in a paragraph: an entry converter 4 or older made whose
body now holds a button counts as having reported `button_flattened`, so it is converted
again. Converter 6 keeps the [alignment](#text-alignment) of paragraphs and headings that
converter 5 and older dropped: an entry they made whose body now holds an aligned one
counts as having reported `text_align_dropped`. Converter 7 gives a block the
[block style](#block-styles) the active theme declares for its look, which converter 6 and
older dropped: an entry they made whose body now holds a style counts as having reported
`style_lost`. Converter 8 reads a [Divi Builder](#divi-builder) body as its layout, where
converter 7 and older removed each of the builder's shortcodes and kept only their text: an
entry they made whose body is Divi content counts as having reported `divi_flattened`.
Converter 9 keeps a text link's new window (`target="_blank"`), which converter 8 and older
dropped: an entry they made whose body now holds such a link counts as having reported
`link_window_dropped`. Converter 10 makes a [layout](#columns-rows-and-spacers) of a
media-and-text block and keeps a layout's wide or full width, where converter 9 and older
flattened the one and dropped the other: an entry they made whose body holds one counts as
having reported `media_text_flattened` or `layout_width_dropped`. Converter 11 keeps the
[font size](#font-sizes) of a paragraph or heading, which converter 10 and older dropped: an
entry they made whose body now holds one counts as having reported `font_size_lost`. Converter
12 reads a [Divi page with block-editor markers left in it](#divi-builder) as Divi content,
where converter 11 and older read the markers as blocks and lost the rows, columns and modules
around them: an entry they made whose body holds such markers counts as having reported
`divi_page_misread`. Converter 13 shows the picture an image names itself where a
caption or block names another attachment, where converter 12 and older showed the other
one ([Content conversion](#content-conversion)): an entry they made whose body now shows
another picture counts as having reported `image_id_overridden`. Converter 15 keeps the
[colour](#text-colour) of words, which converter 14 reported (`style_dropped`) and older ones
dropped without a word: an entry they made whose body now holds a coloured word counts as
having reported `text_color_lost`. Converter 16 keeps the [read-more break](#read-more),
which converter 15 and older removed and reported (`more_tag`): an entry they made whose
body now holds a break counts as having reported it, and one whose only breaks this
converter removes too (`more_dropped`, the same loss renamed) is not converted again.
Converter 17 (0.15.0) imports a [Lightbox Block gallery](#lightbox-block-galleries),
which converter 16 and older left out (`block_unsupported`): an entry they made whose body holds
one counts as having reported `lightbox_lost`. Converter 18 (also 0.15.0) keeps
[enlarge on click](#enlarge-on-click) on images and galleries, which converter 17 and older
dropped without a word (17 linked a Lightbox Block gallery's pictures to their files instead):
an entry they made whose body now holds a picture or gallery that enlarges counts as having
reported `enlarge_dropped`. Converter 19 (the release after 0.15.0) gives a link's words
their own [colour](#text-colour), or none, where converters 15 to 18 put the colour of the text
around the link on them and dropped a block's *Link* colour, and reads `unset`, and `revert`
on anything but a link, as the colour around the element, where those took them for none: an entry they made in which some
words come out in another colour now counts as having reported `link_color_forced`.
For a version-0 record, which kept no codes, what it reported is worked out from what each version
changed: a body that now holds a layout or a spacer was flattened
(`layout_flattened`), unless its stored body already holds one (it was imported by
0.9.0, whose conversion this is). It is converted again only when it is as the
import left it: an entry edited in Ferropress since (its stamp differs), or in the
trash, is left alone and nothing is said about it; `--reconvert` lists those.

`--reconvert` (the admin's *Convert unchanged posts again*, MCP's `reconvert`, a job
body's `reconvert`) converts every post and page whose source is unchanged again,
whether or not this converter does better, and writes it. One edited in Ferropress
since is reported `edited_locally` and left alone, unless `--overwrite` is given too;
one in the trash is `trashed_not_updated`. `--overwrite` alone never rewrites an
unchanged entry.

Each entry converted again is counted as updated and reported `reconverted` (a Note),
saying why: `reconvert was asked for`, or which codes its last conversion reported,
by which converter, that this one no longer does, or both. The conversion's own
findings follow, as for any entry written. The record then holds this converter and
its codes, so the next run finds nothing to do. A dry run reports the same, as
`would be converted again`, and writes nothing. Only posts and pages are converted;
comments, menus and the rest are not affected.

### Dry runs

`--dry-run` does the whole conversion and prints the full report, and writes
nothing. It reads the store (records, users, terms, slugs, redirects) to say what
would be created, updated or left as a conflict, and fetches no media: an image is
counted as one that would be imported, and links to it convert as if it were.

### Old URLs

An imported post or page whose old permalink path differs from its new path gets a
301 `Redirect` from the old path; so does each `_wp_old_slug` (the old permalink with
its last segment, the slug, replaced by the old one; a permalink that does not end in
the slug has no old-slug path to redirect, reported as `old_slug_not_redirected`).
Attachment pages redirect to the image. Old upload URLs — the original file and every
size variant WordPress made (`name-300x200.jpg`, `name-scaled.jpg`,
`name-rotated.jpg`, edited copies `name-e1700000000000.jpg`, the pre-`-scaled`
original) — become media aliases of the imported media item, under each uploads
folder the old site served from its own hosts, so links from elsewhere keep working.
(Uploads served from another host, as a WordPress.com site's are from
`<site>.files.wordpress.com`, get no aliases: requests for them never reach the new
site.) An old permalink's runs of `/` are read as one, as WordPress reads them.
The old permalink's comments feed, `<old permalink>/feed/` (and `…/feed/atom/`), follows the
same redirect to the entry's own comments feed, so a reader subscribed to a post's comments
keeps them; sites imported before 0.15.0 need no re-run for it.
`/?p=123` links are rewritten wherever they appear in imported content, and answered when
they come from elsewhere (*ID links* below).
An author's WordPress archive, `/author/<nicename>` (with `/page/<n>`, `/feed` or
`/feed/atom` after it), 301s to the same place in the author's archive here, when nothing
else answers that path and the author has an archive (archives on, published posts). The
export does not carry the nicename, so this knows WordPress's default, made from the login
(`jane.doe` → `jane-doe`); an author whose nicename was changed in WordPress is not found, and
a redirect for it can be added in **Redirects**. A nicename that is a live author's address
here is that author's archive. Like the old site's own archive, the redirect confirms that a
login of that form wrote posts there, and an imported account's username is its WordPress
login: turning author archives off stops these redirects too. A redirect whose old path is
taken by content or by a redirect the import did not make is not created
(`redirect_refused`); nor is an alias set that clashes with one
(`aliases_refused`, the image is imported without them). A media item takes at most
200 aliases (the media service's limit); past that the rest are reported
(`aliases_truncated`).

### ID links

WordPress also answers links that name an item by its ID, or a date archive by its digits. On
a site with a WordPress import, a request for `/` with one of these parameters gets a 301:

| Link | Goes to |
|---|---|
| `/?p=<id>`, `/?page_id=<id>`, `/?attachment_id=<id>` | the post's or page's URL, or the image's or [file's](#files) own (as its old attachment page does); as in WordPress, any of the three finds any of them |
| `/?cat=<id>` | the category's archive |
| `/?author=<id>` | the author's archive (*Authors* above), while it has one |
| `/?m=<yyyy>`, `/?m=<yyyymm>`, `/?m=<yyyymmdd>` | the date archive, `/2016`, `/2016/01` or `/2016/01/04` (the release after 0.15.0) |

The target is looked up in the import records when the link is asked for, so it is the
item's URL as it is now, after any later slug change. No redirect rows are made.

- **Sites imported before this existed** (0.12.0 and older) need nothing for `p`, `page_id`
  and `attachment_id`: their records hold the IDs. Categories were recorded by slug only, so
  `/?cat=` answers 404 until the import is run again with the same export, which records
  their IDs along with whatever else a re-run does (*Idempotency*). Authors are the same:
  `/?author=` needs a run of 0.15.0 or later, which records author IDs
  (`author_id` records).
- **An ID that leads nowhere public** (never imported, or a draft, scheduled, private,
  trashed or deleted now) is the site's ordinary 404, the same for all of them, so it doesn't
  say which. WordPress answers 404 too.
- **A date without an archive** is that 404 too: no post published then, no such date
  (`?m=201613`), digits that are not a year, month or day (`?m=20161`; WordPress would read
  the year off it, and an hour off ten digits), date archives switched
  off, or a post or page whose own address is the archive's (`/2016`). Nothing is recorded for
  dates, so sites imported before this existed need nothing.
- **An image** is public here when a published post or page uses it, as its featured image or
  in its content. Any other is the same 404: one that only unpublished content uses, that
  published content only links to, that only a setting (the site logo), a widget or a form
  shows, or that nothing uses. IDs can be counted through, and an image's URL is otherwise
  known only to whoever was given it.
- **Several imports** can hold the same ID. The source whose address is the site's own (the
  *Site address* setting; `www.example.org` and `example.org` are two addresses) comes
  first, then the one imported first; an item that is not public leaves the link to the
  next.
- **Other parameters** (`utm_source` and the like) are carried to the target; the ID
  parameters, `m` and `post_type` are not. With several of them, the first of `p`, `page_id`,
  `attachment_id`, `m`, `cat`, `author` decides (in WordPress too an item comes before a date,
  and a date before a category or an author); one given twice counts by its last value.
  WordPress would list only category 3's posts at `/?m=201601&cat=3`; here
  it is the whole month.
- A value that is not a whole number above 0 (`?p=abc`, `?cat=3,4`) names no ID: the
  parameter is ignored, and the front page is served as without it. A number too large to be
  an ID is a 404. `m` is read by its digits alone, as WordPress does (`?m=2016-01` is
  January 2016); without any, or as `0`, it is ignored too.
- The 301 and the 404 carry `Cache-Control: no-store`. `/` itself is served as before. A CDN
  in front must keep the query string in its cache key for `/`: one that ignores it answers
  `/?p=1` with the front page it has stored, without asking Ferropress.

### Feed links

WordPress's plain feed addresses go to the feed that carries the same thing here, so a
reader subscribed to one keeps getting posts (the release after 0.15.0). On a site with a
WordPress import, a request for `/` with `feed` gets one 301, straight to the feed:

| Link | Goes to |
|---|---|
| `/?feed=rss2` (also `rss`, `rdf`, `feed`) | the site's RSS feed, `/feed.xml` |
| `/?feed=atom` | the site's Atom feed, `/feed.atom` |
| `/?feed=comments-rss2` (also `comments-feed`), `/?feed=comments-atom` | the site's comments feed, `/comments/feed` or `/comments/feed/atom` |
| with `p=<id>` or `page_id=<id>` | that post's or page's comments feed, `<its URL>/feed` or `…/feed/atom`, as in WordPress |
| with `cat=<id>` or `author=<id>` | the archive's feed, `<its URL>/feed` or `…/feed/atom` |

A redirect recorded at an author feed's address is followed. `atom` and `comments-atom` give
the Atom form of each, every other name the RSS one. The ID parameters read as in *ID
links*: which one decides, several imports, what is carried along (all but `feed`,
`withcomments`, `withoutcomments` and what an ID link drops), and `Cache-Control: no-store`.
Nothing is recorded, so no re-import is needed beyond what the IDs themselves need.

- **A target that isn't there** is the ID links' 404: an unknown or unpublished item, an
  author without an archive, an image or a file (they have no comments here).
- **A date** (`/?feed=rss2&m=201601`) is a 404 too: date archives have no feeds here.
- **The static front page** by its ID goes to its own comments feed (`/welcome/feed`); `/?feed=rss2`
  is the site's posts whatever the homepage shows. **The posts page** by its ID goes to the
  site's feed. Both as in WordPress.
- **`withcomments=1`** turns `/?feed=rss2` and `/?feed=atom` into the comments feed, as in
  WordPress. With a category or an author WordPress would list the comments on those posts;
  there is no such feed here, so the link goes to the archive's posts, as `comments-rss2`
  does there. **`withoutcomments=1`** asks WordPress for a feed holding just the post itself;
  there is none here either, so it goes to the post's comments feed.
- **An unknown or empty `feed`** (`/?feed=xml`, `/?feed=`) is ignored, as before.
- **A feed narrowed in a way ID links don't read**, with no ID beside it, is not redirected,
  and answers as it did before: a search's (`s`), a tag's (`tag`), several categories'
  (`cat=3,4`), or one by name, `year` or a `post_type` other than `post`. Sending its reader
  to the whole site's feed would subscribe them to posts they never asked for. Beside an ID it
  is carried along unread, as on an ID link.

### Search links

WordPress's search address works unchanged: `/?s=words` (and `/?s=words&paged=2` for the
next page of results) is Ferropress's own results page, on every site, imported or not. So a
search form an imported post or widget still holds, or a saved link to a search, keeps
working. An ID link in the same query wins (`/?p=12&s=x` goes to the post). A date does not
(`/?s=x&m=201601` is a search, as in WordPress, though not narrowed to that month). The results
are never cached and ask search engines not to index them; see [Search](themes.md#search).

## Applying an export

`ferropress_http::import::apply` writes an export through the admin services as the
importing user, and answers the report and what it did to each kind of object. The
command line:

```sh
ferropress-server import wordpress export.xml --as admin \
    [--uploads-dir /path/to/wp-content/uploads] [--allow-private-hosts] \
    [--author-role author] [--posts-page blog] [--dry-run] [--overwrite] [--reconvert] \
    [--fetch-external-images] [--data-dir … | --store remote …] [--blob-dir …] \
    [--themes-dir …]
```

- `--themes-dir` is the server's themes dir (`FERROPRESS_THEMES_DIR`, as for `serve`). The
  import converts for the site's active theme, found there or in its stored live revision
  as the server finds it: the theme's [block styles](#block-styles) are what a block's look
  maps to.

- `--blob-dir` is where the server keeps media files (`FERROPRESS_BLOB_DIR`, as for
  `serve`): the imported images are written there.
- `--as` names the existing user the import acts as, who must be an Administrator
  (see *Who may import*); any other role is refused before anything is
  written. Every write is that user's, authorized by the services exactly as their
  own request would be (the credential is recorded as `cli`).
- It opens the store the way the other one-shot commands do; with the embedded store,
  stop the server first. Scheduled posts are armed by the server's publisher, which
  picks up every Scheduled entry when it starts, so restart a server that was running
  against a remote store after an import that brought scheduled posts.
- Ctrl-C cancels it the way a cancel in the admin does (*Cancelling* below): it stops
  before its next object, prints the report of what it did, and running it again
  finishes it. It then exits non-zero, so a script can tell it from a finished run. A
  second Ctrl-C quits at once (exit 130), which may leave the object under way part-written.

### Who may import

Only **Administrators** may import, as in WordPress, from every entry point: the
command line's `--as`, Tools › Import in the admin, its API, and MCP's import tools.
An import makes and matches accounts, categories and tags, menus and redirects,
moderates comments, and writes posts and pages in every author's name, so it needs
nearly every capability there is; Administrators hold them all. The one check is the
`import_content` capability, which only the Administrator role holds: the import
code runs only for a caller that passed it, so no entry point can skip it. Anyone
else is refused with "only Administrators can import a WordPress export" (a `403`
over the admin's API, a `forbidden` tool error over MCP, an error from the command
line), before anything is written. In the admin, Tools › Import is
not in other roles' sidebar, and its address shows them the same message.

`--author-role` (`author_role` over the admin API and MCP) is unaffected: it is the
role given to the accounts the import makes for the export's authors.

The steps run in this order, each needing ids from the ones before: authors, terms,
media, posts and pages, comments, menus, redirects.

- **Terms**: `category` → the `category` taxonomy (parents first, so the hierarchy
  is kept), `post_tag` → `tag`. A term whose slug its taxonomy already has is adopted.
  Terms of other taxonomies (`post_format`, a plugin's) are not imported, reported
  once per taxonomy as `taxonomy_skipped`; `nav_menu` terms become menus.
- **Media**: images (the type is sniffed from the bytes), and documents, which become
  site files (see [Files](#files)). The file is read from
  `--uploads-dir` by its uploads path (`2024/03/cat.jpg`; for an attachment with no
  `_wp_attached_file`, as in a WordPress.com export, the path after
  `/wp-content/uploads/` in its URL, else its year and month folders and name) when
  given; from the admin or MCP, from an uploads archive in the same way when one was
  sent (see *An uploads archive*); else fetched
  from the attachment's URL over HTTP(S) (see *Media downloads*). The alt text is
  `_wp_attachment_image_alt`. The attachment's excerpt, its caption, goes where
  WordPress shows it: into the image and gallery blocks that use the attachment (a
  Ferropress media item has no caption of its own). An image that cannot be read or
  stored is `media_failed`, a document `file_failed`, an attachment of a type the import
  does not add `non_image_attachment`, and links to them keep pointing at the old site
  (`media_unresolved`). Uploads files no attachment in the export claims (an export
  of posts only) are not fetched: they are `media_unresolved` where used.
- **Posts and pages**: links between them need each one's new path before any is
  written, so the importer first works out every path (the slug; a page's path under
  its parent's), converts every body against them, and writes in order, parents
  first. When a path turns out different (a slug that was taken, an item that
  failed), the posts that link to it are converted again and saved. The slug is
  WordPress's, decoded; an empty one (a draft never named) comes from the title, and
  from `post-<id>` / `page-<id>` when the title has none. Two items of the export at
  one address (posts and pages share one address space) keep the first in write
  order there; the next gets the first free `-2`, `-3`… suffix, as WordPress would
  give it (`slug_changed`). A slug held by content the import did not make is
  `slug_taken`, and that item is not imported. The author is
  the imported user (creating in someone else's name needs `EditOthersContent`, and
  publishing it `PublishOthersContent`, the services' own gates). A private post is
  created private directly (the create services accept `private` as a first status,
  a publish act like `published`); a trashed one is created as a draft and moved to
  the trash. An excerpt over the 1000-character limit is cut (`excerpt_truncated`).
  A page's WordPress template (`_wp_page_template`) is mapped by name to the active
  theme's [page templates](themes.md#page-templates): the file name is taken from
  the path, lowercased, `.php` dropped, `_` and spaces made `-`, and a leading
  `template-`, `page-` or `wp-custom-template-` removed, so `templates/chapter.php`,
  `page-chapter.php` and `template-chapter.php` all name `chapter`, and
  `page-wide.php` names the built-in Full width. `default` (or none) is the
  default template. A name the active theme declares is applied; one it doesn't is
  reported (`page_template_unmatched`) and not applied, so declare it in the theme
  and import again, or pick a template in the editor. A template chosen in
  Ferropress is kept when the import updates the page (WordPress naming none, or
  one the theme lacks, changes nothing), and choosing one counts as a local edit.
- **Comments** are plain text in Ferropress: a body is converted like classic content
  and stored as its text, paragraphs separated by a blank line
  (`comment_as_text` when it had links, formatting or images), cut to 10,000
  characters (`comment_truncated`). They are written by
  the moderator service (`CommentModerate`) with their WordPress status, date,
  author name, email, URL and IP, parents first; a comment whose parent is not in the
  export becomes top-level (`comment_parent_missing`), and one left by a WordPress
  user is linked to that user's account. A comment stays on the post it was made on,
  so it is recorded under its post and its own id together: a site rebuilt at the
  same address (the source key is the address) that numbers its comments from the
  same ids again has comments of its own, each imported on its own post. A comment
  WordPress moved to another post (its id kept) is imported on the new post, and
  the copy imported before is left on the old one (`comment_moved`, when the old
  post is in the export and no longer has it); delete it there if it should go.
  (A rebuilt site that also numbered its posts again can look the same; the
  warning says so.) Comments recorded by an earlier version, under their id alone,
  are still found as themselves; one of those deleted in Ferropress since is taken
  as the comment it was, and is not imported again (`deleted_locally`),
  wherever the export now puts a comment with that id. An empty name becomes `Anonymous`; an
  email or URL Ferropress would not accept from a visitor is dropped
  (`comment_field_dropped`).
- **Menus**: one per `nav_menu` term, its items in order and nesting. An item that
  points at a post, page or term the import did not bring keeps the old URL as a
  custom link (`menu_item_unresolved`). A menu whose slug Ferropress already has,
  with no record of the import making it, is adopted and its items left alone
  (`menu_adopted`). What a Ferropress menu cannot hold is fitted to it rather than
  losing the menu: an item nested deeper than menus go moves up to the deepest level
  under its ancestor there (`menu_flattened`); a link the menu service refuses
  (`javascript:` and other unsafe schemes) and items past the 500-item limit are left
  out (`menu_item_dropped`). A menu whose items are still refused is not kept
  (`menu_failed`), so a later run makes it whole.

### The posts page

A WordPress export doesn't carry the site's options, so it doesn't say which page listed the
posts (WordPress's `page_for_posts`, set under Settings › Reading). The import can be told,
by that page's path on the old site: `--posts-page blog` on the command line, `posts_page` in
the admin API's job body (`POST /admin/api/import/jobs`) and MCP's `import_wordpress`, and the
**Posts page** field on Tools › Import. The path is given as it was in the old site's address,
with or without slashes (`blog`, `/blog/`; `news/blog` for a page under another), and
percent-encoded or not. A blank field or argument names none (the CLI's `--posts-page` takes a path, so leave the flag out instead). `/` alone, an empty segment (`news//blog`) or
whitespace is refused before the run starts (a 400 on `posts_page`, an `invalid_input` over
MCP, an error from the CLI). A job answers the path it was given as `posts_page`.

At the end of the posts-and-pages step, once every page is imported, the page of the export at
that path (its slug under its parent pages' slugs; of two at one path, the published one) is
looked up in what the run made of it (its import record, so it is always the page this export
made, wherever its Ferropress path ended up), and its id saved as `reading.page_for_posts`
through the Settings service as the importing user, validated exactly as a save on the Settings
screen: the page must be published, and not also the homepage. A dry run saves nothing and
says what it would set, foretelling the same refusals from the export (a page that isn't
`publish` in the export, or one that is the homepage now). What keeps it from being set is an
Error finding, and the rest of the import stands: `posts_page_not_found` when no page of the
export has that path, `posts_page_not_set` when the page wasn't imported or the setting was
refused (a draft, private or trashed page). When it is set, `posts_page_set` (a Note) names the
address the posts are listed at, and adds that it takes effect only while the homepage displays
a static page (`reading.show_on_front` = `page`) when the site's homepage shows the latest posts.
A re-run sets it again, to the same page.

The homepage itself (WordPress's `page_on_front`) is picked in Settings › Reading. Its own
address then redirects to `/`, as it did on WordPress ([The static front
page](themes.md#the-static-front-page)).

### Curly quotes

WordPress shows `"quotes"`, apostrophes and `--` dashes curled (its `wptexturize`), so a
WordPress site's pages read “quotes”, it’s and —. Ferropress does the same, at display time,
when the site's **Typography** setting is on (`formatting.texturize`, Settings › Formatting);
what the import stores stays exactly as the export had it, so the editor shows what was
typed. See [Curly quotes](themes.md#curly-quotes) for what is curled and what is not.

The setting is off on a new site. An import turns it on when it has never been stored: once
the run is over (a cancelled one too), if the site holds an import record from WordPress and
no `formatting.texturize` row exists, `true` is saved and `typography_curled` (a Note) says
so. A dry run saves nothing and says it would. Once the setting is stored, by an import or by
the owner, no import changes it: an owner who turns it off keeps it off. (Saving Settings
while the switch is still off on a new site stores nothing for it: a default is not a choice,
so a later import still turns it on.) A site imported
before the setting existed is turned on the same way when the server starts.

### In the admin and over MCP

Tools › Import in the admin, and MCP's `import_wordpress` ([docs/mcp.md](mcp.md#wordpress-import)),
run the same apply as the CLI, as the signed-in user (or the token's), who must be an
Administrator (see *Who may import*). An export of up to 64 MiB is uploaded once
(`POST /admin/api/import/uploads`), parsed at once (a file that is not an export is refused
then), and held in memory for its owner for an hour after its last use; a new upload replaces
theirs. Each run of it (`POST /admin/api/import/jobs`: a dry run, the import, a re-run) is a
**job** in the background. Its job body takes `dry_run`, `overwrite`, `reconvert`
(*Re-running after an upgrade* above), `fetch_external_images` (*Images from other
sites* below; the admin's *Download images from other sites*), `author_role`,
`posts_page` (*The posts page* above) and `uploads_archive_id` (*An uploads archive* below). Its progress is the step it is on (of seven: authors, terms, media,
entries, comments, menus, redirects; the posts page is set at the end of entries) and how many of that step's objects are done. When it finishes it holds
the outcome: the tally and the findings (paged, or by level). Every Administrator sees every
job (each names who started it); an upload is only its owner's. A job is kept for an hour after
it ends (the newest 20).

**One import runs at a time on a site**, dry runs included: two at once would plan against the
same records and both write, and a dry run beside an import would report against records
changing under it. Another start meanwhile is refused (409), and the refusal says what is
running so the caller can act on it: its message names whose dry run or import it is, of which
file, the step it is on and its job id, and the body carries the job itself
(`{"error", "running_job": JobView}`; over MCP, `running_job` beside `error` and `message`). The
admin screen shows that job with its progress and a Cancel button.

**Cancelling.** Any Administrator may cancel a running job, whoever started it
(`POST /admin/api/import/jobs/{id}/cancel`, MCP's `cancel_import_job`, Cancel on the admin
screen). The job looks for a cancel before each object, never in the middle of one, so every
object is either written with its record or not touched; an image download under way is
dropped at once, before any of it is stored. Until it has stopped the job is `running` with
`cancelled_by` set; then it ends `cancelled`, with the result of what it did, and a finding
`import_cancelled` names who cancelled it and the step it stopped in. What it imported before
then stays, recorded, so the site is consistent and running the export again finishes it (it
finds those objects unchanged and carries on). A cancelled dry run wrote nothing, and its report
covers only what it reached. A cancel that comes after the last object is too late to leave
anything out: the job ends `done`. Cancelling a job that has ended is a 409.

Uploads and jobs live in the server's memory (an uploads archive on its disk, without a
name): a restart forgets them, and stops a running
import partway; the object being written then may be left without its record, so running
the export again may report it as adopted or a conflict. Running the export again finishes
it, since re-runs pick up where the records say. A job keeps the role its user had when it started. Media is
fetched from public addresses only; the CLI's `--allow-private-hosts` has no admin or MCP
counterpart.

### An uploads archive

An export names its images by their addresses on the old site. When that site is gone, the
admin and MCP take an archive of its `wp-content/uploads` folder beside the export (the
release after 0.15.0), as the command line takes the folder itself with `--uploads-dir`: a
**zip**, a **tar.gz** or a plain tar. The folder may be the archive's top (year folders, or
the files of a site that keeps none), `uploads/`, `wp-content/uploads/`, or a
`wp-content/uploads/` further down in a backup of the whole site. Files are matched as
`--uploads-dir` matches them, by their uploads path (`2024/03/cat.jpg`). A file the archive
lacks, or whose copy there can't be read, is fetched from its URL; when that fails too it is
`media_failed` (`file_failed` for a document), saying both. A dry run reads no file; it reports each one the archive lacks
(`media_not_in_archive`).

**Sending it.** On Tools › Import, *Add uploads archive* appears once an export is chosen.
Over MCP, `add_import_archive` ([docs/mcp.md](mcp.md#wordpress-import)). Both send it in
parts, so no request is large (each is held in memory, and passes any proxy in front of the
site):

- `POST /admin/api/import/archives` `{ "name", "size" }` announces it and answers
  `{ "archive": { "id", "name", "size", "received", "ready", "files" } }`.
- `PUT /admin/api/import/archives/{id}?offset=<received>` adds a part of at most 16 MiB (the
  admin sends 8). A part sent again because its answer was lost changes nothing; one that
  would leave a gap is a 409 saying where to go on.
- The part that completes it has its list of files read: it is then `ready`, or refused with
  the reason and dropped (asking again within the hour says the reason again). When the
  server's disk has no room for it, it is kept, and sending the last part again tries again.
- `DELETE /admin/api/import/archives/{id}` drops it.

Each user holds one at a time: a new one replaces theirs. It is dropped as soon as an import
with it has finished. After a dry run, a cancelled import or a failed one it is kept for an
hour after its last use, so the next run can go on with it.

**Limits.** The archive is never in memory, nor unpacked into a folder: it is one unnamed
temporary file in the blob folder (`FERROPRESS_BLOB_DIR`), whose disk has room for the
site's images, and the import reads one file at a time out of it. The system frees such a
file when the server closes it or ends, however it ends, so nothing is left behind by a
crash. What bounds an archive is therefore that disk:

| Limit | Value |
|---|---|
| One archive | 4 GiB |
| The archives held for all users together: the size they were announced with, and a tar.gz's unpacked size once it has arrived | 8 GiB, and one more being unpacked |
| A tar.gz unpacked (it is unpacked to a second temporary file, as its files can't be read out of order) | 8 GiB |
| What one import reads out of an archive | 8 GiB |
| Files, folders and links in it | 200,000, their list at most 48 MiB. A tar with sparse files (`tar --sparse`) is refused |
| One image or document | 25 MiB, as for any upload |

A larger uploads folder goes in several archives, by year say: import once with each (a
picture not found in one is `media_failed` until the run that has it), or use the command
line.

An archive is untrusted input. Sizes are counted as the bytes come out, never taken from
what it declares. One with a path that leaves its folder (`..`, an absolute path, a drive
letter) or an encrypted file is refused whole; a link in it is never followed.

### Files

A WordPress media library also holds files that are not images. The import brings the ones
that are plain documents, **PDF, text (`.txt`) and CSV**, in as [site files](site-files.md)
at the address they had (`/wp-content/uploads/2024/03/report.pdf`; one a CDN served goes
where WordPress kept it), and makes links to them local (the release after 0.15.0).

**No other type is added.** A site file runs on this site's own address, with the reach a
theme's scripts have, so an HTML page, a script, a stylesheet, an SVG or an XML file from an
export must be looked at first. Each is `non_image_attachment`, naming the address to upload
it at under **Site → Site files**; import again after that. Video, audio, office documents
and archives are types a site file can't have. Adding files also takes the `ManageSiteFiles`
capability, which every Administrator has.

**Nor is one at the site's root or in a hidden folder.** An export says itself where its files were, and a
file there can speak for the whole site (`/ads.txt`, a
certificate authority's check under `/.well-known/`). A document there is
`non_image_attachment` too, for you to upload if it belongs there.

**Links.** Whenever a site file holds the path a link to the old site names, however it came
to be there, the link becomes that path here, its query and fragment kept (`#page=3`): in
posts and pages, menus and old attachment pages. So a standalone page (`/tool.html`) uploaded
by hand before the import, or before a re-run, is linked locally too. A re-run writes an entry
again when a file it links to has come here since, or gone, with the usual `edited_locally`
rule.

**What is here is kept.** A file already at the address is taken as the attachment, whatever
its type or contents, and never fetched or written over, with `--overwrite` too: replace it
under Site files. One deleted here stays deleted (`deleted_locally`; `--overwrite` brings it
back).

**When it can't be.** `file_failed` says why: the file can't be read or fetched, what came
back is a web page rather than the document (as a site that is gone often answers), the
address is one a site file can't have (a space or accented letter in the name) or something
else holds it, the site has as many files as it may hold ([limits](site-files.md)), or a text
or CSV file isn't UTF-8 (one saved by an older Excel, say: save it as UTF-8 and upload it
under Site files). Links to it keep pointing at the old site. A dry run, which reads no file,
reports the address and the number of files.

### Media downloads

The URLs fetched come from the export, which is whoever started the import's input,
so a download must not reach what the server can reach and they cannot: its own
loopback services, the cloud metadata service at `169.254.169.254`, the network
behind it. Every connection a download makes resolves its host first and is refused
unless every address the host has is a public one: not loopback, private (`10/8`,
`172.16/12`, `192.168/16`), shared (`100.64/10`), link-local (`169.254/16`,
`fe80::/10`), unique-local (`fc00::/7`), multicast, reserved, documentation or
benchmarking space, nor IPv6 outside global unicast or embedding such an IPv4
address (`::ffff:…`, 6to4). An address written in the URL goes through the same
check, and so does each redirect hop, since every hop resolves through it; the
connection is then made to the address checked, so a name cannot answer differently
in between. No proxy from the environment is used. A download follows at most 5
redirects, takes at most 2 minutes (15 seconds to connect) and 25 MiB; a refused or
failed one is `media_failed` (`file_failed` for a document) with the reason, and the import goes on.

The admin screen and the MCP tool always refuse non-public hosts. The command line
does too unless `--allow-private-hosts` is given, for an old site on the operator's
own network; `--uploads-dir` reads attachments from disk and fetches none of them
(images from other sites, below, still come from the web).

### Images from other sites

An image a post or page shows from another site (a CDN, an image host, anything that is
not the old site's own) is by default a link to it (`external_image`): Ferropress shows
only its own media. Asked to (`--fetch-external-images`, a job body's or MCP's
`fetch_external_images`, the admin's *Download images from other sites*), the import
downloads each such image into the media library before the posts and pages are
converted, and shows it from there, as an image (`external_image_fetched`, a Note naming
its source). The source is an `<img>` `src` that is `http`, `https` or `//` (taken as
`https`), at most 2048 characters; a tracking pixel is removed rather than fetched
(`tracking_pixel_dropped`).

- A download is a media download as above: the same host policy (public addresses only,
  unless the CLI's `--allow-private-hosts`), redirect, time and 25 MiB limits; the bytes
  are stored only if the media upload recognises them as an image. One that fails, or
  is not an image, stays a link and is reported (`external_image_not_fetched`, a
  Warning with the reason); the next run that asks tries it again.
- Each image is fetched once per import, however many posts show it, and kept in the
  import's records by its URL (`media`, `url:<URL>`). A re-run finds it there and
  fetches nothing again, with the option or without it: what was fetched stays shown
  from the media library. The same picture at another URL is another image.
- One deleted here since is not fetched again: a run without the option shows the link
  and says nothing more; one with it reports it (`deleted_locally`) and shows the link;
  with `--overwrite` too, it is fetched again (`--overwrite` alone does not fetch it).
- The images are fetched for every post and page in the export, before each is planned:
  a post edited here since, which the run then leaves alone (`edited_locally`), still has
  its images fetched, ready for a run with `--overwrite`.
- A dry run with the option predicts each download (`external_image_fetched`) and makes
  none, so it cannot tell which would fail.
- Only post and page bodies: an image in a comment stays a link.

### What the apply layer reports

Besides the conversion codes below, writing the export reports these. An Error is an
object not imported; the rest were imported with what is said changed or left out.

| Code | Level | Case → what happens |
|---|---|---|
| `import_cancelled` | Warning | the run was cancelled (by whom, in which step) → what came before stays; running it again finishes it |
| `edited_locally` | Warning | the source changed (or its links did, or `--reconvert` asked) but the Ferropress copy was edited since the import → left alone (`--overwrite` replaces it) |
| `reconverted` | Note | an unchanged entry converted again (or, in a dry run, that would be): `reconvert` asked for it, or its last conversion reported codes this converter no longer does → written with this conversion; the message says why |
| `deleted_locally` | Warning | the object was deleted in Ferropress since the import → not brought back (`--overwrite` imports it again); an image fetched from another site is a link again (reported only when the run asks to fetch images) |
| `external_image_not_fetched` | Warning | an image from another site the import was asked to fetch could not be (the host refused or failed, it was too large, it is not an image) → it stays a link to it; the reason in the message ([Images from other sites](#images-from-other-sites)) |
| `author_renamed` | Warning | a login Ferropress does not accept as a username → its slug form |
| `author_matched_by_login` | Warning | an account matched by its username alone, whose email differs from the export's |
| `author_email_missing` | Warning | an author with no usable email → `<username>@import.invalid` |
| `author_failed` | Error | the user service refused the account → content by them is the importing user's (`author_missing`) |
| `author_deleted` | Warning | the item's author was deleted in Ferropress since the import → an imported entry is left as it is; a new one is the importing user's |
| `author_missing` | Warning | an item's author is not an imported user → the importing user is its author |
| `term_parent_missing` | Warning | a category whose parent is not in the export → top level |
| `term_failed` | Error | the term service refused the term |
| `taxonomy_skipped` | Warning | a taxonomy Ferropress does not have (`post_format`, a plugin's) → its terms are not imported, once per taxonomy |
| `post_type_skipped` | Warning | a custom post type → not imported, once per type with a count (a form plugin's form post type is reported per form, as `form_found`: see [Forms](#forms)) |
| `attachment_metadata_unreadable` | Warning | an attachment's serialized metadata does not decode → its size variants are unknown (no aliases for them) |
| `non_image_attachment` | Warning | an attachment that is not an image, nor a document the import adds as a [site file](#files) (or the importing user may not manage site files) → not imported |
| `file_failed` | Error | a PDF, text or CSV file that could not be read, fetched or stored, or whose old address no site file can have ([Files](#files)) |
| `media_failed` | Error | an image that could not be read, fetched or stored |
| `media_not_in_archive` | Warning | in a dry run, an image or document the [uploads archive](#an-uploads-archive) lacks → the import will try its URL |
| `aliases_refused` | Warning | an image's old upload paths clash with an existing alias → imported without them |
| `aliases_truncated` | Warning | more than 200 old upload paths → the first 200 kept |
| `password_removed` | Warning | a password-protected post → Private when published or scheduled; otherwise its password is dropped |
| `sticky_dropped` | Note | a sticky post → an ordinary one |
| `meta_skipped` | Note | post meta Ferropress has no field for → listed once per key |
| `slug_changed` | Warning | another item of the export has its address → the next free `-2`, `-3`… suffix |
| `slug_taken` | Error | its address is held by content the import did not make → not imported |
| `item_failed` | Error | the post or page service refused it |
| `posts_page_set` | Note | the page at the `posts_page` path is (or, in a dry run, would be) the posts page, with a caveat when the homepage doesn't display a static page |
| `posts_page_not_found` | Error | no page of the export has the `posts_page` path → the posts page is not set |
| `posts_page_not_set` | Error | the page at the `posts_page` path wasn't imported, or the Settings service refused it (not published, or the homepage) → the posts page is not set |
| `typography_curled` | Note | the typography setting had never been stored → it is (or, in a dry run, would be) turned on, so quotes and dashes show curled as WordPress showed them ([Curly quotes](#curly-quotes)) |
| `not_trashed` | Warning | a trashed item was imported but could not be moved to the trash |
| `trashed_not_updated` | Warning | the source changed but the Ferropress copy is in the trash → left alone |
| `links_not_updated` | Warning | a post linking to an item whose path changed could not be saved again → its links point at the predicted path |
| `featured_image_missing` | Warning | the featured image was not imported → none set |
| `page_terms_dropped` | Note | a page with categories or tags → Ferropress pages have no terms |
| `page_parent_missing` | Warning | a page whose parent was not imported → top level |
| `excerpt_truncated` | Warning | an excerpt over 1000 characters → cut |
| `page_template_unmatched` | Warning | a page's WordPress template names one the active theme does not declare (or no name a theme could declare) → not applied: a new page gets the default template, an updated one keeps its own |
| `comments_left_open` | Warning | WordPress closed the entry's comments, but it is left as it is (edited here since the import, or its author was deleted here) and they are open here |
| `comment_parent_missing` | Warning | a reply whose parent is not in the export → top level |
| `comment_field_dropped` | Warning | an email, URL or IP Ferropress would not accept from a visitor, or a name over 100 characters → dropped |
| `comment_as_text` | Note | a comment with links, formatting or images → its text |
| `comment_truncated` | Warning | a comment longer than Ferropress's 10,000 characters → its first 10,000 |
| `comment_failed` | Error | the comment service refused the comment |
| `comment_moved` | Warning | a comment imported before on another post, which in this export no longer has it (WordPress moved it, or a rebuilt site numbered its posts again) → imported on its new post; the one imported before is left on the old one |
| `pingback_skipped` | Note | pingbacks and trackbacks → not imported, counted once |
| `menu_adopted` | Note | a menu slug Ferropress already has → that menu kept as it is |
| `menu_item_unresolved` | Warning | an item pointing at something not imported → the old URL as a custom link, or left out when it has none |
| `menu_flattened` | Warning | items nested deeper than menus go → moved up to the deepest level |
| `menu_item_dropped` | Warning | a link the menu service refuses, or items past 500 → left out |
| `menu_failed` | Error | the menu service refused the menu or its items |
| `old_slug_not_redirected` | Warning | an old slug whose permalink does not end in the slug → no redirect for it |
| `redirect_refused` | Warning | an old path held by content or a redirect the import did not make → no redirect |

## Content conversion

A body is block-editor markup (`<!-- wp:name {attrs} -->`) or classic HTML. Both
end in one HTML → blocks walker; the block layer adds what only the attributes say
(an image's attachment id, alignment and width; a gallery's columns; an embed's
URL) and handles blocks with no HTML.

- **Classic** content follows `wpautop`: a blank line ends a paragraph, a single
  newline is a line break (`\n` in a run). Shortcodes are expanded first.
- **Inline**: `strong/b` → bold, `em/i/cite` → italic, `u/ins` → underline,
  `s/del/strike` → strikethrough, `code/kbd` → code, `<br>` → line break, links kept,
  with `target="_blank"` as *Open in new tab* (any other `target`, and `rel` values, are
  reported: `link_target_dropped`, `link_rel_dropped`).
  Links and images pointing at the old site are rewritten to the new paths and to
  `/media/<token>`.
- **Text colour** is kept, on the words that become a paragraph, heading, quote or picture
  caption ([Text colour](#text-colour)).
- **Other colours and fonts set on text** are not kept: the words stay, in the theme's colour and
  font. That is a text colour that can't be kept ([Text colour](#text-colour): an old theme's
  palette slug, a `var(…)`, a colour on a background, a group's or column's `textColor`, words
  that became code or a button's label), a background colour (`background-color`, a
  `has-<name>-background-color` class, a `<mark>`, which browsers highlight), a font
  (`font-family`, `<font face>`, `has-<name>-font-family`, a group's or column's
  `fontFamily`) and `<font size>`. A body that loses any is reported once (`style_dropped`),
  with how many places of each kind and their values, and the start tag of each place in
  the report. A place is an element that sets one for words the page shows: one that repeats
  what is around it, sets a transparent background (the block editor writes
  `rgba(0, 0, 0, 0)` on every inline colour), or whose words all set their own again, is
  none. A button in a `core/buttons` group has its own colours reported with the button; a lone `core/button` block, outside a group, is read as its saved HTML, so its colours are reported here as text and background colours. The note lists at most six values of each kind, each cut to 40 characters.
  Font sizes have rules of their own ([Font sizes](#font-sizes)).
- **Blocks**: paragraph, heading, list (nested lists follow their item, as the
  editor nests them), quote and pullquote (citation as a final `— ` line), code
  (language from `language-x` / SyntaxHighlighter classes), preformatted, verse
  (a paragraph with line breaks), separator, image (caption, alignment, link,
  width, [enlarge on click](#enlarge-on-click)), gallery (columns, enlarge on click; old
  and 5.9+ formats), embed, details; a plugin's
  [Lightbox Block gallery](#lightbox-block-galleries).
- An image, embed, table or list met inside a paragraph splits the paragraph
  around it; so does a [read-more break](#read-more) (`<!--more-->`), which is kept.
- **Which picture an image shows**: the one the `<img>` itself names, as WordPress
  shows it: its `wp-image-N` class, else the attachment its `src` is a file of (the
  original or one of its sizes), else the uploads file its `src` names. An id kept
  beside the image (a `[caption]`'s `id="attachment_N"`, an image block's `id`, a
  media-and-text block's `mediaId`, an old gallery's `data-id`) is used only when the
  image names nothing. An author who replaces the picture often leaves that id naming
  the old one: when the two disagree, the image's own is shown and the disagreement is
  reported (`image_id_mismatch`, naming both ids, or the id and the uploads file the
  image's `src` names when no attachment claims that file).

### Lightbox Block galleries

The Lightbox Block plugin's block (`wp:lbb/lightbox`) saves no HTML: its pictures are in
its attributes. One whose `lightboxType` is `gallery` becomes a gallery block: one image
per item, in order, showing the item's picture (`content`) as an image with that `src`
would ([Content conversion](#content-conversion)), with the alt text of the attachment
it is a file of, the item's caption under it (HTML; the plugin shows it in its popup, and
under the picture only when set to). The gallery [enlarges on click](#enlarge-on-click), as
the plugin's popup did. It has the block's desktop column count, or the plugin's 3.
An item's `thumbnail` is never read or fetched (old blocks saved the plugin vendor's
demo picture there). What the gallery can't hold is reported: a picture that is not an
imported attachment (`media_unresolved`, or `external_image` for one on another site,
which an import that [fetches images](#images-from-other-sites) fetches), each becoming a
link after the gallery; an item that is not a picture or names none
(`lightbox_item_dropped`); the masonry layout (`lightbox_layout_dropped`); a gallery with no pictures, and any other kind
of lightbox (a button, a video, content), which is not imported (`block_unsupported`).

### Embeds

An embed keeps its provider and the URL of the embedded page, and the site shows it
as a link to that page (`<div class="fp-embed">`, [docs/themes.md](themes.md#the-bodys-markup)),
except for the providers below, which play or show in the page. A YouTube or Vimeo
player frame becomes the video's own page. In the site's feeds every embed is its link.

A **YouTube** video plays in the page: the site shows a player 16:9 and as wide as its
column, loaded only as it scrolls near, from `www.youtube-nocookie.com` (YouTube's
privacy-enhanced mode, which sets no cookies on a visitor until they press play),
sandboxed `allow-scripts allow-same-origin` and allowed full screen. The player is
built from the video's id and start time alone, never from the URL as stored. These
URLs are a video, over `https` or `http`, on `youtube.com` with or without `www.` or
`m.`:

- `/watch?v={id}`, `/embed/{id}` (also on `youtube-nocookie.com`), `/shorts/{id}`,
  `/live/{id}`, and `youtu.be/{id}`;
- the id is exactly eleven letters, digits, `-` or `_` (`/embed/videoseries`, a
  playlist's player, is not a video);
- a start time is the `t` or `start` parameter (or a `#t=`), in seconds (`90`, `90s`)
  or as `1h2m3s`, `1m30s`, `2m`; one that doesn't read as a time is dropped, the video
  kept.

Every other parameter (a playlist's `list`, `si`, `feature`, `autoplay`) is dropped.
Any other URL (a channel, a playlist, a look-alike host, a port) stays a link. The
check applies to whatever an embed holds, whatever provider it was saved with, so
videos imported by an older Ferropress, autoembedded URLs and hand-made embeds play
without importing again. A YouTube player `<iframe>` in an export is still imported as
the video's page without its start time. Vimeo videos stay links.

A **Kindle Instant Preview** card (an `<iframe>` of `https://read.amazon.com/kp/card?…`,
which Amazon's *Embed* button gives a book's page, often pasted into a Custom HTML
block) becomes a `kindle` embed, and the site shows it as the card's frame: 336×550,
never wider than its column, sandboxed `allow-scripts allow-same-origin allow-popups`.
Only that host and path count (a look-alike host stays an ordinary embed), and only
the card's `asin` and `preview` (`inline` or `newtab`) are kept; every other parameter
(an affiliate `tag`, `linkCode`, `ref_`) is dropped. The renderer applies the same
check to whatever an embed holds, so a card imported by an older Ferropress, under the
provider `read.amazon.com` with its whole URL, shows as the same frame without
importing again. Such an entry keeps that whole URL (an affiliate `tag` included) in
its stored body, where the editor shows it, until it is converted again
(`--reconvert`); the page never shows it.

### Columns, rows and spacers

These become Ferropress [layouts](themes.md#layouts) (a layout holds cells, each
cell holds blocks):

- **`core/columns`** → a layout with a cell per `core/column`, holding the
  column's blocks. A column's `width` is the cell's size: `66.66%`, `240px`,
  `10em`… (an older editor's numeric width is a percentage; a value with more than
  four decimals is rounded to four). No width: an equal share, as in WordPress.
  `verticalAlignment` becomes the layout's `align` (top → `start`, center,
  bottom → `end`, stretch) and a column's own the cell's. `isStackedOnMobile:
  false` becomes `stack: never`; otherwise the layout stacks on narrow screens.
  The `blockGap` spacing becomes the layout's `gap` (with `left` and `top`
  given apart: `gap` and `row_gap`). An empty column stays, as empty space.
  `align: wide` or `full` becomes the layout's `width`, for a row too; inside another
  layout it has none, as in WordPress.
  WordPress's own stylesheet shows unsized columns two to a row between 600 and
  781px; that step is the WordPress theme's, not the post's, and is not carried:
  your theme decides what a layout does at each [breakpoint](themes.md#layouts).
- **A row** (a `core/group` whose layout is horizontal flex, which the editor
  calls Row) → a layout with a cell per block, wrapping unless `flexWrap` is
  `nowrap`, never stacked (a row wraps instead), centred across unless
  `verticalAlignment` says otherwise, `justifyContent` as `justify` (left →
  `start`, right → `end`). A block that fills the row gets `1fr`, one with a fixed
  size that size, any other `auto` (as wide as its content). A `1fr` cell starts
  from no width and shares the free space, so cells that fill a wrapping row
  shrink to share one line rather than wrapping as WordPress's do (they start from
  their content's width there). A spacer in a row is space along it: an empty cell
  sized as the spacer fills or fixes it, or else as wide as its `width`; a spacer
  with none of these is removed, with a `layout_setting_dropped` note.
- **`core/media-text`** → a layout of two cells, the media's and the text's. The media
  cell is `mediaWidth` percent of the row (any share, such as `15%`; WordPress's 50 when
  the block saves none) and the text's cell takes the rest; `mediaPosition: right` puts
  the text's first. `verticalAlignment` becomes the layout's `align`, centred when unset
  as in WordPress. It stacks on narrow screens unless `isStackedOnMobile` is `false`
  (`stack: never`); a block that doesn't say is read by its `is-stacked-on-mobile`
  class, since WordPress 5.3 and older stacked none by default. `align: wide` or `full` becomes the layout's `width`; so does the
  `alignwide` class of a block saved before WordPress 6.3, where wide was the default and
  left out of the attributes. The picture comes over as any image does, with its link
  (`mediaLink`); a video becomes a link to its file (`non_image_media`). What a layout
  can't say is reported, `layout_setting_dropped`: a right-hand picture stacks after its
  text (WordPress stacks it first), one cropped to fill its side (`imageFill`) is shown
  whole, and its link no longer opens a new window. The entry's featured image in the
  picture's place (`useFeaturedImage`) is not shown there, and is reported
  (`block_unsupported`); media the block saved as well is kept.
- **`core/spacer`** → a spacer of the same height (a number is pixels; no height
  is WordPress's 100px).
- **Other groups** (the default flow, a vertical stack) and covers keep their content
  in order without the arrangement (`layout_flattened`): a group is a box around
  blocks, which Ferropress content doesn't draw; a cover puts text over a picture,
  which a layout of cells doesn't express.

What a layout can't hold flattens as before, with the reason in the note: more than
12 columns (or blocks in a row), or layouts nested more than 4 deep (the inner
ones flatten into the cell). A setting outside the [size grammar](mcp.md#layouts)
(a `calc()` width, a theme spacing preset like `var:preset|spacing|40`) is dropped
alone, the layout kept (`layout_setting_dropped`). An issue raised by something
inside a layout ends with where it was: `(in a layout: column 2 of 3)`.

### Buttons

A `core/buttons` block becomes Ferropress [buttons](themes.md#the-bodys-markup), one per
`core/button`: its text is the label, its link the button's, and *Open in new tab*
(`linkTarget: _blank`) opens it in a new window. Classic markup converts the same way:
a `div.wp-block-buttons` holding `div.wp-block-button`s, each with its `<a>`.

- **One button**, or buttons stacked (`orientation: vertical`, `is-vertical`) → a button
  each, aligned as the group's `justifyContent` says (left → none, center, right).
  `space-between` aligns nothing. A lone `div.wp-block-button` aligned `aligncenter`,
  `alignleft` or `alignright` keeps that alignment.
- **Two or more side by side** → a [layout](themes.md#layouts) of `auto` cells, one
  button each: wrapping, never stacked, centred across, `justify` as the group's
  justification (left → `start`, right → `end`, center, space-between). A row a layout
  can't hold (more than 12 buttons, or inside layouts already nested 4 deep) is
  stacked instead, each button aligned as the group justifies (`layout_flattened`).
- **A button with no usable link** (none, empty, or `javascript:` and other unsafe
  schemes) → its label as a paragraph (`button_unlinked`). A button's link follows the
  same rewriting as any other: one to an imported page becomes its new path.
- **A button's own look** (its colours, gradient, border or width) → dropped, the button
  kept (`style_dropped`): the theme draws buttons. A block style like *Outline* becomes the
  theme's style of that name when it declares one for buttons ([Block styles](#block-styles)).

### Block styles

A block's look becomes a [block style](themes.md#block-styles) the site's **active theme**
declares, by name. A theme draws its styles, so the content keeps only the name:

- **A WordPress block style** (`is-style-<name>` in the block's `className`, the editor's
  *Styles* panel: *Outline* on a button, *Rounded* on an image) → the theme's style `<name>`,
  when it declares one for that kind of block. `is-style-default` is no style. This applies to
  buttons, images, galleries, columns (cells) and columns blocks (layouts).
- **A boxed container**: a `core/column`, `core/columns` or row with a background colour or
  gradient, a border, a radius or a shadow → the theme's `card` style, when it declares one
  for cells (a column) or layouts (the rest). A block style it names comes first, and `card`
  is the fallback.
- **A boxed group** (a stacked `core/group` with that look or a block style the theme
  declares for layouts) → a layout of one cell holding the group's blocks, wearing the style,
  rather than flattened. Without a style to wear, it flattens as any group does.

What maps to no declared style is dropped and reported `style_dropped`, naming what was lost
(`its block style "rounded"`, `its background, radius`) and why: the active theme declares
no matching style for that kind of block, or the block did not become one that takes a
style (a group that flattened). Only the look is dropped: the block and its content are kept.

The mapping follows the theme active **when the import runs**. Switching theme later
changes no imported body: the content keeps the names it was given, and a theme that doesn't
declare one draws nothing for it. To map an export again for the new theme, add the styles
to it and run the import again. A plain re-run converts an entry again when its last
conversion reported `style_dropped` and this one reports none (the theme now declares every
style it needs). One that still drops some look, such as a button's colours, is converted
again only with `--reconvert`.

### Text colour

The colour words are drawn in is kept (converter 15, 0.14.0), on the runs of
the paragraph, heading, quote or picture caption they become, as one of two values a body
holds ([Text colours](themes.md#text-colours)):

- **A WordPress palette colour** (the block editor's `<mark class="has-inline-color
  has-vivid-red-color">`, a paragraph's or heading's `has-<slug>-color` class, or
  `var(--wp--preset--color--<slug>)`) is the **active theme's** colour of that name, case and
  hyphens aside (`vivid-red` is `vividred`). A slug the theme doesn't declare is WordPress's
  own default palette's colour for it (`vivid-red` is `#cf2e2e`), as an exact colour. A slug
  that is neither (the old theme's own palette) can't be known, and is reported.
- **Any other colour** (an inline `color`, `<font color>`) is kept as the **exact colour**
  the old site showed, `#rrggbb` (or `#rrggbbaa` when partly transparent): hex, `rgb()`,
  `hsl()` and CSS's colour names (`red` is `#ff0000`). A CSS colour name never becomes a theme
  colour of the same name, so the words look as they did whatever theme is active.

What the words are drawn in is the nearest colour around them, as in a browser: a paragraph's
or heading's own colour is on all its words, unless some set their own, or are a link's.

**A link's words** (converter 19, the release after 0.15.0) keep a colour set on the `<a>` or
inside it, or else their block's *Link* colour, and never one merely around the link. A theme
gives links a colour of their own, which beats one from around them, so in
`<span style="color:#555">see <a href="/x">this</a></span>` the old site drew "see" in `#555`
and "this" as a link, and so does the import. Nothing is reported: the link never showed that
colour.

- **A block's *Link* colour** (the block editor's `style.elements.link.color.text`) is on every
  link in the block that has no colour of its own, except one that is a button
  (`wp-element-button`, `wp-block-button__link`). Of two blocks, one in the other, the inner
  one's counts, whatever it is. The editor sets it along with the text colour while the two are
  the same, so a paragraph given a text colour in the sidebar often has its links in that colour
  too, and they stay so. A footnotes block's is on the links in the notes. Its hover colour is
  not read: the theme draws a link's hover.
- **`inherit`, `currentcolor` and `unset`**, on the `<a>` or as the *Link* colour, ask for the
  colour around the link, so the link keeps that one. `initial` and `revert` are the browser's
  own colour, not the theme's, and are reported, unless the link becomes plain words.
- **A link that becomes plain words** (an unsafe or empty address, a link around a heading)
  leaves them the colour they were drawn in. If that was the theme's link colour, they take the
  colour around the link.

These are reported
with the other colours and fonts (`style_dropped`), not kept:

- **A colour on a real background.** The two were chosen together, and the theme draws no
  background, so neither is kept: a colour is reported, with the background, when the words
  have a background of their own or from an element around them up to their block (a
  `background-color` or `background`, a `has-<slug>-background-color` or `has-background`
  class, a `<mark>`, which browsers highlight). A transparent background (`transparent`,
  `rgba(…, 0)`, as the block editor writes on every inline colour) is none.
- **A group's, column's or cover's text colour**, or its *Link* colour when it is another
  one and a link in it was drawn in it. Neither is passed down to the blocks in it. Nor is a
  footnotes block's text colour to its notes.
- **Words that became something without colours**: code, a button's label, text kept plain
  (a shortcode's caption).
- **A colour that is no colour**: an unknown palette slug, a `var(--…)` of the old theme,
  a value CSS would ignore.

A re-run converts an entry again when converter 14 or older made it and its body now keeps a
colour ([Re-running after an upgrade](#re-running-after-an-upgrade)), under the usual rules:
an entry edited in Ferropress since is left alone.

### Read more

WordPress's read-more break, `<!--more-->` or the block editor's *More* block, is kept
(converter 16, 0.14.0) as the body's [read-more
break](themes.md#read-more): a listing shows the post up to it, and the post's page shows
the whole body with an anchor there for "Continue reading" to land on. It is not the
excerpt, which stays the post's own, as in WordPress.

- **Mid-paragraph** (`It began one night<!--more--> in May.`, as the classic editor often
  saves it): the paragraph ends at the break, the text before it the paragraph before the
  break, the text after it the paragraph after. The words keep their marks and links on
  both sides.
- **Its own link text** (`<!--more Read the whole story-->`, the block's *customText*) is
  kept, tags removed and spaces collapsed, for the theme to show; past 120 characters it is
  dropped (`more_text_dropped`) and the theme's own words show.
- **One break a body**, between two of its top-level blocks: the first such break is kept.
  A second one, and one inside a list, quote, layout's column, caption or heading, is
  removed and reported (`more_dropped`); so is one in a comment's text. (WordPress cuts at
  the first break wherever it is; where that one was inside another block, the listing
  now stops at the next top-level break, or shows the whole post.)
- `<!--noteaser-->` (show only what follows the break on the post's page) has no
  counterpart, and is reported (`more_noteaser_dropped`).

### Enlarge on click

WordPress 6.4 and later can open a picture full size in an overlay ("Enlarge on click").
Ferropress keeps it (converter 18, 0.15.0) as the block's
[enlarge on click](themes.md#enlarge-on-click):

- **An image block** with `"lightbox":{"enabled":true}` enlarges, unless it links somewhere:
  WordPress enlarges only a picture with no link, and the importer keeps the link instead,
  as WordPress shows it. `"enabled":false` and no `lightbox` at all don't enlarge.
- **A gallery block** set to *Link to: Enlarge on click* (`"linkTo":"lightbox"`) enlarges,
  and so does one whose every image enlarges. Its images then leave the setting to the
  gallery, so the gallery's own toggle turns it on or off for all of them. In a gallery where
  only some images enlarge, those images keep it, and the overlay steps through them.
- **A [Lightbox Block gallery](#lightbox-block-galleries)** (a plugin's) enlarges, as its
  popup did.
- **A site-wide default** is not carried over: WordPress also lets a theme or the site's
  global styles turn enlarging on for every image that doesn't say otherwise, and an export
  doesn't hold that setting. An image block that leaves `lightbox` out imports without
  enlarging; a gallery set to enlarge still says so with its `linkTo`. Turn it on for the rest
  per image or gallery in the editor, or over MCP.

### Font sizes

A paragraph's or heading's font size is kept when the site's **active theme** declares a size of
the same name ([Font sizes](themes.md#font-sizes)). Only the name is stored; the theme draws it.

- The name is read from the block's `fontSize` attribute, or from the `has-<name>-font-size`
  class. Case and hyphens don't count, since WordPress writes `2xl` as `has-2-xl-font-size`.
- A size on a list, or on a container (a `<div>`) in classic markup, is taken by the paragraphs and
  list items in it, as a browser would. So is one on whatever else becomes paragraphs: the parts of
  a definition list, a `<summary>`, a table as a whole, the caption of a picture that became a
  link, the label of a button that had no link. A heading takes only a size set on itself.
- **A name the theme doesn't declare** is dropped and reported (`font_size_dropped`). To keep it,
  declare the size in the theme and run the import again. A plain re-run converts an entry again
  when its last conversion reported `font_size_dropped` and this one reports none (the theme now
  declares every size it needs). One that still drops some size, such as a custom one, is
  converted again only with `--reconvert`.
- **A custom size** (`22px`, typed in the block editor or inline in classic markup) is dropped and
  reported too. It is not matched to the nearest declared size: a theme declares names, and
  their lengths are in its CSS ([why](design/font-sizes.md)).
- **A size on anything else** (a quote or its citation, a button, a picture's caption, code, a
  table's cell, a few words in a paragraph) is reported the same way, since only a paragraph or a
  heading has one. The words stay where they are, at the size of the text around them.
- A size on a group, column or other container block is not passed down to the blocks in it. It is
  reported when some text in it has no size of its own.
- **A block inside one that is converted from its saved HTML** (any block Ferropress doesn't know,
  a list, quote, table or details block, a paragraph or heading, a picture, Custom HTML: all but
  layouts, galleries and groups of buttons) is read as WordPress saved it. A size that HTML carries,
  as the class or an inline `font-size`, follows the rules above. A size only in the inner block's
  settings is reported, however deep the block is, if the block saved any text. It is also reported
  when the HTML has the size on some of that text but not all, or sets another size there, so now and
  then a size is reported that the page didn't show.

Otherwise a size is reported only for text the page shows that doesn't wear it: not on an empty element, not
where everything inside sets its own, and not where it repeats the size already around it. Each is
reported once per body for each reason, with where it was first found. The sizes written inside
markup too deep to read are not listed one by one: `nesting_too_deep` says that only its text was
kept.

### Text alignment

A paragraph's or heading's alignment (left, center, right, justify) is kept, from wherever
WordPress wrote it: the block editor's `has-text-align-*` class, the `textAlign` attribute
(and a paragraph's older `align`, or `style.typography.textAlign`, where the markup has no
class), and in classic content an inline `text-align`, an `align="…"` attribute or
`<center>`. Text inherits the alignment of the block it sits in, as in a browser: a centred
`<div>` or list centres the paragraphs and items inside it, unless one sets its own
left, center, right or justify (a block editor group or column passes nothing down: its
blocks carry their own). A heading's `align` (`wide`, `full`) is its width, not its text's.
`start`, `end` and other values are not kept: on their own they leave the theme's default,
and inside an aligned block they leave the alignment inherited. A caption keeps no
alignment. Nothing is reported: the alignment arrives as it was.

### Divi Builder

A page built with the Divi 4 Builder is stored as nested shortcodes: sections hold rows,
rows hold columns, columns hold modules. A body is read as Divi content when it opens an
`[et_pb_section]` shortcode (written as it is, not escaped as `[[et_pb_section]]`), in a
classic body or in the block editor's Divi placeholder block (`divi/placeholder`). Only
then are `[et_pb_…]` shortcodes the builder's: in any other body, a lone `[et_pb_text]` is
a plugin's shortcode like any other (`shortcode_dropped`, its content kept). Text outside
the builder's shortcodes converts as classic content, and so does every other shortcode
inside a module's text. A comment is never read as Divi content. As in WordPress, an
unescaped `[et_pb_section]` anywhere in a classic body counts, even one written as an
example inside `<code>`: escape it as `[[et_pb_section]]` to keep it text.

**Block-editor markers left in a Divi page.** A page written in the block editor and then
rebuilt with the Divi Builder keeps the editor's comments (`<!-- wp:heading -->`) inside
its modules, often one half of a pair, or around the wrong markup. WordPress takes every
such marker out before it expands shortcodes, so it shows the page as Divi built it, and so
does the importer:

- A body is a Divi page when one of its sections is *the builder's*: the section's opening
  or closing tag stands outside every block. A block is a self-closing marker
  (`<!-- wp:latest-posts /-->`), or an opening marker with its closing one. A marker without
  its other half makes no block (a paragraph marker never closed shows its section, as in
  WordPress); nor does a pair around a whole section that stands outside
  the element such a block always saves (a paragraph's `<p>`, a heading's `<h1>`…, a list,
  quote, code, preformatted or verse block's element, before or after it; a group's or
  columns' wrapper, directly inside the markers).
- On a Divi page, the markers between the tags of the builder's shortcodes, and those that
  make no block, are taken out, wherever they stand: inside a module, between sections,
  before the first or after the last. The HTML they were around converts as the module's
  own (a heading stays a heading, an embed or an image is kept), and a marker on a line of
  its own leaves no empty paragraph. A self-closing block in a module is converted where it
  stands (a reusable block shows its content). Whole blocks between sections stay blocks.
- A section both of whose tags are inside blocks is one the blocks mention or hold: a
  paragraph or code block that shows `[et_pb_section]`, a Custom HTML or shortcode block,
  the Divi placeholder block. It alone makes no Divi page, and the body converts as
  block-editor markup.

- **A section** is a band of rows, which follow one another. A *specialty* section, whose
  columns sit side by side with rows inside them, becomes a layout as a row does; a
  *fullwidth* section's modules follow one another.
- **A row** (`et_pb_row`, and a specialty column's `et_pb_row_inner`) → a
  [layout](themes.md#layouts) with a cell per column. The row's `column_structure`
  (`1_3,1_3,1_3`, `1_2,1_4,1_4`…), or each column's own `type`, sizes the cells: equal
  columns take equal shares, others a share in `fr` (`1_2,1_4,1_4` → `2fr`, `1fr`, `1fr`).
  The cells stretch to one height when the row says *equal column heights* (`make_equal`),
  and are each as tall as their content otherwise (`align: start`). A row of one column is
  its content, with no layout around it, unless its look becomes a style. A row a layout
  can't hold flattens, its content in order (`layout_flattened`): more than 12 columns,
  layouts nested more than 4 deep (Divi inside block-editor columns, say), or modules
  outside the row's columns.
- **A boxed row or column** (a background colour or gradient, a border, a radius or a
  shadow) → the theme's `card` style, when it declares one for layouts (a row) or cells (a
  column), as a boxed `core/column` does ([Block styles](#block-styles)). Otherwise its look
  is reported (`style_dropped`), naming what was lost.
- **Text** (`et_pb_text`) → its HTML, converted as classic content (`wpautop`'s
  paragraphs). Its `text_orientation` (left, center, right, justified) is the
  [alignment](#text-alignment) of its paragraphs and headings, unless their own markup sets
  one.
- **Image** (`et_pb_image`, `et_pb_fullwidth_image`) → an image, its `src` resolved as any
  upload's (to the imported media item, or a link to where it was: `media_unresolved`,
  `external_image`), with its `alt`, its link (`url`) and `align="center"`.
- **Button** (`et_pb_button`) → a [button](#buttons): `button_text` is its label,
  `button_url` its link, `url_new_window` opens it in a new window, `button_alignment` its
  alignment. One with no usable link is its label as text (`button_unlinked`); one with no
  label is removed (`element_dropped`), as is an image module with no `src`.
- **Divider** (`et_pb_divider`) → a separator; with *Show divider* off (space only), a
  spacer of its `height` (removed, with a `layout_setting_dropped` note, when it has none
  in the size grammar).
- **Code** (`et_pb_code`, `et_pb_fullwidth_code`) → its HTML, converted to blocks as a
  Custom HTML block's is (`custom_html_converted`); scripts in it are removed
  (`element_dropped`).
- **Blurb** (`et_pb_blurb`) → its image (none when it shows an icon), its title as a heading
  (`header_level`, `h4` by default, linked to the blurb's `url`, in a new window with
  `url_new_window`), then its text, aligned
  as a text module's.
- **Contact form, email opt-in** (`et_pb_contact_form`, `et_pb_signup`) → a form, reported
  `form_found` as any form plugin's ([Forms](#forms)).
- **Any other module** (slider, tabs, toggle, testimonial, counter, map, blog feed…) →
  reported by name (`divi_module_dropped`). The modules inside it are converted; a module
  with none keeps its text, and its own settings (titles, links, images) are lost.
- **A module hidden on every device** (`disabled_on="on|on|on"`, or disabled) was not shown
  on the old site, so it is removed (`divi_hidden_dropped`). One hidden on some devices
  only is kept, shown everywhere.
- **Design settings**: everything a module sets that is neither its content nor the
  builder's bookkeeping (colours, fonts, sizes, spacing, widths, animation, custom CSS, a
  section's background, a button's own look, an icon) is the theme's to draw. It is dropped
  and reported once per body (`divi_design_dropped`), the names of the settings in the
  report, rather than once per setting.

### What has no Ferropress counterpart

Each case below is decided, and every one reports what it did. Codes are stable;
levels are Note (nothing lost), Warning (something changed or lost), Error (an item
could not be imported).

| Code | Level | Case → what happens |
|---|---|---|
| `form_found` | Warning | a form: a form plugin's block or shortcode, or a literal `<form>` (see [Forms](#forms)) → not imported, nothing of it left in the body; which plugin made it, its id or title when the source names them, and which form of the body it is (`form 2 of this body`), the source in the report |
| `block_from_html` | Warning | a plugin or unknown block with saved HTML → converted from that HTML |
| `block_unsupported` | Warning | a dynamic block (latest posts, archives, a query loop…) or a reusable block missing from the export → nothing; or the featured image a media-and-text block showed, its text kept; its opening comment is in the report |
| `layout_flattened` | Note | a group that isn't a row, a cover, a row of buttons a layout can't hold, a column outside a columns block, columns, a media-and-text block or a row a layout can't hold (more than 12, nested more than 4 deep), a horizontal spacer outside a row, a definition list, `<details>`, a [Divi](#divi-builder) row a layout can't hold → the content in order, without the layout |
| `layout_setting_dropped` | Note | a column width, block size, gap or spacer height outside the size grammar (`calc()`, a theme spacing preset) → that setting dropped (the cell takes an equal share, the theme's gap is used; a spacer is removed), the layout kept. A [media-and-text](#columns-rows-and-spacers) block's unusable media width (half the row is used), its picture's crop and its link's new window, and that its right-hand picture stacks after the text |
| `media_text_flattened`, `layout_width_dropped` | Note | never reported by this converter: what converter 9 and older did with a media-and-text block (its content in order) and with a layout's wide or full width (dropped it), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `button_unlinked` | Warning | a button with no usable link (none, or an unsafe one) → its label as a paragraph |
| `style_dropped` | Note | a button's own colours, gradient, border or width → dropped, the button kept and drawn by the theme; a block's style or boxed look that maps to no style the active theme declares ([Block styles](#block-styles)) → dropped, the block kept; colours and fonts set on text that aren't kept (a background colour, a font, `<font size>`, a text colour [Text colour](#text-colour) can't keep: see *Inline* under [Content conversion](#content-conversion)) → dropped, the words kept; reported once per body, with how many places of each kind, their values, and each place's start tag in the report |
| `style_lost` | Note | never reported by this converter: what converter 6 and older did with a look the active theme now has a style for (dropped it), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `font_size_dropped` | Note | a font size the active theme doesn't declare, a custom one (`22px`), or one on text that did not become a paragraph or heading of that size ([Font sizes](#font-sizes)) → dropped, the text kept at the theme's size; reported once per body for each size and reason |
| `text_color_lost` | Note | never reported by this converter: what converter 14 and older did with the colour of words this one keeps (dropped it), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `link_color_forced` | Note | never reported by this converter: what converters 15 to 18 did with a link inside coloured text (put the text's colour on it) or in a block with a *Link* colour (dropped it), or with a colour of `unset` or `revert` (took it for none), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `font_size_lost` | Note | never reported by this converter: what converter 10 and older did with a font size the active theme declares (dropped it), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `button_flattened` | Note | never reported by this converter: what converter 4 and older did with a button (its link in a paragraph), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `text_align_dropped` | Note | never reported by this converter: what converter 5 and older did with a paragraph's or heading's alignment (dropped it), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `divi_module_dropped` | Warning | a [Divi Builder](#divi-builder) module with no Ferropress counterpart (named in the message) → the modules inside it converted, or else its text kept; its own settings lost |
| `divi_design_dropped` | Note | a Divi body's design settings (colours, fonts, spacing and the like) → dropped, the theme draws the page; reported once per body, the settings' names in the report |
| `divi_hidden_dropped` | Note | a Divi module hidden on every device → removed (the old site did not show it) |
| `divi_markers_tangled` | Warning | a [Divi](#divi-builder) page whose left-over block-editor markers chain from section to section further than the importer follows (a bound on hostile input; real pages are far within it) → what the last reading found inside blocks converted as blocks, so some of the builder's shortcodes may show as text |
| `divi_page_misread` | Note | never reported by this converter: what converter 11 and older did with a Divi page holding block-editor markers (read the markers as blocks, losing its rows, columns and modules), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `divi_flattened` | Note | never reported by this converter: what converter 7 and older did with a Divi Builder body (removed its shortcodes, kept their text), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `custom_html_converted` | Note | a Custom HTML block or a Divi Code module → converted to blocks (content holds no raw HTML) |
| `table_flattened` | Warning | a table → one paragraph per row, cells separated by ` \| `, header cells bold |
| `embed_from_iframe` | Note | an `<iframe>` → an Embed (YouTube / Vimeo players become the video's page URL; a Kindle Instant Preview card becomes a `kindle` embed, shown as its frame: [Embeds](#embeds)) |
| `non_image_media` | Warning | `<video>`, `<audio>`, `[audio]`, `[video]` → a link to the file (a Note when [this site serves it](#files), as nothing is left to do); `[playlist]` → removed |
| `external_image` | Warning | an image hosted elsewhere → a link to it (Ferropress shows only its own media; `--fetch-external-images` fetches it instead: [Images from other sites](#images-from-other-sites)) |
| `external_image_fetched` | Note | an image hosted elsewhere, fetched into the media library (or, in a dry run, that would be) → an image shown from there; its source in the report |
| `tracking_pixel_dropped` | Note | an image hosted elsewhere declared 1×1 or 0×0 by its `width` and `height` (an affiliate or analytics tracking pixel) → removed, with any link around only it; the text around it stays one paragraph; its source in the report |
| `image_id_mismatch` | Warning | an image whose `[caption]` `id`, image block `id`, media-and-text `mediaId` or old gallery `data-id` names another attachment than the `<img>` itself (its `wp-image-N` class, else the file its `src` is) (or else the uploads file its `src` names) → the image's own picture, as WordPress showed it; both in the message, the image's `src` in the report |
| `image_id_overridden` | Note | never reported by this converter: what converter 12 and older did with such an image (showed the picture its caption or block named), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `media_unresolved` | Warning | an upload or attachment that was not imported, nor is served here as a [site file](#files) → a link to where it was |
| `link_not_rewritten` | Note | a link to an old-site page that was not imported → left pointing at the old site |
| `link_target_dropped` | Note | links whose `target` is neither `_blank` nor `_self` (a named window or frame), or an image's link that opened a new window (an image's link has no such setting) → the link kept, opening in the same window; reported once per body, with how many links, the values, and each link in the report |
| `link_rel_dropped` | Note | links with a `rel` value other than `noopener` (`nofollow`, `noreferrer`, `sponsored`…; not WordPress's own `attachment wp-att-…`) → the link kept without it; reported once per body, as above. `noopener` itself is written on every link that opens a new window |
| `link_window_dropped` | Note | never reported by this converter: what converter 8 and older did with a text link's new window (dropped it), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `unsafe_link_dropped` | Warning | a `javascript:` (or other unsafe) link → its text kept, the link removed |
| `element_dropped` | Warning | scripts, styles, form controls outside a `<form>`, `<svg>` and the like, an embed with no URL, a gallery with no imported image, a Divi button with no label or image with no picture → removed, the markup in the report |
| `shortcode_dropped` | Warning | a plugin shortcode other than a form's (has `name=value` attributes, a closing tag or `/]`) → removed; an enclosing one keeps its content |
| `shortcode_kept_as_text` | Note | a bare `[word]` (could be a shortcode or just brackets) → kept as text |
| `gallery_order_fixed` | Note | a `[gallery]` with a random or other order → the listed order |
| `more_dropped` | Note | a [read-more break](#read-more) that can't be kept: a second one, one inside another block (a list, quote, layout's column, caption, heading), one in text kept plain, or one in a comment → removed |
| `more_text_dropped` | Note | a [read-more break's](#read-more) own link text past 120 characters → the break kept, the theme's words shown in its place; the text in the report |
| `more_noteaser_dropped` | Note | `<!--noteaser-->`, a `core/more` block's *Hide the excerpt on the full content page* → dropped: a post's page shows its whole body |
| `lightbox_item_dropped` | Warning | an item of a [Lightbox Block gallery](#lightbox-block-galleries) that is not a picture (a video, audio, content, or no type) or names no picture → left out; the item's URL in the report, or the block's opening comment when it names none |
| `lightbox_layout_dropped` | Note | a [Lightbox Block gallery](#lightbox-block-galleries) with the masonry layout → an even grid |
| `lightbox_lost` | Note | never reported by this converter: what converter 16 and older did with a Lightbox Block gallery (left it out), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `more_tag` | Note | never reported by this converter: what converter 15 and older did with every read-more break (removed it), named so a re-run converts those entries again ([Re-running after an upgrade](#re-running-after-an-upgrade)) |
| `page_break_dropped` | Warning | `<!--nextpage-->` → removed; the pages become one |
| `footnotes_as_list` | Note | block-editor footnotes → a numbered list at the end |
| `footnotes_unreadable` | Warning | footnotes meta that is not valid JSON → not imported |
| `nesting_too_deep` | Warning | markup nested or tangled past what a linear first pass can bound, or shortcodes nested past 256 levels (block-editor blocks nested past 64 are read as plain HTML, one level up). The first pass counts the elements the HTML parser may hold open, conservatively, against a limit of 254: two under the 256 levels the conversion walks, so markup within it converts in full (the walk itself keeps just the text of anything nested deeper; markup read inside something already nested, such as a `[caption]` shortcode's content, gets what is left). Unclosed paragraphs, list items, cells and inline elements that the parser closes again (`<p><span>x</p>`, `<p><b>x<p>y`, `<li><a href=x>y`) count close to what the parser keeps, so no real post comes near the limit; hostile input can, and so can markup the parser really does nest one level deeper each time (a `<p><b>x</p>` left open, then text outside the paragraph, repeated hundreds of times) → that fragment of HTML is kept as plain paragraphs: its text is kept, in source order, but nothing else: headings, images, links, marks, lists and tables are dropped (the text of `<script>`, `<style>`, `<textarea>` and the like too, character references decoded; block tags, `<br>` and blank lines split it); shortcodes past the limit stay as written. Reported once per post, with the original HTML (shortened) in the report. The first pass reads the HTML parser's own tokens through a model of its tree builder, so a fragment within the limit is parsed exactly as without it; the bound keeps the importer's time linear in the body and its stack bounded on any input |

### Forms

WordPress forms are drawn by their plugin when a page is shown, from a definition
the export mostly does not hold, so the importer brings none over (`docs/design/forms.md`
§5). Each form is reported once, as `form_found`, under that code alone (not under the
codes its pieces would otherwise fall under), so the report is a list of the forms to
rebuild as Ferropress forms: the text report (the CLI's) shows them in a group of
their own, *Forms to rebuild*, after the errors. In 0.14.0 nothing makes a form yet (the
admin and MCP for forms come in a later release), so keep that list until then. What counts
as a form:

- **Blocks**: `jetpack/contact-form`, `contact-form-7/contact-form-selector`,
  `wpforms/form-selector`, `gravityforms/form`, `ninja-forms/form`,
  `formidable/simple-form`, `mailchimp-for-wp/form`, and any other block whose name
  after the namespace is the word `form` or `forms`, alone or first in a dashed or
  underscored name (`acme/form`, `acme/form-builder`, WordPress's own `core/form`; not
  `acme/formatted-text`). The
  block and every block inside it (a Jetpack form's fields) leave nothing behind; its
  id (`id`, `formId`, `formID`, `form_id`) and title (`title`, `formTitle`) are
  named when its attributes hold them.
- **Shortcodes**: `[contact-form-7]`, `[contact-form]` (Jetpack), `[wpforms]`,
  `[gravityform]`, `[ninja_form]`, `[formidable]`, `[mc4wp_form]`, however written (a
  bare `[contact-form]` shows Jetpack's default form); an enclosing one goes with what
  it encloses (Jetpack's `[contact-field]`s). Its `id` and `title` are named.
- **A literal `<form>`**, in classic HTML, a Custom HTML block or a plugin block's
  saved HTML: removed with its controls, its plugin unknown.
- **Form post types** (`wpcf7_contact_form`, `mc4wp-form`): each form definition is
  reported, with its id and title, rather than the type once with a count
  (`post_type_skipped`).

Converter 2 is the first to report forms this way; converter 1 reported a form's
pieces as `shortcode_dropped`, `shortcode_kept_as_text`, `block_from_html`,
`block_unsupported` or `element_dropped`. That is the same loss named differently,
so a re-run does not convert an entry again because one of those codes is gone from a
body where it now finds a form (see *Re-running after an upgrade*). Such an entry stays as
converter 1 wrote it (a bare `[contact-form]` kept as text, say), and as for any entry
left unchanged its findings are not repeated: `--reconvert` converts it again and lists
its forms. In a comment, a form plugin's shortcode is text a visitor wrote, not a form:
it is treated as any other shortcode.

Shortcodes understood: `[caption]` / `[wp_caption]` (image with caption, alignment,
width, link), `[gallery]` (ids / include / exclude, or the post's attached images
in menu order; columns, default 3, 0 = all in one row; `link="none"` for no
links), `[embed]`, `[code]` / `[sourcecode]` (language), `[audio]`, `[video]`,
`[playlist]`. Shortcodes inside a tag (in its attribute values, read as a browser
reads them, so a quoted value may hold `>`), a comment, a CDATA section, or a
`<pre>` / `<code>` element are left as written; a `<pre>` / `<code>` that is never
closed protects only its own tag. `[[name]]` is WordPress's escape and becomes the text `[name]`. A URL
alone on a line in classic content becomes an embed when it is a known provider's
(WordPress's autoembed).
