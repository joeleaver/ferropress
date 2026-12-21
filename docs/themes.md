# Writing a theme

A Ferropress theme is a folder of [MiniJinja](https://docs.rs/minijinja) templates, a
`theme.toml` manifest and, optionally, an `assets/` folder of static files. There is no build
step: the server reads the folder at boot.

A complete, working example lives in [`examples/themes/minimal`](../examples/themes/minimal).
Copy it to start your own. Ferropress's own test suite runs the theme contract checker on it,
so it always matches what this page describes.

- [Directory layout](#directory-layout)
- [`theme.toml`](#themetoml)
- [Theme options](#theme-options)
- [Templates](#templates)
  - [Page templates](#page-templates)
- [Context reference](#context-reference)
- [Hooks and islands](#hooks-and-islands)
- [Assets and `asset_url`](#assets-and-asset_url)
- [Deploying new theme files](#deploying-new-theme-files)
- [Hot reload while you work](#hot-reload-while-you-work)
- [Edited themes: serving the live revision](#edited-themes-serving-the-live-revision)
- [Checking a theme against the contract](#checking-a-theme-against-the-contract)

## Directory layout

The server loads every theme under its themes dir (`--themes-dir`, `FERROPRESS_THEMES_DIR`,
default `./themes`), one folder per theme:

```text
themes/
└── minimal/
    ├── theme.toml        manifest (required)
    ├── base.html         page frame every other template extends (required)
    ├── single.html       one post or page (required)
    ├── page-wide.html    a page whose template is "Full width" (required)
    ├── page-chapter.html a page template the manifest declares (optional, any number up to 32)
    ├── home.html         the post listing (front page or posts page), archives (required)
    ├── 404.html          the not-found page (optional)
    ├── form.html         a form's result page (optional)
    └── assets/           static files served to browsers (optional)
        ├── css/site.css
        └── img/mark.svg
```

The built-in theme (id `letterpress`) is always available, whatever the themes dir holds. The site
owner picks the active theme in the **Appearance** section of the admin's **Settings**.
Switching takes effect at once, with no restart.

A theme is registered only if it loads cleanly: the manifest parses (its
[options](#theme-options) included), every required template is present and compiles, its
templates read only the options it declares, its assets load, and each template renders every page shape the
server can produce (with sample content). A theme that fails is skipped and the server logs
why. So a theme the admin lists can always render.

## `theme.toml`

```toml
id = "minimal"                       # required
name = "Minimal (example theme)"     # optional

[menus]                              # optional
primary = "Primary Navigation"
footer = "Footer Navigation"

[widget_areas]                       # optional
sidebar = "Sidebar"

[page_templates]                     # optional, see "Page templates"
chapter = "Chapter"
showcase = { label = "Showcase", recent_posts = 4 }   # see "Recent posts on a page"

[listing]                            # optional, see "Listing excerpts"
excerpt_chars = 270
terms = false                        # optional, see "Terms on listing rows"

[block_styles.card]                  # optional, see "Block styles"
label = "Card"
blocks = ["cell", "layout"]

[settings.home_full_posts]           # optional, see "Theme options"
type = "integer"
label = "Posts shown in full"
default = 2
min = 0
max = 10
```

| Field | Meaning |
| --- | --- |
| `id` | The theme's identity: the stored setting value, and part of its asset URLs. ASCII letters, digits, `-` and `_`; no dots. Must be unique across the themes dir. |
| `name` | The label the admin shows. Defaults to `id`. |
| `[menus]` | The nav locations the theme renders, as `key = "Label"`. The admin assigns a menu to each; templates read it as `nav.<key>`. Absent or empty means one location, `primary`. |
| `[widget_areas]` | The widget areas the theme renders, as `key = "Label"`. Keys use ASCII letters, digits, `-` and `_`, and may not start with `_`. Templates read an area as `widgets.<key>` (or `widgets["below-post"]` for a key with a `-`). Every page gets `widgets`, so an area may be drawn in any template core renders: `base.html` (every page), `single.html`, `page-wide.html`, a declared page template's `page-<name>.html`, `home.html` (the front page and archives), `404.html` or `form.html`. The [contract check](#checking-a-theme-against-the-contract) passes an area that at least one of them shows; one drawn in none of them (only in a partial no page includes, say) fails. Absent means none. |
| `[page_templates]` | The theme's own page templates, as `name = "Label"`, or as a table `name = { label = "Label", recent_posts = 4 }` for one that also lists the site's newest posts, each rendered from `page-<name>.html`. See [Page templates](#page-templates) and [Recent posts on a page](#recent-posts-on-a-page). |
| `[settings.<key>]` | An option the site owner can set in the admin, read by templates as `theme_settings.<key>`. See [Theme options](#theme-options). |
| `[listing]` | How listings present their rows. `excerpt_chars` is the length of a row's derived excerpt. See [Listing excerpts](#listing-excerpts). `terms = false` says rows show no terms. See [Terms on listing rows](#terms-on-listing-rows). |
| `[block_styles.<name>]` | A named look an author can give a block, drawn by the theme's CSS. See [Block styles](#block-styles). |
| `[[font_sizes]]` | A named text size an author can give a paragraph or heading, drawn by the theme's CSS. See [Font sizes](#font-sizes). |
| `[[colors]]` | A named text colour an author can give words, drawn by the theme's CSS. See [Text colours](#text-colours). |

### Listing excerpts

A listing row's `post.excerpt` is the excerpt the author wrote, shown whole. When the author
wrote none, it is derived from the post's body: its plain text, cut at a word boundary to at
most `excerpt_chars` characters, with `…` when anything was cut. Pictures' alt texts and
captions are left out of it (since the release after 0.15.0); a body with no other words shows
its first caption, else its first alt text. `excerpt_chars` defaults to
155 and may be any whole number from 20 to 1000 (WordPress sites commonly showed about 270).
It applies to every listing: the home page, the posts page, term archives, date archives and
author archives, and to [search results](#search). It does not
change an excerpt the author wrote, nor the page's meta description (the author's excerpt, or
else one derived from the body the same way, at 155 characters).

A value outside that range, a value that is not a whole number, or any other key under
`[listing]` stops the theme from loading, with an error naming it, the same as any other
mistake in `theme.toml`.

Switching to a theme with a different length rebuilds nothing: listings are cached with the
start of each post's text, and the excerpt is cut to the active theme's length when the page is
served.

### Terms on listing rows

Every listing row carries its post's terms (`posts[].terms`), and by default a theme shows
them: the [contract check](#checking-a-theme-against-the-contract) requires a row to show at
least one chip's name and link. Some themes show no categories or tags on their listings at
all, as many WordPress themes' archives and blog pages do. A theme like that says so:

```toml
[listing]
terms = false
```

It changes nothing that is served: rows still carry their terms, and the single page is checked
as before. It changes what the check holds the rows to, in two ways:

- `home.html`, and every template it pulls in by name with `{% include %}`, `{% import %}` or
  `{% from … import %}`, must not mention `terms` in template code at all: not as
  `post.terms`, not as `post["terms"]`, not in a branch that is off by default. HTML text,
  comments and `{% raw %}` blocks don't count. A template it imports from is checked whole, so
  keep single-page macros that read `terms` out of it. `{% extends %}` is not followed:
  `base.html` may read the single page's `terms`.
- The listing must render exactly the same with terms on its rows as without them. The check
  renders the first and second page of the front page, and a term, a date and an author
  archive, each with twelve rows of several kinds (with a read-more break, with an excerpt,
  with a featured image) and one to three chips a row.

A theme that declares `terms = false` but still reads a row's terms fails `term-chips`, and
the failure says to show none or drop the declaration. `terms` must be `true` or `false`;
absent means `true`.

## Theme options

A choice the site owner should make, such as how many posts a listing shows in full, belongs
in a theme option, not a number written into a template. Declare each option under
`[settings]` in `theme.toml`. The admin shows the active theme's options as a form under
**Appearance**, and templates read the current values from `theme_settings`.

```toml
[settings.home_full_posts]
type = "integer"
label = "Posts shown in full"
help = "How many of the newest posts the front page shows in full."
default = 2
min = 0
max = 10

[settings.layout]
type = "select"
label = "Layout"
default = "wide"
options = [
  { value = "wide", label = "Wide" },
  { value = "narrow", label = "Narrow" },
]

[settings.show_dates]
type = "boolean"
label = "Show dates"
default = true

[settings.footer_note]
type = "text"
label = "Footer note"
default = ""
max_length = 80
```

The form lists options in the order the manifest declares them.

| Field | Types | Meaning |
| --- | --- | --- |
| `type` | all | `integer`, `select`, `boolean` or `text`. Required. |
| `label` | all | The form label. Required, not blank. |
| `help` | all | A line of help under the field. Optional. |
| `default` | all | The value until the owner sets one. Required, and must itself be a valid value. |
| `min`, `max` | `integer` | The allowed range, inclusive. Both required; `min` ≤ `max`. |
| `options` | `select` | The choices, each `{ value = "…", label = "…" }`. At least one; values unique. |
| `max_length` | `text` | The longest value allowed, in characters: 1 to 1000. Optional, default 200. The form states it under the field. |

An option's key is an ASCII letter followed by ASCII letters, digits or `_`, at most 64
characters. A field that does not apply to the type (`options` on an integer, say) and an
unknown field are errors. A manifest with a bad option fails to load, so the theme is
skipped, and the server logs which option is wrong and why.

**In templates**, `theme_settings.<key>` holds the option's value: what the owner saved, or the
default until they save one. It is set in every template, `404.html` included. Text values are
autoescaped like any other value. The example theme uses `home_full_posts` to decide how many
posts its front page shows in full:

```jinja
{% for post in posts %}
  {% if (not pager or pager.page == 1) and loop.index <= theme_settings.home_full_posts %}
    <article>{{ post.body | safe }}</article>
  {% else %}
    <p>{{ post.excerpt }}</p>
  {% endif %}
{% endfor %}
```

A template may only read options its manifest declares. A theme whose template reads
`theme_settings.X` for an undeclared `X` fails to load, and the error names the template and
the option. The check reads the template source, so it sees `theme_settings.X` written out,
not a computed key such as `theme_settings[name]` or a read through another name
(`{% set ts = theme_settings %}{{ ts.X }}`). Write `theme_settings.X` in full so the check can
see it.

**Values are kept per theme**, under the setting key `theme.<id>.<key>`
(`theme.minimal.home_full_posts`). Switching to another theme and back keeps each theme's
values. A theme that declares no options shows a short note under **Appearance** instead of a
form. A saved value is checked when it is written: out of range, a fraction for an integer, not
in the options, too long, the wrong type, or a key the theme does not declare is refused. If
any value in a save is refused, none of that save is stored. If a theme update narrows an
option so a saved value no longer fits, templates see the default instead, and the server
logs a warning.

**Saved or default.** Under each option, **Appearance** says whether it holds a value the owner
saved or the theme's default, and names the default. A saved option has a **Reset to default**
button: it deletes the stored value, so the theme's default applies again (and follows the
theme if a later version changes it). Saving the form stores only the options you changed, so
an option you never touched keeps following the theme's default.

**Changes take effect at once.** A saved value reaches the next page served, with no restart
and no page to rebuild: core composes the theme's frame around each page on every request, so
nothing cached holds an old value.

**The admin API** reads and writes options with the same rules, for an administrator (the
`ManageSettings` capability). Values are keyed by the option's bare key:

| Request | Does |
| --- | --- |
| `GET /admin/api/appearance/settings` | The active theme's id, label, option form, current values, and `saved`. |
| `PUT /admin/api/appearance/settings` | Save `{ "values": { "<key>": value, … }, "reset": ["<key>", …] }` for the active theme. Both are optional. |
| `GET /admin/api/themes/<id>/settings` | The same, for any registered theme. 404 for an unknown id. |
| `PUT /admin/api/themes/<id>/settings` | Save or reset options of theme `<id>`, active or not. |

`values` always holds every option: the saved value, or the default when none is saved. `saved`
lists the keys whose value the owner saved, so a setup script can tell "saved 2" from "defaults
to 2" and leave an owner's choice alone. `reset` deletes a saved value; the default applies again
and the key leaves `saved`. A stored value the theme no longer allows counts as not saved, since
templates see the default. Only options the theme declares can be reset, and any other field in
the body is refused.

A refused save is a 400 whose message names every bad key (an undeclared key, a bad value, or a
key both set and reset). Nothing is written then. The same reads and writes are the MCP tools
`get_theme_settings` and `update_theme_settings` (see [MCP](mcp.md)).

## Templates

| Template | Used for |
| --- | --- |
| `base.html` | Not rendered on its own. The others `{% extends "base.html" %}` and fill its blocks. |
| `single.html` | A post, or a page with the default template. Also the front page when the site uses a static page as its front page (`is_home` is then `true`). |
| `page-wide.html` | A page whose template is set to **Full width** in the editor. Same context as `single.html`. |
| `page-<name>.html` | A page whose template is set to one the manifest declares in `[page_templates]`. Same context as `single.html`, plus `recent_posts` when its entry opts in. See [Page templates](#page-templates). |
| `home.html` | The list of latest posts and its older pages: on the front page (`/page/2`, …), or on the posts page when the site has one (`/blog`, `/blog/page/2`, …; see [The posts page](#the-posts-page)). Also every term archive (`/category/…`, `/tag/…`), every date archive (`/2024`, `/2024/03`, `/2024/03/15`) and every author archive (`/author/ada-lovelace`). `archive` is set only on an archive, `posts_page` only on the posts page's list. |
| `404.html` | Any URL with nothing to show. Optional: without it, core serves a plain fallback page. |
| `form.html` | The page a visitor sees after posting a [form](#forms) without JavaScript: sent, or the form again with the errors, or why it was refused. Optional: without it, core serves a plain fallback page. |
| `search.html` | The [search results page](#search) (`/?s=words`). Optional: without it, core serves a plain fallback page. |

Templates are HTML with autoescape always on: `{{ value }}` is escaped. Two values are
already HTML and must be written with `| safe`: `body` (the rendered post) and a widget's
`html`. Both are sanitized by core before your template sees them.

### Page templates

Every page has a template, chosen in the page editor (or with `template` in the admin API and
MCP). Every theme offers two: **Default**, which renders `single.html`, and **Full width**,
which renders `page-wide.html`. A theme adds its own in `theme.toml`:

```toml
[page_templates]
chapter = "Chapter"
projects = "Projects"
```

Each name renders `page-<name>.html` (`page-chapter.html`, `page-projects.html`) with the same
context as `single.html`, and the label is what the editor shows (a blank label shows the
name). One rule covers them all: a template has a name, a label and the file
`page-<name>.html`, and a page stores the file's stem as its template value (`page-chapter`;
Full width is the built-in name `wide`, value `page-wide`; Default is the empty value).

- A name is lowercase ASCII letters and digits in runs joined by single hyphens (`about-me`,
  `v2`), at most 40 bytes. `wide` is taken by Full width. A theme declares at most 32.
- Every declared name needs its file, and every `page-<name>.html` needs its declaration: a
  page template file nothing declares would never be rendered, so the theme is refused
  rather than letting it sit there silently. `page-wide.html` is required and never declared.
- Like every template, each declared one must render with sample content for the theme to
  load. A page template's sample is a page whose body has an introduction and several
  `<h2>` sections, so a template may split the body at its headings, for example into cards:

  ```jinja
  {% for part in body | split("<h2>") %}
    {% if not loop.first %}<section class="card"><h2>{{ part | safe }}</section>{% endif %}
  {% endfor %}
  ```

When a page's template is one the active theme does not declare (it was chosen under another
theme), the page renders with **Default**. Its stored value is kept, so switching back to a
theme that declares it restores the layout. The admin editor marks such a page, and the admin
API's and MCP's page answers say so with `template_unavailable: true`. A save may keep that
value but not newly choose one the active theme lacks. Before an edited theme is published,
the [validation gate](#edited-themes-serving-the-live-revision) warns about pages whose
template the draft no longer declares.

#### Recent posts on a page

A page template can also list the site's newest posts after the page's own text, as the
showcase or landing templates of many WordPress themes do. Give its `[page_templates]` entry a
table instead of a label, with a `recent_posts` count:

```toml
[page_templates]
chapter = "Chapter"
showcase = { label = "Showcase", recent_posts = 4 }

# the same, as a table of its own
[page_templates.landing]
label = "Landing"
recent_posts = 6
```

- `label` is the label, as in the short form (blank or absent shows the name). `recent_posts`
  is a whole number from 1 to 20. A table with neither is an ordinary page template; any
  other key, or any other kind of value, refuses the theme with a message naming the entry.
- A page rendered with that template gets `recent_posts`: the newest published posts, newest
  first by publish date, at most that many (fewer on a site with fewer posts; an empty list on
  one with none). Each entry has every field of a listing's [`posts[]`](#context-reference):
  title, URL, excerpt, dateline, author, featured image, term chips, `comments_open`, and the
  whole `body`, so a template can show the newest post in full or up to its
  [read-more break](#read-more) (`lead`, `has_more`, `more_text`). As in a listing, the
  anchor a row's body carries is prefixed with the post's id (`id="12-more"`), so it never
  clashes with the page's own.
- Every other template's context has no `recent_posts` at all, and nothing is read or built for
  it: a theme pays for the list only on the pages that show it.
- The list stays true on pre-rendered pages. It is not baked into the page: the rows for each
  count are cached once, beside the post listing's, and composed into the page on every
  request, as the menus are. Any post change that can change a listing (a publish, an edit, a
  new title or publish date, an unpublish, a trash or a delete) refreshes them with the
  listing, so the page shows the change on its next request without being rebuilt itself.
  This holds for a page shown as the static front page and for a page's preview too.
- Like every template, one that opts in must render when the theme loads, here with two sample
  posts (one with a break, one untitled with none) and with an empty list. The [contract
  check](#checking-a-theme-against-the-contract)'s `recent-posts` step renders it with probe
  posts and fails it unless it shows the title and the URL of at least one of them. A template that
  does not opt in is not checked, so no existing theme is affected.

The example theme's `page-showcase.html` shows the page, then its newest post up to its break
and three more as links.

New in 0.15.0.

### What a template may call, and how long it may run

Templates run in a sandbox. Besides `asset_url` and the theme's own macros, they can call
only this allow-list of MiniJinja builtins (the exact list is in `ferropress_theme::sandbox`):

- **Functions:** `range`, `dict`, `namespace`.
- **Filters:** all of MiniJinja's builtin filters except `indent`, `format` and `pprint`.
- **Tests:** all of MiniJinja's builtin tests.

Anything else (`debug()`, `| indent`, `| format`, …) fails the render as an unknown function
or filter. The load-time sample renders catch it in any branch they reach.

Every render also has a budget: about a million template instructions (MiniJinja's fuel), 250 ms
of CPU time, and 8 MiB of output. The built-in theme's largest page uses under a tenth of
the instructions. A page that goes over is not served: the visitor gets a plain error page, and
the server log names the page, the template and the limit it hit.

The 250 ms are the CPU time of the thread running the render, counted from when the render starts
on it. Time the render waits for a free render thread doesn't count, and neither does time the
server takes the thread away (a busy machine, a paused or migrated virtual machine): a theme is
only charged for its own work. (On platforms other than Linux, which have no per-thread CPU clock
the server can read, the 250 ms are wall-clock time from when the render starts.)

Renders run on their own pool of threads, apart from the threads that answer requests, so a
slow render never holds up requests that don't render a page (assets, the API, health checks).
The pool is shared by every page, though: a template that runs to its budget on a busy page can
keep every render thread busy, and other pages then wait for a thread. Under a flood of renders
the server refuses new ones at once rather than queue them without bound. Behind the CPU budget,
no render may take more than 10 seconds of wall-clock time from when it was queued. A render
stopped by that limit had not used its CPU budget, so the server was stalled or overloaded rather
than the template being slow: the log says so (`did not finish within its 10000 ms wall-clock
limit`, and whether the render was still queued or how much CPU it had used), and a live theme's
fallback revision is not served for it. Visitors refused either way get the same plain error page.

There is no memory limit on a render. One expression can build an arbitrarily large value
(`"x" * n`, or a string doubled in a loop): fuel counts steps, not how big a value gets, and
MiniJinja has no way to cap it. A theme that does this can exhaust the server's memory. That is
accepted because only Administrators (and their API tokens), who are already trusted with
site-wide script, can install or edit a theme. The load-time sample renders usually catch such a
template, but not one that only blows up on real content they don't render.

## Public URLs, and which wins

| URL | What it serves |
| --- | --- |
| `/`, `/page/2`, … | The front page and its older pages (`home.html`, or `single.html` for a static front page, which has no older pages). |
| `/<front-page>` | The own address of the page shown as a static front page: it redirects to `/` (see [The static front page](#the-static-front-page)). |
| `/<posts-page>` and `…/page/2` | With a static front page and a posts page, the list of latest posts and its older pages (`home.html`). |
| `/<post-slug>`, `/<page>/<child>` | A published post or page. |
| `/<taxonomy>/<term>[/<child>…]` and `…/page/2` | A term archive (`home.html`), its posts and its descendants' posts. |
| `/<taxonomy>/<term>/feed`, `…/feed/atom` | The term archive's RSS and Atom feeds (its newest posts, as many as **Feed items**). |
| `/2024`, `/2024/03`, `/2024/03/15` and `…/page/2` | A date archive (`home.html`): the posts published in that year, month or day, on the site timezone's calendar. Off when **Settings › Reading › Date archives** is off. Only the zero-padded spelling counts (`/2024/3` is not one), and a period with no posts is a 404. |
| `/author/<author>` and `…/page/2` | An author archive (`home.html`): the author's published posts, newest first. `<author>` is the account's author address, made from its display name when the account is made and kept through a rename (Users shows it; *Author archives* has the one exception). Off when **Settings › Reading › Author archives** is off, and an author with no published posts is a 404. |
| `/author/<author>/feed`, `…/feed/atom` | The author archive's RSS and Atom feeds. |
| `/feed.xml`, `/feed.atom` | The site's RSS and Atom feeds. |
| `/comments/feed`, `/comments/feed/atom` | The newest approved comments on published posts and pages. |
| `/?s=words`, `/?s=words&paged=2` | The [search results](#search) for `words` (`search.html`). |
| `/<post-slug>/feed`, `/<page>/<child>/feed`, `…/feed/atom` | That published post's or page's approved comments (see [Comment feeds](#comment-feeds)). |

A trailing slash serves the same page or feed, and `…/page/1` redirects to the listing's own
URL. When two could claim one address, the first of these wins:

1. the site's fixed routes (the site feeds, `robots.txt`, the sitemap, the admin, MCP);
2. the comments feed and a live term archive's feed (`feed` is a reserved term slug, so no
   archive can sit at a feed's address, and no page may take the comments feed's path), then
   a published post's or page's own comments feed, unless a published page sits at that very
   path (a child page slugged `feed`);
3. a live term archive and its pages;
4. the posts page's list and its pages;
5. a redirect recorded in **Redirects**;
6. a published post or page;
7. a date archive;
8. an author archive and its feeds.

So a post slugged `2024`, or a page at `2024/03`, keeps its address, and the date archive there
is simply not served; nothing has to be reserved for date archives. A page at
`author/ada-lovelace` likewise keeps that address, and Ada's archive and its feeds are then not
served: `/author/ada-lovelace/feed` is that page's own comments feed.

### Author archives

An author archive is `home.html` with `archive.kind == "author"`: `archive.name` is the
author's display name, `archive.feed` the author's feeds. To link a byline to it, use
`author_url` (on a single) or `post.author_url` (on a listing row), and fall back to the bare
name when it is null:

```jinja
{% if author_url %}<a href="{{ author_url }}" rel="author">{{ author }}</a>{% else %}{{ author }}{% endif %}
```

The address shows only what a byline already does: it is made from the display name, never
the username or the email. It is kept through a rename, so links to it keep working, with one
exception: an account made without a display name bylines as its username, so its first
address is the username's slug form, and its first rename makes the address again from the new
name. An archive's old address is then a 404.

### The static front page

With **Your homepage displays** set to *A static page*, the **Homepage** is shown at `/`, and
its own address (`/welcome`) redirects there (301), its query kept, as in WordPress. Its child
pages (`/welcome/team`) and its comments feed (`/welcome/feed`) keep their addresses. The
redirect follows the setting: nothing is recorded, and it stops when another homepage is picked
or this one is unpublished. It is sent with `Cache-Control: no-store`, so no browser or CDN goes
on redirecting after that. A redirect recorded at the address (**Redirects**) comes first, and
so does a term archive there. As the query is kept, one that means something at `/` works from
the page's address too: `/welcome?s=words` arrives at the search results.

Core links the page at `/` everywhere, so a theme has nothing to do: the menus (its item is the
current one at `/`), the Pages, Navigation Menu and Recent Comments widgets, the sitemap, search
results, the feeds and the canonical URL. A link to the page's own address in a post's or
page's content is shown as one to `/` too (what is stored stays as written). Only a menu item's
custom URL and a link typed into a widget's own text stay as typed, and arrive by the redirect
(the menu item is still the current one at `/`).
All of it changes on the next request after the setting does.

### The posts page

Like WordPress, a site can show a static page as its front page and its list of posts at
another page's address: **Settings › Reading** sets **Your homepage displays** to *A static
page*, picks the **Homepage**, and picks a **Posts page** (`reading.show_on_front`,
`reading.page_on_front` and `reading.page_for_posts` in the settings API and MCP). Then:

- the posts page's address (`/blog`, or `/news/blog` for a child page) and its `/page/2`, … serve
  `home.html` with the list of posts, exactly as the front page would. The page's own content
  isn't shown; `posts_page.title` and `posts_page.url` let the theme head the list with its
  title. The page is never rendered with `single.html` while it is the posts page;
- `canonical`, `meta.url` and the pager point at the posts page. `is_home` is false there;
- the front page has no older pages, so `/page/2`, … redirect (301) to the same page of the
  posts page's list;
- renaming or moving the posts page moves the list with it, and its old address redirects
  to the new one, older pages included (`/old/page/2` to `/new/page/2`);
- the posts page must be published and must not be the homepage too: the settings API refuses
  either. If it is later unpublished or trashed, the list has no address of its own until the
  page is published again or another is picked (the setting is kept). Trashing it says so
  first. If the homepage itself is missing or unpublished, the front page falls back to the
  list, whose canonical URL and pager still point at the posts page, and whose `posts_page`
  and page title are the posts page's (it is that list, shown at the root); its `/page/2`, …
  redirect to the posts page's as above;
- with **Your homepage displays** set to *Your latest posts*, the posts page setting is
  ignored and the page is an ordinary page.

#### The posts page's menu item

New in the release after 0.15.0. While a visitor reads a post, no menu item links to that very
page, so none is `aria_current`; `nav.<location>[].current_parent` marks the posts page's item
there, so a theme can highlight "Blog", as WordPress themes do with `current_page_parent`:

```jinja
<a href="{{ item.href }}"
  {%- if item.aria_current %} aria-current="page"
  {%- elif item.current_parent %} class="current-parent"{% endif %}>{{ item.label }}</a>
```

- It is true on a post (its preview too), on every term, date and author archive, on search
  results, on the 404 page, and on the older pages of the post list itself (`/blog/page/2`).
  The list's first page is the item's own, so there it is `aria_current` instead. When the
  static front page is unset or unpublished, `/` lists the posts too, and the item is marked
  there as well.
- It is false on pages, on the static front page and on a form's result page.
- Any item that links to the posts page counts, at any depth: one that picks the page, or a
  custom link to its path (`/blog`).
- A site without a posts page has no such item, and none is marked: a "Home" link to a front
  page that lists the posts is not, as in WordPress.
- An archive that is in the menu itself is `aria_current` at the same time as "Blog" is
  `current_parent`.
- The parents of a marked item in a nested menu are not marked. CSS can find them:
  `li:has(.current-parent, [aria-current])`.

Like the rest of the menu it is worked out when the page is served, so it follows a change of
the menu or of the posts page at once, cached pages included. The Navigation Menu widget marks
no item: it is the same on every page.

## Context reference

Every variable a template can read, with the templates that receive it (`all` means `single`,
the page templates, `home`, `404`, `form` and `search`; `form` is `form.html`, `search` is `search.html`; `single` here includes `page-wide` and every declared
`page-<name>`; `recent` is a page template whose entry opts in to
[recent posts](#recent-posts-on-a-page), which also gets everything `single` does). `a[].b` is field `b` of
each item of list `a`; `<location>` and `<area>` stand for the keys your manifest declares.
"or null" means the value may be missing; test it with `{% if … %}`.

A test checks this table against the server's real context types in both directions, so it
can't drift.

Every URL the server gives a template for a page of the site (`canonical`, `meta.url`, each
`href` and `url`, the pager and feed links) is already percent-encoded: a post slugged `café`
arrives as `/caf%C3%A9`. Put it in an attribute as it is, and don't encode it again. The server
decodes a request path once before matching it against slugs, so a browser's encoded request and
the raw UTF-8 one both reach that post (`ferropress_core::url` documents the canonical form). A
custom menu link (`nav.<location>[].href`) is sent as the author wrote it.

<!-- context-reference:start -->
| Variable | Type | Templates | Meaning |
| --- | --- | --- | --- |
| `page_title` | string | all | The `<title>` text, already composed with the site title. |
| `page_description` | string or null | all | The page's meta description. |
| `canonical` | string or null | all | The page's canonical URL (absolute when the site address is set). Null on a draft preview. |
| `is_home` | bool | all | `true` only on the site root (the front page, list or static page). |
| `preview_status` | string or null | all | The status label (e.g. "Draft") when an editor previews an unpublished entry; show a banner and leave out the comments island. Null on public pages. |
| `site` | object | all | Site-wide settings. |
| `site.title` | string | all | The site's title. |
| `site.tagline` | string | all | The site's tagline (may be empty). |
| `site.url` | string | all | The site's public base URL ("Site address"); empty when unset. |
| `site.logo` | string or null | all | URL of the site logo image, when one is set. |
| `site.noindex` | bool | all | The owner asked search engines not to index the site; emit `<meta name="robots" content="noindex">`. |
| `site.current_year` | number | all | The year it is now in the site's timezone, for a copyright line. Read when the page is served, so cached pages change at New Year too. See [The current year](#the-current-year). |
| `nav` | object | all | The menus assigned to the theme's nav locations. |
| `nav.<location>` | list | all | The items of the menu in that location. Absent when no menu (or an empty one) is assigned, so test it with `{% if nav.primary %}`. |
| `nav.<location>[].label` | string | all | The item's text. |
| `nav.<location>[].href` | string or null | all | The item's link; null for a label that only groups children. |
| `nav.<location>[].new_tab` | bool | all | Open the link in a new tab. |
| `nav.<location>[].aria_current` | bool | all | The item links to the page being rendered; set `aria-current="page"`. |
| `nav.<location>[].current_parent` | bool | all | The item links to the posts page, and the page being rendered belongs under it: a post, an archive, search results, the 404 page, an older page of the post list. Never true together with `aria_current`. See [The posts page's menu item](#the-posts-pages-menu-item). |
| `nav.<location>[].children` | list | all | Sub-items, with the same fields. |
| `widgets` | object | all | The widgets placed in the theme's widget areas. |
| `widgets.<area>` | list | all | The widgets in that area, in order. Absent when the area has nothing to show. |
| `widgets.<area>[].id` | number | all | The widget's stable id. |
| `widgets.<area>[].kind` | string | all | The widget type (`text`, `custom_html`, `newsletter`, `recent_posts`, `recent_comments`, `archives`, `categories`, `tag_cloud`, `nav_menu`, `pages`, `search`, `meta`, `image`), for styling. |
| `widgets.<area>[].title` | string | all | The widget's heading; empty when it has none. |
| `widgets.<area>[].html` | HTML | all | The widget's body, sanitized; write it with `\| safe`. |
| `features` | object | all | Optional capabilities this server can provide. |
| `features.search` | bool | all | Search is offered. `true` on every server: keyword search answers on every store, at the [results page](#search) and `/api/search`. `false` only where nothing can answer (a preview outside the server); then show no search box and mount no search island. |
| `features.semantic_search` | bool | all | The store also ranks by meaning: `/api/search` answers semantically rather than by keyword. Nothing a theme must do differs; a theme may word its box differently. |
| `meta` | object | single, home | Open Graph and Twitter card values for the page. |
| `meta.title` | string | single, home | Title for `og:title`. |
| `meta.description` | string or null | single, home | Description for `og:description`. |
| `meta.url` | string or null | single, home | Absolute URL for `og:url`. |
| `meta.image` | string or null | single, home | Absolute image URL for `og:image`. |
| `meta.site_name` | string | single, home | Site name for `og:site_name`. |
| `meta.type` | string | single, home | `article` or `website`, for `og:type`. |
| `meta.twitter_card` | string | single, home | `summary_large_image` when there is an image, else `summary`. |
| `title` | string | single, 404, form, search | The post or page title; on the 404 page, its heading; on a form's result page, the form's title; on the search results page, its heading (`Search results for “words”`, or `Search` with no words). A post or page title can be empty (see below). |
| `kicker` | string or null | single | A short label beside the dateline. Core leaves it null today; a theme that shows it must handle null. |
| `dateline` | string or null | single | The publish date, formatted per the site's date settings; null when the entry has never been published (a draft preview). |
| `author` | string or null | single | The author's display name. |
| `author_url` | string or null | single | The author's archive (`/author/ada-lovelace`), to link the byline to; null on a page, when author archives are off, and when the author has no archive. |
| `author_initials` | string | single | The author's initials, for an avatar placeholder; empty when there is no author. |
| `featured_image` | string or null | single | URL of the featured image. |
| `featured_image_srcset` | string or null | single | Its responsive `srcset` (downscaled variants and the original); null when it has none. See [Responsive images](#responsive-images). |
| `featured_image_width` | number or null | single | Its width in pixels, for the `<img>`'s `width`. |
| `featured_image_height` | number or null | single | Its height in pixels, for the `<img>`'s `height`. |
| `terms` | list | single | The post's categories and tags. |
| `terms[].name` | string | single | The term's name. |
| `terms[].href` | string | single | The term archive's URL. |
| `terms[].taxonomy` | string | single | The taxonomy's key (e.g. `category`). |
| `terms[].hierarchical` | bool | single | The taxonomy is hierarchical (categories) rather than flat (tags). |
| `body` | HTML | single | The rendered post body, sanitized; write it with `\| safe`. |
| `older` | object or null | single | The post listed after this one, published before it: what a "previous post" link points at. Null on a page and on the oldest post. See [Older and newer posts](#older-and-newer-posts). |
| `older.title` | string | single | Its title. Can be empty. |
| `older.url` | string | single | Its URL. |
| `newer` | object or null | single | The post listed before this one, published after it. Null on a page and on the newest post. |
| `newer.title` | string | single | Its title. Can be empty. |
| `newer.url` | string | single | Its URL. |
| `comments_open` | bool | single | The entry takes new comments. `false` once its author closed them, or while the site's comments are closed (Settings › Discussion); the comments island then lists the approved comments and says "Comments are closed" instead of showing its form. See [Closed comments](#closed-comments). |
| `comment_count` | number | single | How many approved comments the entry has, replies included; pending, spam and trashed ones never count. Read when the page is served, so approving, unapproving, spamming or deleting a comment changes it at once, cached pages included. See [Comment counts](#comment-counts). |
| `comments_feed` | object or null | single | The entry's own comments feed, to advertise in `<head>`: set while the entry takes comments or has any (as WordPress advertises it), null otherwise and on a draft preview. See [Comment feeds](#comment-feeds). |
| `comments_feed.rss` | string | single | Its RSS feed (`/hello-world/feed`). |
| `comments_feed.atom` | string | single | Its Atom feed (`/hello-world/feed/atom`). |
| `recent_posts` | list | recent | The site's newest published posts, newest first, at most the template's `recent_posts` count. Absent from every other template. See [Recent posts on a page](#recent-posts-on-a-page). |
| `recent_posts[].title` | string | recent | As `posts[].title`. |
| `recent_posts[].url` | string | recent | As `posts[].url`. |
| `recent_posts[].excerpt` | string | recent | As `posts[].excerpt`, at the theme's `[listing]` length. |
| `recent_posts[].body` | HTML | recent | As `posts[].body`. |
| `recent_posts[].lead` | HTML | recent | As `posts[].lead`. |
| `recent_posts[].has_more` | bool | recent | As `posts[].has_more`. |
| `recent_posts[].more_text` | string or null | recent | As `posts[].more_text`. |
| `recent_posts[].dateline` | string or null | recent | As `posts[].dateline`. |
| `recent_posts[].author` | string or null | recent | As `posts[].author`. |
| `recent_posts[].author_url` | string or null | recent | As `posts[].author_url`. |
| `recent_posts[].featured_image` | string or null | recent | As `posts[].featured_image`. |
| `recent_posts[].featured_image_srcset` | string or null | recent | As `posts[].featured_image_srcset`. |
| `recent_posts[].featured_image_width` | number or null | recent | As `posts[].featured_image_width`. |
| `recent_posts[].featured_image_height` | number or null | recent | As `posts[].featured_image_height`. |
| `recent_posts[].comments_open` | bool | recent | As `posts[].comments_open`. |
| `recent_posts[].comment_count` | number | recent | As `posts[].comment_count`. |
| `recent_posts[].terms` | list | recent | As `posts[].terms`. |
| `recent_posts[].terms[].name` | string | recent | As `terms[].name`. |
| `recent_posts[].terms[].href` | string | recent | As `terms[].href`. |
| `recent_posts[].terms[].taxonomy` | string | recent | As `terms[].taxonomy`. |
| `recent_posts[].terms[].hierarchical` | bool | recent | As `terms[].hierarchical`. |
| `posts` | list | home | The posts on this page of the list. |
| `posts[].title` | string | home | The post title. Can be empty (see below). |
| `posts[].url` | string | home | The post's URL. |
| `posts[].excerpt` | string | home | The author's excerpt, else one derived from the body at the theme's length (see [Listing excerpts](#listing-excerpts)). Empty only when both are. |
| `posts[].body` | HTML | home | Its full rendered body, sanitized; write it with `\| safe`. For showing some rows in full (see [Full posts in a listing](#full-posts-in-a-listing)). |
| `posts[].lead` | HTML | home | Its body before its read-more break, sanitized like `posts[].body`, every tag closed; empty when it has no break. See [Read more](#read-more). |
| `posts[].has_more` | bool | home | The post has a read-more break: show `lead` and a "Continue reading" link to `{{ post.url }}#more`. |
| `posts[].more_text` | string or null | home | The break's own link text, when the author gave one (`<!--more Keep reading-->`); null to use the theme's words. |
| `posts[].dateline` | string or null | home | Its formatted publish date. |
| `posts[].author` | string or null | home | Its author's display name. |
| `posts[].author_url` | string or null | home | As `author_url`, for that row's author. |
| `posts[].featured_image` | string or null | home | URL of its featured image. |
| `posts[].featured_image_srcset` | string or null | home | As `featured_image_srcset`. |
| `posts[].featured_image_width` | number or null | home | As `featured_image_width`. |
| `posts[].featured_image_height` | number or null | home | As `featured_image_height`. |
| `posts[].comments_open` | bool | home | As `comments_open`, for that row's entry: `false` once its author closed comments, or while the site's are closed. |
| `posts[].comment_count` | number | home | As `comment_count`, for that row's post. |
| `posts[].terms` | list | home | Its categories and tags. |
| `posts[].terms[].name` | string | home | As `terms[].name`. |
| `posts[].terms[].href` | string | home | As `terms[].href`. |
| `posts[].terms[].taxonomy` | string | home | As `terms[].taxonomy`. |
| `posts[].terms[].hierarchical` | bool | home | As `terms[].hierarchical`. |
| `pager` | object or null | home | Set when the list spans more than one page. |
| `pager.older` | string or null | home | URL of the next page of older posts. |
| `pager.newer` | string or null | home | URL of the previous page of newer posts. |
| `pager.page` | number | home | This page's number, from 1. |
| `pager.total_pages` | number | home | How many pages the list has. |
| `total` | number | home | How many posts this listing holds across all its pages: every published post on the front page, the archive's posts on an archive (the same as `archive.total`). |
| `archive` | object or null | home | Set on a term archive (`/category/…`, `/tag/…`), a date archive (`/2024`, `/2024/03`, `/2024/03/15`) or an author archive (`/author/…`); null on the front page. |
| `archive.kind` | string | home | `"term"`, `"date"` or `"author"`. |
| `archive.name` | string | home | The heading: the term's name, the period's ("2024", "March 2024", or the day in the site's date format), or the author's display name. |
| `archive.description` | string or null | home | The term's description; null on a date or author archive. |
| `archive.total` | number | home | How many posts the archive lists, across all pages. |
| `archive.taxonomy` | string or null | home | A term archive's taxonomy key (`"category"`, `"tag"`, …); null on a date or author archive. |
| `archive.hierarchical` | bool | home | Whether a term archive's taxonomy is hierarchical (categories are, tags are not); false on a date or author archive. |
| `archive.period` | object or null | home | A date archive's period; null on a term or author archive. |
| `archive.period.year` | number | home | The year. |
| `archive.period.month` | number or null | home | The month (1–12) on a month or day archive, else null. |
| `archive.period.day` | number or null | home | The day of the month on a day archive, else null. |
| `archive.feed` | object or null | home | A term or author archive's own feeds, to advertise in `<head>`; null on a date archive. |
| `archive.feed.rss` | string | home | The archive's RSS feed (`/category/fiction/feed`). |
| `archive.feed.atom` | string | home | The archive's Atom feed (`/category/fiction/feed/atom`). |
| `posts_page` | object or null | home | Set on the list of posts when the site has a posts page (see [The posts page](#the-posts-page)): the page whose address the list is at. Null on an archive, and on a site whose list is the front page. |
| `posts_page.title` | string | home | The posts page's title ("Blog"), to head the list with. |
| `posts_page.url` | string | home | The posts page's URL: the list's first page. |
| `path` | string | 404 | The requested path that was not found. |
| `form_result` | object | form | What became of a form post. See [Forms](#forms). |
| `form_result.status` | string | form | `sent`, `invalid` (some fields were wrong), `closed` (the form takes no submissions), `limited` (too many posts from this visitor; try again shortly) or `refused` (another site's post, too large, or not a form post). |
| `form_result.message` | string | form | The message to show: the form's own success or closed message, or core's. |
| `form_result.form_html` | HTML | form | On `invalid`, the form again with what the visitor typed and an error by each wrong field; write it with `\| safe`. Empty otherwise. |
| `form_result.back_url` | string | form | The page the form was on (a path on this site), or `/`. |
| `form_result.form` | object | form | The form. |
| `form_result.form.title` | string | form | The form's title. |
| `search` | object | search | The search on the [results page](#search). |
| `search.query` | string | search | The words searched for, as the visitor typed them (cut to 200 characters); empty when the page is opened with no words. Put it back in the box's `value`. |
| `search.total` | number | search | How many published posts and pages match, across all pages. Only the best 100 are listed. |
| `search.listed` | number | search | How many of `search.total` the pages list: all of them, or the best 100. Say so when it is fewer. |
| `search.results` | list | search | This page's results, best first. Empty when nothing matches (or there are no words). |
| `search.results[].title` | string | search | The entry's title. Can be empty. |
| `search.results[].url` | string | search | Its URL. |
| `search.results[].excerpt` | string | search | Its author's excerpt, else the start of its text cut to the theme's `[listing] excerpt_chars`, as `posts[].excerpt`, even when the words found are in a picture's alt text or caption; can be empty. Plain text. |
| `search.results[].dateline` | string or null | search | Its formatted publish date; null when it has none. |
| `search.results[].kind` | string | search | `post` or `page`. |
| `search.results[].author` | string or null | search | As `posts[].author`, for a post or a page. |
| `search.results[].author_url` | string or null | search | As `posts[].author_url`, for a post or a page (a page's own view carries no byline; its result does). |
| `search.results[].terms` | list | search | As `posts[].terms`; always empty for a page. |
| `search.results[].terms[].name` | string | search | As `terms[].name`. |
| `search.results[].terms[].href` | string | search | As `terms[].href`. |
| `search.results[].terms[].taxonomy` | string | search | As `terms[].taxonomy`. |
| `search.results[].terms[].hierarchical` | bool | search | As `terms[].hierarchical`. |
| `search.results[].featured_image` | string or null | search | As `posts[].featured_image`, for a post or a page. |
| `search.results[].featured_image_srcset` | string or null | search | As `featured_image_srcset`. |
| `search.results[].featured_image_width` | number or null | search | As `featured_image_width`. |
| `search.results[].featured_image_height` | number or null | search | As `featured_image_height`. |
| `search.results[].comments_open` | bool | search | As `posts[].comments_open`, for a post or a page. |
| `search.results[].comment_count` | number | search | As `comment_count`, for that entry. |
| `search.pager` | object or null | search | Set when the results span more than one page; the same fields as `pager`. |
| `search.pager.older` | string or null | search | URL of the next page of results. |
| `search.pager.newer` | string or null | search | URL of the previous page of results. |
| `search.pager.page` | number | search | This page's number, from 1. |
| `search.pager.total_pages` | number | search | How many pages the results fill. |
<!-- context-reference:end -->

**An entry's title can be empty.** WordPress lets a post or page be published untitled, and
imported sites have some. `title` and `posts[].title` are then empty strings; `page_title`
falls back to the site's title. Where a theme makes a title a link's only text, give the link
something to show, as core does in its widgets and its built-in theme:

```jinja
<a href="{{ post.url }}">{{ post.title | trim or "(no title)" }}</a>
```

### The body's markup

`body` (and `posts[].body`) is the post's blocks as plain HTML: `<p>`, `<h2>`–`<h6>`, `<ul>`/`<ol>`,
`<blockquote>`, `<pre><code>`, and these, which a theme should style. A link in text that opens a new
window is `<a href="…" target="_blank" rel="noopener">`; any other is `<a href="…">`.

| Block | Markup |
|---|---|
| Image | `<figure class="fp-image fp-align-left">` holding the `<img>` (with `width="640"` when the author set one), wrapped in `<a href>` when it links somewhere, or in `<a class="fp-enlarge" href="/media/<id>" data-fp-enlarge>` when it [enlarges on click](#enlarge-on-click), then `<figcaption>` when it has a caption. Each part is left out when unset; `fp-align-*` is one of `left`, `right`, `center`, `wide`, `full`, or absent for the theme's default placement. A picture that enlarges is followed by `<script type="module" src="/_fp/enlarge.js">`. |
| Gallery | `<figure class="fp-gallery" data-columns="3">` holding its images, each an image figure as above. `data-columns` (1–8) is absent when the author left it to the theme. A gallery that [enlarges on click](#enlarge-on-click) is followed by `<script type="module" src="/_fp/enlarge.js">`, once. |
| Separator | `<hr>` |
| Read-more break | `<span id="more" class="fp-more"></span>`: nothing to see, only the anchor a listing's "Continue reading" lands on (new in 0.14.0). In a listing's `posts[].body` the id carries the row's prefix (`id="12-more"`), so several rows shown in full don't repeat it. See [Read more](#read-more). |
| Layout | `<div class="fp-layout" data-stack="narrow">` holding its cells, each a `<div class="fp-cell">` holding the cell's blocks (layouts included). See [Layouts](#layouts) below. |
| Spacer | `<div class="fp-spacer" aria-hidden="true" style="--fp-spacer-height:40px"></div>`: empty space. A spacer's `height` is required, so the `style` is always there for a valid tree. |
| Button | `<div class="fp-button-wrap fp-button-center"><a class="fp-button" href="/contact">Book a call</a></div>`: a link drawn as a button. `fp-button-*` is one of `left`, `center`, `right`, or absent for the theme's default (the start of the line). A button that opens a new window adds `target="_blank" rel="noopener"` to its `<a>`. Buttons side by side are a layout of `auto` cells, one button each. |
| Text alignment | `<p class="fp-text-center">`, `<h3 class="fp-text-justify">`: a paragraph or heading the author aligned. `fp-text-*` is one of `left`, `center`, `right`, `justify`; with no class, the theme decides. (`fp-text-*`, not `fp-align-*`, which places images.) |
| Font size | `<p class="fp-size-large">`, `<h2 class="fp-text-center fp-size-x-large">`: a paragraph or heading the author gave a [font size](#font-sizes) (new in 0.13.0). With no class, the theme decides. |
| Text colour | `<span class="fp-color-accent">…</span>`: words the author gave one of the theme's [text colours](#text-colours); `<span style="color:#33cccc">…</span>`: words in an exact colour, as an import keeps them (new in 0.14.0). Inside a link, the `<span>` is inside the `<a>`, so the words' colour wins over the link's. |
| Line break | `<br>` inside a paragraph, heading, quote or caption. |
| Block style | `<div class="fp-cell fp-style-card">`, `<div class="fp-button-wrap fp-style-outline">`: a layout, cell, image, gallery or button the author gave a [block style](#block-styles). The class is on the block's outermost element. |
| Embed | `<div class="fp-embed" data-provider="youtube">` holding a link to the embedded page (`<a href rel="noopener">`, its URL as the text). A Kindle Instant Preview card is its frame instead: `<div class="fp-embed fp-embed-frame" data-provider="kindle">` holding an `<iframe width="336" height="550" style="max-width:100%;border:0" sandbox="allow-scripts allow-same-origin allow-popups" loading="lazy" title="Kindle Instant Preview">` of `https://read.amazon.com/kp/card?asin=…`. Any embed whose URL is such a card shows this way, whatever provider it was saved with (`data-provider` is then `kindle`). A YouTube video is its player: `<div class="fp-embed fp-embed-frame fp-embed-video" data-provider="youtube">` holding an `<iframe width="560" height="315" style="display:block;width:100%;height:auto;aspect-ratio:16/9;border:0" sandbox="allow-scripts allow-same-origin" allow="fullscreen" allowfullscreen referrerpolicy="strict-origin-when-cross-origin" loading="lazy" title="YouTube video">` of `https://www.youtube-nocookie.com/embed/{id}` (with `?start={seconds}` when the URL gave a start time), as wide as its column at 16:9. Any embed whose URL names a video this way shows as its player ([Embeds](import.md#embeds) lists the forms); one that doesn't stays a link. Style the frame through `.fp-embed-video iframe` (the size is inline, so a theme needs no CSS for it to fit). In the site's feeds every embed is its link, a card or a video too. Public pages send no `Content-Security-Policy` of their own; a site that adds one at its proxy needs `frame-src https://www.youtube-nocookie.com` (and `https://read.amazon.com` for cards). The theme preview is sandboxed without `allow-same-origin`, which a frame inside it inherits, so a video or card may show an error there instead of playing; the post's own preview and the site show it. |
| Form | `<form class="fp-form" …>` holding the form's own blocks, its fields among them, then `<script type="module" src="/_fp/forms.js">`. See [Forms](#forms) below. |

The example theme's `assets/css/site.css` styles all of them: floats for `left`/`right`, a full-width
image for `wide`/`full`, a grid whose column count follows `data-columns`, a filled button, the
text alignments, and the layouts and forms below.

An unstyled button is still a working link, so the [contract check](#checking-a-theme-against-the-contract)
doesn't require a `.fp-button` rule: a theme written before buttons keeps passing, and its buttons
read as plain links until it styles them. The example theme's rules, to start from:

```css
.body .fp-button-wrap { margin: 1.5rem 0; }
.body .fp-button-center { text-align: center; }
.body .fp-button-right { text-align: right; }
.body .fp-button {
  display: inline-block; padding: 0.6rem 1.25rem; border-radius: 0.375rem;
  background: var(--accent); color: #fff; font-weight: 600; text-decoration: none;
}
.body a.fp-button:hover, .body a.fp-button:focus-visible { filter: brightness(1.15); }
.body .fp-cell > .fp-button-wrap { margin: 0; }
```

Text alignment needs a rule for each value, which the example theme has:

```css
.body .fp-text-left { text-align: left; }
.body .fp-text-center { text-align: center; }
.body .fp-text-right { text-align: right; }
.body .fp-text-justify { text-align: justify; }
```

The contract check doesn't require them either: in a theme without them, aligned text shows at
the theme's own alignment.

### Curly quotes

When the site's **Typography** setting is on (`formatting.texturize`, Settings › Formatting;
off on a new site, on for a site imported from WordPress, see
[import.md](import.md#curly-quotes)), the text a page shows is curled the way WordPress's
`wptexturize` curls it: `"quotes"` and `'quotes'` become “quotes” and ‘quotes’, apostrophes
become ’ (it’s, ’90s, rock ’n’ roll), `--` and `---` become – or — as WordPress decides,
`...` becomes …, and a few more of its rules (primes after digits, `(tm)`, `×` between
digits) apply where WordPress applies them. The characters are written as themselves, not as
entities. Stored content is never changed: the editor and the API show what was typed.

Curled, when it is on:

- `body` and `posts[].body`: the text of paragraphs, headings, quotes, captions and buttons,
  and a [form](#forms)'s labels, help lines, choices, submit button and closed message;
- `title`, `form_result.message` and `form_result.form.title` on a form's result page;
- `title` and `posts[].title`, the posts page's `posts_page.title`, and the entry's part of
  `page_title` (the document `<title>`);
- `posts[].excerpt`, after it is cut to the theme's length;
- feed entries: their title, summary and body.

Never curled: anything inside `<pre>`, `<code>`, `<kbd>`, `<samp>`, `<script>`, `<style>` or
`<tt>` (so a code block and inline code stay exactly as typed; WordPress curls `<samp>`, this
leaves it alone); tag attributes and HTML comments; what a visitor typed into a form, and the
errors shown by it; embeds; a plugin block's output; and every
value a theme puts in an attribute, such as `meta.title` and `page_description` in the
`<meta>` tags. The site's title and tagline, menus, widgets, comments and term names are shown
as typed. A theme's own template text is never touched.

### Block styles

A block style is a named look, such as a card, that the theme declares and draws. The author
picks one for a block in the editor's **Style** menu (or over MCP), and the content stores only
its name. The look is entirely the theme's CSS, so a body is the same under every theme, and a
theme restyles every card on the site without touching a post.

Declare each style in `theme.toml`:

```toml
[block_styles.card]
label = "Card"                 # what the editor's Style menu shows; defaults to the name
blocks = ["cell", "layout"]    # the kinds of block it is offered for

[block_styles.outline]
label = "Outline"
blocks = ["button"]
```

- A name is lowercase ASCII letters and digits in runs joined by single hyphens (`card`,
  `soft-card`), at most 40 bytes.
- `blocks` lists one or more of `layout`, `cell`, `image`, `gallery` and `button`. These are
  the only kinds that take a style.
- A theme declares at most 32 styles. A bad name, an unknown kind, an empty `blocks` or any
  other key stops the theme from loading, with an error naming it.

A block wearing a style renders with `fp-style-<name>` on its outermost element:

```html
<div class="fp-cell fp-style-card" style="…">…</div>
<figure class="fp-image fp-style-rounded">…</figure>
<div class="fp-button-wrap fp-button-center fp-style-outline"><a class="fp-button" …>…</a></div>
```

The example theme's rules:

```css
.fp-style-card {
  background: #fffdf8; border: 1px solid var(--rule); border-radius: 0.5rem;
  padding: 1.25rem; box-shadow: 0 1px 2px rgb(29 35 39 / 0.08);
}
.fp-layout.fp-style-card { padding: 1.5rem; }
.body .fp-style-outline .fp-button {
  background: transparent; color: var(--accent); box-shadow: inset 0 0 0 2px var(--accent);
}
```

A block keeps its style when the site switches to a theme that doesn't declare it. Its class
is still rendered, so with no rule for it nothing shows, and the editor lists it as
"card (not in this theme)" so the author can see it and clear it. Switching back restores
the look.

Name a style for what it looks like or what it's for (`card`, `outline`, `callout`), not for
the page it was made for. An import maps a WordPress block's look to the active theme's
styles by name, and treats `card` as the name for a boxed column or group: see
[docs/import.md](import.md#block-styles).

The [contract check](#checking-a-theme-against-the-contract) runs one step for them,
`block-styles`: each declared style needs a rule naming `.fp-style-<name>` in the theme's
stylesheets or `<style>` elements, since a style the editor offers and nothing draws does
nothing. A theme that declares no styles skips the step, so themes written before block styles
pass unchanged.

### Font sizes

New in 0.13.0. A font size is a named text size, such as `large`, that the
theme declares and draws. The author picks one for a paragraph or heading in the editor's
**Size** menu (or over MCP), and the content stores only its name.

Declare the sizes in `theme.toml`, in the order the menu should list them:

```toml
[[font_sizes]]
name = "small"
label = "Small"          # what the editor's Size menu shows; defaults to the name

[[font_sizes]]
name = "x-large"
label = "Extra large"
```

- A name follows the same rules as a block style's: lowercase ASCII letters and digits in runs
  joined by single hyphens (`x-large`, `2xl`), at most 40 bytes.
- A theme declares at most 32. A bad name, the same name twice or any other key stops the theme
  from loading, with an error naming it. There is no key for the length: that is in the CSS.

A paragraph or heading of a size renders with `fp-size-<name>`:

```html
<p class="fp-size-small">…</p>
<h2 class="fp-text-center fp-size-x-large">…</h2>
```

The example theme's rules:

```css
.body .fp-size-small { font-size: 0.85rem; }
.body .fp-size-medium { font-size: 1.25rem; }
.body .fp-size-large { font-size: 1.6rem; line-height: 1.4; }
.body .fp-size-x-large { font-size: clamp(1.9rem, 5vw, 2.6rem); line-height: 1.2; }
```

Text keeps its size when the site switches to a theme that doesn't declare it: the class is
still rendered and draws nothing, and the editor lists it as "large (not in this theme)". The
editor doesn't change the text's size on screen, since only the theme's CSS knows it. The
preview does.

An import maps WordPress's sizes by name, so a theme for a migrated site should declare the
names its content uses, commonly `small`, `medium`, `large` and `x-large`
([docs/import.md](import.md#font-sizes)).

The [contract check](#checking-a-theme-against-the-contract) runs one step for them,
`font-sizes`: each declared size needs a rule naming `.fp-size-<name>`. A theme that declares
none passes, so themes written before font sizes pass unchanged.

### Text colours

New in 0.14.0. A text colour is a named colour, such as `accent`, that the
theme declares and draws. The author picks one for some words in the editor's colour menu
(the **A** in the toolbar, or over MCP), and the content stores only its name.

Declare the colours in `theme.toml`, in the order the menu should list them:

```toml
[[colors]]
name = "accent"
label = "Accent"         # what the editor's colour menu shows; defaults to the name
swatch = "#1f4e5f"       # the colour the editor shows the words and the menu entry in

[[colors]]
name = "rust"
label = "Rust"
swatch = "#a1260d"
```

- **A name is lowercase ASCII letters only** (`accent`, `deepsea`): no digits, hyphens or
  spaces, at most 40 bytes. The rule keeps a name apart from every other colour value: a
  run's colour is either such a name or an exact `#rrggbb`, and a letters-only value always
  means a theme colour, never a CSS colour keyword (`red` is your theme's `red`, if it
  declares one, not CSS's).
- `swatch` is required, `#rrggbb` (six hex digits). It should match what your CSS draws: the
  editor can't read the CSS, so it shows the words in the swatch.
- A theme declares at most 32. A name that breaks the rule, the same name twice, a bad swatch or
  any other key stops the theme from loading, with an error naming the name and the rule.

Words in a colour render inside `fp-color-<name>`:

```html
<p>Plain, then <span class="fp-color-accent">in the accent</span>.</p>
<p><a href="/x"><span class="fp-color-rust">a rust link</span></a></p>
```

The example theme's rules:

```css
.fp-color-accent { color: var(--accent); }
.fp-color-muted { color: var(--muted); }
.fp-color-rust { color: #a1260d; }
```

Words can also hold an **exact colour**, `#rrggbb` or `#rrggbbaa`: what an import keeps
of the colour the old site showed ([docs/import.md](import.md#text-colour)). It renders as an
inline `style="color:#…"` and needs no rule; under a dark theme, choose whether to restyle
it (`.body [style*="color"]`) knowing it was the author's choice.

Words keep their colour's name when the site switches to a theme that doesn't declare it: the
class is still rendered and draws nothing, so they show as normal text, and the editor lists
the colour as "forest (not in this theme)". Both forms are checked when a post is saved and
again when it is rendered: anything else renders as plain text.

An import maps a WordPress palette colour (`has-vivid-red-color`) to the theme's colour of the
same name, case and hyphens aside (`vividred`), so a theme for a migrated site can declare the
names its content uses; a slug it doesn't declare is kept as WordPress's own colour for it.

The [contract check](#checking-a-theme-against-the-contract) runs one step for them,
`colors`: each declared colour needs a rule naming `.fp-color-<name>`. A theme that declares
none passes, so themes written before text colours pass unchanged.

### Responsive images

Core keeps every uploaded JPEG, PNG, WebP, BMP or TIFF image at its original size and also makes
smaller copies of it, 320, 640, 1024 and 1600 pixels wide (only the widths below the original's).
They keep the original's shape, are turned upright by its EXIF orientation, and carry no camera
metadata. An opaque image's copies are JPEG; one with transparency gets lossless WebP. GIFs and
animated PNG or WebP images get no copies: their `srcset` is null and the original is all there is.

A copy's URL is the original's with its width added: `/media/<id>.320w`. Like the original, it never
changes, so browsers and CDNs may cache it for good. Core makes the copies once, in the background,
when an image is uploaded; an image that has none yet (one uploaded before this existed) gets them
on the first request for one, or from the sweep the server runs over all media when it starts.

**In the body**, core does this for you: every image block's `<img>` gets a `srcset` listing the
copies and the original, and a `sizes` that says it is shown at most as wide as the block's width
(or the original's) and never wider than the screen. Feeds keep the plain `src`.

**A featured image** is the theme's to place, so the theme writes the `srcset` and `sizes`. Core
gives you `featured_image_srcset` (and `posts[].featured_image_srcset` in a listing), plus the image's
`width` and `height` so the browser can reserve its space. `sizes` tells the browser how wide your
CSS shows the image, so it can pick the smallest copy that is still sharp; write it to match your
stylesheet. A 150-pixel listing thumbnail would be:

```jinja
{% if post.featured_image %}
  <img src="{{ post.featured_image }}" alt=""
    {%- if post.featured_image_width %} width="{{ post.featured_image_width }}" height="{{ post.featured_image_height }}"{% endif %}
    {%- if post.featured_image_srcset %} srcset="{{ post.featured_image_srcset }}" sizes="150px"{% endif %}
    loading="lazy">
{% endif %}
```

On a high-density screen the browser picks a copy at twice that (here the 320-pixel one), still a
few tens of kilobytes where the original may be megabytes. Without a `srcset` the browser downloads
the original, whatever size the image is shown at.

### Enlarge on click

New in 0.15.0. An image or a gallery can **enlarge on click**: clicking the
picture opens it full size in an overlay, as WordPress's "enlarge on click" and lightbox plugins
do. The author turns it on per block (the editor's "Enlarge on click", MCP's `enlarge`); an import
carries WordPress's setting over ([Importing](import.md#enlarge-on-click)). Core renders it
inside `body`, so a theme needs no change for it to work; it only styles it.

The picture is baked as a plain link to its own full-size file, so a visitor without JavaScript
(or a feed reader) simply opens the picture:

```html
<figure class="fp-image">
  <a class="fp-enlarge" href="/media/<id>" data-fp-enlarge><img src="/media/<id>" … alt="A harbour at dawn"></a>
  <figcaption>The harbour at dawn</figcaption>
</figure>
<script type="module" src="/_fp/enlarge.js"></script>
```

A picture with no alt text adds `aria-label="Enlarge image"` to its link, so the link always has
a name. In a gallery that enlarges, every picture without a link of its own gets the link; one the
author linked somewhere keeps that link and stays out of the overlay. The script tag follows the
gallery, once.

**`/_fp/enlarge.js`** is core's small script for it, loaded only by a page that shows such a
picture. It marks each link `aria-haspopup="dialog"`, and a plain click (not one that asks for a new
tab) opens the overlay at the end of `<body>`:

```html
<dialog class="fp-lightbox" aria-modal="true" aria-label="A harbour at dawn" aria-describedby="fp-lightbox-caption" open>
  <button type="button" class="fp-lightbox__close" aria-label="Close">×</button>
  <p class="fp-lightbox__count" aria-live="polite">Image 2 of 5<span class="fp-lightbox__alt">: A harbour at dawn</span></p>
  <figure class="fp-lightbox__figure">
    <img class="fp-lightbox__img" src="/media/<id>" srcset="…" sizes="100vw" alt="A harbour at dawn">
    <figcaption class="fp-lightbox__caption" id="fp-lightbox-caption">The harbour at dawn</figcaption>
  </figure>
  <button type="button" class="fp-lightbox__prev" aria-label="Previous image">‹</button>
  <button type="button" class="fp-lightbox__next" aria-label="Next image">›</button>
</dialog>
```

- It shows the full-size file, letting the browser pick from the picture's own `srcset` at the
  screen's width, and a copy of the picture's caption (links in it work; its ids are left off).
- In a gallery, previous and next (and the arrow keys) step through the gallery's enlarging
  pictures, wrapping round at the ends, and `fp-lightbox__count` says which one is shown; screen
  readers hear it as it changes, with the picture's alt text (in `fp-lightbox__alt`, which core's
  look hides from sight). A lone picture has no count (it is `hidden` and empty) and no previous or
  next (they are taken out of the overlay).
- It closes on Escape, the close button, or a click outside the picture (on the overlay itself or
  the figure around the picture), and gives the focus back to the link that opened it. While it
  is open it is a modal dialog: the page behind is inert and Tab wraps between its own controls.
  Focus starts on the close button. The dialog is named by the picture's alt text (or "Enlarged
  image") and described by its caption.
- While it is open, `<html>` has the class `fp-lightbox-open` (core's look sets `overflow:
  hidden` on it, so the page doesn't scroll behind).
- A browser without `<dialog>` keeps the plain link.

**Styling.** The script brings a plain look of its own (a dark overlay, round buttons, the picture
fitted to the screen, a short fade only when the visitor hasn't asked for reduced motion), every
rule of it inside `:where()`, so it weighs nothing: any rule of yours for `.fp-enlarge`,
`.fp-lightbox`, `.fp-lightbox__figure`, `.fp-lightbox__img`, `.fp-lightbox__caption`,
`.fp-lightbox__count`, `.fp-lightbox__close`, `.fp-lightbox__prev` or `.fp-lightbox__next` wins.
If you style `.fp-lightbox__alt`, keep it out of sight but read (it is only for screen readers).
Write the overlay's rules unscoped (not under your body wrapper): the dialog is a child of
`<body>`. If you add movement, keep it inside `@media (prefers-reduced-motion: no-preference)`.
The example theme draws it in its own paper and ink. Core sends no `Content-Security-Policy`; if
your proxy adds one, the script needs `'self'` in `script-src`, and its look an allowed `<style>`
(`style-src 'unsafe-inline'`, or your own rules for every class above).

The contract checker has no step for it: the overlay is built by the script, and the markup
arrives in `body` as long as the theme writes `body` at all.

### Layouts

A layout is a row of cells: columns, a picture beside its text, a row of cards. The author picks
each cell's size and the layout's spacing, alignment and responsive behaviour; the theme decides
what those look like. The block says *what* through hooks, and the theme's stylesheet says *how*:

```html
<div class="fp-layout" data-stack="narrow" data-justify="center" data-align="center" data-wrap
     data-width="wide" style="--fp-gap:2rem;--fp-row-gap:1rem">
  <div class="fp-cell" data-size="33.33%" data-size-narrow="100%" data-align="end"
       style="--fp-cell-flex:0 1 calc(33.33% - 0.6667 * var(--fp-gap));--fp-cell-flex-narrow:0 1 100%">…</div>
  <div class="fp-cell">…</div>
</div>
```

**Changed in 0.9.0:** layouts are new, and the contract check now has a `layout-blocks` step that
fails a theme whose stylesheets don't style `.fp-layout`, `.fp-cell` and the `--fp-cell-flex*`
properties. A theme written for 0.8.0 fails `theme-contract-check` until it adds layout rules: copy
the reference CSS below. In the theme-editing gate, an edit to a stored theme that already lacked
them is not blocked by it (the finding is inherited from the live revision), but a new theme
imported without them is refused.

**Changed in 0.13.0:** `data-width` is new. A theme without a rule for it shows
such a layout as wide as the text, as before; the contract check doesn't ask for one.

| Hook | On | Values | Absent means |
|---|---|---|---|
| `data-stack` | layout | `never`, `medium`, `narrow` (always present) | — |
| `data-justify` | layout | `start`, `center`, `end`, `space-between`, `space-around`, `space-evenly` | `start` |
| `data-align` | layout | `start`, `center`, `end`, `stretch` | `stretch` |
| `data-wrap` | layout | present: cells that don't fit wrap onto the next row | cells shrink to fit one row |
| `data-width` | layout | `wide`, `full`: how far it reaches past the text column, as the theme decides | as wide as the text |
| `--fp-gap`, `--fp-row-gap` | layout | a length (`2rem`, `0px`, `2%`) | the theme's gap |
| `data-size`, `data-size-medium`, `data-size-narrow` | cell | the cell's size, normalised: `2fr`, `33.33%`, `240px`, `auto` | an equal share |
| `--fp-cell-flex`, `--fp-cell-flex-medium`, `--fp-cell-flex-narrow` | cell | the size as a `flex` value (below) | the theme's default |
| `data-align` | cell | as the layout's, for this cell only | the layout's |

**Breakpoints are the theme's.** The block names two, `medium` (tablets) and `narrow` (phones), and
never says how wide they are: the theme's media queries do. `data-stack="narrow"` (the default)
stacks the cells, one above the next and full width, on narrow screens; `medium` stacks them on
medium screens and below; `never` keeps them side by side everywhere. A cell's `-medium` and
`-narrow` sizes apply at those breakpoints when the layout isn't stacked there (with `data-wrap`,
four `25%` cells with a `50%` medium size become two rows of two on a tablet).

**A wide layout's width is the theme's.** `data-width` is the author's wish (and what a WordPress
block's *Wide width* or *Full width* becomes); how much room there is beside the text only the
theme knows. Style it on a layout directly in the body (`.body > .fp-layout[data-width="wide"]`),
since one inside a cell has only its cell's room. `examples/themes/minimal` widens it where no
sidebar stands beside the text, and never makes it narrower than the text:

```css
.layout:not(:has(.sidebar)) .body > .fp-layout[data-width="wide"] { width: max(100%, min(54rem, 100vw - 8rem)); }
.layout:not(:has(.sidebar)) .body > .fp-layout[data-width="full"] { width: max(100%, min(64rem, 100vw - 8rem)); }
```

**Sizes become `flex` values**, worked out by the renderer from the parsed size, so a theme only
has to apply them: `2fr` is `2 1 0%` (a share of the free space), `240px` is `0 1 240px`, `auto` is
`0 0 auto` (the content's width), and a percentage is of the row *less its gaps*: `33.33%` is
`0 1 calc(33.33% - 0.6667 * var(--fp-gap))`, so cells adding up to 100% fill the row exactly with
their gaps between them.

**Every value is generated.** The `style` attributes carry only custom properties the renderer
writes from sizes it parsed against a fixed grammar (a number and one of `fr`, `%`, `px`, `rem`, `em`,
`ch`, `vw`, `vh`); no CSS an author or an import wrote reaches the page. The `data-*` values come
from fixed lists too.

The reference rules, which `examples/themes/minimal` uses (change the gap, margins and the two
breakpoint widths to suit; keep the defaults set on each element, since custom properties inherit
and a nested layout must not take its parent's sizes):

```css
.fp-layout {
  --fp-gap: 1.5rem; --fp-row-gap: var(--fp-gap);
  display: flex; gap: var(--fp-row-gap) var(--fp-gap); margin: 1.5rem 0; clear: both;
}
.fp-layout[data-wrap] { flex-wrap: wrap; }
.fp-layout[data-justify="center"] { justify-content: center; }
/* …end, space-between, space-around, space-evenly likewise; start is the default */
.fp-layout[data-align="start"] { align-items: flex-start; }
/* …center, end likewise; stretch is the default */
.fp-cell {
  --fp-cell-flex: 1 1 0%;
  --fp-cell-flex-medium: var(--fp-cell-flex);
  --fp-cell-flex-narrow: var(--fp-cell-flex-medium);
  flex: var(--fp-cell-flex); min-width: 0;
}
.fp-cell[data-align="start"] { align-self: flex-start; }
/* …center, end, stretch likewise */
.fp-spacer { height: var(--fp-spacer-height, 2rem); }
@media (max-width: 56rem) {
  .fp-cell { flex: var(--fp-cell-flex-medium); }
  .fp-layout[data-stack="medium"] { flex-direction: column; }
  .fp-layout[data-stack="medium"] > .fp-cell { flex: 0 0 auto; align-self: stretch; }
}
@media (max-width: 37.5rem) {
  .fp-cell { flex: var(--fp-cell-flex-narrow); }
  .fp-layout[data-stack="medium"], .fp-layout[data-stack="narrow"] { flex-direction: column; }
  .fp-layout[data-stack="medium"] > .fp-cell,
  .fp-layout[data-stack="narrow"] > .fp-cell { flex: 0 0 auto; align-self: stretch; }
}
```

The [contract check](#checking-a-theme-against-the-contract) renders a layout and a spacer through
every theme and checks the markup reaches the page; whether it *looks* right is the theme's to test.

### Forms

New in 0.14.0 (rendering only: making and editing forms, in the admin and over MCP, comes
in a later release). A form is made once and embedded in any post or page (a
layout cell included). Core renders it inside `body`, so a theme needs no change for forms to
work; it only styles them. The markup, with `<key>` the embed's own id prefix (so one form shown
twice on a page stays valid HTML):

```html
<form class="fp-form" method="post" action="/_fp/forms/<uuid>" data-fp-form="<uuid>" data-fp-form-v="3">
  <input type="hidden" name="fp_from" value="/about">
  <input type="hidden" name="fp_v" value="3">
  <div class="fp-field fp-field--email" data-fp-field="email">
    <label class="fp-field__label" for="f-<key>-email">Your email<span class="fp-field__required" aria-hidden="true">*</span></label>
    <input class="fp-field__input" type="email" id="f-<key>-email" name="email" required
           aria-describedby="f-<key>-email-help f-<key>-email-err" maxlength="254" autocomplete="email">
    <p class="fp-field__help" id="f-<key>-email-help">We never share it.</p>
    <p class="fp-field__error" id="f-<key>-email-err" data-fp-field-error hidden></p>
  </div>
  <button class="fp-form__submit" type="submit">Subscribe</button>
  <div class="fp-form__hp" aria-hidden="true" style="position:absolute;left:-10000px;…">…</div>
  <div class="fp-form__status" data-fp-form-status role="status" aria-live="polite"></div>
</form>
<script type="module" src="/_fp/forms.js"></script>
```

- Every field is a `div.fp-field` with a modifier for its control: `fp-field--text`, `--email`,
  `--textarea`, `--number`, `--url`, `--tel`, `--date`, `--checkbox` or `--choice`. A checkbox
  puts its input before its label. A choice shown as radio buttons or checkboxes is a
  `fieldset.fp-field` whose `legend.fp-field__label` is the label, holding a
  `div.fp-field__options` of `label.fp-field__option`s, each wrapping its input. A select is a
  plain `select.fp-field__input`.
- The help line (`fp-field__help`) is there only when the author wrote one. The error slot
  (`fp-field__error`) is always there, `hidden` until there is an error; a wrong field's control
  carries `aria-invalid="true"`.
- The form's prose, headings and layouts are the ordinary body markup above, between the fields.
- A **closed** form has the class `fp-form--closed`, no `method` or `action`, every control
  `disabled`, its closed message in the status line, and no script. A form in the trash renders
  nothing.
- `<key>` tells one embed from another, so ids never repeat on a page, in a listing of full
  posts included. Don't write CSS or scripts against the ids; use the classes and `data-fp-*`.
- Keep the status line in the page while it is empty (no `display: none` on `:empty`): a screen
  reader announces a message only in a line it already knew of.
- The honeypot (`fp-form__hp`, after the form's blocks) hides itself with an inline style;
  don't show it.
- A form in a listing row (a post shown in full on the front page or an archive) posts the
  post's own address as `fp_from`, so a visitor who posts without the script is sent back to
  the post, not to the listing page.

**`/_fp/forms.js`** is core's small script for forms. Without it a form still works: it posts,
and the visitor gets `form.html` back. With it the form is sent in place: errors fill the error
slots and the first wrong field gets the focus, other answers go in the status line, and on
success the fields are hidden (the form gets `fp-form--sent`) and the message shows in the
status line, unless the form redirects. It only decorates core's markup, so the same CSS
applies either way. Core sends no `Content-Security-Policy`; if your proxy adds one, the script
needs `'self'` in `script-src` and `connect-src`, and the form in `form-action`.

**Styling.** Core asserts nothing about your form CSS. The example theme styles the classes
above with the custom properties the [islands](islands.md) read (`--fp-accent`, `--fp-border`,
`--fp-danger`, `--fp-radius`), so a theme that set them for the islands gets matching forms.

**The result page** (`form.html`) receives the shared chrome fields, `title` (the form's
title) and `form_result` ([Context reference](#context-reference)). Show
`form_result.message`, and on `invalid` write `form_result.form_html` with `| safe`: it is the
form again, filled in, with the errors. The contract checker fails a `form.html` that does
neither. A theme without `form.html` gets core's plain page, as one without `404.html` does.
A successful post redirects to `/_fp/forms/<uuid>/sent`, which is this page with the status
`sent`, so reloading it sends nothing again. If the author chose a page to go to instead, the
visitor lands there, while it is published.

Saving a form rebuilds every page that embeds it, as editing a post does.

### Full posts in a listing

Every listing row carries both `post.excerpt` and `post.body`, so a theme can show the newest
posts in full and the rest as excerpts, the way many blogs do. A post with a read-more break
also carries the part before it ([Read more](#read-more)), to show in place of the full body.
`loop.index` counts from 1 on each page, so test `pager` too if only the first page should expand (it is null when the list
fits on one page). Make the count a [theme option](#theme-options), so the site owner sets it
rather than the template:

```jinja
{% for post in posts %}
  {% if (not pager or pager.page == 1) and loop.index <= theme_settings.home_full_posts %}
    <article>{{ post.body | safe }}</article>
  {% else %}
    <p>{{ post.excerpt }}</p>
  {% endif %}
{% endfor %}
```

The body is the same sanitized HTML as `body` in `single.html`. Core renders it once, when the
listing page is built, and rebuilds every listing that shows a post when the post changes (or when the settings of a
plugin whose block it uses change), so
rendering it costs nothing extra per request. Write it with `| safe`; escaped, it would show as
markup text, and the contract checker fails a theme that does that.

### Read more

An author can mark where a listing should stop showing a post: the editor's **Read more**
break, WordPress's `<!--more-->`, which an import keeps. A body has at most one, between two
of its blocks. Each listing row then carries:

- `post.has_more`: whether the post has a break;
- `post.lead`: its body before the break, the same sanitized HTML as `post.body`, ending at a
  block's end, so every tag is closed. Empty when `has_more` is false;
- `post.more_text`: the link text the author gave the break, or null for the theme's own.

The post's own page shows the whole body, and nothing at the break but an anchor,
`<span id="more" class="fp-more">`, so link "Continue reading" to `{{ post.url }}#more`. A
break the author put before the first block gives an empty `lead` with `has_more` true: show
the link alone.

The break is not the excerpt, as in WordPress: `post.excerpt` is still the author's excerpt,
or the start of the body's text, and the theme chooses which it shows. Where a row would show
the full body, show the lead instead when there is a break:

```jinja
{% if post.has_more %}
  {{ post.lead | safe }}
  <p><a href="{{ post.url }}#more">{{ post.more_text or "Continue reading" }}</a></p>
{% else %}
  {{ post.body | safe }}
{% endif %}
```

`has_more` is false for a post without a break, and a theme that ignores these fields shows
what it showed before. The contract check asks nothing of them. The lead is baked with the
body (new in 0.14.0), so every listing is rebuilt once after an upgrade.

### Older and newer posts

`single.html` gets the posts on either side of the one it shows, in the listing's own order:
newest first, and among posts published at the same instant, the one with the higher id (normally
the one created later) first.
`older` is the next post down the listing, `newer` the next one up. Each is `{title, url}`, or
null on a page, on the oldest post (`older`) and on the newest (`newer`). Only published posts
with a URL count; a draft, a scheduled post, a trashed one and a page never appear.

```jinja
{% if older or newer %}
<nav aria-label="More posts">
  {% if older %}<a href="{{ older.url }}" rel="prev">{{ older.title | trim or "(no title)" }}</a>{% endif %}
  {% if newer %}<a href="{{ newer.url }}" rel="next">{{ newer.title | trim or "(no title)" }}</a>{% endif %}
</nav>
{% endif %}
```

They are filled in on every request from what is published now, as the nav menus are, so
publishing, unpublishing, trashing, redating, retitling or moving a post changes its
neighbours' links at once, with no page rebuilt.

## The current year

New in the release after 0.15.0. `site.current_year` is the year it is now, in the site's
timezone (**Settings › General**), on every page and preview:

```jinja
<p>&copy; {{ site.current_year }} {{ site.title }}</p>
```

It is an ordinary number, not a placeholder, so a theme can compare it or calculate with it.
A range that starts with the site's first year:

```jinja
&copy; {% if site.current_year > 2019 %}2019–{% endif %}{{ site.current_year }}
```

It is read when a page is served, not baked into the cached page: every page shows the new year
from midnight on 1 January in the site's timezone, and follows a change of timezone at once,
with no page rendered again for it.

An older server gives a theme no `site.current_year`, and it prints as nothing there.

## Comment counts

`comment_count` on `single.html` (posts and pages) and `posts[].comment_count` on listing
rows say how many approved comments the entry has, replies included, as WordPress's
comment count does. Pending, spam and trashed comments never count. An imported site's
counts are right from the start: the import brings each comment in with its WordPress
status, and a running server counts each one as it arrives, while a server started after a
command-line import counts them all as it starts.

```jinja
{% if comment_count %}
  <a href="#fp-comments">{{ comment_count }} comment{{ "s" if comment_count != 1 }}</a>
{% endif %}
```

The example theme prints it like that in the post's meta line, and on each listing row, where
a row with none says "Leave a comment" while its comments are open.

The count is read when a page is served, not baked into the cached page: a moderation decision
changes it on the post's page and on every listing showing the post at once, and no page is
rendered again for it, however busy the thread.

## Comment feeds

Every published post and page has its own comments feed, as in WordPress: `<its URL>/feed`
(RSS 2.0) and `<its URL>/feed/atom` (Atom 1.0), a trailing slash allowed. It lists the
entry's newest approved comments, replies included, newest first, as many as **Feed items**
(Settings › Reading); each is titled "By: {commenter}" and links to the entry's comments. A
draft, pending, scheduled, private or trashed entry's feed is a 404, and so is the posts
page's, which is a listing rather than a page. Closing an entry's comments keeps its feed, with
the comments already there.

Like the page, the feed is cached; approving, unapproving, spamming, editing or deleting a
comment drops only that entry's feed, which the next request builds again. The entry's title
and address are read when the feed is served, so renaming or moving the entry needs nothing
rebuilt. A post or page that moved, an imported one at its old WordPress permalink
(`/2023/11/06/hello-world/feed/`) included, forwards its old feed address (301) to the new
one, through the same redirect its page uses.

`comments_feed` on `single.html` gives the two URLs, set while the entry takes comments or has
some, which is when WordPress advertises it. The built-in theme and the example theme put it in
`<head>`:

```jinja
{% if comments_feed %}<link rel="alternate" type="application/rss+xml" title="Comments on this page" href="{{ comments_feed.rss }}">{% endif %}
```

A theme without the line still has the feeds; readers just don't discover them from the page.

## Comments on the front page

A page shown as the static front page has its one comment thread both at `/` and at its own
address: approved comments are listed, a visitor can post, and closed comments are closed. A
theme needs nothing for that beyond `id="fp-comments"` in the page's template and a written-out
`</head>` (or `<body>`) tag, which HTML would let it omit. Core adds the shown page's id to the
head of the page it serves at `/` (`<meta name="fp-comments-page" content="42">`), just before
the head closes, and the island lists and posts by that id. A comment therefore goes to the page the visitor was reading, even
when the front page setting changed while they wrote. At `/` with no static front page there is
no thread, and an `id="fp-comments"` element there stays empty.

## Comment dates

The comments island shows each comment's date as the page's own dateline is written: in the
site's timezone and **Date format** (Settings › General). A comment made at 9:51 pm on April 16
says April 16, whatever the day was in UTC. Changing either setting changes the dates at the
next page load. The Recent Comments widget shows no dates. The comments feeds give the same
moment in their formats' own machine-readable form, in UTC (`Tue, 17 Apr 2018 01:51:00 +0000`),
which a feed reader shows in its reader's timezone.

## Closed comments

An author can close comments on one post or page, in its editor's Discussion section or
over MCP, and an import closes them where WordPress had. The public comment endpoint then
refuses every new comment and reply on it, whatever the page shows, and the comments island
lists the approved comments with a "Comments are closed." line where its form was. A theme
needs nothing for that.

`comments_open` (and `posts[].comments_open` on listing rows) is there for the rest of the
page: a "Leave a comment" link on listing rows that leads to the island, say, as the
example theme's `home.html` has, or a note beside the island. Closing or reopening is a save
of the entry, so its own page and every listing showing it are rendered again with the new
value.

The owner can also close comments on the whole site, in **Settings › Discussion** or with
`update_settings` (`discussion.comments_open`). Closed site-wide means closed on every post
and page, old ones included: `comments_open` is `false` in every template context, the
endpoint refuses every new comment and reply, and the island shows each entry's approved
comments with its "Comments are closed." line. Open site-wide, the default, leaves each
entry's own setting in force, so turning it back on restores what each entry had. The site's
setting is read when a page is served, so a change reaches every page at once, cached ones
included; nothing is rebuilt.

### Search

New in 0.15.0. Every site answers keyword search, on every store, the
embedded one included: core keeps an index of the published posts' and pages' titles and text,
current as they change, and serves the results at **`/?s=words`** (`&paged=2` for the next
page), the address WordPress uses, so old search links keep working. Words match whole or by
their start (`garden` finds "gardening"), case and accents ignored, and every word must match;
title matches rank first. Drafts, scheduled, private and trashed entries are never found. The
page is not cached and asks search engines not to index it.

A search box is a plain form; it works without JavaScript:

```html
{% if features.search %}
<form class="search-form" role="search" action="/" method="get">
  <input type="search" name="s" value="{{ search.query if search else '' }}" aria-label="Search">
  <button type="submit">Search</button>
</form>
{% endif %}
```

It must send `s` to `/` by GET: the contract checker fails a form with a field named `s` that
posts, or sends it anywhere else. The Search widget renders the same form
(`form.fp-widget-search`, with `.fp-widget-search__input` and `.fp-widget-search__button`):

```html
<form class="fp-widget-search" role="search" action="/" method="get" data-fp-widget="search">
  <input class="fp-widget-search__input" type="search" name="s" aria-label="Search" placeholder="Search">
  <button class="fp-widget-search__button" type="submit">Search</button>
</form>
```

The field's `placeholder` is the widget's **Placeholder** setting (in the admin's widget editor,
or `config.placeholder` through MCP), `Search` unless changed; a widget left empty there has no
`placeholder` attribute. Style it with `.fp-widget-search__input::placeholder`.

**The results page** (`search.html`) receives the shared chrome fields, `title` (its heading)
and `search` ([Context reference](#context-reference)): the words, how many entries match, this
page's results and a pager with the listing pager's fields. Show `search.query`, each result's
title and link, and something for no results (`search.total == 0`) and for no words
(`search.query == ""`). Pages hold the site's **Posts per page** results (at most 50), and only
the best 100 are listed. A theme without `search.html` gets core's plain page.

Since the release after 0.15.0, a result carries what a listing row (`posts[]`) carries where it
applies to its kind, so a theme can reuse its row markup: the byline (`author`, `author_url`),
a post's `terms` (a page has none), the featured image, `comments_open` and `comment_count`.
Its derived excerpt is cut to the theme's [`[listing] excerpt_chars`](#listing-excerpts), as a
row's is; there is no separate setting for search. A result does not carry a row's `body`,
`lead`, `has_more` or `more_text`: a results page shows excerpts, as WordPress's search
templates do, and rendering every result's full body on a page that is never cached would cost
a full render per result.

The contract check holds a results page to these fields only when it reads them: one that shows
a result's `author` must show the name as given (change its case in CSS, not with a filter), one that reads `author_url` must link the name there,
and one that reads `terms` must link at least one chip's name to its `href`. A `search.html`
written for 0.15.0, which reads none of them, passes as before.

`/api/search` (the `#fp-search` island's source) answers on every store too: by meaning where
the store can (`features.semantic_search`), by keyword otherwise.

## Hooks and islands

A few attributes and ids let core's scripts and the interactive islands work with any theme's
markup. The contract checker verifies them.

| Hook | Where | What it does |
| --- | --- | --- |
| `data-fp-rows` | `home.html`: the element whose children are the post rows | Endless scroll appends the next page's rows here. |
| `data-fp-pager` | `home.html`: the element around the older/newer links | Endless scroll hides it once it works, and shows it again if a fetch fails. |
| `data-fp-next` | `home.html`: the link to `pager.older` | The page endless scroll fetches next. Only when `pager.older` is set. |
| `id="fp-search"` | anywhere, only `{% if features.search %}` | The search island mounts here: results as the visitor types, from `/api/search`. Optional; a plain [search form](#search) needs no island. |
| `id="fp-comments"` | `single.html`, not when `preview_status` is set | The live comments island mounts here, at `/` too when a static page is the [front page](#comments-on-the-front-page). Keep it when `comments_open` is false: the island still lists the approved comments. |

Write each `data-fp-*` hook as a bare attribute right before the tag's closing `>`
(`<ol class="rows" data-fp-rows>`), as the example does; the checker looks for it that way.
The endless-scroll script is theme-agnostic: copy it from the built-in theme
(`crates/ferropress-serve/src/templates.rs`, the `<script>` after "Endless-scroll enhancement")
into your `base.html` if you want the enhancement. Without it the pager is a plain set of
links, which is a fine theme too.

Core also adds to every public page, itself, the site's analytics snippet when an
Administrator has turned analytics on: just before the first `</head>`, after your own head
markup. A theme needs nothing for it and its templates see nothing of it; keep `</head>` in
`base.html` and `404.html`. See [analytics.md](analytics.md#for-theme-authors).

The islands are a WebAssembly bundle. Load it once, at the end of `base.html`, when the page has
something to mount:

```html
<script type="module">
import init from '/_fp/islands/ferropress_islands.js';
init({ module_or_path: '/_fp/islands/ferropress_islands_bg.wasm' });
</script>
```

## Assets and `asset_url`

Files under a theme's `assets/` folder are served to browsers. In a template, link to one with
`asset_url`, giving its path relative to `assets/`:

```html
<link rel="stylesheet" href="{{ asset_url('css/site.css') }}">
<img src="{{ asset_url('img/mark.svg') }}" alt="">
```

`asset_url` returns a URL of the form

```text
/_fp/theme/<theme id>/<version>/<path>
```

where `<version>` is a hash of all the theme's assets (16 hex digits). Any change to any asset
gives every asset a new URL, so browsers never use a stale file, and assets can be cached
forever. The version is per theme rather than per file so that relative references between
assets keep working: `url(../img/mark.svg)` in `css/site.css` resolves to the same version.

- **Caching.** A request for the current version is served with
  `Cache-Control: public, max-age=31536000, immutable`, the right `Content-Type` and an
  `ETag`. A request for an older version (a page cached before the theme changed) still gets the
  current file, with `no-cache`. `If-None-Match` answers `304 Not Modified`.
- **A missing asset is an error.** `asset_url('css/typo.css')` fails to render, so a theme
  whose templates reference a file it doesn't ship is rejected when it loads, and the log names
  the missing path. The contract checker also scans for literal `asset_url('…')` references in
  branches the load-time render may not reach.
- **What is served.** Every file under `assets/`, at any depth, except hidden files and folders
  (any name starting with `.`). A symlink is followed only if it points at a visible file or
  folder inside `assets/`; one that points elsewhere (outside the theme, at its templates or
  manifest, or at a hidden file), dangles or loops is skipped with a warning. Nothing outside
  `assets/` is ever served, and `assets/` itself must be a real folder, not a symlink.
- **Limits.** 16 MiB per file, 64 MiB and 4096 files per theme, and 512 bytes per path
  (`assets/` included). A theme over a limit doesn't load.
- **Inactive themes.** The assets of every registered theme are served, active or not, so a
  page rendered just before a theme switch still loads its stylesheet. An unknown theme id is a
  404.
- **Theme switches.** `asset_url` always yields the active theme's URLs; switching theme in the
  admin switches them at once.

Assets are read into memory when the theme loads. Editing a file on disk changes nothing until
the server restarts, or until hot reload picks it up.

## Deploying new theme files

The site keeps a history of each theme folder's files. Each version of a folder's files is a
**base**, named by a hash of its files. The first boot of a theme records its first revision and
its first base. Each boot after that checks every folder against what the site has recorded:

- **New files** are recorded as a new base. The newest base is the one that booted last, unless
  you stamp your builds (below).
- **The newest files, and nobody edited the theme in the admin**: the files become the next
  revision at once, as a deploy always has. One exception: a file someone settled in the admin
  by taking the deployed version of a conflict. If a later deploy takes that file back to an
  older version, it waits for a person, as below.
- **The newest files, and the theme was edited in the admin**: the server merges file by file.
  A file only the deploy changed takes the new version; a file only the admin edit changed keeps
  the edit; a file both changed the same way is fine. If nothing clashes, the merge is checked
  like any admin publish and goes live. A file both changed differently, a file that goes back
  to a version an earlier deploy had (a revert, or an old image booting late), or a merge that
  fails the checks **waits for a person**. The previous revision keeps serving meanwhile, and
  the server logs a warning naming the files.
- **Older files** (an old image restarting during a rolling deploy, or a deploy of files the site
  has already seen, such as a git revert) change nothing. Someone can still choose them from the
  admin of a server that has them ("Bring in"), and they go live when that choice is published.
  Over MCP or the admin API, a rebase with no target on a server whose files are older does
  the same: `rebase_theme` (or `POST /admin/api/themes/{id}/rebase` with no body) puts those
  files into the draft, and says so in its answer's `onto_disk_base`. On a server with the
  newest files, or while a newer deploy waits for a person, it rebases onto the live revision
  and the waiting deploy instead, as `onto_live: true` always does.

If your deploys can boot out of order, pass the build time of the theme files with
`--themes-built-at` (or `FERROPRESS_THEMES_BUILT_AT`), in RFC 3339 (`2026-12-04T15:00:00Z`).
When two bases both carry a stamp, the stamps decide which is newer, so an older build never
replaces a newer one, and a revert in git ships without waiting for a person.

A folder whose id is a theme created in the admin (not from files) is skipped with a warning:
the stored theme wins.

## Hot reload while you work

Start the server with `--theme-dev` (or `FERROPRESS_THEME_DEV=1`) and it watches the themes
dir. When a template, the manifest or an asset changes, it reloads the themes about 120 ms
after the last change, with no restart. Reload the browser to see the edit. A new theme folder
appears in the admin's list; a folder whose `theme.toml` is removed disappears from it.

An edit that no longer loads (a template syntax error, a half-saved manifest, a reference to a
missing asset) does not take the site down: the server logs the error and keeps serving that
theme's last good version until you fix it.

Hot reload is off by default. Leave it off in production, so a deploy that is still copying
files is never picked up half-written.

## Edited themes: serving the live revision

A theme edited in the admin or over MCP has a stored history of revisions, and the site serves
its **live revision**, not the folder. Every server instance on the same store does: a publish or
revert on one instance reaches the others through the store's change feed within moments, with
no restart and no polling. A request is rendered entirely by one revision, even while a publish
lands. Cached pages hold no theme output, so a publish regenerates nothing.

- **Unedited themes are served from the folder.** While a theme's live revision is exactly its
  folder's files, the server uses the folder as loaded, reading nothing from the store.
- **Assets come from the live revision**, under that revision's asset version (`immutable`, like
  any current asset). A request for another version gets the live file with `no-cache`.
- **A template that fails at runtime falls back.** If the live revision's templates fail to
  render a page (an error, or a render over its CPU time, fuel or size budget), that request is
  rendered with the revision that was live before it. The failure is logged, and each instance
  reports a count, the last path and the error to the store at most once a minute, for the admin
  to show. A page the fallback rendered links the fallback's assets, which stay current. A busy
  render pool, or a render the server stalled past the wall-clock limit, is not a template fault
  and does not fall back.
- **A live revision that does not load** (corrupt bytes, or a tree this server version refuses)
  is replaced by the newest earlier revision that does, or failing that the folder, and the
  error is logged. If its bytes are only not stored yet (another instance writes them just after
  its commit), or the server failed its load-time check renders (they stalled past the
  wall-clock limit, or the render queue was full, a few times in a row: the server's failure,
  not the revision's), the instance keeps serving what it served and tries again over the next
  minute. Bytes still missing after that are given up on, as above. A revision the server still
  cannot check is never treated as broken: what is served stays, and the instance tries again
  every minute until the server recovers. The same goes for the revision a live one falls back
  to: while the server cannot check it, the live revision serves without a fallback, and the
  fallback is loaded once the server recovers. Meanwhile the instance's live status says what
  it is waiting for.
- **A theme folder the server could not check.** If the server fails a folder's load-time
  check renders on its own account at boot (they stalled, or the render queue was full, a few
  times in a row), the folder is not served yet (the site falls back to the default theme if
  it is the selected one) and is not treated as broken: the server scans the themes dir again,
  after a delay that grows to a minute, until the check renders pass, then serves the folder
  and runs its deploy check. Each such scan reads the whole themes dir, so it also picks up
  any other change made there since boot. A folder that fails on its own account (a template error, say) is
  skipped as before.
- **Checking an edit.** Every check of a theme (publishing, reverting, importing, a deploy's
  rebase, the quick check while editing) renders it. A check render the server fails on its
  own account (it stalled past the wall-clock limit, the render queue was full, or the render
  threads could not start) is tried again a few times; if it still fails, the check reports a
  `server-busy` error that names no theme file. Nothing in the theme is at fault: try again
  once the server is less busy. A preview's page is rendered once, like a live page, and a
  host failure there is reported as `server-busy` too.
- **Hot reload and edited themes.** With `--theme-dev`, a change on disk to a theme that has
  stored revisions shows only once it becomes the live revision (design section 3.8: the reload
  rebases the live revision onto the new files).

## Previewing an edited theme

The admin's Preview (and MCP's `preview_theme`) renders a page of the site's real content with
the draft or a past revision, in a sandboxed frame at `/_fp/theme-preview/<token>/<path>`. The
frame runs in an opaque origin, so a few things behave differently from the live site:

- **No redirects.** The preview renders the path you give it and does not consult the site's
  redirect table: an old URL that answers 301 on the live site is a 404 in the preview. Preview
  the new URL.
- **Link assets with `asset_url`.** In the preview, `asset_url` points at the preview's own copy
  of the tree's assets, which any origin may load. A URL written out by hand to the live assets
  (`/_fp/theme/<id>/<version>/…`), in a template or in a stylesheet, has no CORS header, so
  what the browser fetches with CORS fails from the frame: module scripts
  (`<script type="module">`) and fonts (`@font-face`). Stylesheets, images and classic scripts
  still load. Relative `url()` references between assets work, because they stay inside the
  preview's copy.
- **Paths under `/_assets/`.** The frame serves the preview's assets at
  `/_fp/theme-preview/<token>/_assets/<version>/<path>`, so a public path that starts with
  `/_assets/` and has two or more segments after it (a grandchild of a page slugged `_assets`)
  can't be previewed.

## Getting live edits back into git

`ferropress-server theme …` reads a site's stored themes straight from the store, for an
operator or a deploy script. Point it at the same store and blob dir as `serve` (`--data-dir`
and `--blob-dir`, or `FERROPRESS_DATA_DIR` and `FERROPRESS_BLOB_DIR`; `--store remote` works as
for `serve`). No `theme` command edits a theme or reverts one: those go through the admin or
MCP, which validate every change.

- `theme status [--theme <id>]`: for each stored theme, its kind (files or store-owned), its
  live revision, whether it is customized (its live files differ from the base they sit on), where it
  stands against the newest files (`current`, `behind`, or a rebase pending, with the two
  bases), what the themes dir here holds for it (`--themes-dir`, as for `serve`), the files a
  pending deploy conflicts on, and the draft with its unresolved conflicts. Folders that have
  no stored revisions yet (the server has not booted with them) are listed too.
- `theme history --theme <id> [--limit <n>]`: the revisions, newest first (20 by default): who
  made each (and with which API token), when, from where (`admin`, `mcp`, `deploy`, `revert`),
  its message, its tree and base hashes, and the files it added, modified and deleted.
- `theme export --theme <id> --patch <file>`: the live revision's changes against its base as
  a git-style patch (`-` writes it to standard output). Paths are relative to the theme
  folder, so from the repo root:

  ```sh
  ferropress-server theme export --theme bold --patch bold.patch
  git apply --directory=themes/bold bold.patch
  ```

  The patch's header names the base it was made against. `git apply` checks each hunk's
  surrounding lines, not that hash, so compare the hash with `theme base-hash` first if the
  folder may have moved on. An image or a font is in the patch as a git binary patch, which
  `git apply` applies only to the exact file the export's base holds (it checks the file's
  git blob id), so a binary file that has moved on is refused rather than overwritten. With no
  changes the patch is only its header, which `git apply` refuses
  ("No valid patches"), and the command says so on standard error.
- `theme export --theme <id> --into <dir>`: write the changed files into the theme folder
  `dir`, and remove the deleted ones. It first checks that the folder's tree hash equals the
  export's base and refuses otherwise, writing nothing, so it never puts older versions over
  newer files. Afterwards the files the loader reads (`theme.toml`, the templates and
  `assets/`) are exactly the live tree; anything else in the folder is left alone. If a write
  fails part-way, the folder is no longer at the base and a retry is refused: restore it (`git
  checkout -- themes/<id>`) and export again. A store-owned theme's export
  is against an empty folder, so `--into` a new folder brings the whole theme into git.
- `theme base-hash <dir>`: the tree hash of a theme folder, the hash a base is named by. Only
  the files the theme loader reads count (`theme.toml`, the templates and `assets/`), so a
  README or `.git` beside them does not change it.

The admin's **Export** screen downloads the same patch, or a zip: of the changed files (the
deleted ones listed in the archive's comment), or of the whole theme. MCP's
`export_theme_changes` gives either with `format: "zip"`. A store-owned theme (an imported one,
say) has no files, so its Export screen offers all of it, for a new theme folder in your repo.

Once the exported files are committed and deployed, the deploy's rebase finds them equal to the
live edits, and the theme is plain files again (`customized: no`). Exporting is never required:
a theme can stay customized, at the price of the conflicts a later deploy may raise.

## Importing a theme from a zip

An Administrator can add a theme without touching the server's files: **Import a theme from a
zip** on the admin's theme list (or MCP's `import_theme`) takes a zip of a theme folder and
makes a new theme that lives in the site's store. Zip the folder itself or its contents:
`theme.toml` must be at the top of the archive or inside one top-level folder, and that
folder's name must not start with `.` (a hidden file or folder at the top is ignored). Only
`theme.toml`, the templates and `assets/` are taken; anything else in the archive (a README,
`.git`, `__MACOSX`) is left out and listed. The theme's id is the `id` in its `theme.toml`, and
it must not be one the site already has.

The archive goes through the same validation gate as a publish before anything is stored, and
the limits above apply (1 MiB per text file, 16 MiB per image or font, 64 MiB and 4096 files of
assets, 512 bytes per path), so the archive may be at most 151 439 271 bytes, which holds any
theme within them however a zip tool packs it, with up to 33 816 576 bytes of other files beside
it (Finder's `__MACOSX` resource forks, a README). A file the archive holds in more bytes than
any zip tool would for its size is refused, and so are bytes outside the files (a prefix, padding)
past what a zip tool writes. An archive that tries to write outside its folder, holds links or encrypted entries,
names a file twice, or has two names that differ only in case is refused, with each problem at
its path. The new theme is not active: choose it under Appearance (or set `appearance.theme`).
A whole-theme zip from another site's Export screen imports as the very same files.

## Checking a theme against the contract

Ferropress ships a checker for the structural contract above: that every theme folder loads
(including that templates read only declared [theme options](#theme-options), and that
`[listing]` is valid), the pager and
archive hooks, that terms and archive fields reach the page, that every declared widget area reaches some page that can show it (see `[widget_areas]` in [`theme.toml`](#themetoml)), that search is not
mounted when `features.search` is false, that a listing row's body shown as markup is not
escaped, that every page shape renders (every declared [page template](#page-templates)
included, with a body of several `<h2>` sections), that a page template opting in to
[recent posts](#recent-posts-on-a-page) shows them (`recent-posts`), that every literal `asset_url` reference
resolves, that a [layout](#layouts) and a spacer reach the page and the theme's
stylesheets use their hooks, that every declared [block style](#block-styles) and
[font size](#font-sizes) and [text colour](#text-colours) has a rule, and, when the theme ships `form.html`, that it shows every
[form](#forms) result's message and, on an invalid one, the form unescaped (`form-result`),
and that every search box sends `s` to `/` by GET and a shipped `search.html` shows the words
searched for and each result's title and link, and the byline and terms when it reads them
(`search`; see [Search](#search)).
It asserts nothing about your copy, class names or styling.

The values it injects have the same shape as the real context, so a theme may branch or
filter on any documented field. For term chips it hands both a category-like chip
(`hierarchical: true`) and a tag-like one (`hierarchical: false`), and passes when at least
one of them shows its name and link: a theme that shows only categories
(`terms | selectattr("hierarchical")`) passes, one that shows no chips at all fails. A theme
whose listing rows show no terms declares `[listing] terms = false`, and its rows must then
show nothing that depends on their terms (see [Terms on listing rows](#terms-on-listing-rows));
its single page must still show a chip.
Archives are probed as every kind: a term, a date and an author archive must each show
`archive.name` (a theme may phrase the others differently, such as "Posts from March 2024"
or "Posts by Ada Lovelace"). Since 0.15.0 that includes author archives: a
`home.html` that names only term and date archives, with no fallback heading, now fails until
it names an author archive too. Linking a byline to `author_url` is up to the theme; the check
does not ask for it.

Each failure names the check (such as `pager-hooks`), the template, and what in it failed
(such as `page 1 data-fp-next`).

Point it at the folder that **contains** your theme folders (the themes dir, not the theme
itself), from a Ferropress checkout:

```sh
cargo run --manifest-path xtask/Cargo.toml -- theme-contract-check /path/to/your-project/themes
```

or set `FERROPRESS_EXTERNAL_THEME_DIR=/path/to/your-project/themes` and leave the argument out.
Every theme in that folder is checked. The checker always checks the bundled example theme
too.
