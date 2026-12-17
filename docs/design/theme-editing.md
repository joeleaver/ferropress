# Theme editing from the admin and over MCP

Status: **design; every open question decided by the owner** (2026-12-04: tokens, the code
editor, revision history and the admin's address first, then all the remaining recommendations
accepted). Nothing here is built yet.

Owner requirement (2026-12-04): *"We should be able to do theme changes **both** ways."* A theme
must stay a folder of files that can live in a site's git repo, and it must also be editable live,
from the admin and over MCP, with MCP able to do everything the admin can from the first release
(the MCP parity rule, `docs/mcp.md`).

Today a theme is only a folder under `--themes-dir` (`docs/themes.md`). On a hosted deployment
such as jkbase, changing one line of CSS means a commit in the site's repo, a PR, and an image
rebuild, because the image is rebuilt on every deploy and only the data volume survives.

This doc decides where live edits are stored, how they live alongside the files that ship in the
image, how a change is checked before it goes live, who may make one, and what the admin and MCP
offer. Section 10 records the owner's decisions. Two companion
files hold the rest: [`theme-editing-surface.md`](theme-editing-surface.md) (sections 6 to 8: the
admin, the HTTP API, MCP and the CLI) and [`theme-editing-history.md`](theme-editing-history.md)
(section 11: revisions, lineage and the records).

## Summary of decisions

| Question | Decision |
| --- | --- |
| Storage | Every published state of a theme is a **revision**: a complete **tree** (path → SHA-256) stored as a rhypedb row. File bytes live in the `BlobStore`, **content-addressed** (`themes/objects/<sha256>`), so a one-line CSS edit stores one new blob. Nothing lives in the image's filesystem. |
| Snapshot or overlay | **Store full trees; derive the overlay.** "What changed against the files" is a diff computed on demand, never the stored form. A revision then renders the same whatever the image holds, a revert needs nothing from an old image, and a theme survives its folder disappearing. |
| Files and edits together | A file theme gets a **base identity**: the hash of its file tree, recorded from the first boot, edited or not; bases are ordered by when their image first booted. Edits record the base they were made on. When a deploy brings a new base, a **file-level three-way rebase** runs: files only one side changed merge on their own; files both sides changed are **conflicts**, and files that go back to an older version wait for a person; meanwhile the old live revision keeps serving. Nothing is ever overwritten silently, in either direction. |
| Back to git | `export_theme_changes` (MCP), an admin download, and `ferropress-server theme export` give the changes as a git-style patch or as files. Once the repo holds the same files and is deployed, the rebase finds the two sides identical and the customization **dissolves**: the theme is plain files again. |
| Lineage | Every theme has **one numbered lineage**: revision 1, 2 … N, each with its parent, source (admin, MCP, deploy, revert, fork), author, token, time, message and changed files. A file theme gets revision 1 at its first boot and one `deploy` revision per deploy that changes it. **Reverting** to r32 from r36 publishes r37 with r32's content, parent r36 and "reverted to r32"; history is never rewritten. Numbers are allocated inside the publishing transaction, so they stay dense under concurrent writers (section 11). |
| Fork | "Duplicate" makes a **store-owned** theme with a new id and no base, whose r1 records the theme and revision it came from ("big-and-bold r1, forked from letterpress r12"). It never rebases. The built-in `letterpress` theme can only be forked, not edited in place. |
| Safety | Edits go to **one draft per theme**. Publishing runs a **validation gate** (limits, manifest, compile, the contract checks, smoke renders, and renders of a sample of the site's real pages) and creates a revision. History, diff between any two revisions, and revert to any revision. Preview on real content before publishing. A render error on a live page falls back to the previous revision for that request. |
| Who | Administrators only, through the existing, so far unused, `ManageThemes` capability. **A token acts with its user's role, with no extra scope**: an Administrator's token can do everything the admin's theme editor can, publishing and reverting included (owner's decision). An Administrator, and their tokens, are trusted with site-wide script, as in WordPress (section 5). Every change is recorded with its author and the token used. |
| Admin | File tree, code editor, validate, preview, publish, a history timeline with diff, view-as-of, preview and revert, the lineage across forks, "modified against base", conflict resolution, export. Designed in HTML first, then ported to rinch. The editor is rinch-ce's `CodeEditor` from the first phase that has an editor (section 6.3). |
| MCP | 19 tools (section 7.2), one per admin action, over the same service code. |
| Phases | P0 foundations (render budget, in-memory loader, contract module, guarded transactions, and the rinch-ce prerequisites upstream). P1 stored edits of text files with validation, revisions and lineage, revert, rebase, export, MCP, and the admin with the code editor and history. P2 preview (of drafts and past revisions) and binary assets. P3 forks with cross-theme lineage, zip import and export, line-level merge. |

---

## 1. How themes work today

