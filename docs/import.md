# Importing from WordPress

Ferropress imports a WordPress site from its export file (WordPress admin →
**Tools → Export → All content**, a WXR file). This note is the design: what is
read, what each WordPress thing becomes, and what happens to whatever has no
Ferropress counterpart. Nothing is dropped silently: every loss or change is a line
in the import report.

Status: the pure conversion layer (`crates/ferropress-import`) is in place. Writing
to a store (the `ferropress import wordpress` command, the MCP tool and the admin
upload screen) and the media aliases for old upload URLs come in the PRs that
follow; their design is below so the pieces fit.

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
| `post_date_gmt` | publish date in the site's time zone | an unscheduled draft (zero GMT date) uses `post_date` as site wall-clock |
| author | User | see *Authors* |
| category (with parents), tag | Term (category hierarchy kept), Term | archive paths `/category/parent/child` and `/tag/slug` match WordPress's defaults |
| comment | Comment | threading (`parent`), status (approved / pending / spam / trash), author name, email, URL, IP, date; body converted like classic content |
| pingback, trackback | — | skipped, counted in the report |
| nav menu + items | Menu + MenuItems | order, nesting, target; items pointing at imported posts / pages / terms link to their new paths. Menu *locations* are theme settings, not in the export: reported |
| attachment (image) | Media | the file comes from `--uploads-dir` or is downloaded from its URL; alt text and caption kept |
| attachment (not an image) | — | Ferropress media holds images only: reported, links to it stay pointing at the old site |
| `_thumbnail_id` | featured image | |
| `_wp_old_slug`, the old permalink | Redirect | see *Old URLs* |
| other post meta | — | only meta with a Ferropress field is read; the rest is listed (key names, once per key) in the report |
| reusable block (`wp_block`) | inlined where used | a reusable block that shows itself (directly or through others) is shown once, as WordPress does |
| custom post types | — | reported per type with a count |

### Authors

Each export author becomes a Ferropress user — matched first to an existing user
by email, then by login, so a re-run or a site that already has the person does not
create a duplicate. WordPress password hashes are **never** imported: they are not
in the export, and a hash from another system would be a login nobody chose. An
imported user has no password and cannot sign in until an administrator sets one
or sends a reset. The role is `author` by default (`--author-role` to choose
another); WordPress roles are not in the export.

### Idempotency

Every object the import creates is recorded in an `ImportRecord` keyed by the
source and the WordPress id (`wp:<site>:<kind>:<id>`), with a fingerprint of the
source data. A re-run:

- skips an object whose source is unchanged (a second run of the same file writes
  nothing),
- updates one whose source changed, unless the Ferropress copy was edited since the
  import, which is reported as a conflict and left alone (`--overwrite` to replace
  it).

Block uids are fresh on every conversion, so the fingerprint is of the source,
not of the converted tree.

`--dry-run` does the whole conversion and prints the full report, and writes
nothing.

### Old URLs

An imported post or page whose old permalink path differs from its new path gets a
301 `Redirect` from the old path; so does each `_wp_old_slug`. Attachment pages
redirect to the image. Old upload URLs — the original file and every size variant
WordPress made (`name-300x200.jpg`, `name-scaled.jpg`, `name-rotated.jpg`, edited
copies `name-e1700000000000.jpg`, the pre-`-scaled` original) — become media
aliases of the imported media item, so links from elsewhere keep working. `?p=123`
links cannot be redirected (a query string is not a path), so they are rewritten
wherever they appear in imported content.

## Content conversion

A body is block-editor markup (`<!-- wp:name {attrs} -->`) or classic HTML. Both
end in one HTML → blocks walker; the block layer adds what only the attributes say
(an image's attachment id, alignment and width; a gallery's columns; an embed's
URL) and handles blocks with no HTML.

- **Classic** content follows `wpautop`: a blank line ends a paragraph, a single
  newline is a line break (`\n` in a run). Shortcodes are expanded first.
- **Inline**: `strong/b` → bold, `em/i/cite` → italic, `u/ins` → underline,
  `s/del/strike` → strikethrough, `code/kbd` → code, `<br>` → line break, links kept.
  Links and images pointing at the old site are rewritten to the new paths and to
  `/media/<token>`.
