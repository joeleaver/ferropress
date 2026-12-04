# Theme editing: admin, HTTP API, MCP and CLI

Companion to [`theme-editing.md`](theme-editing.md), which holds the decisions, the reasons and
the open questions. This file is the surface those decisions produce. Section numbers continue
the main doc's, and "section N" refers to either file.

## 6. Admin UX (outline)

Designed in plain HTML and CSS first (the frontend-design skill), then ported to rinch, as the
project's process requires. A new **Appearance → Theme editor** screen, Administrators only:

- **Theme list:** each theme's kind, whether it is active, *Customized* or not, base status, last
  revision, and a draft marker. Actions: Edit, Duplicate, Delete (store-owned and not active).
- **Editor:** a file tree on the left (rinch-components already has a `Tree`), with a mark per
  file: modified, added or deleted against the base, and conflicted. The editor sits on the right.
  Text files open in the editor; images show a preview with "Replace" (P2). A toolbar has
  **Validate**, **Preview** (opens the sandboxed preview in a new tab, P2), **Publish** (asks for
  a message) and **Discard draft**. Validation results list each error with its file and line;
  clicking one opens the file there.
- **Modified against base:** a view listing only the changed files, each with a side-by-side diff
  and a "Reset to files" button (into the draft).
- **History:** revisions newest first, each with kind, author, token, message and the files it
  changed; a diff against the previous revision or against live; **Roll back to this**.
