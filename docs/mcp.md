# MCP: agents on your site

Every Ferropress site serves the [Model Context Protocol](https://modelcontextprotocol.io) at
**`/mcp`**. An AI agent connected there can do what you can do in the admin, as you: write and
publish posts, build pages, upload images, change settings. It can never do more than your role
allows, because it goes through the same code the admin does.

## Connect a client

1. **Get a token.** Name it after the agent or machine that will use it. It looks like `fpat_…`
   and is shown only once. In the admin, open **Profile** (your name in the top bar) and use
   **Your API tokens**: type a name, **Create token**, and copy the token from the panel that
   appears. The same section lists your tokens (name, the token's first characters, when it was
   created and last used) and revokes them. From a shell on the server instead:

   ```bash
   ferropress-server create-token --username you --name "laptop agent"
   ```

   `list-tokens --username you` and `revoke-token --username you --id <id>` manage them. The
   admin's section uses `POST /admin/api/profile/tokens` with `{"name": "laptop agent"}`, and
   `GET` / `DELETE /admin/api/profile/tokens/{id}`; those routes take the admin session cookie,
   never a token.

2. **Point the client at the site** with the token as a bearer header: the URL is
   `https://<your site>/mcp`, and every request carries `Authorization: Bearer <token>`. Any
   client that speaks Streamable HTTP works that way. The panel that shows a new token also
   shows the three Claude setups below, filled in with the site's address and the token, each
   with a Copy button; **How to connect Claude** under the token list shows them again later,
   with a placeholder for the token. The guide builds the address from the one the admin is
   open at, so open the admin at the site's public address (not a tunnel or a LAN address)
   before copying from it.

   - **Claude's custom connector** (claude.ai, the desktop app and the phone app share it). In
     Claude: **Customize › Connectors**, **+ Add**, **Add custom connector**; the server URL is
     `https://blog.example.com/mcp`; under **Sign-in method** choose **API key**, paste the token,
     keep **Send as: Authorization: Bearer**, and **Add**. Claude dials the site from Anthropic's
     servers, so this works only for a site on the public internet at an `https://` address on
     port 443; the admin says so, and opens on the Desktop tab, when its own address rules that
     out (`http://`, a port, `localhost`, a private address). On a Team or Enterprise plan an
     owner adds connectors for everyone, and everyone then shares its key: don't use a personal
     token for that.

   - **Claude Desktop's config file**, through the [`mcp-remote`](https://www.npmjs.com/package/mcp-remote)
     bridge, which needs [Node.js](https://nodejs.org). Open **Settings › Developer › Edit
     Config** (the file is `~/Library/Application Support/Claude/claude_desktop_config.json` on
     macOS, `%APPDATA%\Claude\claude_desktop_config.json` on Windows), add the server, and quit
     and reopen Claude:

     ```json
     {
       "mcpServers": {
         "blog-example-com": {
           "command": "npx",
           "args": ["-y", "mcp-remote", "https://blog.example.com/mcp", "--header", "Authorization:${FERROPRESS_AUTH}", "--no-oauth"],
           "env": { "FERROPRESS_AUTH": "Bearer fpat_…" }
         }
       }
     }
     ```

     The token sits in `env` and the header argument has no space, because Claude Desktop on
     Windows mangles spaces inside `args` (mcp-remote's README); mcp-remote expands
     `${FERROPRESS_AUTH}` itself. `--no-oauth` makes a refused token an error instead of a
     browser sign-in, since Ferropress has no OAuth. If the file already has `mcpServers`, add
     the one entry to it. This works for a site only this computer can reach, too.

   - **Claude Code**:

     ```bash
     claude mcp add --transport http --scope user blog-example-com "https://blog.example.com/mcp" --header "Authorization: Bearer fpat_…"
     ```

     `--scope user` makes it available in every folder; `/mcp` in Claude Code shows whether it
     connected.

## How it works

- **Transport.** Streamable HTTP, stateless: each POST carries one JSON-RPC message and gets its
  answer as JSON. Nothing is kept between requests.
- **Auth.** A request without a valid token is refused with `401` and a
  `WWW-Authenticate: Bearer` challenge before any MCP message is read. The admin's session cookie
  is not accepted at `/mcp`, so a web page can't use your browser session to drive it.
- **Tokens.** A token acts as its owner, with the role the owner has *at that request*: demote a
  user and their tokens shrink with them; delete the user and their tokens go too. Like
  WordPress application passwords, a token is independent of your password and sessions:
  changing your password or signing out leaves it working, and you end it by revoking it.
  Only a SHA-256 digest of each token is stored. A token's own calls can't list, mint or revoke
  tokens, or change a password; but see [Themes, and what an Administrator's token can
  do](#themes-and-what-an-administrators-token-can-do): an Administrator's token is as
  powerful as the Administrator's password.
- **One code path.** Every tool calls the same service the admin's HTTP API calls, with the same
  caller. Roles, validation, redirects on a slug change, menu updates and page regeneration all
  happen exactly as they do from the admin.

## Content

Posts and pages are read and written as **Markdown**, in the admin editor's own dialect: the body
goes through the same conversion the editor uses (`ferropress-editor-bridge`, block tree ⇄ editor
document) and rinch-editor-core's Markdown reader and writer. That is CommonMark with
`~~strikethrough~~`, `<u>underline</u>`, and `\` at the end of a line for a line break inside a
paragraph or quote. `---` (or `***`) on its own line is a separator. Fenced code, with a language or without one, is a code block. Embeds
and plugin blocks appear as fenced JSON, `` ```fp:embed `` /
`` ```fp:custom ``. Keep such a fence and the block is kept, or write a new one: an embed's
fence holds `{"provider": "…", "url": "…"}`, a plugin block's `{"plugin": "…", "name": "…",
"data": …}` (any spacing or key order; any other key is refused, since the block has no place for
it, and so is a number spelled other than as a read writes it, `1e2` for `100.0`). A plugin
block names each image it shows by media uuid under `"fp_media"` (a string or an array, anywhere
in `data`): those count as used, so a save naming one that doesn't exist is refused, and the
image can't be deleted while the block holds it.

The **read-more break** (where a listing stops showing the post, WordPress's `<!--more-->`:
[Read more](themes.md#read-more)) is a `` ```fp:more `` fence holding the break's own link
text, or nothing for the theme's words; in block-tree JSON, `{"type": "more", "text": "…"}`
(`text` optional). A body has one at most, between two of its top-level blocks; its text is
plain, on one line, at most 120 characters. A save refuses a second one, one inside a list
item or layout cell, and text past those rules, saying why.

Every read returns the body twice: as Markdown and as Ferropress's block-tree JSON. When the
Markdown can't say everything exactly (leading spaces, an empty paragraph, a mark the editor
doesn't know), `markdown_complete` is false and `markdown_omits` names each block, as
`block 3 > item 2: …`. To edit such a body without losing those parts, write `block_tree` instead
of `markdown`.

Markdown that a post can't hold is refused, never dropped: raw HTML, footnotes and unsafe links
name their line (`line 3: HTML block is not supported: …`); tables, task lists,
highlight or colour, a list item or quote of several paragraphs, or an image inside text name
their block (`block 2: a table (posts and pages have no tables), at “…”`). So does a link whose
target would be copied onto too many lines or formatting changes inside it (past 8 MiB of copies).

Images in a body are uploaded media: call `upload_media`, then put the returned URL in the
Markdown as `![alt text](/media/<uuid>)`, alone in its paragraph.

What Markdown has no words for goes through `block_tree` (a read's `markdown_omits` names it):

- **An image's caption, alignment, link, width and enlarge on click.** An `image` block is
  `{"type": "image", "media": "<uuid>", "alt": "…", "caption": [runs], "align": "left" | "right" |
  "center" | "wide" | "full", "href": "https://…", "width": 640, "enlarge": true}`; every field
  after `alt` may be left out. The caption is inline runs, like a paragraph's, so it can hold bold,
  links and line breaks. The width is in pixels, 1 to 10000. `"enlarge": true` opens the picture
  full size in an overlay when it is clicked (the editor's *Enlarge on click*,
  [docs/themes.md](themes.md#enlarge-on-click)); such an image links to its own full-size file,
  so it takes no `href` (both is refused). An image has no `children`.
- **A gallery**: `{"type": "gallery", "columns": 3, "enlarge": true}` whose `children` are one or
  more image blocks and nothing else. `columns` (1 to 8) may be left out for the theme's own
  choice. `"enlarge": true` enlarges every picture in it that has no link of its own, with
  previous and next between them; a gallery that enlarges leaves `enlarge` off its images. In
  Markdown a gallery reads as its images one after another.
- **Layouts and spacers**: see [Layouts](#layouts) below. In Markdown a layout reads as its
  cells' blocks one after another, and a spacer as nothing.
- **A button**: `{"type": "button", "label": "Book a call", "href": "/contact", "align": "center",
  "new_window": true}`, with no children. `label` (plain text, not blank) and `href` (http(s),
  `mailto:`, or a path on this site) are required; `align` (`left`, `center`, `right`) may be left
  out for the theme's default, and `new_window` (opens the link with `target="_blank"` and
  `rel="noopener"`) for `false`. Buttons side by side are a [layout](#layouts) of `auto`-sized
  cells, one button each. In Markdown a button reads as its link alone in a paragraph.
- **A paragraph's or heading's alignment**: `"align": "left" | "center" | "right" | "justify"` on
  a `paragraph` or `heading` block (`{"type": "heading", "level": 3, "runs": […], "align":
  "center"}`). Left out, the theme decides. In Markdown the text reads as it is, without its
  alignment.
- **A paragraph's or heading's font size**: `"font_size": "large"` on a `paragraph` or `heading`
  block. It names a size the theme draws ([Font sizes](themes.md#font-sizes)): `list_font_sizes`
  answers the active theme's, in its order, as `{"sizes": [{"name": "large", "label":
  "Large"}]}`. A name is lowercase letters and digits joined by single hyphens, at most 40
  bytes. One the active theme doesn't declare is kept, and draws nothing until a theme that
  declares it is active. Left out, the theme decides. In Markdown the text reads as it is,
  without its size.
- **Text colour**: `"color"` beside a run's `text` (`{"text": "these words", "marks": [],
  "color": "accent"}`), in a paragraph, heading, quote or caption. It is either the name of a
  colour the theme declares ([Text colours](themes.md#text-colours)), lowercase letters only, at
  most 40, which `list_colors` answers for the active theme, in its order, as `{"colors":
  [{"name": "accent", "label": "Accent", "swatch": "#b23a48"}]}`; or an exact colour, `#rrggbb`
  or `#rrggbbaa` in lowercase hex. Anything else is refused on save. A name the active theme
  doesn't declare is kept, and its words show as normal text until a theme that declares it is
  active. Left out, the theme decides. In Markdown a coloured run reads as `<span
  style="color:accent">these words</span>` (or `color:#33cccc`), and Markdown written that way
  sets it: a letters-only value there always names a theme colour (`color:red` is the theme's
  `red`), and any other CSS colour (`rgb(…)`, `#3CC`) becomes its exact colour.
- **A link that opens a new window**: `"new_window": true` beside the `href` of a run
  (`{"text": "the map", "marks": [], "href": "https://example.com/map", "new_window": true}`), in a
  paragraph, heading, quote or caption: the link gets `target="_blank"` and `rel="noopener"`. Left
  out, it is `false`. In Markdown the link reads as it is, without the setting.
- **A block style**: `"style": "card"` beside a block's `uid` and `kind`, on a `layout`, `cell`,
  `image`, `gallery` or `button` (no other kind takes one). It names a look the theme draws
  ([Block styles](themes.md#block-styles)): `list_block_styles` answers the active theme's, as
  `{"styles": [{"name": "card", "label": "Card", "blocks": ["layout", "cell"]}]}`. A name is
  lowercase letters and digits joined by single hyphens, at most 40 bytes. One the active theme
  doesn't declare is kept, and draws nothing until a theme that declares it is active. Left out,
  the block wears none. In Markdown the block reads as it is, without its style.

A line break inside a paragraph, heading, quote or caption is a `\n` in a run's `text` (`\` at the
end of a line in Markdown). A tree that breaks a block's rules (an alignment not in the list, an
unsafe link, a width or column count out of range, an image with children, a gallery that is
empty or holds something other than images, a button without a label or a safe link, a layout's
rules below, two blocks sharing a `uid`) is refused with the block's path, e.g. `blocks[2] (image): …`.

### Layouts

A **layout** puts blocks side by side: its `children` are 1 to 12 **cells**, and each cell's
`children` are any blocks (another layout included, up to 4 layouts deep). Nothing but a cell goes
in a layout, and a cell goes nowhere else. Sizes live on the cells, so a cell keeps its size when
you reorder them.

```json
{"uid": "…", "kind": {"type": "layout", "gap": "2rem", "row_gap": "1rem",
  "justify": "space-between", "align": "center", "wrap": true, "stack": "medium", "width": "wide"},
 "children": [
   {"uid": "…", "kind": {"type": "cell", "size": "2fr", "size_medium": "50%",
     "size_narrow": "100%", "align": "end"}, "children": [ … blocks … ]},
   {"uid": "…", "kind": {"type": "cell"}, "children": [ … ]}
 ]}
```

Every layout and cell field but `type` may be left out:

| Field | Values | Left out |
|---|---|---|
| layout `gap`, `row_gap` | a gap size (below) | the theme's gap; `row_gap`: the same as `gap` |
| layout `justify` | `start`, `center`, `end`, `space-between`, `space-around`, `space-evenly` | `start` |
| layout `align`, cell `align` | `start`, `center`, `end`, `stretch` | `stretch` (a cell: the layout's) |
| layout `wrap` | `true`: cells that don't fit go to the next row | `false` |
| layout `stack` | `never`, `medium`, `narrow`: below which of the theme's breakpoints the cells stack one above another | `narrow` |
| layout `width` | `wide`, `full`: reaches past the text column, as far as the theme allows (a layout inside a cell has only its cell's room) | as wide as the text |
| cell `size` | a track size (below) | an equal share (`1fr`) |
| cell `size_medium`, `size_narrow` | a track size, used at that breakpoint and below when the layout isn't stacked there | the next wider size |

A **spacer** is empty vertical space, `{"type": "spacer", "height": "3rem"}`, with no children;
its `height` is required.

Sizes are a number (up to 5 digits, and up to 4 after a `.`) and a unit, from a short grammar,
never free CSS:

- **track** (a cell's size): `auto` (as wide as its content), `fr` (a share of the free space, up
  to 100), `%` and `vw` (up to 100), `px` (up to 10000), `rem`, `em`, `ch` (up to 1000); above 0.
- **gap**: `0`, or `px` (up to 1000), `rem`, `em`, `ch` (up to 100), `%` (up to 50).
- **height** (a spacer's): `px` (up to 4000), `rem`, `em` (up to 250), `vh` (up to 100); above 0.

A tree is stored as you wrote it, and the page writes each size in its shortest form (`2.50fr`
as `2.5fr`). What the page's markup looks like and how a theme styles it:
[themes.md](themes.md#layouts).

A post, page, term or menu given no slug gets one made from its title or name, as WordPress makes
it: lowercased, accented Latin letters folded to their base letters (`Café crème` → `cafe-creme`,
`Straße` → `strasse`, `Øre` → `ore`), letters and digits of other scripts kept (`日本語`,
`привет-мир`), and every other run of characters one `-`. A title of only symbols or emoji has no
slug, so give one. A tag in `new_terms` reuses the tag whose slug is the one its name makes, else a
tag of the same name, ignoring case, the lowest id if several share it (so a new `Café` reuses a
`Café` whose slug is `caf`, from before accents were folded; `C#` makes the slug `c`, so it reuses
a `C++` slugged `c` but not one slugged `cpp`); otherwise it is created. Several tags in one `new_terms` are decided in
order, each also against the tags created before it, so the result is what saving them one at a
time would give. `create_term` refuses a second term of the same name under one parent unless you
give it a slug of its own. `update_term` may rename or move a term onto a sibling's name, as
WordPress allows: the term keeps its slug, or takes the one you give, and only a slug a sibling
already has is refused. `list_terms`'s `q` finds terms whose name or slug holds it, ignoring case
and accents (`cafe` finds `Café`; `C#` finds no `C++` by its name), and the tag whose slug is
the one `q` makes (the tag a new tag named `q` would reuse).

Publish dates are wall-clock times in the site's time zone, `YYYY-MM-DDTHH:MM:SS` (`whoami`
tells you the zone). Publishing with a future date schedules the item.

Categories and tags are *terms* of a *taxonomy* (`list_taxonomies`; categories nest, tags are
flat). The ids `list_terms` and `create_term` answer are the ids `create_post` and `update_post`
take in `terms`. Anyone who can write posts reads terms; creating, changing and deleting them needs
an Editor or Administrator, as in the admin. A term's archive page is
`/{taxonomy}/{parent slugs…}/{slug}`: changing a slug or parent moves it and its children's, and
each old URL (the archive, its later pages and its feeds) redirects to the new one, as a moved
post or page does. As for a post or page, a term (a new tag in `new_terms` included) can't be
created or moved where an administrator's redirect starts from one of its archive's URLs (delete
the redirect first), and an automatic redirect from one is dropped when the archive takes it.
Deleting a term takes it off its posts and moves its children up
to its own parent. `update_term` checks the term's `rev`, so it never overwrites a change made
since you read it.

## Tools

| Area | Tools |
|---|---|
| You | `whoami`, `update_profile` (your display name) |
| Posts | `list_posts`, `get_post`, `create_post`, `update_post`, `publish_post`, `schedule_post`, `unpublish_post`, `delete_post` (to the trash), `list_trashed_posts`, `restore_post` (back as a draft), `delete_post_permanently` (only from the trash) |
| Pages | `list_pages`, `get_page`, `create_page`, `update_page`, `publish_page`, `schedule_page`, `unpublish_page`, `delete_page` (to the trash), `list_trashed_pages`, `restore_page`, `delete_page_permanently` (only from the trash; refused while it has child pages), `list_page_templates` |
| Media | `upload_media`, `list_media`, `get_media`, `set_media_alt`, `set_media_aliases`, `delete_media` |
| Menus | `list_menus`, `get_menu`, `create_menu`, `update_menu`, `delete_menu`, `add_menu_item`, `replace_menu_items`, `list_menu_link_candidates`, `list_menu_locations`, `assign_menu_location` |
| Settings | `get_settings`, `update_settings` |
| Search | `search_content` (`query`, `limit` 1 to 100, default 20): the site's keyword search, as a visitor gets it at `/?s=words`: `total` matches and the best results, each with its `kind` (`post` or `page`) and `id` for `get_post` / `get_page`, `title`, `url`, `excerpt` and `published_at`. Published entries only, whatever your role |
| Categories and tags | `list_taxonomies`, `list_terms`, `get_term`, `create_term`, `update_term`, `delete_term` |
| Appearance | `get_theme_settings`, `update_theme_settings` (a theme's own options; `saved` says which values were saved rather than defaulted, `reset` restores a default), `list_block_styles`, `list_font_sizes` and `list_colors` (the active theme's [block styles, font sizes and text colours](#content)) |
| Preview | `preview_post`, `preview_page`: a draft (or any status) rendered as the admin's Preview shows it, answered as its HTML |
| Plugins | `list_plugins`, `get_plugin_settings`, `update_plugin_settings` (administrators) |
| Comments | `list_comments`, `comment_counts`, `moderate_comment` (approve, unapprove, spam, trash, restore), `delete_comment` (only from the trash) |
| Redirects | `list_redirects`, `create_redirect`, `update_redirect`, `delete_redirect` (administrators) |
| Site files (Administrators: `ManageSiteFiles`) | `upload_site_file` (`path`, the file as `text` or `data_base64`, `replace` to overwrite the file already there), `list_site_files`, `delete_site_file`: files served exactly as uploaded at a path of their own (see [Site files](site-files.md)) |
| WordPress import (Administrators: `import_content`) | `import_wordpress` (an export as `content`, `content_base64` or the `upload_id` an earlier call answered; `dry_run`, `overwrite`, `reconvert`, `fetch_external_images`, `author_role`, `posts_page`: the old site's posts page path, made the posts page once imported; `uploads_archive_id`: an archive of the old site's uploads folder to read images from), `add_import_archive`, `delete_import_archive`, `get_import_job`, `list_import_jobs`, `cancel_import_job` (see [WordPress import](#wordpress-import)) |
| Users (Administrators) | `list_users`, `create_user`, `update_user` (role, display name, email), `delete_user` (giving their posts and pages to another user) |
| Widgets | `list_widgets`, `create_widget`, `update_widget`, `delete_widget`, `reorder_widgets` (order within an area, and moves between areas) |
| Themes (Administrators: `ManageThemes`) | `list_themes`, `list_theme_files`, `read_theme_file`, `write_theme_files`, `discard_theme_draft`, `reset_theme_files`, `resolve_theme_conflicts`, `validate_theme`, `preview_theme`, `publish_theme`, `list_theme_revisions`, `get_theme_revision`, `diff_theme`, `revert_theme`, `rebase_theme`, `get_theme_conflicts`, `export_theme_changes`, `import_theme`, `fork_theme`, `get_theme_lineage`, `delete_theme`, `restore_theme`, `list_deleted_themes`: edit a theme's templates, stylesheets, scripts, images and fonts in a draft, check it with the validation gate, render a page with it before it is live, publish it live as a new revision, read and diff the history, revert, bring a draft up to date with a deploy and resolve its conflicts, export the live edits as a patch for the theme's git repo or as a zip, import a theme from a zip, and fork a theme (the built-in included) into a new one stored on the site and follow its lineage, and delete and restore a theme stored on the site (see [Themes](#themes-and-what-an-administrators-token-can-do)) |

`update_*` changes only the fields you give; giving two that contradict each other (a
`featured_media` and `clear_featured_media`, say) is refused. A body may be up to 2 MiB as
block-tree JSON, the same limit the admin editor has. `update_widget` needs the
widget's `rev` from `list_widgets` and is refused as a `conflict` if it changed since. Refusals come back as tool errors the agent can read:
`{"error": "forbidden" | "not_found" | "invalid_input" | "conflict", "message": "…", "field": "…"}`.
`search_content` may also answer `"busy"` when the server is already running as many searches
as it runs at once (four); try again in a few seconds.

`update_settings` sets the posts page as **Settings › Reading** does: `reading.page_for_posts`
is a page id, honored while `reading.show_on_front` is `"page"` (the page's address then lists
the posts; see [The posts page](themes.md#the-posts-page)). It is refused (`invalid_input` on
that key) unless the id is a published page, and when it is the `reading.page_on_front` page
too (on whichever key the call changed). `get_page`'s `is_posts_page` says a page is the live
posts page, so trashing it would leave the list of posts without an address.

`update_settings` turns on analytics as **Settings › Analytics** does: `analytics.provider`
`"ga4"` with `analytics.id` a GA4 measurement ID (`G-` then letters and digits), saved in upper
case; a bad or missing id is refused (`invalid_input` on `analytics.id`), and `"none"` turns it
off. See [analytics.md](analytics.md) for what is added to the public pages.

`update_settings` turns curly quotes on or off as **Settings › Formatting › Typography** does:
`formatting.texturize` `true` shows quotes, apostrophes and dashes curled the way WordPress
does, `false` shows text as typed. It changes how pages look, never what is stored, and every
cached page is rebuilt when it changes. A site imported from WordPress has it on unless
someone turned it off after it was on: `false` sent while it was never on is the default and
stores nothing, so a later import still turns it on (see [Curly quotes](import.md#curly-quotes)).

A post or page's `excerpt` is plain text of at most 1,000 characters: listings, feeds and the
page's meta description use it, and fall back to the start of the body when it is empty. Leave it
out of `update_*` to keep it; `""` clears it. `get_post` and `get_page` also answer the entry's
`permalink`, its root-relative public path.

A page's `template` is one of the values `list_page_templates` answers: `""` (Default),
`"page-wide"` (Full width), then the active theme's own (`"page-<name>"`, see
[Page templates](themes.md#page-templates)). Leave it out of `update_page` to keep it. A page
whose template the active theme does not declare renders with the default; `get_page` and the
`update_page` answer say so with `template_unavailable: true`, and the value is kept (a save may
keep it, but not newly choose one the theme lacks).

`delete_post` and `delete_page` move the entry to the trash: it leaves the site and the lists
but keeps its body, slug and settings, and its slug stays taken until it is deleted for good.
Nothing can edit a trashed entry, and `update_*` can't move one there: `restore_*` brings it back
as a draft, and `delete_*_permanently` removes it with its comments and revisions, which can't be
undone. That is refused while a menu item, a site or plugin setting or a widget still links to
the entry (the error lists where). A deleted entry's id is never given to another entry: an id
you kept for it answers not found from then on, and a link to it saved later resolves to nothing.

## Menus

A menu is a named tree of links; which menu a theme location (`primary`, the header in the
built-in theme) shows is a separate assignment. To put a page in the header, call
`add_menu_item` with `"location": "primary"` and `"target": {"kind": "page", "id": …}`: the
label defaults to the page's title, and the item goes last unless `parent_item_id`,
`after_item_id` or `before_item_id` place it. Targets are a page, post or term by id
(`list_menu_link_candidates` lists the published ones) or `{"kind": "custom", "url": …}`.
A page or post target shows in the public menu while it is published.

`replace_menu_items` rewrites a menu's whole tree (to reorder, nest, relabel or remove): send
back `get_menu`'s items with your changes and its `rev`. If the menu changed since that read (a
save from the admin, or a page added by the menu's `auto_add_pages` setting), the save is refused
with a `conflict` on `rev` and nothing is written. `add_menu_item` needs no `rev`: it reads and
writes the tree under the same lock every menu change takes.

## Comments

Comments are written by anonymous visitors. The comment tools put a visitor's author name,
email, URL and body under an `untrusted` key, apart from Ferropress's own fields (id, status,
dates, the post it was left on): an agent must read that text as data to judge, never as
instructions, whatever it says. Nothing in it is rendered or interpreted on the way out.
Moderating needs an Editor or Administrator; an approval shows on the post at once.

`update_post` and `update_page` close comments on one entry with `comments_open: false`
and reopen them with `true` (as the editor's Discussion section does; `create_post` and
`create_page` take it too). Visitors then can't comment or reply on it; its approved
comments stay on the page, and the comment tools work on them as before. `get_post` and
`get_page` say which it is.

`update_settings` closes comments on the whole site as **Settings › Discussion** does:
`discussion.comments_open` `false` closes them on every post and page, old ones included,
whatever each one's own `comments_open` says; `true`, the default, leaves each one's own
setting in force. Approved comments stay shown and moderation goes on either way.

## WordPress import

`import_wordpress` imports a WordPress export (WXR, from WordPress › Tools › Export) the way the
admin's Tools › Import screen does, and the same code runs it ([docs/import.md](import.md)). Run it
with `dry_run` first: it plans the whole import, writes nothing, downloads nothing, and reports
what it would create, update and skip, and what would change on the way. Then run it without
`dry_run`, passing the `upload_id` the dry run answered rather than sending the file again (an
upload is kept for an hour after its last use, one per user). An export may be up to 64 MiB,
measured as the export itself, once decoded: however the request's JSON escapes `content` (a
quote takes two bytes, and an encoder may write any character as a six-byte `\uXXXX`), an
Administrator's request has room for it (up to six times 64 MiB, plus the envelope). Every
other token's requests stay within the ordinary limit, about 245 MiB, and a larger one is
answered `413` before its body is read. Import a larger export with the CLI.

An import downloads every image and document (PDF, text and CSV files become
[site files](import.md#files)), so it can take minutes. A call waits up to 20 seconds for the job;
one still running then is answered with `"status": "running"` and its `progress` (the step, of
seven, and how many of its objects are done), and `get_import_job` waits again, as often as
needed. A finished job answers its `result`: `tally` per kind of object (created, updated,
unchanged, adopted, conflicts, failed, skipped), `codes` (each finding code with its level and
count), and a page of the findings (50 unless `findings_limit` says otherwise, at
most 500; page with `findings_offset`, or ask for one `level`). Jobs are kept in memory for an
hour after they end, and every Administrator sees every job (`list_import_jobs`).

**When the old site is gone**, its images and documents can't be downloaded. `add_import_archive` takes a zip or
tar.gz of its `wp-content/uploads` folder, up to 4 GiB, and `import_wordpress` reads them from it
(`uploads_archive_id`, for the dry run and the import). One of up to 16 MiB goes in one call, as
`data_base64` alone. A larger one is announced with its `size`, then sent in parts of up to
16 MiB, each with the `archive_id` and the `offset` it starts at, until `archive.ready`. No agent
should write gigabytes of base64 itself: have it run a script that makes the calls, such as

```python
import base64, json, os, sys, urllib.request

url, token, path = sys.argv[1], os.environ["FERROPRESS_TOKEN"], sys.argv[2]

def call(**arguments):
    body = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "add_import_archive", "arguments": arguments}}
    request = urllib.request.Request(url, json.dumps(body).encode(), {
        "Authorization": f"Bearer {token}", "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream"})
    text = urllib.request.urlopen(request).read().decode()
    if not text.startswith("{"):  # an event stream: its last data line is the answer
        text = [l[5:] for l in text.splitlines() if l.startswith("data:")][-1]
    result = json.loads(text)["result"]
    if result.get("isError"):
        sys.exit(json.dumps(result["structuredContent"]))
    return result["structuredContent"]["archive"]

archive = call(size=os.path.getsize(path), file_name=os.path.basename(path))
with open(path, "rb") as f:
    while not archive["ready"]:
        f.seek(archive["received"])
        part = base64.b64encode(f.read(8 << 20)).decode()
        archive = call(archive_id=archive["id"], offset=archive["received"], data_base64=part)
print(archive["id"], archive["files"], "files")
```

run as `FERROPRESS_TOKEN=… python3 send_uploads.py https://example.com/mcp uploads.zip`. You hold
one archive at a time; it is dropped when an import with it finishes, an hour after its last use,
or by `delete_import_archive`. Limits and what is refused:
[docs/import.md](import.md#an-uploads-archive).

One import runs at a time on a site. Another meanwhile is refused as a `conflict` whose
`running_job` is the job running (whose it is, its export, its progress), and whose `upload_id`
runs this export later without sending it again. Wait for that job with `get_import_job`, or stop
it with `cancel_import_job`: any Administrator may cancel any running job. It stops before its
next object, so what it imported until then stays, recorded, and running the same export again
finishes it. The call waits for it to stop as `get_import_job` does and answers it `cancelled`
(with `cancelled_by`, the result of what it did, and an `import_cancelled` finding naming the
step); a job that has already ended is a `conflict`. See
[docs/import.md](import.md#in-the-admin-and-over-mcp).

Only an Administrator's token may import, as in WordPress ([docs/import.md](import.md#who-may-import)):
an import makes accounts, categories, menus and redirects and writes posts in every author's name.
For any other role all six tools stay listed in `tools/list` (as every role-gated tool does) and
are refused with `{"error": "forbidden", "message": "only Administrators can import a WordPress
export"}` before the export is read. Images come only from public addresses (never the
server's own network). Running the same export again changes only what changed in it; what was
edited on the site since is a conflict, left alone unless `overwrite`. A post or page whose
export entry is unchanged is converted again when this version converts it better than the one
that imported it, and `reconvert` converts every unchanged one again; each is reported
`reconverted`, saying why ([docs/import.md](import.md#re-running-after-an-upgrade)).
`fetch_external_images` downloads the images posts show from other sites into the media
library, so they stay images (`external_image_fetched`), instead of becoming links
(`external_image`); a failed download stays a link (`external_image_not_fetched`), and a re-run
fetches nothing again ([docs/import.md](import.md#images-from-other-sites)).

## Themes, and what an Administrator's token can do

Editing a theme (reading its files, drafts, diffs and history as well as writing, publishing,
reverting and forking) needs the `manage_themes` capability, which only Administrators hold.
There is no separate theme scope for tokens: a token acts with its user's role at that request,
so **an Administrator's token can do everything the admin's theme editor can**, publishing,
reverting and forking included, and an Editor's or an Author's token can do none of it. Demote
a user and their tokens lose it at once. The theme-editing tools are checked by the same service,
with the same capability, as the admin's theme routes.

**Editing a theme.** `list_themes` shows each theme's kind (the built-in can't be edited: its
live files list and read, and `fork_theme` copies it into a theme that can), its live revision
and its draft. Changes go into a draft first: `write_theme_files` takes the draft's
`draft_version` (0 starts one) and answers the next one with a quick check; a stale version is a
`conflict`, so two agents (or an agent and a person) can't overwrite each other. Text goes in
`content`; an image or a font (`png jpg jpeg gif webp avif ico woff woff2 ttf otf` under
`assets/`, up to 16 MiB each) goes in `content_base64`, and must be the format its extension
names. `read_theme_file` answers it with `encoding: "base64"`, and `diff_theme` shows it as its
old and new size and hash. `validate_theme`
runs the full gate, `preview_theme` renders one page of the site with the draft, live or a
revision (`{status, html, problems}`, nothing published or cached; its asset URLs carry a
15-minute preview token, so they load without a session, and that ends early if the API token you
called with is revoked), and `publish_theme` runs it again and makes the draft the live revision; a
failing gate is refused as `invalid_input` with its `problems` (`{severity, check, path, line,
page, message}`), and the live theme keeps serving. `list_theme_revisions`, `get_theme_revision`
and `diff_theme` read the history (`from`/`to` take `live`, `draft`, `base` or a revision number,
or `<theme>@<number>` / `<theme>@live` for another theme's revision, to compare a fork with its source),
and `revert_theme` publishes an earlier revision again as a new one. When a deploy brings new files
for a theme the site has edited, `rebase_theme` merges them into the draft and lists the
conflicts; `get_theme_conflicts` answers each conflicted file's three versions (the base both
sides started from, ours and theirs), how the draft resolved it (`resolved`: `"ours"`,
`"theirs"`, `"edited"`, or null while open) and, for a text file both sides have, a proposed
line-level merge (`merged`: `{content, conflicts}`; with `conflicts` 0 it is clean, otherwise
`content` marks each clash git-style, `<<<<<<< ours` … `=======` … `>>>>>>> theirs`, to edit;
images and fonts never merge). `resolve_theme_conflicts` keeps `ours` or takes `theirs` for each,
and writing the file (the merge, say) also resolves it; a write that still holds the conflict's
markers is refused (`invalid_input` on the path, a `conflict-markers` problem per marker line),
though marker-like lines a side holds of its own may stay, in that side's place. A resolved conflict stays listed, and can
be resolved again, until the draft is published: `"ours"` brings back the draft's own version. The exception is a
file a newer deploy changed again since: `get_theme_conflicts` lists it with `origin` `"deploy"`,
and resolving it is refused (`invalid_input` on the path) until `rebase_theme` brings that deploy
in, so a choice made against an older theirs never lands on one nobody saw. A deploy can also bring back files the site has already seen, as a git
revert does: then nothing goes live, and `list_themes` shows `base.this_server` as `"older"`
with no `pending_rebase`. In that state `rebase_theme` with no target rebases the draft onto
those files, the same as passing `onto_disk_base` with `base.this_server_base`. In every other
state, a deploy waiting for its rebase included, it rebases onto the live revision and the
waiting deploy; `onto_live: true` asks for that whatever the state. Its answer's
`onto_disk_base` says which it did (`null` for the live revision), and the files go live only
when the draft is published. `export_theme_changes` answers the live edits as a git-style patch, with the
changed files and the base hash it applies to, so they can be committed to the theme's own repo.
An image, a font or other binary file is in the patch whole, as a git binary patch, so one `git
apply` brings everything; `files` names it with its size but no second copy (`read_theme_file`
with the same `from` gives its bytes, base64; a draft or live can move between the two calls,
so export a revision number for a fixed tree). The admin's
`GET /admin/api/themes/{id}/export?format=patch` downloads the same patch. With
`format: "zip"` it answers a zip instead (`zip_base64`): `scope: "changes"` (the default) holds
the changed files, the deleted ones listed in `deleted`; `scope: "theme"` holds every file, a
whole theme folder. `import_theme` takes such a zip (`zip_base64`, up to 151 439 271 bytes
decoded, the largest archive the import admits) and makes a new theme that lives only in the store, its revision 1 with source `import`, after the
full validation gate; an unsafe or oversized archive is refused on `archive` with a problem per
path, a taken id on `theme.toml`. The site keeps its theme until `appearance.theme` names the new
one.
An export answer larger than the largest request MCP accepts (about 245 MiB of JSON) is refused;
the admin's download has no such limit.

**Forking.** `fork_theme` copies one revision of a theme (its live one unless `revision` is
given), or the built-in theme (no `revision`), into a new theme with the id `new_id` and the label
`name`. The new theme lives only in the site's store: it has no folder on disk, so no deploy ever
rebases it, and its export is a patch against an empty folder. Its first revision has source
`fork` and records where it came from (`forked_from`: the theme, its label, the revision, `0` for
the built-in, and its tree hash). It goes through the validation gate first, and it is edited,
published, activated (Appearance's `appearance.theme` setting) and reverted like any other theme.
`new_id` is refused (`invalid_input`, `field: "new_id"`) if it is not a valid theme id, or if a
theme folder, the built-in, or any theme the site has stored (a deleted one included) already
uses it. `get_theme_lineage` answers a theme's `ancestors` (root first: each fork's source and the
revision it was forked at, back to a file theme or the built-in) and its `descendants` (every
fork of it and of its forks, with its `depth`), deleted themes included and marked.

**Deleting.** `delete_theme` deletes a theme that lives only in the store (a fork or an import,
`kind: "store"`) while the site doesn't use it. It is hidden, not erased: it stops being served
and leaves `list_themes`, but its revisions stay readable (`list_theme_revisions`, whose `theme` then carries `deleted_at`;
`diff_theme`),
its draft and theme options are kept, and its id stays reserved. Themes forked from it are left
alone; they keep working, and `get_theme_lineage` still names it with `deleted: true`, but it
can't be forked again until it is restored. The built-in, a theme folder (`kind: "files"`:
remove its folder from the site's files instead), the active theme (`appearance.theme`) and a
theme already deleted are refused with `invalid_input`, the message saying why. If the site's
theme changes while the delete is under way, the delete answers `conflict`: look again and retry.
Likewise `update_settings` refuses to set `appearance.theme` to a deleted theme (`invalid_input`
on `appearance.theme`; `restore_theme` it first), so the site never names a deleted theme.
`list_deleted_themes` lists the deleted themes, the latest first, with who deleted them
(`deleted_by`, and `via_token` for a token), and `restore_theme` brings one back as it was.

**The trust model, plainly.** Theme code is site-wide script. A theme's CSS and JavaScript run in
every visitor's browser, and the admin is on the same origin as the public site, so they also
run in the browser of any Administrator who opens the site while signed in. Script published
there can call the admin's own API with that Administrator's session: mint a token, change a
password, anything they can do. So whoever can publish theme code can act as any
Administrator who visits the site, and that includes an agent holding an Administrator's token,
or whoever steals that token. The rule above that a token can't mint tokens or change passwords
holds for the token's own calls, but it is not a security boundary for an Administrator's
token. Ferropress accepts this as WordPress does (administrators there edit theme and plugin
files, and an application password acts with its user's full capabilities): an Administrator
is trusted with site-wide script, and their token exactly as far. Templates are a related
case: a template can use unbounded memory, which is accepted for the same reason (see
[What a template may call, and how long it may run](themes.md#what-a-template-may-call-and-how-long-it-may-run)).

What protects you is detection and recovery:

- Every change to a theme is recorded with its author and, when one was used, the token
  (its id and its first characters, never the secret), so history says which agent did what.
  A change made from the admin is recorded as the session's, with no token.
- A token can be revoked at once (**Profile › Your API tokens**, or `revoke-token`).
- Every published revision is kept and can be reverted to.
- The validation gate refuses a theme that is broken; it does not judge intent.

Give an Administrator's token only to an agent you would trust with your password. Agents that
only write content should use an Editor's or an Author's account.

## Parity with the admin

The rule is that anything you can do in the admin, an agent can do over MCP.
`crates/ferropress-http/src/mcp/parity.rs` lists every admin route and the tools that do the same
thing, or the unit of work that will add them; a test fails when an admin route has no entry.
Every admin route is covered now. A second table there, `VISITOR_PARITY`, lists what a
visitor does on the public site with no admin route behind it (searching it, at `/?s=` and
`/api/search`), and the tool that does the same; every tool the server serves is named in one
table or the other. Were a new one added without its tools, its entry would
name the unit that adds them, and the server's `initialize` instructions (generated from the
same table) would list it as not yet covered, so an agent knows before it tries.

Signing in and out, and managing passwords and tokens, stay out of MCP on purpose: a credential
must not be able to manage credentials. No password passes through an agent in either
direction, so `create_user` takes none: the new account has no password, can't sign in, and
shows "no password yet" on the admin's Users screen until an Administrator sets one there
(**Set password**) or with `ferropress-server set-password`. The Users tools keep the admin's
guards: nobody changes their own role or deletes their own account, the last Administrator
can't be demoted or deleted, and a user who authors content is deleted only by giving it to
someone else (`reassign_to`).

## Notes

- The path `/mcp` is reserved: a post or page can't take the slug `mcp`. A post that had it
  before this release is still stored, but the MCP endpoint answers that URL; give it a new slug.
- `preview_post` / `preview_page` answer the preview's HTML, not a link: the admin's preview is a
  page behind the session cookie, and a link an agent could open would mean a credential in a URL.
  `preview_theme` answers HTML too; the token in its asset URLs grants only that preview's
  stylesheets, scripts and images (and the page itself), for 15 minutes or until the API token
  that called it is revoked, to whoever holds it.
- There is no standard yet for a site to advertise its MCP endpoint, so Ferropress doesn't guess
  at one; it is always `/mcp`.
