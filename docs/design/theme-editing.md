# Theme editing from the admin and over MCP

Status: **design, for the owner's decision** (2026-12-04). Nothing here is built yet.

Owner requirement (2026-12-04): *"We should be able to do theme changes **both** ways."* A theme
must stay a folder of files that can live in a site's git repo, and it must also be editable live,
from the admin and over MCP, with MCP able to do everything the admin can from the first release
(the MCP parity rule, `docs/mcp.md`).

Today a theme is only a folder under `--themes-dir` (`docs/themes.md`). On a hosted deployment
such as jkbase, changing one line of CSS means a commit in the site's repo, a PR, and an image
rebuild, because the image is rebuilt on every deploy and only the data volume survives.

This doc decides where live edits are stored, how they live alongside the files that ship in the
image, how a change is checked before it goes live, who may make one, and what the admin and MCP
offer. Section 10 lists the questions the owner must answer.

## Summary of decisions

| Question | Decision |
| --- | --- |
| Storage | Every published state of an edited theme is a **revision**: a complete **tree** (path → SHA-256) stored as a rhypedb row. File bytes live in the `BlobStore`, **content-addressed** (`themes/objects/<sha256>`), so a one-line CSS edit stores one new blob. Nothing lives in the image's filesystem. |
| Snapshot or overlay | **Store full trees; derive the overlay.** "What changed against the files" is a diff computed on demand, never the stored form. A revision then renders the same whatever the image holds, rollback needs nothing from an old image, and a theme survives its folder disappearing. |
| Files and edits together | A file theme gets a **base identity**: the hash of its file tree, recorded from the first boot, edited or not; bases are ordered by when their image first booted. Edits record the base they were made on. When a deploy brings a new base, a **file-level three-way rebase** runs: files only one side changed merge on their own; files both sides changed are **conflicts**, and files that go back to an older version wait for a person; meanwhile the old live revision keeps serving. Nothing is ever overwritten silently, in either direction. |
| Back to git | `export_theme_changes` (MCP), an admin download, and `ferropress-server theme export` give the changes as a git-style patch or as files. Once the repo holds the same files and is deployed, the rebase finds the two sides identical and the customization **dissolves**: the theme is plain files again. |
| Fork | "Duplicate" makes a **store-owned** theme with a new id and no base. It never rebases. The built-in `letterpress` theme can only be forked, not edited in place. |
| Safety | Edits go to **one draft per theme**. Publishing runs a **validation gate** (limits, manifest, compile, the contract checks, smoke renders, and renders of a sample of the site's real pages) and creates a revision. History, diff and one-step rollback for every revision. Preview on real content before publishing. A render error on a live page falls back to the previous revision for that request. |
| Who | Administrators only, through the existing, so far unused, `ManageThemes` capability. Over a token, **writes also need an opt-in `themes` scope** on that token, because theme JavaScript runs in every visitor's browser, the admin's included, and can do there whatever the admin's session can. Every change is recorded with its author and token. |
| Admin | File tree, editor, validate, preview, publish, history with rollback, "modified against base", conflict resolution, export. Designed in HTML first, then ported to rinch. rinch has no code editor component today; phase 1 uses a monospace textarea. |
| MCP | 16 tools (section 7.2, in `theme-editing-surface.md`), one per admin action, over the same service code. Writes need the token's `themes` scope. |
| Phases | P0 foundations, then P1 stored edits of text files with validation, revisions, rebase, export, MCP and a minimal editor. P2 preview and binary assets. P3 forks, zip import and export, line-level merge, a proper code editor. |

---

## 1. How themes work today

The facts this design builds on, from the code as of `581d81d`:

- **A theme is a value.** `ThemeRegistry` (`crates/ferropress-serve/src/themes/mod.rs`) holds
  `ThemeSources` per id: a label, the four template sources (`base.html`, `single.html`,
  `home.html`, `page-wide.html`), the optional `404.html`, the menus and widget areas from
  `theme.toml`, the declared options, and the assets as bytes in memory (`ThemeAssets`). The
  module docs already anticipate this work: "a later store-backed theme source only has to
  produce the same value."
- **Registered means renderable.** `load_theme` (`themes/load.rs`) parses the manifest, compiles
  every template, rejects reads of undeclared options, loads the assets, and smoke-renders each
  template against seven sample contexts plus the 404 shape. A theme that fails is skipped, so
  boot never fails because of a theme.
- **Chrome is composed per request.** Cached page envelopes hold only the theme-agnostic body
  HTML; the theme frames it on each request. A theme change therefore **evicts nothing and needs
  no regeneration**: the next request on each instance uses the new engine. The regen loop
  already swaps the engine when a `Setting` row changes (`regen.rs`, `ThemeHandle::apply`).
- **Asset URLs are content-versioned.** `/_fp/theme/<id>/<version>/<path>`, where `version` is a
  hash over every asset's path and bytes. The current version is served `immutable`; a stale
  version gets the current file with `no-cache`. Limits: 16 MiB a file, 64 MiB and 4096 files a
  theme. `ThemeAssets::from_files` already builds the set from in-memory bytes.
- **The template slots are fixed.** A theme fills four slots plus `404.html`; it cannot add
  partials or new page templates. This design does not change that.
- **The sandbox is incomplete.** `ferropress-theme` caps recursion and output size, but the
  wall-clock render budget and the function allow-list are still `TODO`s
  (`crates/ferropress-theme/src/lib.rs`). Today every theme is code someone reviewed in a repo,
  so this has been tolerable. Live editing removes that review step, so phase P0 closes it.
- **The contract checker is test code.** The structural checks (`data-fp-*` hooks, terms and
  archive fields reaching the page, every widget area rendered, no search island when search is
  off, literal `asset_url` references resolving) live under `#[cfg(test)]` in
  `crates/ferropress-serve/src/tests/external_theme.rs` and run through `xtask
  theme-contract-check`. The server cannot call them on a save yet.
- **The store has no multi-row transaction in its port.** `RhypeStore`
  (`crates/ferropress-core/src/store.rs`) offers single-row `create`/`update`/`delete`/`link`.
  rhypedb itself has write transactions with guards (`only_if`, in the engine's `write_txn` and
  `rhypedb-client`'s `Transaction`), but Ferropress does not expose them yet.
- **Roles.** `Capability::ManageThemes` exists, is granted only to Administrators, and is used
  nowhere. Choosing the active theme is a site setting (`appearance.theme`, `ManageSettings`),
  and theme options use `ManageSettings` too. API tokens act as their owner with the owner's
  current role. They have no scopes, and `AuthedUser` does not record whether a request came
  from a session or a token.
- **The session cookie is `Path=/admin; SameSite=Strict; HttpOnly`,** on the same origin as the
  public site. Script on any public page can `fetch('/admin/api/…')`, and the browser sends the
  cookie, because the request is same-origin. Section 5.1 explains why that matters.

## 2. Storage

### 2.1 What a theme tree is

A **theme tree** is exactly what the loader reads, and nothing else:

- `theme.toml`, `base.html`, `single.html`, `home.html`, `page-wide.html`, and `404.html` if
  present;
- every admitted file under `assets/`, by its path (`assets/css/site.css`).

A README, a LICENSE or a `.git` folder beside the templates is not part of the tree; the loader
ignores them today, and so does the store. A tree is a map `path → (sha256, size)`. Its
**tree hash** is the SHA-256 over the sorted `(path, sha256)` pairs, with a length prefix on each
path, the same scheme `ThemeAssets` uses for the asset version.

### 2.2 Where the bytes and the records live

**File bytes go in the `BlobStore`,** under `themes/objects/<sha256>`, written once and never
changed. Reasons:

- Assets may be binary and up to 16 MiB. rhypedb's `Bytes` is the wrong home (the architecture
  notes record that its HTTP gateway masks bytes), and two storage paths for "text" and "binary"
  files would be two code paths for one thing.
- Content addressing makes revisions cheap. Twenty revisions of a theme whose only change is one
  stylesheet store that stylesheet twenty times and everything else once.
- Media already keeps its originals there, so a deployment that keeps media keeps themes. The
  `BlobStore` root must be on the persistent volume, which hosted deployments already need for
  media.

**Records go in rhypedb,** as new, additive types (the embedded store adds them at open; a remote
rhypedb server needs them added to its schema before the new build connects, as with
`ApiToken`):

```text
type ThemeRevision {            # immutable once written
    theme_id: String @indexed
    number: u64                 # 1, 2, 3 … per theme
    kind: String @indexed       # publish | rollback | rebase | reset | fork | import
    tree: Json                  # { "<path>": { "sha256": "<hex>", "size": <bytes> } }
    tree_hash: String @indexed
    base_hash: String           # the file base it sits on; "" for a store-owned theme
    message: String
    created_at: DateTime @indexed
    author: User @on_delete(remove)
    author_name: String         # kept as text too, so history survives the user's deletion
    via_token: String           # the token's hint when made over a token, else ""
}

type ThemeState {               # one per file theme (from its first boot) or store-owned theme;
    theme_id: String @unique    # changes on publish, rollback, rebase and deploys, never on a
    origin: String              # draft write. origin: "files" | "store" (a fork)
    live: u64                   # live revision number; 0 = none, serve the files
    newest_base: String         # the newest file base (section 3.3)
    pending_rebase: Json        # null, or { from_base, onto } (section 3.4, step 4)
    runtime_failures: Json      # section 4.4
    rev: u64                    # bumped by every write; every update is guarded on it
}

type ThemeDraft {               # at most one per theme (section 4.1)
    theme_id: String @unique
    version: u64                # bumped by every write
    from_revision: u64          # the live revision it started from (0 = from the files)
    from_base: String           # the file base it started from
    chosen_base: String         # an older base a person chose (section 3.4, step 5), else ""
    newest_at_choice: String    # the newest base when it was chosen; publish is guarded on it
    tree: Json
    conflicts: Json             # paths still to resolve, each with base, ours and theirs
}

type ThemeBase {                # a file base this site has seen
    tree_hash: String @unique
    theme_id: String @indexed
    tree: Json
    first_seen: DateTime
    newest_since: DateTime      # when it last became newest; orders "earlier" in section 3.4
}

type ThemeObject {              # one per stored file body (section 2.2, "Blobs")
    sha256: String @unique
    refs: u64
    deleting: Bool
}

type ThemeChange {              # the audit trail (section 5.4)
    theme_id: String @indexed
    at: DateTime @indexed
    action: String              # write | delete | reset | discard | publish | rollback | …
    paths: Json
    revision: u64               # the revision it produced, or that later published it
    author: User @on_delete(remove)
    author_name: String
    via_token: String
}
```

The draft is its own row so that typing in the editor does not touch `ThemeState`: the regen loop
rebuilds a live theme only when `ThemeState` changes, so a draft write costs no instance a
rebuild.

**Blobs and their references.** Bytes are content-addressed, so a new file can name a blob an old
draft left behind, and a naive "delete unreferenced blobs" sweep could delete it in the instant
between the check and the new reference. To make that impossible, each blob has a `ThemeObject`
row counting the revisions, drafts and base snapshots that name it, changed in the same
transaction as the rows that name it:

- A **writer** first commits its rows and the reference counts, guarded on each `ThemeObject`
  not being `deleting`, and only then writes the bytes (an overwrite with identical bytes is
  harmless). If it meets a `deleting` row, it waits until the row is gone and creates a new one.
- The **sweep** (on the `Scheduler` port, daily) marks an object `deleting` in a transaction
  guarded on `refs = 0`, then deletes the blob, then deletes the row. A writer that committed
  before the mark has made `refs` non-zero, so the guard fails; a writer after the mark waits,
  and writes the bytes after the sweep's delete.
- A crash between a writer's commit and its byte write leaves a reference with no bytes. In a
  draft, publish refuses (it reads every blob to validate) and names the file. In a base snapshot,
  each boot on that base writes any missing blobs; until then a rebase, reset or diff needing them
  refuses, naming the files. A revision's blobs were all read when it was validated, so nothing
  live can lack bytes.

**Commit points.** Every operation that changes more than one row (publish writes a revision,
moves `ThemeState.live`, deletes the draft and adjusts reference counts) runs as one rhypedb
transaction guarded on `ThemeState.rev` and the draft's `version`. Two admins, an admin and an
agent, or two server instances racing therefore cannot both win: the loser gets a `conflict`
error and retries on fresh state. The `RhypeStore` port has no guarded multi-row transaction
today (`create_batch` creates several rows, but takes no guard and does nothing else). P0 adds a
`transaction` verb with guards, implemented by both the embedded and the remote adapter. The
rhypedb engine and client already support it; only the port is missing.

### 2.3 Full trees, not overlays

The alternative was to store only the overlay (the changed files) and compute the live theme as
"files from the image, plus overlay" at every boot. It is smaller, and untouched files would
follow the image automatically. It is rejected because:

- **What is live would not be what was validated.** Each deploy would produce a new combination
  that nobody checked or previewed, and the first sign of a broken one would be a live page.
- **Rollback would need the old image.** Rolling back to last week's revision means last week's
  base files, which a rebuilt image no longer has.
- **Rolling deploys would disagree.** During a deploy, old and new instances would serve different
  combinations of the same "revision".
- **A removed theme folder would take the edits with it.**

A full tree costs almost nothing extra, because unchanged files are the same blobs. The overlay
is still what people want to look at, so it is **derived**: "modified against base" is
`diff(base tree, live tree)`, shown per file as modified, added or deleted. Base snapshots are
recorded too (`ThemeBase`, plus their bytes as blobs, from the first boot that sees them), so the
old base is available for the diff and, later, for a line-level merge.

### 2.4 Assets, hashes and caching

Nothing changes for browsers. A stored theme's assets go through the same
`ThemeAssets::from_files`, so their version is the same hash over paths and bytes. A stored tree
identical to the disk files gives byte-identical URLs. Publishing a CSS change gives every asset a
new version, as editing a file on disk does today; the current version is `immutable`; an old
version still answers with the current file and `no-cache`. Page caches hold no theme output, so
publish evicts nothing.

Draft assets are never served at `/_fp/theme/…`. Only the preview serves them, behind a
short-lived preview token and with `Cache-Control: no-store` (section 4.3).

### 2.5 Loading stored themes

- **At boot**, after the disk scan, the registry reads every `ThemeState`. For each one with a
  live revision it reads the tree's blobs and builds `ThemeSources` through the same validating
  loader as a folder. P0 refactors `load_theme` to take an in-memory file map, with a folder
  being one way to fill it. Then it runs the base check (section 3.4).
- **If a stored live revision no longer loads** (a Ferropress upgrade tightened a rule, or a blob
  is missing), the registry serves the newest earlier revision that loads, or failing that the
  file base. It logs the error and sets a flag that the admin and `list_themes` show. Boot never
  fails because of a stored theme, as it never fails because of a folder.
- **On a change**, the regen loop already watches the change feed. A `ThemeState` change makes
  each instance rebuild that one theme from the store and swap it into `ThemeHandle`, under the
  existing writer mutex, so every instance converges with no extra broadcast.
- **Memory.** Only the live tree (and the fallback tree, section 4.4) of each theme is held in
  memory, as assets are today. A draft is built in memory only while it is being validated or
  previewed.

## 3. Files and stored edits together

### 3.1 What WordPress did

- **Child themes** let a site override some of a parent theme's files and inherit the rest. They
  work, but they put the burden of tracking the parent on the user, and a parent update can
  silently break an override.
- **The Site Editor** (block themes) stores edited templates as `wp_template` posts in the
  database, which **shadow** the theme's files. The editor labels them "Customized" and offers
  "Reset" ("Clear customizations"). This is the good part, and we borrow it. What went wrong: a
  theme update never reaches a customized template, and nothing says so. The site keeps the old
  copy indefinitely, the theme author's fixes never arrive, and the database and the files drift
  apart with no merge step. Getting the edits back into files needs a separate plugin (Create
  Block Theme), which many sites never install.
- **The theme file editor** wrote PHP straight to disk, so one typo could take a site down. WP 4.9
  added a loopback check that reverts an edit causing a fatal error, and many hosts turn the
  editor off (`DISALLOW_FILE_EDIT`), because a compromised admin account becomes code execution.
- **Additional CSS** (Customizer) is stored as a post with revisions. Small, safe, popular.

We take the "Customized" marker and per-file reset, revisions, and a check before anything goes
live. We fix the shadowing problem with an explicit base identity and a rebase on every new base,
and we ship export as a core feature. Our templates are sandboxed MiniJinja, not PHP, so a
template edit cannot run code on the server. The real risk is browser-side; section 5 covers it.

### 3.2 Three kinds of theme

| Kind | Where it comes from | Editable how |
| --- | --- | --- |
| **Built-in** (`letterpress`) | compiled into the binary | Fork only (section 3.7). Its sources change with every Ferropress release and no repo owns them, so an overlay on it would have no one to send changes back to. |
| **File theme** | a folder under `--themes-dir`, usually from the site's repo | Edited in place: a draft, then stored revisions over its **base**. |
| **Store-owned theme** | a fork, or later a zip import | Fully in the store, with no base. Never rebased. Deleted from the admin or MCP when it is not active. |

The registry lists all three. The admin and `list_themes` show which kind each is, whether a
file theme is **customized** (its live tree differs from its base), and its base status.

### 3.3 Base identity

A file theme's **base** is the tree hash of its folder as loaded. At every boot, each instance
records its base for **every file theme, edited or not**: the first to see a theme creates its
`ThemeState` (`live` 0, so the folder keeps serving as today), and a base never seen before is
added to `ThemeBase` with its tree, its bytes snapshotted as blobs. Any instance can then work
with any recorded base whatever its own image holds. Every revision and draft records its base.

**Which base is newest.** Two folders do not say which is newer, so the order is the order in
which images first boot, which is the order they were deployed. A base recorded for the first time
becomes `newest_base`, in the same guarded transaction. A base seen before never becomes newest
again on its own; only publishing a person's choice can (step 5 below). Recording from the first
boot is what makes this hold: an old image restarting mid-deploy finds its base already seen and
changes nothing, so **only an instance whose files are the newest base acts on them**. Others
write nothing about bases (beyond repairing snapshot bytes, section 2.2) and serve the live
revision from the store.

The order cannot see an image that first boots *after* a newer one (a superseded deploy whose
instance starts late): its base looks new. Step 3 holds it when it brings back a version an
earlier base had, which is the usual shape; otherwise its rebase goes live like a deploy, visible
in history and the banner, with the newer image's instances reporting "older", and one rollback
undoes it (Q11).

### 3.4 When a deploy brings a new base

At boot (and on a hot reload in `--theme-dev` mode), after recording its base, each instance takes
its folder's tree hash **N** for each file theme with a live revision, whose base hash is **O**.
It acts only when N is the theme's `newest_base`, so if the instance that recorded N crashed
before rebasing, the next instance on N does it:

1. **N = O.** Nothing to do.
2. **N ≠ O, and no pending rebase onto N.** Run a **file-level three-way rebase** of the live
   tree **L** from O onto N, path by path over all three trees (a hash, or absent):
   - L = O → take N's version (the edit didn't touch it; follow the files, including adds and
     deletes);
   - N = O → keep L's version (the files didn't change it; keep the edit);
   - L = N → keep it (both made the same change; this is how an exported change comes home);
   - otherwise → **conflict**.
