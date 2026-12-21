# Releases

Each Ferropress release is a prebuilt archive on the repository's
[GitHub releases](https://github.com/joeleaver/ferropress/releases) page, so an
install downloads it rather than compiling the server, `wasm-bindgen` and three
wasm bundles itself (about ten minutes of build).

GitHub Actions builds every release from its tagged commit (`.github/workflows/release.yml`).
No release is built on a workstation.

## Assets

Each release has three assets:

| Asset                                        | What it is                                          |
| -------------------------------------------- | --------------------------------------------------- |
| `ferropress-<version>-x86_64-linux.tar.gz`   | the archive                                         |
| `ferropress-<version>-x86_64-linux.tar.gz.sha256` | its SHA-256, in `sha256sum` format             |
| `SHA256SUMS`                                 | the SHA-256 of every asset, in `sha256sum` format  |

The archive also has a signed
[build-provenance attestation](https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations),
which records the workflow run and commit that built it.

## Archive layout

The archive unpacks to one directory:

```text
ferropress-<version>-x86_64-linux/
├── ferropress-server        the server binary
├── islands/                 public-site islands bundle, served at /_fp/islands
│   ├── ferropress_islands.js
│   └── ferropress_islands_bg.wasm
├── admin/                   admin SPA bundle, served at /_fp/admin
│   ├── ferropress_admin.js
│   └── ferropress_admin_bg.wasm
├── plugins/                 the reference plugins, one dir each
│   └── <name>/              plugin.toml + its wasm (e.g. wiki/ferropress_plugin_wiki.wasm)
├── LICENSE-MIT
├── LICENSE-APACHE
├── README.md
└── toolchain.txt            the toolchain that built it (see below)
```

`xtask/src/release.rs` builds this layout, and `.github/scripts/verify-release-archive.sh` checks it.

## Reproducible builds

The archive for one commit is byte-identical wherever it is built, on the same
toolchain: in another checkout path, with another `CARGO_HOME`, another copy of
the Rust toolchain, another `HOME` and other cargo target and build dirs. That
holds for everything in it: the server binary, both wasm bundles and the plugins.
Its file times come from the commit (or `SOURCE_DATE_EPOCH`), and its file modes
and ordering are fixed.

### The toolchain

"The same toolchain" is more than Rust. aws-lc, which the server links, is C,
compiled by the system C compiler; the admin's code editor has tree-sitter
grammars, also C, compiled for wasm32 by clang (and archived by the `llvm-ar`
beside it); and the server binary is linked by the system linker against the
system C library's startup files. So the toolchain is: rustc and cargo, the
`wasm-bindgen` CLI, the C and C++ compilers, the wasm32 C compiler, the linker,
and the C library. Each archive records the version of every one of them in `toolchain.txt`,
and the release workflow prints it in its log. To rebuild a release byte for byte,
use those versions.

Where they come from in a release: the Rust toolchain is the `stable` that
`rust-toolchain.toml` names, as of the day the release is built (rustup installs it
in the container); the `wasm-bindgen` CLI is pinned in the workflows; the C
compiler, linker and C library are Debian bookworm's, from the `rust:1-bookworm`
container image; and clang and llvm are bookworm's too, which the workflows install
in that image (`.github/scripts/install-wasm-clang.sh`).

Neither the image nor the Rust version is pinned further. Pinning the image by
digest, or `rust-toolchain.toml` to a version, would keep releases on a compiler
that only goes forward when someone bumps it, and the repository has no automated
bumping for either. The project tracks stable on purpose (the comment in
`rust-toolchain.toml` says when it would pin). What the guarantee needs is that a
build can be repeated, and `toolchain.txt` names what to repeat it with. Within
bookworm the C toolchain stays on the same upstream versions (Debian stable takes
only fixes, as new Debian revisions, which `toolchain.txt` names too), and the
nightly check below runs on the same moving image and stable, so a toolchain
update that broke reproducibility shows within a day.

### How the build keeps the machine out of its output

- **Machine paths.** rustc writes source paths into its output (every panic
  location), absolute ones for registry and git dependencies. Every build `dist`
  runs therefore remaps `CARGO_HOME`, the checkout, and the cargo target and build
  dirs to fixed placeholders (`/cargo-home`, `/checkout`, and `/cargo-target` for
  both dirs) with `--remap-path-prefix`. The standard library's paths are already
  `/rustc/<commit hash>/...`. The flags are passed as `CARGO_ENCODED_RUSTFLAGS`,
  after any rustflags set in `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS`; rustflags
  from a cargo config file do not apply to these builds. C code that build scripts
  compile (aws-lc) gets the same maps as `-ffile-prefix-map` in `CFLAGS` and
  `CXXFLAGS`. `xtask/src/path_remap.rs` has the details.
- **Paths a dependency bakes in itself.** A path from `env!("CARGO_MANIFEST_DIR")`
  is not one rustc remaps. One dependency of the plugin host, `witx` (through
  extism and wiggle), has one, in a function the server never calls. Without LTO
  the linker drops that function but keeps its exception-handling table (rustc
  does not tie the table's section to the function's), and the table's offsets
  depend on the length of the path, so the server binary depended on where
  `CARGO_HOME` was. The release profile therefore builds with cross-crate thin
  LTO (root `Cargo.toml`, `[profile.release]`), which removes dead functions
  before any code is generated for them. Measured on one cold release build of
  the server (on a busy 24-core machine, so the times are rough): without LTO
  161 s and 55,355,880 bytes; thin LTO 141 s and 55,744,104 bytes; fat LTO 344 s
  and 42,907,192 bytes. Both kinds of LTO remove the bytes; thin costs no build
  time, which matters as a release builds the archive twice.
- **C compiler caches.** A compiler cache installed as shims (kache, ccache, ...:
  a `cc`, `gcc` and so on early on `PATH` that are the cache's own binary)
  rewrites source paths for the C compiler again: with kache's, aws-lc's
  `__FILE__` becomes `/kache/cc-root/...`. Every build `dist` runs therefore sets
  the host's C and C++ compilers (`CC_<host>` and `CXX_<host>`, in the `cc`
  crate's form with underscores, such as `CC_x86_64_unknown_linux_gnu`) and the
  host linker (`CARGO_TARGET_<HOST>_LINKER`) to the first `cc` and `c++` on `PATH`
  that are not a cache, as the release container (which has none) runs. They name
  the host only, so C code compiled for wasm32 is never handed the host's
  compiler. For wasm32 (the admin's code-editor grammars) they name the first
  `clang` and `clang++` on `PATH` that are not a cache, in
  `CC_wasm32_unknown_unknown` and `CXX_wasm32_unknown_unknown`, unless you set a
  compiler for wasm32 yourself (`CC_wasm32-unknown-unknown` with hyphens or
  underscores, `TARGET_CC`, `CC`, the order the `cc` crate reads them in, so a
  plain `CC` you set reaches wasm32 too). `PATH` itself is not changed. A shim
  is recognized by name once symlinks are resolved, or as a hard link to or a
  copy of a cache binary that is on `PATH`; a copy of a cache
  whose own binary is nowhere on `PATH` is not (`xtask/src/compiler_cache.rs`).
  A host compiler you set in any variable the `cc` crate reads for the host
  (`CC_<host>` with hyphens or underscores, `HOST_CC`, `CC`, and the same for
  `CXX`), and a linker you set in `CARGO_TARGET_<HOST>_LINKER`, are used as they
  are. A `target.<host>.linker` in a cargo config file is overridden: the
  variable `dist` sets takes precedence over config files, just as the rustflags
  it sets replace `build.rustflags`. A release is built in a container with no
  cargo config, and `toolchain.txt` names the C compiler's linker; to link a
  `dist` build with another linker, set the variable. A rustc wrapper
  (`RUSTC_WRAPPER`) is kept: it does not change rustc's output, which the check
  below proves by building its second copy without one.
- **The checkout's location.** The admin SPA is built in its own workspace,
  `crates/Cargo.toml`, rooted at `crates/` so that every local crate it compiles
  is inside that workspace (the comment there says why that matters).

### The check

`cargo run --manifest-path xtask/Cargo.toml -- dist-repro-check` runs `dist` in
the checkout, then again in a copy of the checkout at another path, and fails
unless the two archives are byte-identical. If they differ, it names each file in
them that does. The second build also runs with:

- a new, empty `CARGO_HOME` (only the cargo config files are copied in), so every
  dependency is downloaded again and really sits at another path;
- a copy of the Rust toolchain at another path, run directly, with an empty
  `RUSTUP_HOME`, so the standard library's source paths move too;
- a new, empty `HOME` and `TMPDIR`;
- its own target and build dirs, and no rustc wrapper.

It cannot move the C compiler, linker, C library or `wasm-bindgen`, which both
builds run from where they are installed. Their install paths are fixed by the
container a release is built in, and none of them writes its own path into what
it builds; a dependency that baked one in would not be caught.

With `--out DIR` it writes the first build's archive and checksums to `DIR`, and
removes them again if the check fails in any way, a build error as much as a
mismatch. The release workflow publishes that
archive, so the bytes released are the bytes proven reproducible.

It runs in two places, as it takes two cold release builds (too slow to gate
every pull request):

- **Every release** (`release.yml`, the `build` job), which publishes only if it
  passes.
- **Every night on `develop`** (`repro.yml`, also runnable by hand on any branch with
  `gh workflow run repro.yml --ref <branch>`), so a dependency bump or a new
  stable Rust that leaks a path is caught within a day, before it is promoted to
  `main`, not at the next release.
  GitHub mails a failed scheduled run to whoever last changed the workflow's
  schedule.

Neither reads or writes a build cache: the second build must be cold, and two
release builds' caches would evict `ci.yml`'s (GitHub keeps 10 GB per
repository). On every pull request, `ci.yml` runs xtask's unit tests, which build
a tiny crate twice the same way and check that a path the remapping covers
leaves no trace while a leaked one (`env!("CARGO_MANIFEST_DIR")`) fails the
comparison.

### `dist` and `cargo build --release` do not share a build

Because `dist` passes the remapping flags, cargo treats its server build and a
plain `cargo build --release` as different builds: each compiles everything once,
and the two sets of artifacts are then cached side by side in `target/`, so
switching between them does not rebuild either. `target/release/ferropress-server`
is whichever ran last. Sharing one build would need the remapping in a form cargo
applies to every build, which is `-Ztrim-paths`, not stable yet; a fixed cargo
config can't carry it, as the paths it maps differ per machine.

### Two lockfiles

The host workspace (`Cargo.lock`) and the admin workspace (`crates/Cargo.lock`)
are resolved separately, and both compile `ferropress-core`,
`ferropress-editor-bridge` and `ferropress-render-form`. So a crate the two share (serde, serde_json, ...) can be
locked at one version for the server and another for the admin bundle. Each
build is still reproducible, as each uses its own lockfile with `--locked`. What
it means:

- The server and the admin only exchange JSON over HTTP, so no type or layout
  crosses between the two builds, and a version difference cannot break linking.
- It can change behavior: the same `ferropress-core` code running in the admin
  runs against the admin's versions, which the host workspace's tests do not
  cover. A fix in a shared dependency reaches only the side whose lockfile has it.
- So when you update a shared dependency, update it in both lockfiles
  (`cargo update -p <crate>` and
  `cargo update --manifest-path crates/Cargo.toml -p <crate>`). Two things are
  checked to match: `wasm-bindgen` (`xtask wasm-bindgen-version-lint`) and the
  rinch commit (`xtask dep-graph`), since the admin hands the bridge's `DocNode`
  to its own `rinch-editor-core`.

## Runtime requirements

The binary is built in a `rust:1-bookworm` container (glibc 2.36), but the newest
glibc symbol version it uses is `GLIBC_2.34`, so it needs **glibc 2.34 or newer**.
The release workflow's `build` job fails if a build ever needs a newer one, so this
stays true. With the OpenSSL 3 it also needs, that means Debian 12 (bookworm),
Ubuntu 22.04, RHEL 9 (and Rocky or Alma 9), or anything newer. It also needs:

- **OpenSSL 3** (`libssl3`). One of the server's dependencies links it (rhypedb's
  embedding stack uses `native-tls`). The default embedded store never uses it, but
  the binary will not start without it.
- **The system CA certificates** (`ca-certificates`), for outbound TLS (ACME, a
  remote store over HTTPS).
- **For a remote store only:** rhypedb-server 0.3.0 or later, with write
  transactions. [remote-store.md](remote-store.md) has the details.

On Debian bookworm, install them with
`apt-get install --no-install-recommends libssl3 ca-certificates`.
`debian:bookworm-slim` does not include `libssl3`.

The binary is not static musl, because a static musl binary can't link the
system OpenSSL.

## Upgrading is roll-forward only

Back up the store before you upgrade if you might need to go back. Once a newer release has
opened a store, an older release refuses to open it: the newer release records the types and
fields it adds in the store's schema, and the older one, which doesn't know them, stops at boot
with `schema would drop catalog entries`. Going back to an older binary therefore means going
back to the store as it was before the upgrade.

- **Embedded store:** stop the server and copy its data dir (`--data-dir` /
  `FERROPRESS_DATA_DIR`) and blob dir (`--blob-dir` / `FERROPRESS_BLOB_DIR`) before starting the
  new release. To roll back, stop the server, put both copies back, and start the old binary.
  Anything written since the upgrade is lost.
- **Remote store:** back up through the rhypedb-server that holds it before the upgrade, and
  restore that backup to roll back.

Whenever you put back an older copy of the store without the blob dir copied with it (a remote
store's backup, say), stop every server first and delete the blob dir's `prerender/` directory (and
`prerender-forms-closed/`, the page cache of a server run without `FERROPRESS_ADMIN_SECRET`)
before starting them again. Cached pages are versioned by the store's commit numbers, and a
restored store reuses the numbers above its backup, so a page cached since then could be
mistaken for a current one. A server that finds such pages hides the whole cache and logs an
error, but it can't refill the cache until the store's commits pass those numbers.

Don't work around the refusal: the error mentions an option that retires the unknown entries,
which is one-way and takes the newer release's types and fields out of the schema for good.
Ferropress doesn't expose it.

**Changed in 0.11.0:** images get smaller copies for `srcset` (see "Responsive images" in
[`docs/themes.md`](themes.md)). The store schema doesn't change, but three things happen on the
first start after the upgrade:

- **Pages render again.** Every page cached before the upgrade is rendered once more on its next
  request or regeneration, so it picks up its `srcset`s.
- **Images get their copies in the background.** The server sweeps all existing media and makes
  their copies. On one site that took about 47 seconds for 496 images, single-threaded, and the
  blob dir grew by about 26%. The server serves pages meanwhile, and a copy that's requested before
  the sweep reaches its image is made on that request.
- **Themes need a change.** A theme that writes its own featured-image `<img>` gets no `srcset`
  until it adds `srcset="{{ post.featured_image_srcset }}"` and a `sizes`, as that section shows.
  Body images get theirs from core.

**Fixed in 0.11.1:** 0.11.0 gave body images a `sizes` starting with `auto`, and browsers lay out
such an image 150 px tall unless it has both `width` and `height`, so images in posts and pages
showed squashed. 0.11.1 drops `auto`. Every page cached by 0.11.0 is rendered once more on its next
request or regeneration. The store schema doesn't change, and nothing in a theme needs to change.

**Changed in 0.12.0:** the store schema grows (see [`docs/remote-store.md`](remote-store.md)),
so this upgrade, like every one, can't be rolled back.

- **New types.** Forms (`Form`, `FormDefinition`, `FormSubmission` and their delivery records)
  and `StoredSecret`, plus `SiteFile`. The embedded store adds them when it opens. A remote
  server needs them added before this build connects. The forms internals are there to store and
  deliver submissions, but no part of the admin or a theme shows forms yet. Upgrade every
  instance sharing a remote store before using forms ([`docs/remote-store.md`](remote-store.md)).
- **The server secret now seals secrets.** A secret an owner enters in the admin (a plugin's
  `secret` setting, and once forms ship, a form webhook's signing secret) is sealed under a key
  derived from `FERROPRESS_ADMIN_SECRET`. Every instance sharing the store needs the same one,
  and changing it makes the sealed secrets unreadable until they are entered again.
- **Site files** ([`docs/site-files.md`](site-files.md)): an Administrator can publish a file
  at a path of its own, such as `/tool.html`. It is served exactly as uploaded, on the site's
  own origin. An older instance still running during a rolling upgrade doesn't serve site files
  and doesn't refuse content at their paths, so upgrade every instance before uploading one.
- **Re-running an import converts more.** The importer converts Divi 4 Builder pages, buttons,
  text alignment, block styles, Kindle preview cards and tracking pixels. Its converter version
  is now 8, so a re-run converts again the entries an older one carried over less well, and
  leaves alone the ones edited since ([`docs/import.md`](import.md), *Re-running after an
  upgrade*). `import` now takes `--themes-dir`, so a look can map to a style the site's own
  theme declares. `--fetch-external-images` fetches images hosted elsewhere, on request.
- **Pages render again.** Pages cached before the upgrade are rendered once more on their next
  request or regeneration.
- **Themes need no change.** A theme can declare named block styles (`[block_styles.<name>]`
  in `theme.toml`; [Block styles](themes.md#block-styles)). The contract check's new step
  applies only to a theme that declares some. A theme without CSS for the new markup still
  works: a button (`.fp-button`) reads as a plain link and aligned text (`.fp-text-*`) keeps
  the theme's alignment. To style them, start from the example theme's rules
  ("The body's markup" in [`docs/themes.md`](themes.md)).

**Changed in 0.13.0:** the store schema grows (see [`docs/remote-store.md`](remote-store.md)),
so this upgrade, like every one, can't be rolled back.

- **Three back-relations on `Media`.** The embedded store adds them when it opens. A remote
  server needs them added before this build connects. Once they are added, a 0.12.0 instance
  that restarts or reconnects is refused, so upgrade every instance promptly.
- **Upgrade every instance, and reload open admin tabs, before using what is new in content**:
  font sizes, wide layouts and links that open in a new window, or re-running an import, which
  writes them. A 0.12.0 instance, or an admin tab opened before the upgrade, drops them without
  a word when it saves a post that has them.
- **Imported sites show curled quotes and dashes**, as WordPress does, in bodies, titles,
  excerpts and feeds. The site title and tagline, menus, widgets, comments and term names stay
  as typed. Starting this version on a site imported from WordPress turns on **Settings ›
  Formatting › Typography**, unless the setting was already stored. Stored content stays as
  typed, and turning the setting off shows it that way again. Sites made in Ferropress keep it off
  ([`docs/design/typography.md`](design/typography.md)).
- **WordPress ID links redirect.** On an imported site, `/?p=`, `/?page_id=` and
  `/?attachment_id=` go to the imported item without a re-import, if it is public (for an
  image: if a published post or page uses it). Any other ID is a 404, where 0.12.0 showed the
  front page. `/?cat=` needs the import run again on a site imported by 0.12.0 or older. A CDN in
  front must keep the query string in its cache key for `/` ([`docs/import.md`](import.md), *ID links*).
- **Analytics** ([`docs/analytics.md`](analytics.md)): an Administrator can add Google Analytics 4
  in the settings. It is off until they do, and an import never turns it on. If your theme
  already loads Google Analytics, remove that first, or visits count twice.
- **Re-running an import converts more.** The importer now carries over media-and-text blocks,
  wide and full-width layouts, links that open in a new window, and font sizes the site's theme
  declares. Declare those sizes before re-running, and give the `import` command the server's
  `--themes-dir`. Its converter version is now 11, so a re-run converts again the entries an older
  one carried over less well, and leaves alone the ones edited since
  ([`docs/import.md`](import.md), *Re-running after an upgrade*).
- **Pages render again.** Pages cached before the upgrade are rendered once more on their next
  request or regeneration.
- **Themes need no change.** A theme can declare font sizes (`[[font_sizes]]` in `theme.toml`;
  [Font sizes](themes.md#font-sizes)), and the contract check's new step applies only to a theme
  that declares some. A theme without a rule for `data-width` shows a wide layout as wide as the
  text.

**Changed in 0.14.0:** the store schema grows (see [`docs/remote-store.md`](remote-store.md)),
so this upgrade, like every one, can't be rolled back. Content saved by 0.14.0 (read-more
breaks, text colours, closed comments) doesn't load in 0.13.0.

- **A back-relation on `Form` and a field on `Post` and `Page`.** `Form.usages` and
  `comments_open` are added by the embedded store when it opens. A remote server needs them
  added before this build connects. Upgrade every instance sharing a store before closing
  comments anywhere: an older one ignores the setting and keeps taking comments.
- **Upgrade every instance, and reload open admin tabs, before using what is new in content**:
  read-more breaks, text colours and the comments setting. An older instance, or an admin tab
  opened before the upgrade, drops them without a word when it saves a post that has them.
- **Comments can be closed** on one post or page (its settings, or MCP), or on the whole site
  (**Settings › Discussion › Allow comments**). Closed entries keep showing approved comments
  under "Comments are closed" and refuse new ones. Themes get `comments_open` on `single` and
  `posts[]`. The example theme now shows "Leave a comment" on open rows.
- **Read more:** a post can have one read-more break. Listings get `posts[].lead`,
  `posts[].has_more` and `posts[].more_text`, and the post's page has a `#more` anchor
  ([Read more](themes.md#read-more)).
- **Text colours:** the editor's colour menu offers the colours a theme declares (`[[colors]]`
  in `theme.toml`; [Text colours](themes.md#text-colours)). The contract check's new step
  applies only to a theme that declares some. Imported exact colours are kept as they are.
- **Previous and next posts:** `single.html` gets `older` and `newer` (`{title, url}` or null).
  The Archives widget, a "(no title)" fallback and the tag cloud's sizes come with it.
- **YouTube videos play in the page**, from `youtube-nocookie.com`, keeping a start time. In
  feeds every embed, Kindle cards included, is now its link.
- **Forms are rendered and take posts**, but nothing makes or edits a form yet: the admin and MCP
  come in a later release. Forms take posts only when `FERROPRESS_ADMIN_SECRET` is set; without
  it they show closed. Behind a proxy, pass `--trusted-proxy`
  ([`docs/form-webhooks.md`](form-webhooks.md), *Operating the server*).
- **Re-running an import converts more**: text colour, read-more breaks (split mid-paragraph
  where WordPress put them), closed comments, captions whose image id doesn't match, and Divi
  pages with leftover markers. Its converter version is now 16, so a re-run converts again the
  entries an older one carried over less well, and leaves alone the ones edited since
  ([`docs/import.md`](import.md), *Re-running after an upgrade*).
- **Pages render again.** Pages and listings cached before the upgrade are rendered once more on
  their next request or regeneration.
- **Themes need no change.** The contract check now also passes a widget area drawn only in
  `404.html` or a page template.

**Changed in 0.15.0:** the store schema grows (see [`docs/remote-store.md`](remote-store.md)),
so this upgrade, like every one, can't be rolled back.

- **A field on `User`.** `author_slug` (the author's address) is added by the embedded store
  when it opens; a remote server needs it added before this build connects. Each start-up gives
  every account without one an address made from its display name. Upgrade every instance
  sharing a store together: an older one makes accounts without an address until the next
  start-up fills it in.
- **Keyword search on every store**, at `/?s=words`, WordPress's address, so old search links
  keep working ([Search](themes.md#search)). Every word must match, whole or by its start, case
  and accents ignored; title matches rank first. `features.search` is now `true` on every
  server, and the new `features.semantic_search` says the store also ranks by meaning. A theme
  may add `search.html`; without it core serves a plain results page. MCP `search_content`
  gives agents the same search. A search box a theme hid behind `features.search` now shows on
  every site, the embedded store included.
- **Author archives:** `/author/<name>/` lists an author's published posts, with RSS and Atom
  feeds. Users shows each author's address. Themes get `author_url` and `posts[].author_url`
  to link bylines; **Settings › Reading › Author archives** turns them off.
- **Comment feeds per post and page:** `<post>/feed/` (and `…/feed/atom`) serves that entry's
  approved comments, as WordPress did, still on entries with comments closed. An entry's feed
  outranks a recorded redirect, and a redirect from one can no longer be created.
- **Enlarge on click:** an image or gallery can open full size in an overlay (the editor's
  "Enlarge on click", MCP's `enlarge`). Core renders it inside `body`, so themes need no change.
- **Comment counts:** `single` gets `comment_count`, read when the page is served, so approving
  or deleting a comment changes it at once, cached pages included
  ([Comment counts](themes.md#comment-counts)).
- **Recent posts on a page template:** a `[page_templates]` entry written as
  `name = { label = "…", recent_posts = N }` (1 to 20) gives that template the site's newest
  posts ([Recent posts on a page](themes.md#recent-posts-on-a-page)).
- **Re-running an import converts more:** Lightbox Block galleries now import (as a three-column
  gallery that enlarges on click), and WordPress's "enlarge on click" is kept on images and
  galleries. Its converter version is now 18, so a re-run converts those entries again and
  leaves alone the ones edited since ([`docs/import.md`](import.md), *Re-running after an
  upgrade*).
- **Theme contract check:**
  - A listing's archive heading is now also checked on an author archive. A `home.html` that
    names only term and date archives, with no fallback heading, fails until it names an author
    archive too ([Checking a theme against the contract](themes.md#checking-a-theme-against-the-contract)).
  - A theme whose listing rows show no terms can declare `[listing] terms = false`. Its rows
    are then checked to show none, instead of being required to show them
    ([Terms on listing rows](themes.md#terms-on-listing-rows)).
  - New `search` step: a form with a field named `s` must send it to `/` by GET, and a
    `search.html`, if the theme has one, must show the searched words and each result's title
    and link ([Search](themes.md#search)). A box that posts, or sends `s` to `/search`, fails.
  - A page template that opts into `recent_posts` fails unless it shows the title and URL of at
    least one of them. Templates that don't opt in aren't checked.

**Changed in 0.16.0:** the store schema doesn't change. Going back to an older version still isn't
supported, so back up first ([Upgrading is roll-forward only](#upgrading-is-roll-forward-only)).

- **Upgrade every instance sharing a store together.** While a 0.15.0 instance still answers beside
  a 0.16.0 one, comments can show without dates, comments on a static front page fail, and a shared
  page cache is rendered back and forth.

- **Imports work when the old site is gone.** The admin's Import screen and MCP
  (`add_import_archive`, then `import_wordpress` with `uploads_archive_id`) take a zip, tar.gz or
  tar of the old site's `wp-content/uploads`, up to 4 GiB, sent in parts. It is held on the disk
  that keeps the site's images until an import finishes, or for an hour after its last use, and a
  tar.gz needs room for its unpacked size as well. With several instances behind a balancer, send
  every part, and the import, to the same one ([`docs/import.md`](import.md#an-uploads-archive), *An uploads archive*).
- **Imports bring documents along.** PDF, text and CSV attachments become site files at their old
  addresses, when the person importing may manage site files, and links to any file the site
  serves become local. HTML, scripts, SVG and XML are reported, never added. Re-running an import
  does this for a site already imported ([`docs/import.md`](import.md#files), *Files*).
- **Comments work on a static front page.** At `/` they were neither listed nor accepted, and the
  form showed even with comments closed. No theme change is needed
  ([`docs/islands.md`](islands.md)).
- **Comment dates follow the site's settings.** They were the UTC date, so an evening comment
  could show the next day's; they now use the site's timezone and date format.
- **Search results are listing rows.** An excerpt is cut to the theme's `[listing] excerpt_chars`
  instead of always 155 characters, and each result has `author`, `author_url`, `terms`,
  `featured_image`, `comments_open` and `comment_count`. MCP and `/api/search` keep 155
  ([Search](themes.md#search)). The built-in theme now shows a result's byline and categories.
  A results page reads those from the store, a few more calls each on a remote one, and the search
  index in memory can grow by about 10 MB per ten thousand entries.
- **The Search widget has a placeholder.** Its field now shows "Search", in existing widgets too.
  The widget's Placeholder setting changes it; empty removes it.
- **WordPress date links redirect.** On an imported site, `/?m=2016`, `/?m=201601` and
  `/?m=20160104` go to that year's, month's or day's archive, with no re-import. A date without
  one is a 404. Both showed the front page before ([`docs/import.md`](import.md), *ID links*).
- **WordPress feed addresses redirect.** On an imported site, `/?feed=rss2`, `/?feed=atom`,
  `/?feed=comments-rss2` and the like go to the matching feed, and with a post's, page's,
  category's or author's ID to that one's. They answered with an HTML page before, so subscribers
  got nothing. No re-import is needed, except that a category's feed needs an import run by 0.13.0
  or later, and an author's one by 0.15.0 or later: until then those are a 404 ([`docs/import.md`](import.md), *Feed links*).
- **A static front page has one address.** The page picked as the homepage answered both at `/`
  and at its own address; the second now redirects to `/`, as in WordPress, and menus, widgets,
  feeds and links in content name it at `/`. Nothing is recorded: pick another homepage and the
  old one is back at its address ([`docs/themes.md`](themes.md#the-static-front-page), *The
  static front page*).
- **Themes can show the current year.** `site.current_year` is the year in the site's timezone,
  read when a page is served, for a copyright line that never goes stale. The example theme's
  footer uses it ([`docs/themes.md`](themes.md#the-current-year), *The current year*).
- **Menus can highlight "Blog" on a post.** `nav.<location>[].current_parent` is true for the
  posts page's item on posts, archives, search results and the 404 page, as WordPress's
  `current_page_parent` is; `aria_current` means what it did. The example theme uses it
  ([`docs/themes.md`](themes.md#the-posts-pages-menu-item), *The posts page's menu item*).
- **Excerpts leave out pictures' words.** A derived excerpt (listings, search results, the page's
  description) no longer runs alt texts and captions into the sentences around them. Search still
  finds an entry by them ([Listing excerpts](themes.md#listing-excerpts)).
- **Re-running an import fixes links in coloured text.** A link inside coloured text took the
  text's colour; it now shows in the theme's link colour, as in WordPress,
  unless the link or its block (the editor's *Link* colour) sets one. The converter version
  is now 19, so a re-run converts those entries again and leaves alone the ones edited since
  ([`docs/import.md`](import.md), *Text colour*).
- **Pages render again.** Pages and listings cached before the upgrade are rendered once more on
  their next request or regeneration.
- **Theme contract check:**
  - `theme-contract-check` now runs its `form-result`, `search` and `recent-posts` steps on your
    themes. It skipped them before, so a theme that passed on 0.15.0 may now fail one: run it
    before upgrading ([Checking a theme against the contract](themes.md#checking-a-theme-against-the-contract)).
  - The `search` step also checks each result's byline and terms, but only in a theme whose
    `search.html` reads those new fields.

## Pointing the server at the archive's directories

The defaults for these settings are paths inside a source checkout
(`./crates/ferropress-islands/dist` and so on), so set them when you run from the archive:

| Directory   | Flag                | Environment variable      |
| ----------- | ------------------- | ------------------------- |
| `islands/`  | `--islands-dir`     | `FERROPRESS_ISLANDS_DIR`  |
| `admin/`    | `--admin-dir`       | `FERROPRESS_ADMIN_DIR`    |
| `plugins/`  | `--plugins-dir`     | `FERROPRESS_PLUGINS_DIR`  |

Your site's own data lives outside the archive. Keep it on a volume:

| Data                      | Flag           | Environment variable    | Default          |
| ------------------------- | -------------- | ----------------------- | ---------------- |
| the embedded database     | `--data-dir`   | `FERROPRESS_DATA_DIR`   | `./data/db`      |
| media + prerendered HTML  | `--blob-dir`   | `FERROPRESS_BLOB_DIR`   | `./data/blobs`   |
| installed themes          | `--themes-dir` | `FERROPRESS_THEMES_DIR` | `./themes`       |
| ACME certificate cache    | `--acme-cache` | `FERROPRESS_ACME_CACHE` | `./data/acme`    |

The blob dir must be on a local filesystem. Several server processes on one host may share
it (they coordinate through file locks), but servers on different hosts must not share one
over a network filesystem such as NFS or SMB. Those cache file names and attributes, and may
not honor the locks, so a server could keep serving a page another server had invalidated.

`ferropress-server serve --help` lists every setting, and the secrets
(`FERROPRESS_ADMIN_SECRET`, `FERROPRESS_BOOTSTRAP_ADMIN_USER` /
`FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD`) that are read only from the environment.
`ferropress-server --version` prints the version.

## Health checks

The server has two health probes. Both answer `200 ok` when they pass and `503` with a
one-line reason when they fail.

| Probe | Use it as | Fails with |
| ----- | --------- | ---------- |
| `GET /healthz` | **liveness**: restart the server when it fails | `regen loop ended` |
| `GET /readyz` | **readiness**: route no traffic to the server while it fails | `regen loop stalled`, `regen loop ended` |

- `regen loop ended`: the loop that applies changes from the store has stopped, and nothing
  in the process starts it again. The server keeps answering, but renders every page from
  the store and its pages may lag it. Restart it.
- `regen loop stalled`: a rebuild has failed several times in a row (the log says what
  failed) and is still being retried. The server recovers by itself once the rebuild
  succeeds, and `/readyz` passes again. A store outage that a rebuild runs into looks like
  this, and it hits every server at once.

Don't use `/readyz` as a liveness probe, or as a platform's single health check that may
restart the app (point jkbase's `[servers.*.health_check] path` at `/healthz`, for
instance). A short store outage would then restart every server together, and a server
restarted while the store is still down stops at boot. Neither state serves a cached page
that might be stale.

**Changed in 0.8.0:** `/readyz` is new. `/healthz` answered `200 ok` whenever
the server was up through 0.7.0; it now also fails once the regen loop has ended. Like
`/healthz`, `/readyz` is answered before any content, so a post, page, redirect or media
alias at that path is no longer reachable there: give it another path before upgrading.

## Verifying a download

Download the archive and its checksum into one directory, then:

```sh
sha256sum -c ferropress-0.1.0-x86_64-linux.tar.gz.sha256
```

The output should be `ferropress-0.1.0-x86_64-linux.tar.gz: OK`. If you have
downloaded several assets, `sha256sum -c --ignore-missing SHA256SUMS` checks them
all at once.

A checksum fetched from the same place as the archive only detects a corrupted
download. To protect against a tampered release, pin the checksum in your own
config, as the Dockerfile below does. You can also check the provenance
attestation with the GitHub CLI:

```sh
gh attestation verify ferropress-0.1.0-x86_64-linux.tar.gz --repo joeleaver/ferropress
```

## Dockerfile

This Dockerfile installs a pinned release. Copy the `FERROPRESS_SHA256` value from
that release's `SHA256SUMS` once, and commit it with the version:

```dockerfile
FROM debian:bookworm-slim

ARG FERROPRESS_VERSION=0.1.0
# From SHA256SUMS of that release; the build fails if the download differs.
ARG FERROPRESS_SHA256=<sha256 of ferropress-0.1.0-x86_64-linux.tar.gz>

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl libssl3 \
 && rm -rf /var/lib/apt/lists/*

RUN set -eux; \
    name="ferropress-${FERROPRESS_VERSION}-x86_64-linux"; \
    curl -fsSL -o /tmp/ferropress.tar.gz \
      "https://github.com/joeleaver/ferropress/releases/download/v${FERROPRESS_VERSION}/${name}.tar.gz"; \
    echo "${FERROPRESS_SHA256}  /tmp/ferropress.tar.gz" | sha256sum -c -; \
    tar -xzf /tmp/ferropress.tar.gz -C /opt; \
    mv "/opt/${name}" /opt/ferropress; \
    rm /tmp/ferropress.tar.gz; \
    useradd --system --home-dir /var/lib/ferropress --create-home ferropress

ENV FERROPRESS_ISLANDS_DIR=/opt/ferropress/islands \
    FERROPRESS_ADMIN_DIR=/opt/ferropress/admin \
    FERROPRESS_PLUGINS_DIR=/opt/ferropress/plugins \
    FERROPRESS_DATA_DIR=/var/lib/ferropress/db \
    FERROPRESS_BLOB_DIR=/var/lib/ferropress/blobs \
    FERROPRESS_THEMES_DIR=/var/lib/ferropress/themes \
    FERROPRESS_ACME_CACHE=/var/lib/ferropress/acme \
    FERROPRESS_BIND=0.0.0.0:8080

USER ferropress
WORKDIR /var/lib/ferropress
VOLUME /var/lib/ferropress
EXPOSE 8080
ENTRYPOINT ["/opt/ferropress/ferropress-server"]
CMD ["serve"]
```

Pass the secrets (`FERROPRESS_ADMIN_SECRET` and so on) at run time, not as build arguments.

## Cutting a release (maintainers)

1. **Set the version.** The release version is the workspace version in the root
   `Cargo.toml` (`[workspace.package] version`), which `ferropress-server`
   inherits. If it is not already the version you are releasing, bump it in a
   PR into `develop` the usual way (refresh `Cargo.lock` with
   `cargo check --workspace`), then promote it to `main` once its landing run
   has passed ([ci.md](ci.md): `git push origin <sha>:main`).
2. **Optionally, do a dry run.** Run the `release` workflow by hand on `main`
   (Actions → release → Run workflow, or `gh workflow run release.yml --ref main`).
   It runs the full CI, builds and verifies the archive, and attaches it to the
   run as an artifact. It never publishes.
3. **Tag the commit on `main` and push the tag:**

   ```sh
   git fetch origin
   git tag -a v0.1.0 -m "Ferropress 0.1.0" origin/main
   git push origin v0.1.0
   ```

4. **The workflow does the rest.** A release is published only if every guard passes:
   - **`guards`:** the tag is `v<semver>` and equals the `ferropress-server`
     version (`cargo run --manifest-path xtask/Cargo.toml -- release-version-check <tag>`),
     and the tagged commit is reachable from `main`.
   - **`ci`:** the whole CI workflow (`ci.yml`, called with `workflow_call`)
     passes on the tagged commit at its landing tier ([ci.md](ci.md)): lints,
     clippy, the test suite, the remote conformance suite and the wasm crates.
   - **`build`:** `cargo run --manifest-path xtask/Cargo.toml -- dist-repro-check
     --out release-assets` builds the archive and its checksums in a
     `rust:1-bookworm` container, builds it again elsewhere and requires the two to
     be byte-identical (see "The check" above), and checks the binary needs no
     glibc newer than the 2.34 documented above.
   - **`verify`:** the archive passes its checksums, layout check,
     `--version` and a `serve` smoke test (bundles served byte for byte, every
     plugin loaded) on a stock `debian:bookworm-slim`.
   - **`publish`:** attests the archive's provenance, then runs `gh release create`
     with the three assets. Only this job gets a write token. A SemVer
     pre-release tag (`v0.2.0-rc.1`) is published as a GitHub pre-release. The
     tag must still name the commit the guards checked and `build` built: if it
     was moved meanwhile, the job fails and takes down the release it made (the
     release is created as a draft and made public only once that holds).

   If a guard fails, nothing is published. Fix the problem on `develop`, promote
   the fix to `main` ([ci.md](ci.md)), delete the tag (`git push origin :v0.1.0`
   and `git tag -d v0.1.0`), and tag again.

### Building an archive locally

`cargo run --manifest-path xtask/Cargo.toml -- dist` builds the same archive into
`target/dist/`. You need the `wasm32-unknown-unknown` target, the `wasm-bindgen`
CLI at the repository's pinned version, GNU tar, gzip and `sha256sum`. The
binary links against the glibc of the machine that builds it, so to get a
bookworm-compatible binary, build in a `rust:1-bookworm` container as the
workflow does. To check the result the way `verify` does:

```sh
docker run --rm -v "$PWD/target/dist:/assets:ro" -v "$PWD/.github/scripts:/scripts:ro" \
  debian:bookworm-slim bash /scripts/verify-release-archive.sh /assets 0.1.0
```