- **Blocks**: paragraph, heading, list (nested lists follow their item, as the
  editor nests them), quote and pullquote (citation as a final `— ` line), code
  (language from `language-x` / SyntaxHighlighter classes), preformatted, verse
  (a paragraph with line breaks), separator, image (caption, alignment, link,
  width), gallery (columns; old and 5.9+ formats), embed, details.
- An image, embed, table or list met inside a paragraph splits the paragraph
  around it.

### What has no Ferropress counterpart

Each case below is decided, and every one reports what it did. Codes are stable;
levels are Note (nothing lost), Warning (something changed or lost), Error (an item
could not be imported).

| Code | Level | Case → what happens |
|---|---|---|
| `block_from_html` | Warning | a plugin or unknown block with saved HTML → converted from that HTML |
| `block_unsupported` | Warning | a dynamic block (latest posts, archives, a query loop…) or a reusable block missing from the export → nothing; its opening comment is in the report |
| `layout_flattened` | Note | group / columns / cover / media-text / buttons / spacer / definition list / `<details>` → the content in order, without the layout |
| `custom_html_converted` | Note | a Custom HTML block → converted to blocks (content holds no raw HTML) |
| `table_flattened` | Warning | a table → one paragraph per row, cells separated by ` \| `, header cells bold |
| `embed_from_iframe` | Note | an `<iframe>` → an Embed (YouTube / Vimeo players become the video's page URL) |
| `non_image_media` | Warning | `<video>`, `<audio>`, `[audio]`, `[video]` → a link to the file; `[playlist]` → removed |
| `external_image` | Warning | an image hosted elsewhere → a link to it (Ferropress shows only its own media) |
| `media_unresolved` | Warning | an upload or attachment that was not imported → a link to where it was |
| `link_not_rewritten` | Note | a link to an old-site page that was not imported → left pointing at the old site |
| `unsafe_link_dropped` | Warning | a `javascript:` (or other unsafe) link → its text kept, the link removed |
| `element_dropped` | Warning | scripts, styles, forms, `<svg>` and the like, an embed with no URL, a gallery with no imported image → removed, the markup in the report |
| `shortcode_dropped` | Warning | a plugin shortcode (has `name=value` attributes, a closing tag or `/]`) → removed; an enclosing one keeps its content |
| `shortcode_kept_as_text` | Note | a bare `[word]` (could be a shortcode or just brackets) → kept as text |
| `gallery_order_fixed` | Note | a `[gallery]` with a random or other order → the listed order |
| `more_tag` | Note | `<!--more-->` → removed (the excerpt does its job) |
| `page_break_dropped` | Warning | `<!--nextpage-->` → removed; the pages become one |
| `footnotes_as_list` | Note | block-editor footnotes → a numbered list at the end |
| `footnotes_unreadable` | Warning | footnotes meta that is not valid JSON → not imported |
| `nesting_too_deep` | Warning | markup nested or tangled past what a linear first pass can bound, or shortcodes nested past 256 levels (block-editor blocks nested past 64 are read as plain HTML, one level up). The first pass counts the elements the HTML parser may hold open, conservatively, against a limit of 254: two under the 256 levels the conversion walks, so markup within it converts in full (the walk itself keeps just the text of anything nested deeper; markup read inside something already nested, such as a `[caption]` shortcode's content, gets what is left). Unclosed paragraphs, list items, cells and inline elements that the parser closes again (`<p><span>x</p>`, `<p><b>x<p>y`, `<li><a href=x>y`) count close to what the parser keeps, so no real post comes near the limit; hostile input can, and so can markup the parser really does nest one level deeper each time (a `<p><b>x</p>` left open, then text outside the paragraph, repeated hundreds of times) → that fragment of HTML is kept as plain paragraphs: its text is kept, in source order, but nothing else: headings, images, links, marks, lists and tables are dropped (the text of `<script>`, `<style>`, `<textarea>` and the like too, character references decoded; block tags, `<br>` and blank lines split it); shortcodes past the limit stay as written. Reported once per post, with the original HTML (shortened) in the report. The first pass reads the HTML parser's own tokens through a model of its tree builder, so a fragment within the limit is parsed exactly as without it; the bound keeps the importer's time linear in the body and its stack bounded on any input |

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