3. **No conflicts, nothing older brought back.** Validate the merged tree (section 4.2). If it
   passes, publish it as a revision of kind `rebase`, authored by the system and recorded in
   history and the audit trail. The admin shows "updated from the files on <date>" until someone
   dismisses it. Rollback works on it like any other revision. If validation fails, treat it as a
   conflict whose reason is the validation error. "Brought back" means a file the merge takes from
   N returns to a version (or absence) that an earlier base had and O had moved past, where
   "earlier" is the order in which bases **became newest** (first boot, or a published step-5
   choice, recorded as `newest_since`): a late-booting older image, or a revert in git. The
   files cannot tell which, so both wait for a person (step 4), with those files listed as
   "older version".
4. **Conflicts, or older versions brought back.** Change nothing that is live: the previous live
   revision keeps serving, because it is a complete tree that does not depend on the new files.
   Set `ThemeState.pending_rebase = { from_base: O, onto: N }`. It stores no merged tree: the
   merge and what it holds are computed when read, from the live tree and the recorded bases, so
   they can never go stale. After **every** publish or rollback while a rebase is pending, the
   rebase is tried again from the new live tree; if step 3 now applies, it does, and the pending
   rebase clears. The admin shows a banner,
   `list_themes` reports it, and the server logs a warning naming the files. To resolve it,
   someone brings the pending rebase into the draft (`rebase_theme`): with no draft, the draft
   becomes the merged tree; with a draft, the draft's own changes (from its start to now) are
   merged onto the merged tree with the same file-level rule, and any new conflicts join the list.
   They resolve each file (keep ours, take theirs, or edit), check the files marked "older
   version", and publish; the draft then sits on N, so the publish clears the pending rebase.