The facts this design builds on, from the code as of `581d81d`:

- **A theme is a value.** `ThemeRegistry` (`crates/ferropress-serve/src/themes/mod.rs`) holds
  `ThemeSources` per id: a label, the four template sources (`base.html`, `single.html`,
  `home.html`, `page-wide.html`), the optional `404.html` and `form.html`, the menus and widget areas from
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
- **The template slots are fixed.** A theme fills four slots plus `404.html` and `form.html`; it cannot add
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
  rhypedb has since gained write transactions with guards (`only_if`, the engine's `write_txn`,
  `rhypedb-client`'s `Transaction`) upstream, but not at the rev Ferropress pins (section 2.2).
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

- `theme.toml`, `base.html`, `single.html`, `home.html`, `page-wide.html`, and `404.html` and
  `form.html` if present;
- the page template files `page-<name>.html` at the top (a theme declares them in
  `[page_templates]`; at most 32, see [Page templates](../themes.md#page-templates));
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

**Records go in rhypedb,** as new, additive types: `ThemeRevision`, `ThemeState`, `ThemeDraft`,
`ThemeBase`, `ThemeObject` and `ThemeChange`. Their fields, and how revisions are numbered and
linked into a lineage, are in section 11.2 ([`theme-editing-history.md`](theme-editing-history.md)).

**Blobs are reference-counted** (`ThemeObject`), in the same transaction as the rows that name
them, so the daily sweep of unreferenced blobs can never delete one a writer is about to name;
section 11.8 has the protocol.

**Commit points.** Every operation that changes more than one row (publish writes a revision,
moves `ThemeState.live`, deletes the draft and adjusts reference counts) runs as one rhypedb
transaction guarded on `ThemeState.rev` and the draft's `version`. Two admins, an admin and an
agent, or two server instances racing therefore cannot both win: the loser gets a `conflict`
error and retries on fresh state; section 11.3 shows how this keeps revision numbers dense. The
`RhypeStore` port has no guarded multi-row transaction
today (`create_batch` creates several rows, but takes no guard and does nothing else). P0 adds a
`transaction` verb with guards, implemented by both the embedded and the remote adapter. The
rhypedb engine and client have it from rhypedb 0.3.0, but not at the rev Ferropress pinned
until P0 (`20aa951f2`, 2026-12-01), so P0 first bumps the rhypedb pin (now 0.3.1), and a remote
rhypedb server (jkbase's managed one included) must run 0.3.0 or later: an older one is refused
at connect ([remote-store.md](../remote-store.md)).

### 2.3 Full trees, not overlays

The alternative was to store only the overlay (the changed files) and compute the live theme as
"files from the image, plus overlay" at every boot. It is smaller, and untouched files would
follow the image automatically. It is rejected because:

- **What is live would not be what was validated.** Each deploy would produce a new combination
  that nobody checked or previewed, and the first sign of a broken one would be a live page.
- **A revert would need the old image.** Reverting to last week's revision means last week's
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

- **What an instance serves is the live revision.** At boot, after the disk scan and the base
  check (section 3.4), the registry reads every `ThemeState`. If the live revision's tree hash
  equals this instance's own folder, it serves the folder it already loaded (the same bytes).
  Otherwise it reads the tree's blobs and builds `ThemeSources` through the same validating
  loader as a folder. P0 refactors `load_theme` to take an in-memory file map, with a folder
  being one way to fill it. So every instance serves the same revision, whatever its image
  holds: during a rolling deploy the old image's instances serve the new revision from the
  store as soon as the first new instance has recorded it, instead of their own older files as
  today. If the old binary cannot load the new tree (it uses a feature the old Ferropress lacks),
  the next bullet applies.
- **If a stored live revision no longer loads** (a Ferropress upgrade tightened a rule, a blob
  is missing, or an older binary meets a newer theme), the registry serves the newest earlier
  revision that loads, or failing that its own folder. It logs the error and sets a flag that the admin and `list_themes` show. Boot never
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
records its base for **every file theme, edited or not**. A base never seen before is added to
`ThemeBase` with its tree, its bytes snapshotted as blobs. The first instance to see a theme
creates its `ThemeState` together with **revision 1**, of source `deploy`, whose tree is the
folder's (section 11.5), so the theme's lineage starts at its first boot and the folder's content
is what goes on serving. Any instance can then work with any recorded base whatever its own image
holds. Every revision and draft records its base.

**Which base is newest.** Two folders do not say which is newer, so the order is the order in
which images first boot, which is the order they were deployed. A base recorded for the first time
becomes `newest_base`, in the same guarded transaction. A base seen before never becomes newest
again on its own; only publishing a person's choice can (step 5 below, or an exact revert,
section 11.4). Recording from the first
boot is what makes this hold: an old image restarting mid-deploy finds its base already seen and
changes nothing, so **only an instance whose files are the newest base acts on them**. Others
write nothing about bases (beyond repairing snapshot bytes, section 11.8) and serve the live
revision from the store.

The order cannot see an image that first boots *after* a newer one (a superseded deploy whose
instance starts late): its base looks new. Step 3 holds it when it brings back a version an
earlier base had, which is the usual shape; otherwise its rebase goes live like a deploy, visible
in history and the banner, with the newer image's instances reporting "older", and one revert
undoes it. The build stamp below closes this gap where a deployment passes one.

The other side of the same limit: a deploy whose theme folder is **exactly** a tree seen before
(a `git revert` of the theme's last change, say) cannot be told from an old image restarting. It
is not newest, so it changes nothing on its own; its instances serve the live revision and report
"older files", and one click ("rebase onto these files", step 5) or one `rebase_theme` call over MCP puts
it live. Today such a deploy goes live by itself on the instances that have it.

**The build stamp (Q11, optional).** A deployment may pass its build time
(`--themes-built-at <RFC 3339>`, or `FERROPRESS_THEMES_BUILT_AT`, typically the commit time),
and jkbase's target should. Each base record keeps the stamp of the image that brought it
(`ThemeBase.built_at`; `ThemeState` keeps the newest's). When both the newest base and an
instance's base are stamped, the stamps decide instead of first boot: a base with a newer stamp
becomes newest even if its tree was seen before (so a `git revert` deploy goes live by itself,
as today), one with an older stamp never does (so a late superseded image changes nothing), and
step 3's "older version" hold does not apply, because the order is known. If either is
unstamped, first-boot order applies as above. A stamp never overrides a person's published
choice of other files or an exact revert: those record the time of the choice as the newest's
stamp, so only a deploy built after it moves the base again.

### 3.4 When a deploy brings a new base

At boot (and on a hot reload in `--theme-dev` mode), after recording its base, each instance takes
its folder's tree hash **N** for each file theme; the live revision's base hash is **O**.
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
3. **An unedited theme** (L = O: the live revision is the old files exactly). The merge is N.
   Publish it as a revision of source `deploy` (section 11.5) as soon as this instance's loader
   has accepted the folder, as a deploy goes live today: no gate and no "older version" hold, so
   a plain file theme behaves as it does now, and only gains a history. The one exception is a
   file a person chose when resolving a conflict (step 4): the choice is recorded with the
   revision and carried forward while the live tree still holds the version chosen, and if N
   takes that file back to an older version, the rebase waits as for an edited theme. Taking
   the files' version settles a conflict; it does not hand the file back to the files'
   history unreviewed.
   **An edited theme with no conflicts and nothing older brought back.** Validate the merged tree
   (section 4.2). If it passes, publish it as a revision of source `deploy`, marked as merged,
   authored by the system and recorded in history and the audit trail. The admin shows "updated
   from the files on <date>" until someone dismisses it. It can be reverted like any other
   revision. If validation fails, treat it as a conflict whose reason is the validation error.
   "Brought back" means a file the merge takes from
   N returns to a version (or absence) that an earlier base had and O had moved past, where
   "earlier" is the order in which bases **became newest** (first boot, or a published step-5
   choice, recorded as `newest_since`): a late-booting older image, or a revert in git. The
   files cannot tell which, so both wait for a person (step 4), with those files listed as
   "older version".
4. **Conflicts, or older versions brought back.** Change nothing that is live: the previous live
   revision keeps serving, because it is a complete tree that does not depend on the new files.
   Set `ThemeState.pending_rebase = { from_base: O, onto: N }`. It stores no merged tree: the
   merge and what it holds are computed when read, from the live tree and the recorded bases, so
   they can never go stale. After **every** publish or revert while a rebase is pending (except
   an exact revert that makes another base newest, which clears it, section 11.4), the
   rebase is tried again from the new live tree; a publish or revert whose result already sits
   on `onto` clears it in its own transaction; if step 3 now applies, it does, and the pending
   rebase clears. The admin shows a banner,
   `list_themes` reports it, and the server logs a warning naming the files. To resolve it,
   someone brings the pending rebase into the draft (`rebase_theme`): with no draft, the draft
   becomes the merged tree; with a draft, the draft's own changes (from its start to now) are
   merged onto the merged tree with the same file-level rule, and any new conflicts join the list.
   They resolve each file (keep ours, take theirs, or edit), check the files marked "older
   version", and publish; the draft then sits on N, so the publish clears the pending rebase.
   For a text file both sides have, the conflict comes with a proposed resolution: a line-level
   three-way merge of ours and theirs from the stored base bytes, clean or with git-style
   conflict markers where both changed the same lines, to accept or edit (an image or a font
   never merges). A resolved conflict keeps its three sides on the draft until the draft
   publishes (or is discarded), so a person can change their mind: going back to "keep ours"
   restores the draft's own version exactly, not live's. The revision records only the choice
   (keep ours or take theirs; an edit is no choice, the tree holds it), never the sides.
   A conflict an `edits_only` revert raised (section 11.4) is held the same way: bringing in a
   later deploy re-asks it against the deploy's version of the file if the deploy changed it,
   and otherwise leaves it standing. The revert's version is kept without asking only once
   the newest files equal it or are back to the conflict's base, where the revert's edit
   applies cleanly.
5. **Files that are not the newest base** (an old image restarting during a rolling deploy, a
   deploy of exactly an earlier tree, or the newer image after an exact revert, section 11.4): that instance does nothing automatically, or two image versions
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
untouched files change, only forward, and only to what the deploy shipped, after validation. It
is a policy choice, and the owner chose it (Q1).

### 3.5 Who wins

| Situation | What is live | Lost? |
| --- | --- | --- |
| Edited in the admin, no deploy since | The live revision | Nothing |
| Deploy changes files nobody edited live | The files' new versions, merged in (step 3) | Nothing |
| Deploy changes a file that was also edited live | The live revision, unchanged, until resolved | Nothing: both versions are kept, and the conflict is loud |
| Someone wants the repo to win outright | "Reset to files" (all files or chosen ones) in the draft, then publish | The edits stay in history and can be reverted to |
| Someone wants the live edits to win and stop seeing the conflict | Resolve each conflicted file as "keep ours", then publish | Nothing; but export, or the next deploy conflicts again |

### 3.6 Getting edits back to git

Export (MCP, an admin download, or the CLI) gives the live changes against the base as a
git-style patch or as files. Committed and deployed, they make the rebase find both sides equal,
and the customization dissolves. Section 8.1 has the formats and the safety checks.

### 3.7 Forks

"Duplicate" copies a revision of a theme (its live revision unless another is named), or the
built-in's sources with a `theme.toml` generated for them, into a new store-owned theme with a
new id and name. The fork's `theme.toml` gets the new id. Its theme options start empty, since
they are stored per theme id (an id that still holds options from a theme that is gone is refused). A fork never rebases. Its lineage starts with revision 1, of source
`fork`, which records the theme and revision it came from, so "big-and-bold r36, forked from
letterpress r12" can always be shown and followed (section 11.6).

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
  the live revision's tree (every theme has one, section 3.3), never from the answering
  instance's own folder, which may be an older image mid-deploy.
- **Only publish changes what is live.** Publish validates the draft, writes a revision, moves
  `live`, and clears the draft, in one guarded transaction.
- **A draft never undoes a newer live revision, or newer files.** The draft records the live
  revision and the file base it started from. Publishing is refused with `conflict` until the
  draft is updated (`rebase_theme`) if either has moved: `live` changed since (a deploy
  revision, a revert, another publish), or the draft's base is not the newest base (a deploy
  arrived whose rebase is still pending). The one exception is a draft whose base a person chose (section 3.4, step 5),
  which may publish onto that base. Updating merges the draft's own changes (from its start to
  now) onto the current live tree, or onto the newest files, with the file-level rule of section
  3.4. It lists any file both sides changed as a conflict to resolve, and any file that goes back
  to an older version (section 3.4, step 3) for the person to check. Without this, a draft opened
  before a deploy and published after it would quietly put the old versions of the deploy's files
  back.
- **Revisions are immutable, and numbered per theme.** Reverting to revision *r* publishes a new
  revision with *r*'s content, recording its parent and "reverted to r*r*"; when a deploy lies
  between *r* and live, the caller chooses between keeping the newer files and reverting them
  too. The result is validated again (Ferropress may have changed since). History is never
  rewritten. Section 11.4 has the details.
- **Reset** puts the base's version of chosen files (or all of them) into the draft. It does not
  publish by itself.
- **Diff** works between any two of: `base`, `live`, `draft`, a revision number, or another
  theme's revision (`<theme>@<number>`, for a fork and its source). Text files get a unified
  diff; binary files get old and new sizes and hashes.
- **Retention.** Every revision is kept: thanks to content addressing they are small. A discarded
  draft's blobs are collected by the sweep. See Q7.

### 4.2 The validation gate

Publishing, a revert and an automatic rebase of an edited theme all run the same gate. It can also be run on demand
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
   content: the front page and its page 2, the newest five posts, the newest three pages plus
   the newest page of each other page template in use that the draft renders, the largest
   category archive and one tag archive, and a 404. Any render error fails the gate, naming the
   page. Pages whose template the draft does not offer are a warning
   (`page-template-dropped`): while that theme is active they render with the default template.
8. **Warnings:** CSS `url(…)` references to theme-relative paths that don't exist (a parse of
   `url()` in `.css` assets), and an output size close to the cap.

Every error has a `check`, a `path` and, where MiniJinja or the TOML parser gives one, a `line`.

**The render budget is a prerequisite.** The gate renders templates someone just typed. Without
the wall-clock budget that `ferropress-theme` still marks `TODO`, a template with nested loops
over large ranges would pin a server thread during validation, and later on every request. P0
adds two limits to every render, live and preview. MiniJinja's `fuel` (the crate's `fuel`
feature) is a deterministic instruction budget: the same template fails the same way every time,
which makes a refusal reproducible. Fuel counts instructions, not time, so one slow call can
spend little fuel and much time; the wall-clock `SandboxLimits::render_timeout`, with a new
`Timeout` error, backs it up. (Since built: the budget is the CPU time of the render thread
from when the render starts, `SandboxLimits::render_cpu_time`, so a stalled host or a queued
render is not charged; a separate wall-clock limit, `render_wall_time`, keeps callers from
waiting forever and fails with `Stalled`, the host's fault, not the template's. The loader's
smoke renders and the gate's page renders retry a render the host fails (`Stalled`,
`Overloaded`, or `Worker` for a render pool that could not start) a bounded number of times; one that still fails is a `server-busy` issue naming no
file, and a live revision (or its fallback) whose smoke renders the host fails is tried again later like one whose
bytes are not stored yet, and never replaced as broken: past the first retries it is tried every minute until the host recovers.) Renders run on
a bounded pool of dedicated render threads, never on the async runtime, so a slow or refused render never holds a request worker. P0 also installs the function allow-list the same file marks `TODO`.
Neither limit bounds memory; section 5.1 says why that is accepted.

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

