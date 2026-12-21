# Site files

A site file is a file your site serves exactly as you uploaded it, at an address you choose:
a standalone page such as `/tool.html` with its own script at `/tool.js`, a
`/.well-known/security.txt`, a verification file a search console asks for, a web app
manifest. The theme isn't added around it, and nothing is rewritten inside it.

Site files are stored in the site's own store and blobs, so a backup of the site includes
them, and a restore brings them back.

## Who can manage them

Administrators only (the `ManageSiteFiles` capability). A site file runs on your site's own
address, with the same reach a theme's own scripts have, so it takes the same trust as
editing the theme.

## In the admin

**Site → Site files** lists every file by address, with its type, size and last change; the
address opens the file on the site.

- **Upload a file**: choose the file, and the address follows its name (`tool.html` is served
  at `/tool.html`) until you type another. Press **Upload**: the file is served at once.
- When a file is already served at the address you typed, the form asks first: tick
  **Replace the file at …** to put the new one in its place.
- **Manage** opens one file: its type, size and dates; **Replace file** to upload new
  contents at the same address; **Delete file** to remove it. A deleted file's address answers
  "not found" again, and is free for a post, page or redirect.

## From WordPress

A WordPress import adds the media library's PDF, text and CSV files as site files at their old
addresses, and points old links at any site file that holds the address they name. It never
adds a type a browser runs, and never replaces a file already here: see
[Files](import.md#files) in the import guide.

## Over MCP

`upload_site_file` (`path`; the file as `text`, or binary as `data_base64`; `replace: true`
to overwrite the file already there), `list_site_files` and `delete_site_file` (by `id`). See
[MCP](mcp.md#tools). The admin API is `GET`/`POST /admin/api/site-files` (a multipart upload:
`file`, and optionally `path` and `replace`) and `DELETE /admin/api/site-files/{id}`.

## Addresses

An address is a path at the site's root: `/tool.html`, `/tools/app.js`,
`/.well-known/security.txt`. It

- uses letters, digits and `- _ . ~` in each segment, at most 8 segments and 200 characters;
- ends in one of the allowed file types (below), which is also what it's served as;
- never has a segment that starts with a dot, except a first `.well-known` folder.

An address is claimed like a post's, in both directions:

- A file can't take an address the site itself answers: the admin, `/media/…`, the theme's
  assets under `/_fp/…`, the API and MCP endpoints, the feeds, `robots.txt` and the sitemaps.
- A file can't take an address a post or page (in any status), a category or tag archive, the
  home page or posts page, a redirect you added, or an old media path holds.
- While a file holds an address, no post, page, category, tag, redirect or old media path can
  take it: delete the file first.
- A redirect recorded automatically when a post or page moved gives way: the file takes the
  address, and that redirect is retired, as it would be for a post.

## Types and limits

| Type | Extensions | Served as |
|---|---|---|
| Page | `.html`, `.htm` | `text/html; charset=utf-8` |
| Stylesheet | `.css` | `text/css; charset=utf-8` |
| Script | `.js`, `.mjs` | `text/javascript; charset=utf-8` |
| Data | `.json`, `.map`, `.webmanifest`, `.xml`, `.csv`, `.txt` | their own types (`application/json`, …) |
| Image | `.svg`, `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.avif`, `.ico` | their own image types |
| Document, font, WebAssembly | `.pdf`, `.woff`, `.woff2`, `.wasm` | their own types |

A text type (pages, stylesheets, scripts, data, SVG) must be saved as UTF-8. A file can be up
to 25 MiB, and a site can hold up to 1,000 site files.

## How they're served

- `Content-Type` comes from the extension, never from the file's contents, and
  `X-Content-Type-Options: nosniff` tells browsers not to guess otherwise.
- `ETag` is the file's SHA-256, and `Cache-Control: public, no-cache`: browsers and caches keep
  a copy but check it on every visit, so a replacement is seen at once, and an unchanged file
  costs a `304 Not Modified`.
- `HEAD` is answered without reading the file.
- No `Content-Security-Policy` or sandbox is added, by design: a site file is your own page on
  your own address, so its scripts, cookies and storage work as on any page of the site. That is
  why only Administrators (`ManageSiteFiles`) can upload one, with the same trust as editing the
  theme. Upload only what you'd put in your theme.

A file is checked before anything else at its address, so a site file always answers where it's
served; the rules above make sure nothing else could answer there.
