# Writing a theme

A Ferropress theme is a folder of [MiniJinja](https://docs.rs/minijinja) templates, a
`theme.toml` manifest and, optionally, an `assets/` folder of static files. There is no build
step: the server reads the folder at boot.

A complete, working example lives in [`examples/themes/minimal`](../examples/themes/minimal).
Copy it to start your own. Ferropress's own test suite runs the theme contract checker on it,
so it always matches what this page describes.

- [Directory layout](#directory-layout)
- [`theme.toml`](#themetoml)
- [Templates](#templates)
- [Context reference](#context-reference)
- [Hooks and islands](#hooks-and-islands)
- [Assets and `asset_url`](#assets-and-asset_url)
- [Hot reload while you work](#hot-reload-while-you-work)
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
    ├── page-wide.html    a page whose template is "Wide" (required)
    ├── home.html         the front page, its older pages, and term archives (required)
    ├── 404.html          the not-found page (optional)
    └── assets/           static files served to browsers (optional)
        ├── css/site.css
        └── img/mark.svg
```

The built-in theme (`default`) is always available, whatever the themes dir holds. The site
owner picks the active theme under **Appearance** in the admin. Switching takes effect at once,
with no restart.

A theme is registered only if it loads cleanly: the manifest parses, every required template
is present and compiles, its assets load, and each template renders every page shape the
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
```

| Field | Meaning |
| --- | --- |
| `id` | The theme's identity: the stored setting value, and part of its asset URLs. ASCII letters, digits, `-` and `_`; no dots. Must be unique across the themes dir. |
| `name` | The label the admin shows. Defaults to `id`. |
| `[menus]` | The nav locations the theme renders, as `key = "Label"`. The admin assigns a menu to each; templates read it as `nav.<key>`. Absent or empty means one location, `primary`. |
| `[widget_areas]` | The widget areas the theme renders, as `key = "Label"`. Keys use ASCII letters, digits, `-` and `_`, and may not start with `_`. Templates read an area as `widgets.<key>` (or `widgets["below-post"]` for a key with a `-`). Absent means none. |

## Templates

| Template | Used for |
| --- | --- |
| `base.html` | Not rendered on its own. The others `{% extends "base.html" %}` and fill its blocks. |
| `single.html` | A post, or a page with the default template. Also the front page when the site uses a static page as its front page (`is_home` is then `true`). |
| `page-wide.html` | A page whose template is set to **Wide** in the editor. Same context as `single.html`. |
| `home.html` | The front page's list of latest posts and its older pages (`/page/2`, …), and every term archive (`/category/…`, `/tag/…`). `archive` is set only on a term archive. |
| `404.html` | Any URL with nothing to show. Optional: without it, core serves a plain fallback page. |

Templates are HTML with autoescape always on: `{{ value }}` is escaped. Two values are
already HTML and must be written with `| safe`: `body` (the rendered post) and a widget's
`html`. Both are sanitized by core before your template sees them.

## Context reference

Every variable a template can read, with the templates that receive it (`all` means `single`,
`page-wide`, `home` and `404`; `single` here includes `page-wide`). `a[].b` is field `b` of
each item of list `a`; `<location>` and `<area>` stand for the keys your manifest declares.
"or null" means the value may be missing; test it with `{% if … %}`.

A test checks this table against the server's real context types in both directions, so it
can't drift.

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
| `nav` | object | all | The menus assigned to the theme's nav locations. |
| `nav.<location>` | list | all | The items of the menu in that location. Absent when no menu (or an empty one) is assigned, so test it with `{% if nav.primary %}`. |
| `nav.<location>[].label` | string | all | The item's text. |
| `nav.<location>[].href` | string or null | all | The item's link; null for a label that only groups children. |
| `nav.<location>[].new_tab` | bool | all | Open the link in a new tab. |
| `nav.<location>[].aria_current` | bool | all | The item links to the page being rendered; set `aria-current="page"`. |
| `nav.<location>[].children` | list | all | Sub-items, with the same fields. |
| `widgets` | object | all | The widgets placed in the theme's widget areas. |
| `widgets.<area>` | list | all | The widgets in that area, in order. Absent when the area has nothing to show. |
| `widgets.<area>[].id` | number | all | The widget's stable id. |
| `widgets.<area>[].kind` | string | all | The widget type (`text`, `custom_html`, `newsletter`, `recent_posts`, `recent_comments`, `categories`, `tag_cloud`, `nav_menu`, `pages`, `search`, `meta`, `image`), for styling. |
| `widgets.<area>[].title` | string | all | The widget's heading; empty when it has none. |
| `widgets.<area>[].html` | HTML | all | The widget's body, sanitized; write it with `\| safe`. |
| `features` | object | all | Optional capabilities this server can provide. |
| `features.search` | bool | all | Search has a backend. When `false`, mount no search island. |
| `meta` | object | single, home | Open Graph and Twitter card values for the page. |
| `meta.title` | string | single, home | Title for `og:title`. |
| `meta.description` | string or null | single, home | Description for `og:description`. |
| `meta.url` | string or null | single, home | Absolute URL for `og:url`. |
| `meta.image` | string or null | single, home | Absolute image URL for `og:image`. |
| `meta.site_name` | string | single, home | Site name for `og:site_name`. |
| `meta.type` | string | single, home | `article` or `website`, for `og:type`. |
| `meta.twitter_card` | string | single, home | `summary_large_image` when there is an image, else `summary`. |
| `title` | string | single, 404 | The post or page title; on the 404 page, its heading. |
| `kicker` | string or null | single | A short label beside the dateline. Core leaves it null today; a theme that shows it must handle null. |
| `dateline` | string or null | single | The publish date, formatted per the site's date settings; null when the entry has never been published (a draft preview). |
| `author` | string or null | single | The author's display name. |
| `author_initials` | string | single | The author's initials, for an avatar placeholder; empty when there is no author. |
| `featured_image` | string or null | single | URL of the featured image. |
| `terms` | list | single | The post's categories and tags. |
| `terms[].name` | string | single | The term's name. |
| `terms[].href` | string | single | The term archive's URL. |
| `terms[].taxonomy` | string | single | The taxonomy's key (e.g. `category`). |
| `terms[].hierarchical` | bool | single | The taxonomy is hierarchical (categories) rather than flat (tags). |
| `body` | HTML | single | The rendered post body, sanitized; write it with `\| safe`. |
| `posts` | list | home | The posts on this page of the list. |
| `posts[].title` | string | home | The post title. |
| `posts[].url` | string | home | The post's URL. |
| `posts[].excerpt` | string | home | Its excerpt (may be empty). |
| `posts[].body` | HTML | home | Its full rendered body, sanitized; write it with `\| safe`. For showing some rows in full (see [Full posts in a listing](#full-posts-in-a-listing)). |
| `posts[].dateline` | string or null | home | Its formatted publish date. |
| `posts[].author` | string or null | home | Its author's display name. |
| `posts[].featured_image` | string or null | home | URL of its featured image. |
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
| `total` | number | home | How many posts this listing holds across all its pages: every published post on the front page, the term's posts on an archive (the same as `archive.total`). |
| `archive` | object or null | home | Set on a term archive (`/category/…`, `/tag/…`); null on the front page. |
| `archive.name` | string | home | The term's name. |
| `archive.description` | string or null | home | The term's description. |
| `archive.total` | number | home | How many posts the term has, across all pages. |
| `path` | string | 404 | The requested path that was not found. |
<!-- context-reference:end -->

### Full posts in a listing

Every listing row carries both `post.excerpt` and `post.body`, so a theme can show the newest
posts in full and the rest as excerpts, the way many blogs do. `loop.index` counts from 1 on
each page, so test `pager` too if only the first page should expand (it is null when the list
fits on one page):

```jinja
{% for post in posts %}
  {% if (not pager or pager.page == 1) and loop.index <= 2 %}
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

## Hooks and islands

A few attributes and ids let core's scripts and the interactive islands work with any theme's
markup. The contract checker verifies them.

| Hook | Where | What it does |
| --- | --- | --- |
| `data-fp-rows` | `home.html`: the element whose children are the post rows | Endless scroll appends the next page's rows here. |
| `data-fp-pager` | `home.html`: the element around the older/newer links | Endless scroll hides it once it works, and shows it again if a fetch fails. |
| `data-fp-next` | `home.html`: the link to `pager.older` | The page endless scroll fetches next. Only when `pager.older` is set. |
| `id="fp-search"` | anywhere, only `{% if features.search %}` | The search island mounts here. |
| `data-fp-island="search"` | rendered by core inside a Search widget | The same island, for each Search widget. |
| `id="fp-comments"` | `single.html`, not when `preview_status` is set | The live comments island mounts here. |

Write each `data-fp-*` hook as a bare attribute right before the tag's closing `>`
(`<ol class="rows" data-fp-rows>`), as the example does; the checker looks for it that way.
The endless-scroll script is theme-agnostic: copy it from the built-in theme
(`crates/ferropress-serve/src/templates.rs`, the `<script>` after "Endless-scroll enhancement")
into your `base.html` if you want the enhancement. Without it the pager is a plain set of
links, which is a fine theme too.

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
- **Limits.** 16 MiB per file, 64 MiB and 4096 files per theme. A theme over a limit doesn't
  load.
- **Inactive themes.** The assets of every registered theme are served, active or not, so a
  page rendered just before a theme switch still loads its stylesheet. An unknown theme id is a
  404.
- **Theme switches.** `asset_url` always yields the active theme's URLs; switching theme in the
  admin switches them at once.

Assets are read into memory when the theme loads. Editing a file on disk changes nothing until
the server restarts, or until hot reload picks it up.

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

## Checking a theme against the contract

Ferropress ships a checker for the structural contract above: the pager and archive hooks,
that terms, archive fields and every declared widget area reach the page, that search is not
mounted when `features.search` is false, that every page shape renders, and that every literal
`asset_url` reference resolves. It asserts nothing about your copy, class names or styling.

Point it at the folder that **contains** your theme folders (the themes dir, not the theme
itself), from a Ferropress checkout:

```sh
cargo run --manifest-path xtask/Cargo.toml -- theme-contract-check /path/to/your-project/themes
```

or set `FERROPRESS_EXTERNAL_THEME_DIR=/path/to/your-project/themes` and leave the argument out.
Every theme in that folder is checked. The checker always checks the bundled example theme
too.