As built (P2): the token has the session token's format, signed under a key derived from the
server's key for this purpose alone, so a preview token is never a session and a session token
never a preview (`ferropress-auth::preview_token`). It carries the user, the theme, the target
and the credential that minted it: the user's session generation for the admin's preview page,
or the API token's id for MCP's `preview_theme`. Every frame request checks that the user still
exists and still holds `ManageThemes`, and that the credential still stands, so a demotion,
logging out (an admin preview) or revoking the API token (an MCP preview) ends the preview at
once. The loaded tree is cached per tree hash (a draft save is a new hash) and the site's option
values, a few at a time (`ferropress-http::theme_preview`), so a reload or another MCP call
with a new token reuses the compiled tree; each render runs on a copy of its engine whose
`asset_url` gives that response's own token's URLs, so the page holds the real URLs however a
template escapes or transforms them. The frame also carries `frame-ancestors 'self'`,
`nosniff` and `X-Robots-Tag: noindex, nofollow`, and the preview page frames it with a
`sandbox` attribute matching the CSP, so either alone confines it. The page itself is served
HTML, not the SPA, so it can set that attribute and its own `frame-ancestors 'none'`; the
editor's Preview and each history row's Preview open it in a new tab. A tree that does not load,
or a page that fails to render, shows its problems in the frame (500). `preview_theme` also
accepts `from: "live"` (the live revision as of the call) and refuses `base`, and it mints a
token for the caller so the asset URLs in its HTML load; its `problems` are the render failure,
the output-size warning, the stylesheet reference warnings or the load error.