5. **Files older than the newest base** (an old image restarting during a rolling deploy, or a
   deliberate rollback deploy): that instance does nothing automatically, or two image versions
   could flip the site back and forth. The admin, answering from such an instance, shows "the
   files on this server are an older version" and offers "rebase onto these files". That action
   carries the base hash the person saw, and is refused if the answering instance's files differ,
   so a request that lands on another instance cannot rebase onto something else. It changes
   nothing shared: it runs steps 2 to 4 into the draft and sets the draft's `chosen_base`.
   **Publishing that draft** makes that base newest in the same transaction, guarded on
   `newest_base` still being the draft's `newest_at_choice` (else `conflict`, rebase again). Until then restarting
   instances see the old newest base and do nothing, so nothing goes live unreviewed.
6. **The folder is gone, or no longer loads.** The live revision keeps serving. The answering
   instance reports "missing" or "fails to load" (with the loader's error), and the admin offers
   to convert the theme to store-owned, or to delete it.

**Status is computed, not stored.** `list_themes` and the admin report a theme as *conflict* when
a rebase is pending, *current* when the live revision sits on the newest base, and *behind*
otherwise; and, separately, what the answering instance's own files are: the newest base, older,
missing, or failing to load.

Rebases and base records are guarded on `ThemeState.rev` (creating a `ThemeState` is guarded by
its unique `theme_id`), so when several instances boot together, one does the work and the others
load its result.

If the merged tree equals N exactly, the edits have all reached the files. The theme is shown as
**not customized** again: its live tree is its base. It keeps its history.

Step 3 publishes without a person in the loop. It is safe in the sense that matters: only
untouched files change, only forward, and only to what the deploy shipped, after validation. But
it is a policy choice, so it is question Q1.

### 3.5 Who wins

| Situation | What is live | Lost? |
| --- | --- | --- |
| Edited in the admin, no deploy since | The live revision | Nothing |
| Deploy changes files nobody edited live | The files' new versions, merged in (step 3) | Nothing |
| Deploy changes a file that was also edited live | The live revision, unchanged, until resolved | Nothing: both versions are kept, and the conflict is loud |
| Someone wants the repo to win outright | "Reset to files" (all files or chosen ones) in the draft, then publish | The edits stay in history and can be rolled back to |
| Someone wants the live edits to win and stop seeing the conflict | Resolve each conflicted file as "keep ours", then publish | Nothing; but export, or the next deploy conflicts again |

### 3.6 Getting edits back to git

The round trip is: edit live → export → commit to the repo → deploy → the rebase sees L = N for
those files → the customization dissolves. Three ways to export, all giving the same content:

- **MCP `export_theme_changes`** returns the changed files (text, or base64 for binary) with their
  status, and a patch.
- **Admin "Export changes"** downloads the patch, or the changed files as a zip (P3 for the zip).
- **CLI**: `ferropress-server theme export --theme <id> --patch out.patch`, or
  `--into ./themes/<id>`, which first checks that the folder's tree hash equals the export's
  base and refuses otherwise (so it can never write old versions over newer files), then writes
  the live tree's changed files into the folder and removes
  deleted ones. It reads the store directly, like `create-token`.

The patch is a git-style unified diff with paths relative to the theme folder (`a/base.html`,
`b/assets/css/site.css`), so `git apply --directory=themes/<id>` applies it from the repo root.
Binary files are listed as changed but not encoded in the patch (use the files or the folder
export for them). The export header names the base hash it was made against. `git apply` checks
each hunk's context lines, not that hash, so it refuses a hunk whose surroundings changed but can
apply cleanly to a folder that has moved on elsewhere. `ferropress-server theme base-hash
<dir>` prints a folder's tree hash, so a person or an agent can compare it with the header
first; the `--into` export does that check itself.

Exporting is never required. A site can stay customized forever; it just carries the conflict
risk above.

### 3.7 Forks

"Duplicate" copies a theme's live tree (or the built-in's sources, with a `theme.toml` generated
for them) into a new store-owned theme with a new id and name. The fork's `theme.toml` gets the
new id. Its theme options start empty, since they are stored per theme id. A fork never
rebases; its history starts with a revision of kind `fork` that records where it came from.

