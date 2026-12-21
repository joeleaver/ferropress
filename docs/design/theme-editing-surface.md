# Theme editing: admin, HTTP API, MCP and CLI

Companion to [`theme-editing.md`](theme-editing.md), which holds the decisions and the reasons,
and to [`theme-editing-history.md`](theme-editing-history.md), which holds
the revision and lineage model. This file is the surface those decisions produce. Section
numbers continue across the three files, and "section N" refers to any of them.

## 6. Admin UX

Designed in plain HTML and CSS first (the frontend-design skill), then ported to rinch, as the
project's process requires. A new **Appearance → Theme editor** screen, Administrators only.

### 6.1 Screens

- **Theme list:** each theme's name and id, kind, whether it is active, *Customized* or not, base
  status, "revision 36" with its date and author, a draft marker, and for a fork "forked from
  Letterpress r12". Actions: Edit, History, Duplicate, Delete (store-owned and not active), and
  a "Deleted themes" list with Restore (P3). **Import a theme from a zip** (P3, as built) in
  the heading opens the browser's file picker; a slip under the heading follows the upload
  (importing; imported, with what was taken, what was left out and the gate's warnings, and
  Open in the editor; or refused, with each problem at its path), mockup `themes.html`.
- **Editor:** a file tree on the left (rinch-components already has a `Tree`), with a mark per
  file: modified, added or deleted against the base, and conflicted. The code editor (section
  6.3) sits on the right, one tab per open file. Images show a preview with "Replace" (P2; as
  built, an image or a font opens over the code area rather than in a tab, with its type, size
  and dimensions, a font specimen for a font, Replace, and its `asset_url` line to copy;
  **Upload** in the tree's header adds one under `assets/`, mockup `assets.html`). A
  toolbar has **Validate**, **Preview** (opens the sandboxed preview in a new tab, P2),
  **Publish** (asks for a message) and **Discard draft**. Validation results list each error
  with its file and line; clicking one opens the file at that line. The header says what the
  draft sits on: "Draft on revision 36 of Big and Bold".
- **Modified against base:** only the changed files, each with a diff and a "Reset to files"
  button (into the draft).
- **Conflicts after a deploy:** a banner on the editor and on the dashboard. A list of conflicted
  files, each with three panes (base, the files' new version, the live version) and **Keep
  ours**, **Take theirs** or **Edit**, and a list of files the new files take back to an older
  version, to check; then Validate and Publish. A resolved file stays listed with how it was
  resolved and a **Change** action, until the draft publishes; changing it re-resolves from the
  sides the draft kept, so "Keep ours" brings back the draft's own edit (P3). A text file's
  three panes are followed by the **proposed merge** (P3, mockup `conflicts-merge.html`): a
  clean one offers **Use the merged version**; one with conflict markers opens in an editor
  with the markers highlighted, and saving is refused while any remain.
- **Export:** download the patch, or a zip (P3, as built: the changed files, or the whole theme
  for another site to import), with the CLI and MCP equivalents shown. A store-owned theme's row
  offers Export too: against its empty base, every file is a change.

### 6.2 History and lineage

The owner's test: it must be easy to see "this is revision 36 of Big and Bold" and revert to
32. So the History screen leads with the theme and its number, and every revision is one row.

**Header.** "Big and Bold · revision 36 (live) · 37 revisions · forked from Letterpress r12 ·
on the files deployed 2 December". The fork link opens the source theme's history at r12.

**Timeline,** newest first, paged (50 a page), filterable by source:

| Column | Shows |
| --- | --- |
| Number | `r36`; the live one is marked **Live** |
| Source | a badge: Admin, MCP, Deploy (with "merged" when it carried edits), Revert ("to r32"), Fork ("from Letterpress r12"), Import |
| Who | the author's name, and for MCP the token's name and hint (`laptop agent · fpat_k3J9…`); "System" for a deploy |
| When | relative ("2 hours ago"), with the exact time on hover |
| Message | the publish message, or the generated one for a deploy or revert |
| Changed | "3 files", expanding to the list, each marked added, modified or deleted, each opening its diff against the parent |

A deploy whose rebase is pending shows as a marker row above the newest revision, not a
revision: "Deploy of 4 December waiting: 2 conflicts", linking to the conflict view.

**Row actions:**

- **View files:** the file tree as of that revision, each file opened in the code editor in
  read-only mode ("Viewing r32 · read-only"). "Copy to draft" puts the file's content at r32 into
  the draft, for a one-file revert.
- **Compare:** tick any two rows, or "Compare with live" on one, to get a diff between them: the
  list of changed files and, per file, a unified diff (side by side in P2), or old and new size
  and hash for a binary file. As built (P2): a Unified / Side by side switch in the compare bar,
  kept across comparisons; side by side, each run of removed lines sits beside the added lines
  that replaced it, and the longer run's extra lines face a hatched gap.
- **Preview** (P2): opens the sandboxed preview (section 4.3) on that revision, with a revision
  token, so a past state can be seen on the site's real pages before reverting to it.
- **Revert to this:** a dialog with the summary of what changes (the diff from live to that
  revision), a message prefilled with "Reverted to r32", and **Revert**. When a deploy lies
  between the two, or anything else moved the theme to other files (section 11.4), the dialog
  also asks:
  *"Since r32 the theme moved to newer files (r34: deploy of 2 December). Keep the newer files
  and undo only the edits since r32 (recommended), or go back to exactly r32, files included?"*,
  naming whichever revision moved the base (a deploy, the publish that resolved one, or a choice
  of other files). The second choice says that the
  newer image's files will then wait as "a different version" until someone rebases onto them.
  After the revert the timeline shows r37 on top, "Revert to r32", live.

**Lineage** (P3, with forks): a panel above the timeline drawing the theme's ancestry as a
chain of themes: Letterpress (built-in, Ferropress 0.2) → r12 of Letterpress → **Big and Bold**
r1 … r36, and below it the themes forked from this one, each at the revision it forked from
("Big and Bold Dark, forked from r30"). Every node links to that theme's history at that
revision, and "Compare with this" diffs across the two themes. Deleted themes appear greyed,
still followable.

### 6.3 The code editor: rinch-ce

The editor is rinch-ce's `rinch_code_editor::CodeEditor` (owner's decision, Q5), from P1, the
first phase that has an admin editor: no plain text box first. rinch-ce
(`github.com/joeleaver/rinch-ce`) is an upstream we own, read-only from here: changes go to it
as issues and PRs. What it offers, read at `4547462`:

- A Monaco-parity rinch component: rope buffer, multi-cursor editing, undo, tree-sitter
  highlighting, virtualized scrolling, mouse selection, clipboard. Its props are the initial
  `text`, the `language`, `peers` (collaborators), `on_change`, and an `EditorHandle` that reads
  the text and selection. No folding, minimap, diagnostics or LSP yet.
- **Languages**, each a cargo feature compiled in: Rust, TypeScript, JavaScript, HTML, CSS, JSON,
  TOML, YAML and Markdown. A theme needs `lang-html` (templates), `lang-css`, `lang-javascript`
  (`js`, `mjs`), `lang-json` (`json`, `map`) and `lang-toml` (`theme.toml`). There is no Jinja or
  MiniJinja grammar, so `{{ … }}` and `{% … %}` show as plain HTML text, and no XML grammar for
  SVG. (Since then, rinch-ce#14 has added `lang-jinja`, which the admin uses for templates, and
  rinch-ce#34 `lang-xml`, for SVG: see the table below.)
- **wasm:** it already runs in the browser on rinch-web (`examples/code-editor-web`). Grammars are
  C, so the admin's wasm build needs a clang with the `wasm32` target, locally and in CI, and must
  copy rinch-ce's `[patch.crates-io]` block for the forked grammars (HTML, JavaScript, JSON and
  TOML are forked for wasm; CSS builds as published).
- **Size:** each grammar is "a few hundred KB gzipped" by rinch-ce's own note; its web demo with
  only the Rust grammar is a 4.5 MB `.wasm` uncompressed (a July build, profile not recorded). A
  local admin build is 10.3 MB uncompressed. The P0 spike measures the admin's gzipped size before
  and after with the five grammars, and the result goes in the PR.
- **The rinch rev.** Ferropress pins rinch at `578b6b8a2` (2026-12-03) in every lockfile, and
  `xtask`'s rinch-rev lint fails a build that locks two revs. rinch-ce declares rinch as
  `branch = "main"`, and its own lock is at `7b58166d6` (2026-10-22), 3,057 commits older than
  Ferropress's pin. Cargo treats a `branch` and a `rev` of the same repository as two sources,
  so adding rinch-ce as it stands would bring a second rinch into the admin, which fails both the
  lint and the type checks (a `rinch::Signal` from one is not one from the other). So P0 needs
  rinch-ce to build against Ferropress's rev, and a way for a consumer that pins rinch by rev to
  use it, upstream, before P1 can mount the editor.

**What the admin needs from rinch-ce,** to file as rinch-ce issues (two already exist):

| Need | For | Status | Phase |
| --- | --- | --- | --- |
| Consumers that pin rinch by `rev` can depend on rinch-ce without a second rinch, and rinch-ce builds against current rinch | Any use at all | to file | P0 |
| A read-only mode | Viewing a file as of a past revision, and the base and "theirs" panes of a conflict | done, joeleaver/rinch-ce#13 | P1 |
| Moving the caret to a line from the embedder | A validation error opens its file at its line | done, joeleaver/rinch-ce#2 | P1 |
| Colours themeable by the embedder | The editor matches the admin's theme, light and dark | done, joeleaver/rinch-ce#3 | P1 |
| Jinja (MiniJinja) highlighting inside HTML (the Jinja grammar, its text between tags parsed as one HTML document) | Templates, the files edited most | done, joeleaver/rinch-ce#14 | P1 |
| Replacing the document of a mounted editor, or a documented remount per file | Switching files in tabs without losing scroll and undo per tab (`EditorHandle::apply_remote` can already splice text in, but shares one undo history) | done, joeleaver/rinch-ce#15 (`EditorHandle::set_document`) | P1 |
| Find and replace | Editing larger stylesheets and templates | done, joeleaver/rinch-ce#35 (Monaco's find widget: match case, whole word, regex, replace all as one undo step) | P2 |
| An XML grammar | SVG assets | done, joeleaver/rinch-ce#34 (`lang-xml`; the admin opens `.svg` and `.xml` with it) | P2 |

P1 depends on the P0 and P1 rows landing upstream. The admin keeps each file's text in its own
state and remounts the editor per file only if the upstream answer to "replacing the document"
is that a remount is the supported way.

## 7. HTTP API and MCP

Both call one service module, `admin::themes::service`, with the caller's `AuthedUser`, as every
other MCP tool does. `{id}` is the theme id. `from` and `to` take `base`, `live`, `draft`, a
revision number, or `<theme>@<number>` for another theme's revision.

### 7.1 Admin routes

| Method and path | Does | MCP tool |
| --- | --- | --- |
| `GET /admin/api/themes` | List themes with kind, active, customized, base status, live revision, draft | `list_themes` |
| `GET /admin/api/themes/{id}/files?from=` | The tree, each file with size, hash, status against base | `list_theme_files` |
| `GET /admin/api/themes/{id}/files/{*path}?from=` | One file, as JSON (`encoding`, `content`), never as the file's own type, so a draft SVG or script never runs under `/admin` | `read_theme_file` |
| `PUT /admin/api/themes/{id}/draft` | Write and delete files in the draft (`draft_version`, `files`) | `write_theme_files` |
| `DELETE /admin/api/themes/{id}/draft` | Discard the draft | `discard_theme_draft` |
| `POST /admin/api/themes/{id}/draft/reset` | Put the base's version of `paths` (or all) into the draft | `reset_theme_files` |
| `POST /admin/api/themes/{id}/draft/resolve` | Resolve conflicted files: each `{path, keep: "ours"/"theirs"}` (Edit is a draft write, which resolves the path it writes; a resolved path can be resolved again until publish); answers `{draft_version, conflicts}` | `resolve_theme_conflicts` |
| `GET /admin/api/themes/{id}/conflicts` | Each conflicted file's base, ours and theirs, with content (P2, for the three-pane view): the draft's open conflicts, then a waiting deploy's that the draft does not hold open | `get_theme_conflicts` |
| `POST /admin/api/themes/{id}/validate` | Run the gate on `from` (default draft) | `validate_theme` |
| `POST /admin/api/themes/{id}/publish` | Validate and publish the draft | `publish_theme` |
| `GET /admin/api/themes/{id}/revisions?limit=&before=&source=` | The timeline | `list_theme_revisions` |
| `GET /admin/api/themes/{id}/revisions/{n}` | One revision: its record, its file list, the audit rows tied to it | `get_theme_revision` |
| `GET /admin/api/themes/{id}/diff?from=&to=` | Diff two states | `diff_theme` |
| `POST /admin/api/themes/{id}/revert` | Revert to revision `to`, with `mode` when its file base is not the newest (section 11.4) | `revert_theme` |
| `POST /admin/api/themes/{id}/rebase` | Bring the draft up to date: onto the current live revision and the pending rebase if there is one; or, with `onto_disk_base` (or with none when this server's files are an older base and no deploy waits: see the P2 note below; `onto_live` forces the live revision), onto this server's files, which become the newest base only when that draft is published (section 3.4, step 5) | `rebase_theme` |
| `GET /admin/api/themes/{id}/export?format=&scope=&from=` | The changes of `from` (default `live`) against its base, downloaded as a patch (`format=patch`, the default), or as a zip (`format=zip`) of the changed files (`scope=changes`, the default) or the whole theme (`scope=theme`) (P3) | `export_theme_changes` |
| `POST /admin/api/themes/import?message=` | Import a zip of a theme folder (the body) as a new store-owned theme, revision 1 with source `import` (P3) | `import_theme` |
| `GET /admin/api/themes/{id}/lineage` | Ancestors and descendants across forks (P3) | `get_theme_lineage` |
| `POST /admin/api/themes/{id}/fork` | Duplicate a revision into a store-owned theme (P3) | `fork_theme` |
| `DELETE /admin/api/themes/{id}` | Delete a store-owned, inactive theme, keeping its history (P3) | `delete_theme` |
| `POST /admin/api/themes/{id}/restore` | Undo a delete (P3) | `restore_theme` |
| `GET /admin/api/themes/deleted` | The deleted themes, for the admin's "Deleted themes" list with Restore (P3, as built) | `list_deleted_themes` |
| `GET /admin/theme-preview/{id}?path=&rev=` | The preview page, which mints a preview token for the draft or a revision (P2) | `preview_theme` |

The frame routes under `/_fp/theme-preview/{token}/` are not admin routes: they serve what the
preview page and `preview_theme` already grant, to whoever holds the token. Every admin route gets
its entry in `ADMIN_PARITY` (`crates/ferropress-http/src/mcp/parity.rs`) in the
same change that adds it, with the tool named above. The parity test then holds both sides.

As built (P1): every route is `ManageThemes`, reads included, through one service layer
(`admin::themes::service`) that the MCP tools call too. The HTTP error body is the admin's own,
`{"error": "<message>", "field"?, "problems"?}`, with the status saying the kind (400
`invalid_input`, 403 `forbidden`, 404 `not_found`, 409 `conflict`); MCP spells the kind out as in
7.2. A failed gate on publish is a 400 whose `problems` are the gate's issues; `validate` answers
200 with `ok: false` instead. `DELETE .../draft` takes `?draft_version=`; `publish` answers the
`Rev` plus the gate's `warnings`. `from` alone may be `base`: the base the draft sits on if there
is a draft, else the live revision's; in a diff, `base` is the base of the other side. A diff
side may name another theme's revision (`<theme>@<n>`, as built in P3 below); every other `from`
refuses it. A draft write's body may be up to
32 MiB, so the stored limits answer an oversized theme with their own `problems`. Its quick check
is the load the registry does, which renders samples, so a failed sample render is reported too.
The export route answers the patch itself (`text/x-diff`, as an attachment named
`<theme>-live-r<n>.patch`, `<theme>-draft.patch` or `<theme>-r<n>.patch`, `nosniff`,
`no-store`), not JSON; `format` defaults to `patch` (the zip came in P3, below), and
`from` is as for MCP's `export_theme_changes`, which shares its service entry
(`service::export`) and adds the changed files. A draft that still holds conflicts is refused on
publish as `invalid_input` (400), not `conflict`: the draft is current, its content is what is
wrong.

As built (P2, found by the first production consumer): a rebase with no target picks it from
the theme's state. When this server's files are an older recorded base and no deploy is
waiting (`this_server: "older"`, lineage not `conflict`: a deploy brought back files the site
had already seen, as a git revert does, so nothing went live), it rebases onto those files
exactly as if their hash had been passed (section 3.4, step 5); before this, it rebased onto
the live revision, merged nothing and answered success. In every other state the default is
the live revision and a waiting deploy, as the table says. While a deploy waits its files are
newer than this server's, which may be an old image in a rolling deploy, so they win. A new
`onto_live: true` asks for the live revision whatever the state (refused with
`onto_disk_base`); the admin's "Update the draft" and the conflicts screen's "Bring into the
draft" send it, and its "Bring in" on the theme list sends the hash, so no admin button depends
on the default. `service::rebase` decides, so the route and `rebase_theme` agree, and the
answer adds `onto_disk_base`: the hash it rebased onto, or `null` for the live revision.

As built (P2): `GET /admin/theme-preview/{id}` answers HTML (the page, or a refusal page with
the same status the API would use: 401, 403, 400 for a bad `path` or `rev`, 404 for an unknown
theme or revision), `no-store`, `noindex`, `Referrer-Policy: no-referrer` and
`frame-ancestors 'none'`. `path` must be a path on this site (no scheme, host, query or
fragment); `rev` absent previews the draft.

As built (P3, zips; the design named no import route or tool, so these follow this section's
conventions): `POST /admin/api/themes/import` takes the archive as its raw body (up to about 184 MiB:
the largest admissible theme, its 64 MiB of assets and its text files of 1 MiB each (eight fixed
ones and up to 32 page templates), plus room for the archive's headers and compression; the
admin refuses a larger file before uploading it) and answers `{id, name, revision: Rev, warnings, folder,
ignored}`. The theme's id is the one its `theme.toml` declares and must be free under the same
rule as a fork's `new_id` (a valid id, not the built-in's, no folder of that name, no stored
theme of it, deleted or not), refused on field `theme.toml`. The archive is read before
anything is stored, and refused on field `archive` with a `problems` entry per path for: not
a zip, more entries than a theme can hold, duplicate names, a path that is absolute, has `..`,
a backslash, a drive letter or a NUL, a link, an encrypted entry, names that differ only in
case or a file that is also a folder, a layout with no `theme.toml` at the top or in one
top-level folder, or any of section 4.5's limits (a text file over 1 MiB, an asset over 16 MiB,
over 4096 assets, over 64 MiB of assets), counted as the bytes decompress, so a zip bomb stops
at the limit. Only `theme.toml`, the templates and visible files under `assets/` are taken;
anything else (a README, `.git`, `__MACOSX`) is listed in `ignored`. Then the whole gate runs
with no live tree to compare against, so every finding it raises blocks, contract ones
included, and a failure is a 400 with the gate's `problems`. The export's zip is
reproducible (fixed times and modes; images and fonts stored, text deflated), its entries under
a `<theme>/` folder, its comment the export header (theme, from, scope, tree, base and the
deleted paths). Its attachment is named like the patch with `.zip`, and `-changes` before it
for the changes scope. `scope` with `format=patch` is refused on field `scope`. A whole-theme
zip imported on another site gives the same tree hash, images and fonts included. The theme
list offers Export for a store-owned theme with a live revision as well as a customized file
theme. Its base is the empty tree, so its Export screen says the export is all of it, for a new
folder, and drops the base-hash check (the folder must not exist yet).