### 4.4 When a live theme fails at runtime

Validation renders sample and real pages, but a rare page can still hit a render error (a field
shape a sample did not cover). Today that is a 500 (`content/compose.rs` maps the error to a
store error). For a theme with stored revisions:

- `ThemeHandle` keeps a **fallback engine** next to the live one: the live revision's parent, the
  last revision that served real traffic (after a revert, the one reverted from, which is still
  the best-tested choice for a single failing request). Revision 1 has no parent, so a theme on r1
  has no fallback, as a folder theme has none today. A render error with the live engine
  re-renders that request with the fallback, logs the error with the path, and counts it.
- The asset route serves the fallback's asset version too, as current (`immutable`), while a
  fallback is held. Otherwise a fallback page would link its own asset version, and the route's
  rule for an old version would answer with the live revision's files.
- The count is written to `ThemeState` at most once a minute, and the admin and `list_themes` show
  "revision 12 failed on /some/path; served revision 11 there".
- Nothing switches the live revision automatically: a person decides between reverting and
  fixing forward. If the fallback fails too, the request is a 500, as today.

### 4.5 Limits

| Limit | Value | Reason |
| --- | --- | --- |
| Paths | the template names, `theme.toml`, and `assets/<path>` with the existing `valid_asset_path` rules; at most 512 bytes each | Only what the loader reads can be stored; a filesystem holds no longer name, and the bound gives an archive of any admissible theme a known largest size |
| Import archive | at most 151 439 271 bytes, the sum of what the reader admits (`archive::limits`): the theme's largest file bytes, each file in at most its size, an eighth more and 320 bytes per started 16 KiB and per file (any writer's stored or deflated form: stored blocks, forced 9-bit codes, a block or flush every 16 KiB), refused past that; at most 33 816 576 bytes of files beside the theme (a 4 KiB Finder twin per entry), refused past that; and at most 3 745 bytes of zip records per entry listed (the longest name, 779 bytes, twice, extra fields, a comment, a data descriptor) and 65 633 for the closing records, refused past that | Held by construction: no archive the reader would accept is refused for its size, whatever tool zipped it; a larger upload is one the reader would refuse, so it is refused unread |
| Text files | UTF-8; templates and `theme.toml` at most 1 MiB each | Generous for templates; refuses accidents |
| Asset size | 16 MiB a file, 64 MiB and 4096 files a theme | The existing loader limits, unchanged |
| Asset types (stored files) | `css js mjs map json txt svg png jpg jpeg gif webp avif ico woff woff2 ttf otf` | An `.html` or `.xml` asset would be a page on the site's own origin; no theme needs one (Q6) |
| Binary contents (stored files) | an image or a font starts with its format's signature (PNG, JPEG, GIF, WebP, AVIF's `ftyp` brand, ICO, WOFF, WOFF2, sfnt for `ttf`/`otf`, refusing a `ttcf` font collection with its own message, as browsers load one font per file); checked on write | A file named `.png` that is something else would be served as an image and silently not work |
| One write call | at most 200 files, and the transport's own request cap (admin: the media upload limit; MCP: its request limit) | Bounded work per request |
| Drafts | one per theme | Section 4.1 |