If a later deploy adds a folder whose id equals a store-owned theme's id, the folder is skipped
with a warning shown in the admin, the same rule as two folders with one id today. A stored theme
is never replaced silently.

### 3.8 Theme development mode

`--theme-dev` keeps working as today for themes with no live revision. For an edited theme, a
change on disk is a new base, and the rebase runs on each reload. Developers who edit both on disk
and in the admin at once will see conflicts, which is the correct answer. Putting a file on disk
back to an earlier version waits as "older version" (step 3), for the same reason.

## 4. Safety

### 4.1 Draft, live, revisions

- **One draft per theme,** shared by everyone editing it, like a working copy. Every write names
  the `draft_version` it was based on; a stale version is refused with `conflict`, so two editors
  never overwrite each other silently. The first write to a theme with no draft starts one from
  the live tree, or, if there is no live revision, from the newest base's recorded tree, never
  from the answering instance's own folder, which may be an older image mid-deploy.
- **Only publish changes what is live.** Publish validates the draft, writes a revision, moves
  `live`, and clears the draft, in one guarded transaction.
- **A draft never undoes a newer live revision, or newer files.** The draft records the live
  revision and the file base it started from. Publishing is refused with `conflict` until the
  draft is updated (`rebase_theme`) if either has moved: `live` changed since (an automatic
  rebase, a rollback, another publish), or the draft's base is not the newest base (a deploy
  arrived, which matters most for a theme's first publish, when nothing is live yet and no boot
  rebase runs). The one exception is a draft whose base a person chose (section 3.4, step 5),
  which may publish onto that base. Updating merges the draft's own changes (from its start to
  now) onto the current live tree, or onto the newest files, with the file-level rule of section
  3.4. It lists any file both sides changed as a conflict to resolve, and any file that goes back
  to an older version (section 3.4, step 3) for the person to check. Without this, a draft opened
  before a deploy and published after it would quietly put the old versions of the deploy's files
  back.