- **Conflicts after a deploy:** a banner on the editor and on the dashboard. A list of conflicted
  files, each with three panes (base, the files' new version, the live version) and **Keep
  ours**, **Take theirs** or **Edit**, and a list of files the new files take back to an older
  version, to check; then Validate and Publish.
- **Export:** download the patch (and later a zip), with the CLI and MCP equivalents shown.

**The editor component.** rinch has no code editor today. Reading rinch
(`e03f79a25`): `rinch-components` offers `Textarea`, `Tree`, `Tabs` and a display-only `Code`;
`rinch-editable` has text-editing primitives (positions, selections, commands, undo) that a code
editor could be built on. Phase P1 uses a monospace `Textarea` with line numbers drawn beside it:
honest, workable for small edits, and enough for validation errors to point at lines. A proper
code editor (syntax highlighting for HTML, Jinja, CSS and JS, search, indentation) belongs
upstream as a rinch component built on `rinch-editable`, contributed by PR to rinch (Q5).

## 7. HTTP API and MCP

Both call one service module, `admin::themes::service`, with the caller's `AuthedUser`, as every
other MCP tool does. `{id}` is the theme id. `from` and `to` take `base`, `live`, `draft` or a
revision number.

### 7.1 Admin routes

| Method and path | Does | MCP tool |
| --- | --- | --- |
| `GET /admin/api/themes` | List themes with kind, active, customized, base status, live revision, draft | `list_themes` |
| `GET /admin/api/themes/{id}/files?from=` | The tree, each file with size, hash, status against base | `list_theme_files` |
| `GET /admin/api/themes/{id}/files/{*path}?from=` | One file, as JSON (`encoding`, `content`), never as the file's own type, so a draft SVG or script never runs under `/admin` | `read_theme_file` |
| `PUT /admin/api/themes/{id}/draft` | Write and delete files in the draft (`draft_version`, `files`) | `write_theme_files` |
| `DELETE /admin/api/themes/{id}/draft` | Discard the draft | `discard_theme_draft` |
| `POST /admin/api/themes/{id}/draft/reset` | Put the base's version of `paths` (or all) into the draft | `reset_theme_files` |
| `POST /admin/api/themes/{id}/validate` | Run the gate on `from` (default draft) | `validate_theme` |
| `POST /admin/api/themes/{id}/publish` | Validate and publish the draft | `publish_theme` |
| `GET /admin/api/themes/{id}/revisions` | History, with the changes in each | `list_theme_revisions` |
| `GET /admin/api/themes/{id}/diff?from=&to=` | Diff two states | `diff_theme` |
| `POST /admin/api/themes/{id}/rollback` | Publish revision `n`'s tree again | `rollback_theme` |
| `POST /admin/api/themes/{id}/rebase` | Bring the draft up to date: onto the current live revision and the pending rebase if there is one; when nothing is live yet, onto the newest base; or, with `onto_disk_base`, onto this server's older files, which become the newest base only when that draft is published (section 3.4, step 5) | `rebase_theme` |
| `GET /admin/api/themes/{id}/export?format=patch` | The changes against base | `export_theme_changes` |
| `POST /admin/api/themes/{id}/fork` | Duplicate into a store-owned theme (P3) | `fork_theme` |
| `DELETE /admin/api/themes/{id}` | Delete a store-owned, inactive theme (P3) | `delete_theme` |
| `GET /admin/theme-preview/{id}` | The preview page, which mints a preview token (P2) | `preview_theme` |

The frame routes under `/_fp/theme-preview/{token}/` are not admin routes: they serve what the
preview page and `preview_theme` already grant, to whoever holds the token. Every admin route gets
its entry in `ADMIN_PARITY` (`crates/ferropress-http/src/mcp/parity.rs`) in the
same change that adds it, with the tool named above. The parity test then holds both sides.

### 7.2 MCP tools

Writes need `ManageThemes` and the token's `themes` scope; reads need `ManageThemes`. Errors use
the existing shape `{"error": "forbidden" | "not_found" | "invalid_input" | "conflict",
"message", "field"}`; validation failures are `invalid_input` with a `problems` list
(`{check, path, line, message, severity}`).

| Tool | Arguments | Returns |
| --- | --- | --- |
| `list_themes` | none | `[{id, name, kind: "built_in"/"files"/"store", active, customized, live_revision, base: {hash, newest, status: "current"/"behind"/"conflict", this_server: "newest"/"older"/"missing"/"fails_to_load"}, pending_rebase: {conflicts, older_versions} or null, draft: {version, changed_paths, conflicts, chosen_base} or null, runtime_failures}]` |
| `list_theme_files` | `theme`, `from?` (default `live`) | `[{path, size, sha256, kind: "manifest"/"template"/"asset", status: "unchanged"/"modified"/"added"/"deleted"/"conflict"}]` |
| `read_theme_file` | `theme`, `path`, `from?` | `{path, sha256, size, encoding: "utf8"/"base64", content}` |
| `write_theme_files` | `theme`, `draft_version` (0 starts a draft), `files: [{path, content} or {path, content_base64} or {path, delete: true}]` | `{draft_version, quick_check: {errors, warnings}}` (manifest and compile only; the full gate runs on validate and publish) |
| `reset_theme_files` | `theme`, `draft_version`, `paths?` (all if absent) | `{draft_version}` |
| `discard_theme_draft` | `theme`, `draft_version` | `{}` |
| `validate_theme` | `theme`, `from?` (default `draft`) | `{ok, problems, pages_rendered: [path]}` |
| `preview_theme` | `theme`, `path`, `from?` (default `draft`) | `{status, html, problems}` (P2) |
| `publish_theme` | `theme`, `draft_version`, `message` | `{revision, tree_hash}` |
| `list_theme_revisions` | `theme`, `limit?` (default 20), `before?` | `[{number, kind, message, author, via_token, created_at, base_hash, changes: [{author, via_token, action, paths}]}]` |
| `diff_theme` | `theme`, `from`, `to` | `{files: [{path, status, patch} or {path, status, binary: {old_size, new_size, old_sha256, new_sha256}}]}` |
| `rollback_theme` | `theme`, `revision`, `message?` | `{revision}` |
| `rebase_theme` | `theme`, `onto_disk_base?` (the base hash the caller saw; section 3.4, step 5) | `{draft_version, merged: [path], conflicts: [{path, base_sha256, ours_sha256, theirs_sha256}], older_versions: [path]}` |
| `export_theme_changes` | `theme`, `from?` (default `live`) | `{base_hash, patch, files: [{path, status, encoding, content}]}` |
| `fork_theme` | `theme`, `new_id`, `name` | `{id, revision}` (P3) |
| `delete_theme` | `theme` | `{}` (P3) |

Activating a theme stays `update_settings` with `appearance.theme`, which MCP already covers.
`docs/mcp.md` gets a **Themes** row and a short section on the scope.

## 8. CLI

`ferropress-server theme …`, reading the store directly, for operators and deploy scripts:

- `theme status [--theme <id>]`: kind, customized, base status, live revision, conflicts.
- `theme export --theme <id> (--patch <file> | --into <dir>)`: section 3.6.
- `theme base-hash <dir>`: a folder's tree hash, to compare with an export's base.

No CLI command edits a theme: editing goes through the validated service, and the admin and MCP
already reach it.