As built (P2, three-pane conflicts): section 6.1's three panes need the base each conflict
started from, which no P1 route read (the P1 admin rebuilt it by running live's patch
backwards). `GET .../conflicts` answers all three sides from the bytes the rebase recorded,
and its `ours` is the draft's version for a conflict open in the draft, so a draft's own edit
to a conflicted file shows as ours rather than live's. A deploy's conflict stays listed after
it is resolved, while the deploy waits, so a person changing their choice still sees the base. The
admin aligns the three on the base as diff3 does: lines all three share are set once per row,
each side's changes take that side's ink, the lines both sides changed differently are the
conflict, and unchanged runs fold to three lines of context. A non-text file shows each side's
size and hash.

As built (P3, forks and lineage): `fork` takes `{revision?, new_id, name}` (`revision` refused
for the built-in, which has none) and answers `{id, revision: Rev, warnings}`; it runs the full
gate with the fork's own tree as both live and draft, so a finding the source already had only
warns. `new_id` is refused on that field if it is malformed or taken by a theme folder, the
built-in, or any stored theme, deleted ones included; two racing forks of one id make one theme.
The fork's manifest is rewritten (id and name) keeping its comments, and the built-in forks from
a generated folder (its six templates and a `theme.toml` naming its menus and widget areas). A
fork of a deleted theme is refused. `forked_from` (history section 11) also records the source's
label, `name`, so a built-in ancestor can be named without a stored theme. `lineage` answers 404
for an id that is neither stored, registered, a folder, nor the built-in; its ancestors add
`built_in` and `ferropress_version` (for the built-in root), and its descendants are transitive
(each with `forked_from_theme` and `depth`, breadth-first, each level by id), so a delete can
find every theme forked from one. A cross-theme diff side is `<theme>@<n>`, `<theme>@r<n>` or
`<theme>@live` (that theme's live revision today, history 11.6); `base` on the other side means
that side's own theme's base. The built-in can't be a diff side, having no stored revisions:
compare with the fork's r1, which is the built-in's files under the fork's manifest.

As built (P3, delete and restore): `delete_theme` sets `ThemeState.deleted_at` in one
transaction guarded on `rev` (bumped, so a publish or revert racing it loses its own guard), with
a `delete_theme` audit row; `restore_theme` clears it, with a `restore_theme` row. A delete is
refused, as `invalid_input` with the reason, for the built-in, a file theme (a folder on this
server with no lineage yet included), a theme already deleted, and the active theme, read from
the stored `appearance.theme` setting rather than this instance's memory. The draft, the theme
options and every revision are kept and stay readable. **Forks are left alone** (the decision
this section leaves open): each is a whole copy, so it keeps serving, its lineage names the
deleted source greyed, a diff against the source's revisions still works, and only a new fork of
the deleted theme is refused. A theme with forks may be deleted; the admin's confirmation names
them. The deleted list needed a read the table lacked, `GET /admin/api/themes/deleted`
(`list_deleted_themes`), which adds who deleted each theme from its audit row. The lineage's
descendants also carry `store_owned`. A folder that appears on disk under a deleted store-owned
theme's id stays hidden while the theme is deleted, as it is while the theme is live
(history 11.6). In the admin, Delete shows only on a store-owned row the site doesn't use; the
confirm reads the theme's lineage to name its forks. "Deleted themes" under the list has Restore
but no History button: the history screen works on a theme in the list, so a deleted theme's
revisions are read over the API or MCP until it is restored. The lineage panel tags each fork
"Store-owned" or "Has files". A store-owned row says "no files" once, in its kind tag; the line
beside it says "Forked from …" or "Imported from a zip".

As built (P3, line merge and kept sides): a resolved conflict is now listed with origin
`"draft"` and `resolved` (`"ours"`, `"theirs"` or `"edited"`), from the sides the draft keeps
until it publishes, rather than as the deploy's; `"deploy"` is only a deploy's conflict not
brought in yet: with a draft, what bringing it in would ask, so a deploy that changes a file only
the draft edited, or one the draft chose a side of against an older deploy, is listed before the
rebase as after it. `POST .../draft/resolve` accepts a resolved path again. Each text file both sides
have carries `merged: {content, conflicts}`, the line-level three-way merge (diff3 over lines:
changes that touch conflict, as in git; a conflict is trimmed of the lines both sides share;
markers `<<<<<<< ours`, `=======`, `>>>>>>> theirs` on lines of their own, in the files' own line
ending). No route or tool was added: accepting a merge is a draft write of `content`, which
records the file as `"edited"`.

As built (polish): a draft write that leaves a conflict's markers in the file it settles is
refused, from the admin and over `write_theme_files` alike: `invalid_input` on the path, with a
`conflict-markers` problem per marker line left. The one rule both share (`ferropress-core`'s
`theme_conflict_markers::markers_left`) counts a marker line unless it is a side's own line in
the side's own place (between the same lines, aligned by the file's other lines), so a file
holding such lines of its own (a Markdown sample, a test fixture) still saves, and the merge's
`=======` left where a side's own rule was deleted is still caught; the rule applies only at a path the draft holds a
conflict for, open or resolved with its sides kept. "Edit the merge" on a file resolved as
`"edited"` starts from that saved edit, not the proposal. A newer deploy's conflict at a path
an older one was resolved at is listed (as `"deploy"`) over the old resolution; one asking the
same question (same base and theirs) keeps the answer given. The built-in theme's files list
and read (`from=live` only; any other `from` is `not_found`, saying to fork it), with every
entry `unchanged`, so the editor shows them read-only with a Fork button.