- **Revisions are immutable.** Rollback to revision *r* re-applies *r*'s own edits on top of the
  newest files: it rebases *r*'s tree from *r*'s base onto the newest base with the same
  file-level rule, so rolling back an edit never also rolls back a deploy. If that conflicts, the
  result goes into the draft to resolve instead. The result is validated again (Ferropress may
  have changed since) and published as a new revision of kind `rollback`. History is never
  rewritten.
- **Reset** puts the base's version of chosen files (or all of them) into the draft. It does not
  publish by itself.
- **Diff** works between any two of: `base`, `live`, `draft`, or a revision number. Text files
  get a unified diff; binary files get old and new sizes and hashes.
- **Retention.** Every revision is kept: thanks to content addressing they are small. A discarded
  draft's blobs are collected by the sweep. See Q7.

### 4.2 The validation gate

Publishing, rollback and an automatic rebase all run the same gate. It can also be run on demand
(`validate_theme`). Errors block. Warnings are shown but do not block.

1. **Limits and paths** (section 4.5).
2. **Manifest:** `theme.toml` parses with the existing rules (ids, menus, widget areas, options).
   For a file theme, `id` must not change: identity is the id, and a rename is a fork.
3. **Compile** all templates, and **undeclared options** (the existing
   `reject_undeclared_settings`).