## 5. Who can edit

### 5.1 What theme code can do, and who is trusted with it

Templates are sandboxed and their values are escaped, so a template edit cannot run code on the
server. But CSS and JavaScript in a theme reach every visitor, and the admin is on the same origin
as the public site, so theme script also runs in the browser of an Administrator who is signed in:

> Someone with theme access (an Administrator in the admin, an agent holding an Administrator's
> API token, or whoever stole that token) publishes a theme whose script calls
> `fetch('/admin/api/profile/tokens', {method: 'POST', …})`. The next time the owner opens the
> public site while signed in, the browser sends the session cookie (same origin,
> `SameSite=Strict` satisfied, `Path=/admin` matched), and the script mints a fresh token, or
> changes the password.

So whoever can publish theme code can act as any Administrator who visits the site. **The
owner's decision (2026-12-04) is to accept that, as WordPress does:** an Administrator is trusted
with site-wide script (in WordPress, administrators have `unfiltered_html` and the theme and
plugin file editors, and an application password acts with its user's full capabilities), and an
Administrator's token is trusted exactly as far as the Administrator. Said plainly:

- **An Administrator's API token is as powerful as the Administrator's password.** `docs/mcp.md`
  says a token cannot mint tokens or change passwords. That stays true of the token's own calls,
  but once theme editing ships it is no longer a security boundary for an Administrator's token,
  because the token can publish script that does those things in the owner's browser. The same
  change updates `docs/mcp.md` to say so, and the admin's token form says it next to the
  **Create token** button for Administrators.
- **Other roles cannot reach theme code.** Theme editing needs `ManageThemes`, which only
  Administrators hold, and a token has its user's current role, so an Editor's or an Author's
  token cannot edit a theme, and demoting a user removes it from their tokens at once.
- **What remains as protection** is detection and recovery, not prevention: every change names
  its author and token (section 5.4), a token can be revoked at once, every revision can be
  reverted to (section 11.4), and the validation gate stops broken themes (it does not judge
  intent).
- **A template can use unbounded memory, and that is accepted for the same reason.** One
  template expression can build an arbitrarily large value (`"x" * n`, or `s ~ s` doubled in a
  loop): fuel bounds how many steps a render runs, not how big one value gets, and MiniJinja has
  no hook to bound it. So whoever edits a theme can make a render exhaust the server's memory.
  The owner's decision (2026-12-04) is to accept this only because theme editing is limited to
  Administrators and their tokens, who are already trusted with site-wide script. The validation
  gate's renders (section 4.2) usually catch such a template before it goes live, but not one
  that only blows up on content the gate doesn't render. **If theme editing ever opens to a
  less-trusted role, renders must first move to memory-capped worker processes:** the server
  re-executes itself as a pool of render workers, each with a counting global allocator that
  ends the worker past a cap and `RLIMIT_AS` as a backstop, and a worker that dies that way
  becomes a typed `MemoryLimit` error (and a timeout becomes a real kill of the worker).
- **The preview still protects the previewer.** A draft is not yet published work, and another
  Administrator or an agent may have written it. The preview frame runs it in a sandboxed,
  opaque origin (`Content-Security-Policy: sandbox` without `allow-same-origin`, section 4.3), so
  looking at someone else's draft does not run it with your session. That needs no separate
  address for the admin: the sandbox gives the frame its own origin inside the same site.

The admin keeps its current address (`/admin` on the site's own origin). Serving it from a
separate origin was considered in the first draft of this design and dropped by the owner;
nothing in this design depends on it.

### 5.2 Capability

All theme editing requires `ManageThemes`, which only Administrators hold. Reading theme files,
diffs and history needs it too: drafts are unpublished work, and the whole surface belongs to
one role. Choosing the active theme stays a site setting (`ManageSettings`, also Administrators).
Theme options stay `ManageSettings` as today, and over MCP they need nothing more than the
token's role, like theme files.

### 5.3 Tokens

**No token scope.** A token acts as its user with the user's current role, as every other MCP
tool does: an Administrator's token can do everything the admin's theme editor can, including
publishing, reverting and forking (owner's decisions on Q2 and Q3). The MCP tools in section 7.2
are checked by the same service layer, with the same capability, as the admin's routes.

`AuthedUser` gains how the request was authenticated (`Session`, or `Token { id, hint }`). It is
not used to allow or refuse anything. It is recorded: it sets a revision's source (`admin` or
`mcp`, section 11.1) and names the token in the revision and the audit trail.

### 5.4 Audit trail

- Every revision records its source, its author, the token if one was used, the time and a
  message (section 11.2).
- Every draft write, delete, reset, discard, rebase resolution, publish, revert, fork and theme
  deletion writes a `ThemeChange` row with the actor, the token and the paths. On publish, the
  draft's rows are tied to the revision they produced, so history can say "revision 14: Ann
  changed `assets/css/site.css`; the agent token `fpat_k3J9…` changed `base.html`".
- History in the admin and `list_theme_revisions` over MCP show both. The rows are never deleted,
  and never edited except that publish sets a draft row's `revision`, once.

## 6–8. Admin UX, HTTP API, MCP tools and CLI

These are in a companion file, [`theme-editing-surface.md`](theme-editing-surface.md), to keep
each file readable: section 6 designs the admin screens (the editor, the history timeline and
the lineage view) and the code editor component, section 7 lists every admin route and MCP tool
with its arguments and results (with the parity entries), and section 8 the CLI and export.

## 9. Phases

Each phase ships on its own, with tests, and is proved by running the app.

**P0: foundations (no new user-facing feature).**
- The render budget: MiniJinja `fuel`, plus `render_timeout` (now `render_cpu_time`, see 4.2)
  enforced on a worker thread with a `Timeout` error, and the function allow-list (closes the `TODO`s in `ferropress-theme`).
- `load_theme` from an in-memory file map; folders become one source of that map.
- The contract checks as a runtime module, `themes::contract`, used by the tests, the xtask and
  (later) the gate. The external checker's behavior is unchanged.
- A bump of the rhypedb pin to a rev with guarded write transactions, then a guarded
  `transaction` verb on `RhypeStore`, in both adapters and the store conformance suite.
- **The code editor's prerequisites, upstream** (section 6.3): rinch-ce building against the rinch
  rev Ferropress pins, and the rinch-ce issues P1 needs, contributed by PR to rinch-ce. Then a
  spike in the admin crate that mounts `CodeEditor` in the wasm build, with the rinch rev lint
  green, and measures the bundle before and after.
- Tests: a template with nested `range` loops fails with `Timeout` instead of running on; the
  checker's existing tests pass against the moved code; the conformance suite covers a guard
  that fails.

**P1: stored edits of file themes, text files only, with history.** The smallest useful thing:
fix a line of CSS or a template from the admin or an agent, safely, see who changed what, revert
it, and get it back to git.
- The records (section 11.2), blobs, one draft per theme, publish, revisions with their lineage
  fields, numbering (section 11.3), revert in both modes (section 11.4), reset, diff, and the
  gate (section 4.2, all eight steps).
- Base recording for every file theme from its first boot, with revision 1 and a `deploy`
  revision per deploy; the newest-base rule; snapshot byte repair; serving the live revision on
  every instance (section 2.5); the file-level rebase at boot, with auto-publish of clean
  rebases (Q1), the optional build stamp (Q11), pending rebases, "older version" holds, and the older, missing and
  failing-folder cases.
- The fallback engine (section 4.4).
- Export as patch and files (MCP, admin download, CLI), and `theme status`.
- `ManageThemes` enforced; `AuthedUser` knows its credential; revision sources and `ThemeChange`
  audit rows name the token; `docs/mcp.md` says what an Administrator's token can now do
  (section 5.1).
- All the P1 MCP tools and routes in section 7, with their parity entries.
- Admin: theme list, file tree, **the rinch-ce code editor**, validate, publish, the history
  timeline (section 6.2) with diff between any two revisions, view a file as of a revision, and
  revert; modified-against-base list with reset; a conflict list with keep ours or take theirs per
  file.
- Text files only: `theme.toml`, templates, and text assets (`css js mjs map json txt svg`).
- Tests: publish and revert round trip, including the r36 → "revert to r32" → r37 example with
  its parent and `reverted_to`; two publishes racing get r37 and a `conflict`, never two r37s or a
  gap; a revert to a revision on another base refuses without a mode, keeps the deploy's files in
  `edits_only`, and holds on the newer image in `exact`; a broken template is refused with its
  line; a draft that removes `data-fp-rows` is refused while a base that never had it only
  warns; a stale `draft_version` is refused; the rebase table in section 3.4, case by case,
  including two instances racing; a v1 instance restarting after v2's first boot changes
  nothing and serves v2 from the store; a revert waits as "older version"; step 5 changes
  nothing shared until publish; snapshot bytes are repaired; an export applied to a copy of the
  folder and redeployed dissolves the customization; an Editor's token is refused; the audit
  trail and the revision name the token.

**P2: preview and binary assets.**
- The preview page, preview tokens, the sandboxed frame and draft asset routes, CORS on islands
  and preview assets, and `preview_theme`, for the draft and for any past revision (the
  timeline's **Preview** action). Tests: a draft token survives draft writes; a revision token
  renders that revision while live has moved on.
- Binary assets (images, fonts): upload in the admin, base64 over MCP.
- Side-by-side diff and the three-pane conflict view in the admin.
- Find and replace in the editor, once rinch-ce has it (section 6.3).

**P3: store-owned themes and comfort.**
- Fork (including the built-in) with `forked_from`, the lineage view across themes and
  `get_theme_lineage`, cross-theme diff (`<theme>@<number>`), delete and restore, zip import of a
  theme folder, zip export.
- A line-level three-way merge that proposes a resolution with conflict markers for text files
  (uses the stored base bytes).

## 10. Decisions

The owner decided every question of the first draft on 2026-12-04: four with answers of his
own, then the rest by accepting the recommendations (*"Yes, all your recommendations for
now."*). Nothing is open.

| # | Question | Owner's decision |
| --- | --- | --- |
| Q1 | When a deploy changes only files nobody edited live, should the merge go live on its own (after validation), or wait for someone to click? | **Go live on its own.** Otherwise every deploy of an edited theme silently fails to ship. Conflicts, validation failures, and files going back to an older version always wait. An unedited theme follows its files as today (section 3.4, step 3). |
| Q2 | Should API tokens need an explicit `themes` scope to change a theme? | **No.** *"For now, the token should be able to do anything."* A token acts with its user's role; section 5.3. |
| Q3 | May an agent publish, or only write drafts for a person to publish? | **Publish**, with no scope, and revert and fork too. Every change is recorded with its token; section 5.4. |
| Q4 | Is the built-in `letterpress` theme editable in place, or only by forking? | **Fork only.** It changes with every Ferropress release and no repo owns it, so in-place edits would have nowhere to export to. |
| Q5 | Which code editor? | **rinch-ce's `CodeEditor`** (*"There's a rinch companion project, rinch-ce we can use for a code editor."*), shipped in P1, the first phase with an admin editor, not a plain text box; section 6.3. |
| Q6 | Should stored themes refuse `.html` and `.xml` assets, and disk themes eventually too? | **Yes for stored themes now; disk themes later,** after a release that warns about them. |
| Q7 | Keep every published revision forever? | **Yes.** Content addressing makes them small (section 11.7), and the lineage needs them; drafts' unused blobs are collected. Revisit if a site's theme storage ever matters. |
| Q8 | Serve the admin from a separate origin as a follow-up? | **No.** *"Not sure why moving admins' serving address is part of this. Don't love that."* Removed from this design; the preview's sandbox needs no separate address (section 5.1). |
| Q9 | Should contract checks block a publish only when the edit breaks one, and only warn when the base already fails it? | **Yes.** It catches every regression without making an imperfect base uneditable. |
| Q10 | If a deploy adds a folder whose id equals a store-owned theme, which wins? | **The stored theme**, with a warning in the admin. A deploy never silently replaces live work. |
| Q11 | Should a deployment be able to stamp its build order? | **Yes, optional, in P1** (section 3.3, "The build stamp"). Without it, a deploy of exactly an earlier tree waits for a click. |
| Q12 | Can a deleted store-owned theme be purged for good? | **Not in this design.** Deleting hides it and keeps its history, so its forks' lineage stays readable (section 11.6). Add a purge with its own confirmation if storage ever matters. |

The owner also asked for ancestry and revision history as part of the model (section 11).

## 11. Revisions and lineage

In [`theme-editing-history.md`](theme-editing-history.md): the revision model, the records,
numbering under concurrent writers, reverting, how deploys and forks appear in the lineage, and
lineage across themes.