### 7.2 MCP tools

Every tool needs `ManageThemes`, checked by the service from the token's user's current role;
there is no token scope (section 5.3). Errors use the existing shape `{"error": "forbidden" |
"not_found" | "invalid_input" | "conflict", "message", "field"}`; validation failures are
`invalid_input` with a `problems` list (`{check, path, line, message, severity}`). A revision
record, `Rev` below, is `{number, parent, source, message, author, via_token, created_at,
base_hash, tree_hash, changes: {added, modified, deleted}, reverted_to, revert_mode, deploy,
forked_from}`.

| Tool | Arguments | Returns |
| --- | --- | --- |
| `list_themes` | none | `[{id, name, kind: "built_in"/"files"/"store", active, customized, live_revision, head, forked_from, base: {hash, newest, status: "current"/"behind"/"conflict", this_server: "newest"/"older"/"missing"/"fails_to_load"}, pending_rebase: {conflicts, older_versions} or null, draft: {version, from_revision, changed_paths, conflicts, chosen_base} or null, runtime_failures}]` |
| `list_theme_files` | `theme`, `from?` (default `live`) | `[{path, size, sha256, kind: "manifest"/"template"/"asset", status: "unchanged"/"modified"/"added"/"deleted"/"conflict"}]` |
| `read_theme_file` | `theme`, `path`, `from?` (a revision number reads the file as of that revision) | `{path, sha256, size, encoding: "utf8"/"base64", content}` |
| `write_theme_files` | `theme`, `draft_version` (0 starts a draft), `files: [{path, content} or {path, content_base64} or {path, delete: true}]` | `{draft_version, quick_check: {errors, warnings}}` (manifest and compile only; the full gate runs on validate and publish) |
| `reset_theme_files` | `theme`, `draft_version`, `paths?` (all if absent) | `{draft_version}` |
| `discard_theme_draft` | `theme`, `draft_version` | `{}` |
| `get_theme_conflicts` | `theme` | `{files: [{path, origin: "draft"/"deploy", base, ours, theirs, resolved, merged}]}`, each side `{path, sha256, size, encoding, content}` as `read_theme_file` answers it, or null where that side lacks the file; `"draft"`'s ours is the draft's version; `"deploy"` is what `rebase_theme` would ask when bringing the waiting deploy in, ours being the draft's version, or live's with no draft (P2); `resolved` is `"ours"`/`"theirs"`/`"edited"` for a conflict the draft resolved, null while open; `merged` is `{content, conflicts}`, the proposed line merge of a text file both sides have (markers where `conflicts` > 0), or null (P3) |
| `validate_theme` | `theme`, `from?` (default `draft`) | `{ok, problems, pages_rendered: [path]}` |
| `preview_theme` | `theme`, `path`, `from?` (default `draft`; `live`, or a revision number previews that revision) | `{status, html, problems}` (P2; `status` 200, 404 with the theme's not-found page, or 500 with `html` null) |
| `publish_theme` | `theme`, `draft_version`, `message?` (empty if absent, as the admin route takes it) | `Rev` plus the gate's `warnings` |
| `list_theme_revisions` | `theme`, `limit?` (default 20), `before?`, `source?` | `{theme: {id, name, live, head, deleted_at}, pending_deploy: {onto, conflicts} or null, revisions: [Rev]}` |
| `get_theme_revision` | `theme`, `revision` | `Rev` plus `files: [{path, size, sha256}]` and `audit: [{author, via_token, action, paths, at}]` |
| `diff_theme` | `theme`, `from`, `to` | `{files: [{path, status, patch} or {path, status, binary: {old_size, new_size, old_sha256, new_sha256}}]}` |
| `revert_theme` | `theme`, `to` (a revision number), `mode?` (`"edits_only"`/`"exact"`, required when the revision's file base is not the newest), `message?`, `into_draft?` | `Rev`, or with `into_draft` (or on a conflict in `edits_only`) `{draft_version, conflicts}` |
| `rebase_theme` | `theme`, `onto_disk_base?` (the base hash the caller saw; section 3.4, step 5; `onto_live?`; with neither, this server's files when they are an older base and no deploy waits, else the live revision: see 7.1's P2 note) | `{draft_version, merged: [path], conflicts: [{path, base_sha256, ours_sha256, theirs_sha256}], older_versions: [path], onto_disk_base: hash or null}` |
| `resolve_theme_conflicts` | `theme`, `draft_version`, `resolutions: [{path, keep: "ours"/"theirs"}]` (writing a file with `write_theme_files` also resolves it; a resolved path can be resolved again until publish, P3) | `{draft_version, conflicts: [path]}` (the paths still to resolve) |
| `export_theme_changes` | `theme`, `from?` (default `live`; `draft` or a revision number; `base` is refused), `format?` (`"patch"`, the default, or `"zip"`, P3), `scope?` (with `"zip"` only: `"changes"`, the default, or `"theme"`) | `{theme, from, revision, base_hash, tree_hash, patch, files: [{path, status, binary, size, encoding, content}]}` (a binary file's `encoding` and `content` are null, as the patch holds it; a deleted file's `size` too); with `"zip"`, `{theme, from, revision, scope, base_hash, tree_hash, paths, deleted, zip_base64}`; refused when larger than the largest request MCP accepts |
| `import_theme` | `zip_base64` (a zip of a theme folder), `message?` | `{id, name, revision: Rev, warnings, folder, ignored}` (P3; see 7.1's P3 note) |
| `get_theme_lineage` | `theme` | `{ancestors: [{theme, name, revision, deleted, built_in, ferropress_version}], descendants: [{theme, name, forked_from_revision, deleted, forked_from_theme, depth}]}` (P3) |
| `fork_theme` | `theme`, `revision?` (default live), `new_id`, `name` | `{id, revision: Rev, warnings}` (P3) |
| `delete_theme` | `theme` | `{}` (P3) |
| `restore_theme` | `theme` | `{}` (P3) |
| `list_deleted_themes` | none | `{themes: [{id, name, deleted_at, deleted_by, via_token, live_revision, head, forked_from}]}`, the latest deleted first (P3, as built) |

Activating a theme stays `update_settings` with `appearance.theme`, which MCP already covers.
`docs/mcp.md` gets a **Themes** row, and its note on tokens says what an Administrator's token
can reach through theme code (section 5.1).

## 8. CLI and export

`ferropress-server theme …`, reading the store directly, for operators and deploy scripts:

- `theme status [--theme <id>]`: kind, customized, base status, live revision, conflicts.
- `theme history --theme <id> [--limit <n>]`: the timeline as text, for an operator without the
  admin at hand.
- `theme export --theme <id> (--patch <file> | --into <dir>)`: section 8.1.
- `theme base-hash <dir>`: a folder's tree hash, to compare with an export's base.

No CLI command edits a theme or reverts one: changes go through the validated service, and the
admin and MCP already reach it.

### 8.1 Getting edits back to git

The round trip is: edit live → export → commit to the repo → deploy → the rebase sees L = N for
those files → the customization dissolves. Three ways to export, all giving the same content:

- **MCP `export_theme_changes`** returns a patch, and the changed files with their status and
  size: a text file's content as is, a binary file none, since the patch holds it whole as a git
  binary patch (`read_theme_file` with the same `from` gives its bytes base64). An answer larger
  than the largest MCP request (about 245 MiB of JSON) is refused, pointing at the admin's download.
- **Admin "Export changes"** downloads the patch, or the changed files as a zip (P3, as built;
  the deleted paths are in the archive's comment), or the whole theme as a zip another site's
  theme list imports.
- **CLI**: `ferropress-server theme export --theme <id> --patch out.patch`, or
  `--into ./themes/<id>`, which first checks that the folder's tree hash equals the export's
  base and refuses otherwise (so it can never write old versions over newer files), then writes
  the live tree's changed files into the folder and removes
  deleted ones. It reads the store directly, like `create-token`.

The patch is a git-style unified diff with paths relative to the theme folder (`a/base.html`,
`b/assets/css/site.css`), so `git apply --directory=themes/<id>` applies it from the repo root.
An image or a font is in the patch as a git binary patch (`GIT binary patch`, a full `index`
line of git blob ids, and `literal` hunks forward and back), so one `git apply` brings every
change home, binaries included; git applies such a hunk only to the exact file it names by blob
id. (As designed this said binaries were listed but left out of the patch; P2 put them in.) The export header names the base hash it was made against. `git apply` checks
each hunk's context lines, not that hash, so it refuses a hunk whose surroundings changed but can
apply cleanly to a folder that has moved on elsewhere. `ferropress-server theme base-hash
<dir>` prints a folder's tree hash, so a person or an agent can compare it with the header
first; the `--into` export does that check itself.

The export's base is the tree hash of the folder it applies to: a file theme's recorded base,
or, for a store-owned theme (whose revisions record no base), the hash of the empty tree, so its
export applies to an empty or absent folder. The library function is
`StoredThemes::export(theme, At)`, which the admin route, MCP and the CLI share; the CLI reads
the theme bytes from the blob dir as well as the store, so it takes `--blob-dir` like `serve`.

Exporting is never required. A site can stay customized forever; it just carries the conflict
risk above.