4. **Smoke renders:** the existing seven sample shapes and the 404 shape, with `asset_url` live,
   so a reference to a missing asset fails.
5. **Contract checks:** the structural checks from the external-theme checker, moved out of test
   code into a runtime module (`themes::contract`, P0) that the test harness, the xtask and the
   save path all call. A check that **passes on the live tree and fails on the draft** is an
   error: the edit broke it. A check that already failed on the live tree is a warning, so a
   base with an existing gap does not block every edit (Q9).
6. **Literal `asset_url('…')` references** in every template branch resolve (the checker's static
   scan).
7. **Real pages:** render, with the draft engine and no caching, a sample of this site's own
   content: the front page and its page 2, the newest five posts, the newest three pages (one
   with the Wide template if any exists), the largest category archive and one tag archive, and a
   404. Any render error fails the gate, naming the page.
8. **Warnings:** CSS `url(…)` references to theme-relative paths that don't exist (a parse of
   `url()` in `.css` assets), and an output size close to the cap.

Every error has a `check`, a `path` and, where MiniJinja or the TOML parser gives one, a `line`.

**The render budget is a prerequisite.** The gate renders templates someone just typed. Without
the wall-clock budget that `ferropress-theme` still marks `TODO`, a template with nested loops
over large ranges would pin a server thread during validation, and later on every request. P0
adds two limits to every render, live and preview. MiniJinja's `fuel` (the crate's `fuel`
feature) is a deterministic instruction budget: the same template fails the same way every time,
which makes a refusal reproducible. Fuel counts instructions, not time, so one slow call can
spend little fuel and much time; the wall-clock `SandboxLimits::render_timeout`, enforced by
rendering on a worker thread with a new `Timeout` error, backs it up. P0 also installs the
function allow-list the same file marks `TODO`.

### 4.3 Preview on real content

- **Admin:** `GET /admin/theme-preview/{id}?path=/some/post&rev=` is an ordinary admin page (session
  cookie, `ManageThemes`) with an address box and a preview banner around a frame. It mints a
  **preview token**: signed with the server's key, valid for 15 minutes, and bound to the user,
  the theme, and either "the draft" or one revision. A draft token renders the draft as it is at
  each request (the built engine is cached per draft version), so a save and a reload show the
  change with no new token; once the draft is gone, the frame says so.
- **The frame** loads `/_fp/theme-preview/{token}/{*path}`, which renders that public URL through
  the draft (or revision), uncached, `noindex`, `no-store` and `Referrer-Policy: no-referrer`.
  Its assets are served at `/_fp/theme-preview/{token}/_assets/{version}/{*path}`, and the draft
  engine's `asset_url` points there; relative `url()` references between assets still resolve,
  because they share the version folder. These routes authenticate by the token in the path,
  not by the cookie, which matters because of the next point. Draft assets are therefore never
  public: without a live token, these routes answer 404.
- **Sandboxed.** Every `/_fp/theme-preview/` response carries `Content-Security-Policy: sandbox
  allow-scripts allow-forms allow-popups` (no `allow-same-origin`). The draft's scripts run, so
  the preview is faithful, but in an opaque origin: they cannot read the admin's pages, and the
  browser treats their requests to `/admin/api` as cross-site, so the `SameSite=Strict` session
  cookie is not sent. Without this, previewing a draft written by someone else, or by an agent,
  would run that draft's JavaScript with the previewer's session. The opaque origin is also why
  the frame cannot rely on the cookie. A token that leaks reveals one draft for 15 minutes and
  grants nothing else.
- **Islands and links.** The islands bundle (`/_fp/islands/`) loads as a module script, which an
  opaque origin can only fetch with CORS, so the islands files and the preview assets answer with
  `Access-Control-Allow-Origin: *` (the islands files are public anyway; preview assets still
  need the token). Links in the previewed page lead to the public site, not the preview; the
  address box previews another path.
- **What works in preview:** layout, CSS, fonts, images, the theme's scripts, islands mounting.
  Not anything that calls the site's APIs (search, comments, a script's own `fetch`): the opaque
  origin sends `Origin: null`, and opening the APIs to `null` would open them to every sandboxed
  page on the web. The banner says "search and comments are not live in preview".
- **MCP:** `preview_theme` returns the rendered HTML of one path as text, plus the validation
  warnings for that page. An agent cannot use a browser session, and it reads HTML better than it
  reads a screenshot.

### 4.4 When a live theme fails at runtime

Validation renders sample and real pages, but a rare page can still hit a render error (a field
shape a sample did not cover). Today that is a 500 (`content/compose.rs` maps the error to a
store error). For a theme with stored revisions:

- `ThemeHandle` keeps a **fallback engine** next to the live one: the previous published revision
  (or, for the first revision, the file base). A render error with the live engine re-renders
  that request with the fallback, logs the error with the path, and counts it.
- The asset route serves the fallback's asset version too, as current (`immutable`), while a
  fallback is held. Otherwise a fallback page would link its own asset version, and the route's
  rule for an old version would answer with the live revision's files.
- The count is written to `ThemeState` at most once a minute, and the admin and `list_themes` show
  "revision 12 failed on /some/path; served revision 11 there".
- Nothing switches the live revision automatically: a person decides between rolling back and
  fixing forward. If the fallback fails too, the request is a 500, as today.

### 4.5 Limits

| Limit | Value | Reason |
| --- | --- | --- |
| Paths | the template names, `theme.toml`, and `assets/<path>` with the existing `valid_asset_path` rules | Only what the loader reads can be stored |
| Text files | UTF-8; templates and `theme.toml` at most 1 MiB each | Generous for templates; refuses accidents |
| Asset size | 16 MiB a file, 64 MiB and 4096 files a theme | The existing loader limits, unchanged |
| Asset types (stored files) | `css js mjs map json txt svg png jpg jpeg gif webp avif ico woff woff2 ttf otf` | An `.html` or `.xml` asset would be a page on the site's own origin; no theme needs one (Q6) |
| One write call | at most 200 files, and the transport's own request cap (admin: the media upload limit; MCP: its request limit) | Bounded work per request |
| Drafts | one per theme | Section 4.1 |

## 5. Who can edit

### 5.1 Why this is the most dangerous capability on the site

Templates are sandboxed and their values are escaped, so a template edit cannot run code on the
server. But CSS and JavaScript in a theme reach every visitor, and the admin is on the same origin
as the public site. Here is the scenario that decides the design:

> An agent holds an Administrator's API token. Tokens deliberately cannot mint tokens or change
> passwords (`docs/mcp.md`). The agent, or whoever stole its token, publishes a theme whose
> script calls `fetch('/admin/api/profile/tokens', {method: 'POST', …})`. The next time the
> owner opens the public site while signed in, the browser sends the session cookie (same
> origin, `SameSite=Strict` satisfied, `Path=/admin` matched), and the script mints a fresh
> token, or changes the password.

So theme write access through a token is equivalent to the owner's session. Every rule below
follows from that.

### 5.2 Capability

All theme editing requires `ManageThemes`, which only Administrators hold. Reading theme files,
diffs and history needs it too: drafts are unpublished work, and the whole surface belongs to
one role. Choosing the active theme stays a site setting (`ManageSettings`, also Administrators).

### 5.3 Token scope

Add **scopes** to API tokens, with one scope for now: **`themes`**. A token without it can call
the read-only theme tools (list, read, diff, history, validate, preview, export) but no tool that
changes a draft or what is live. A session needs no scope: the owner at the keyboard is the owner.

- The admin's "Your API tokens" form gets a checkbox, off by default: *"Can change the site's
  theme. Theme code runs in every visitor's browser, including yours while you are signed in, so
  this token can act as you there. Only give it to an agent you trust like yourself."* The CLI
  gets `create-token --scope themes`.
- Theme options are inputs to theme code: a template may print one with `| safe`, so a token
  that can set options could turn one into script. When MCP gains the theme-options tools (unit
  `mcp-appearance`), writing options over a token needs the `themes` scope too.
- The token list shows each token's scopes. Changing a token's scopes means minting a new token,
  so a scope can never be added to a token that already leaked.
- `AuthedUser` gains how the request was authenticated (`Session` or `Token { id, hint, scopes }`),
  so the service layer, not each tool, enforces the scope, and the audit trail can name the
  token.

This is question Q2. The alternative, any Administrator token can edit themes, matches "a token
acts as its owner" but quietly removes the one boundary tokens were given.

### 5.4 Audit trail

- Every revision records its author, the token hint if one was used, the time, the kind and a
  message.
- Every draft write, delete, reset, discard, rebase resolution, publish, rollback, fork and theme
  deletion writes a `ThemeChange` row with the actor, the token and the paths. On publish, the
  draft's rows are tied to the revision they produced, so history can say "revision 14: Ann
  changed `assets/css/site.css`; the agent token `fpat_k3J9…` changed `base.html`".
- History in the admin and `list_theme_revisions` over MCP show both. The rows are never edited
  or deleted by any theme operation.

### 5.5 Later: a separate admin origin

Content-Security-Policy on public pages cannot fix the scenario above, because the theme itself
writes the page and its policy. The structural fix is to serve the admin from its own origin (for
example `admin.example.com`), so that no public-page script is same-origin with the admin API.
That is a deployment change with its own design, outside this project; it is recommended as a
follow-up (Q8). The scope in 5.3 is what makes this design safe without it.

## 6–8. Admin UX, HTTP API, MCP tools and CLI

These are in a companion file, [`theme-editing-surface.md`](theme-editing-surface.md), to keep
each file readable: section 6 outlines the admin screens, section 7 lists every admin route and
MCP tool with its arguments and results (with the parity entries), and section 8 the CLI.

## 9. Phases

Each phase ships on its own, with tests, and is proved by running the app.

**P0: foundations (no new user-facing feature).**
- The render budget: MiniJinja `fuel`, plus `render_timeout` enforced on a worker thread with a
  `Timeout` error, and the function allow-list (closes the `TODO`s in `ferropress-theme`).
- `load_theme` from an in-memory file map; folders become one source of that map.
- The contract checks as a runtime module, `themes::contract`, used by the tests, the xtask and
  (later) the gate. The external checker's behavior is unchanged.
- A guarded `transaction` verb on `RhypeStore`, in both adapters and the store conformance suite.
- Tests: a template with nested `range` loops fails with `Timeout` instead of running on; the
  checker's existing tests pass against the moved code; the conformance suite covers a guard
  that fails.

**P1: stored edits of file themes, text files only.** The smallest useful thing: fix a line of
CSS or a template from the admin or an agent, safely, and get it back to git.
- The schema (section 2.2), blobs, one draft per theme, publish, revisions, rollback, reset,
  diff, and the gate (section 4.2, all eight steps).
- Base recording for every file theme from its first boot, the newest-base rule, snapshot byte
  repair, and the file-level rebase at boot, with auto-publish of clean rebases (subject to Q1),
  pending rebases, "older version" holds, and the older, missing and failing-folder cases.
- The fallback engine (section 4.4).
- Export as patch and files (MCP, admin download, CLI), and `theme status`.
- `ManageThemes` enforced; token scopes with `themes`; `AuthedUser` knows its credential;
  `ThemeChange` audit rows.
- All the P1 MCP tools and routes in section 7 (`theme-editing-surface.md`), with their parity entries.
- Admin: theme list, file tree, textarea editor, validate, publish, history with rollback,
  modified-against-base list with reset, and a conflict list with keep ours or take theirs per
  file.
- Text files only: `theme.toml`, templates, and text assets (`css js mjs map json txt svg`).
- Tests: publish and rollback round trip; a broken template is refused with its line; a draft
  that removes `data-fp-rows` is refused while a base that never had it only warns; a stale
  `draft_version` is refused; the rebase table in section 3.4, case by case, including two
  instances racing; a v1 draft of a never-published theme, published after v2 deploys, must
  rebase onto v2; a v1 instance restarting after v2's first boot changes nothing; a revert waits
  as "older version"; step 5 changes nothing shared until publish; snapshot bytes are repaired;
  an export applied to a copy of the folder and redeployed dissolves the
  customization; a token without `themes` cannot write; the audit trail names the token.

**P2: preview and binary assets.**
- The preview page, preview tokens, the sandboxed frame and draft asset routes, CORS on islands
  and preview assets, and `preview_theme`. Tests: a draft token survives draft writes.
- Binary assets (images, fonts): upload in the admin, base64 over MCP.
- Side-by-side diff and the three-pane conflict view in the admin.

**P3: store-owned themes and comfort.**
- Fork (including the built-in), delete, zip import of a theme folder, zip export.
- A line-level three-way merge that proposes a resolution with conflict markers for text files
  (uses the stored base bytes).
- The rinch code editor component, upstream first, then adopted here.

## 10. Open questions for the owner

| # | Question | Recommendation |
| --- | --- | --- |
| Q1 | When a deploy changes only files nobody edited live, should the merge go live on its own (after validation), or wait for someone to click? | **Go live on its own.** Otherwise every deploy of an edited theme silently fails to ship, which is the opposite failure, and harder to notice. Conflicts, validation failures, and files going back to an older version (a late-booting old image, or a revert in git: the files can't tell which) always wait. |
| Q2 | Should API tokens need an explicit `themes` scope to change a theme? | **Yes, off by default.** Theme script runs with the owner's session (section 5.1), so without a scope every admin token can do what tokens were barred from doing. |
| Q3 | May an agent publish, or only write drafts for a person to publish? | **Publish, with the scope.** Parity says anything the admin can do, MCP can do; the scope, validation, history and rollback are the safeguards. |
| Q4 | Is the built-in `letterpress` theme editable in place, or only by forking? | **Fork only.** It changes with every Ferropress release and no repo owns it, so in-place edits would conflict on every upgrade with nowhere to export them to. |
| Q5 | The code editor: build a rinch component upstream (textarea until then), or embed a JavaScript editor such as CodeMirror in the admin? | **rinch upstream.** The admin is a rinch app; a JS editor would be a second UI stack in it. The textarea is enough for P1's small edits. |
| Q6 | Should stored themes refuse `.html` and `.xml` assets, and should disk themes eventually too? | **Yes for stored now; disk themes later,** after a release that warns about them. |
| Q7 | Keep every published revision forever? | **Yes.** Content addressing makes them small; drafts' unused blobs are collected. Revisit if a site's theme storage ever matters. |
| Q8 | Plan a separate admin origin as a follow-up? | **Yes**, as its own design. It is the structural fix for theme script acting as a signed-in admin. |
| Q9 | Should contract checks block a publish only when the edit breaks one (pass on live, fail on draft), and only warn when the base already fails it? | **Yes.** It catches every regression without making an imperfect base uneditable. |
| Q10 | If a deploy adds a folder whose id equals a store-owned theme, which wins? | **The stored theme**, with a warning in the admin. A deploy must never silently replace live work. |
| Q11 | Should a deployment be able to stamp its build order (for example the commit time, `--themes-built-at`), so a base stamped older never becomes newest? | **Not now.** First-boot order covers ordinary orchestrators, which do not start a superseded deploy's instance after the next deploy's; the gap left (section 3.3) is visible and one rollback away. Add the stamp if a target proves otherwise. |
