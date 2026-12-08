# Theme editing: revisions, lineage and records

Companion to [`theme-editing.md`](theme-editing.md) (decisions, storage, safety, phases) and
[`theme-editing-surface.md`](theme-editing-surface.md) (admin, HTTP API, MCP, CLI). Section
numbers continue across the three files, and "section N" refers to any of them.

Owner requirement (2026-12-04): *"Themes shouldn't just be their own copies, they should have
ancestry. Should be easy to see that this is revision 36 of "big and bold" theme, and revert to
32."* So a revision is not only a stored copy: it has a number in its theme's own sequence, a
parent, an author and a source, and a fork remembers what it came from.

## 11. Revisions and lineage

### 11.1 The model

- **Every theme has one lineage:** a numbered chain of revisions, 1, 2, 3 … N. Each revision is
  a complete tree (section 2.1) plus its record: number, parent, source, author, token, time,
  message, the file base it sits on, and the files it changed against its parent.
- **The live revision is always one of them.** A file theme gets revision 1 at its first boot,
  from its files (section 3.3), so even a theme nobody ever edited has a history: one revision
  per deploy that changed it.
- **A revision is only created by an operation that makes it live** (a publish, a revert, a
  deploy, or a fork or import, whose r1 is its new theme's live revision), in the same guarded
  transaction that moves `live` (section 11.3). So within one theme the chain is linear: a revision's parent is
  the revision that was live when it was published, which is always the one numbered just
  before it. The parent is still stored, not inferred, so the record says what it means and a
  check can assert the invariant.
- **History is never rewritten.** No operation edits or deletes a revision. Reverting adds one.
- **A fork starts a new lineage** whose revision 1 records the theme and revision it came from:
  "big-and-bold r1, forked from letterpress r12". Lineage across themes is that pointer, followed
  up (ancestors) and down (forks of this theme).

Every revision has one **source**, shown in history as a badge:

| Source | Made by | Its tree |
| --- | --- | --- |
| `deploy` | the system, when a deploy brings a new file base (sections 3.3, 3.4) | the new files as shipped, or, for a customized theme, the live edits merged onto them |
| `admin` | a person publishing from the admin (session) | the published draft |
| `mcp` | a token over MCP | the published draft |
| `revert` | a person or a token reverting (section 11.4) | an earlier revision's content |
| `fork` | a person or a token duplicating a theme (section 3.7) | the source revision's tree |
| `import` | a zip import (P3) | the imported folder |

`admin` and `mcp` come from how the request authenticated (section 5.3): API tokens are accepted
only by the MCP endpoint, and the admin's own routes take only the session cookie
(`docs/mcp.md`). A revert or a fork records the channel the same way, in its author and token
fields.

### 11.2 Records

New, additive rhypedb types. The embedded store adds them at open; a remote rhypedb server needs
them added to its schema before the new build connects, as with `ApiToken`.

```text
type ThemeRevision {            # immutable once written
    key: String @unique         # "<theme_id>/<number>": a second guard on numbering (11.3)
    theme_id: String @indexed
    number: u64                 # 1, 2, 3 … per theme
    parent: u64                 # the revision live when this one was published; 0 for r1
    source: String @indexed     # deploy | admin | mcp | revert | fork | import
    tree: Json                  # { "<path>": { "sha256": "<hex>", "size": <bytes> } }
    tree_hash: String @indexed
    base_hash: String           # the file base it sits on; "" for a store-owned theme
    changes: Json               # { "added": [path], "modified": [path], "deleted": [path] } vs parent
    message: String
    created_at: DateTime @indexed
    author: User @on_delete(remove)   # absent for deploy revisions (the system)
    author_name: String         # kept as text, so history survives the user's deletion
    via_token: String           # the token's id and hint when made over MCP, else ""
    reverted_to: u64            # source revert: the revision reverted to; else 0
    revert_mode: String         # "exact" | "edits_only" (11.4); else ""
    deploy: Json                # source deploy: { base_hash, first_boot_at, merged: bool }; else null
    forked_from_theme: String @indexed   # r1 of a fork: the source theme id; else ""
    forked_from: Json           # r1 of a fork: { theme_id, name, number, tree_hash, ferropress_version }
    resolutions: Json           # the conflict resolutions in force: [{ path, choice: keep_ours |
                                # take_theirs, base, sha256 }], each kept while the tree still
                                # holds the version chosen (section 3.4, step 3); else null
}

type ThemeState {               # one per file theme (from its first boot) or store-owned theme
    theme_id: String @unique
    origin: String              # "files" | "store"
    name: String                # the display name, for lineage views after a deletion
    head: u64                   # the highest revision number allocated
    live: u64                   # the live revision's number
    newest_base: String         # the newest file base (section 3.3)
    newest_built_at: DateTime   # its build stamp, or the time of a person's choice; unset if none
    pending_rebase: Json        # null, or { from_base, onto } (section 3.4, step 4)
    runtime_failures: Json      # section 4.4
    failures_rev: u64           # bumped by every runtime_failures write, which is guarded on it
                                # (not on rev, so a failure report never fails a publish's guard)
    deleted_at: DateTime        # a deleted store-owned theme (11.6); else unset
    rev: u64                    # bumped by every write but a runtime_failures report; every
                                # such update is guarded on it
}

type ThemeDraft {               # at most one per theme (section 4.1); the first write creates
                                # the row, publish or discard deletes it, so its id names one draft
    theme_id: String @unique
    version: u64                # bumped by every write; 0 = opened, nothing written yet (below)
    from_revision: u64          # the live revision it started from
    from_base: String           # the file base it started from
    chosen_base: String         # an older base a person chose (section 3.4, step 5), else ""
    newest_at_choice: String    # the newest base when it was chosen; publish is guarded on it
    revert: Json                # null, or { to, mode } when the draft holds a revert to resolve
    tree: Json
    conflicts: Json             # paths still to resolve, each with base, ours and theirs
    resolutions: Json           # the conflicts resolved here, as on ThemeRevision; publish
                                # records the ones the tree still holds
}

type ThemeBase {                # a file base this site has seen
    tree_hash: String @unique
    theme_id: String @indexed
    tree: Json
    first_seen: DateTime
    newest_since: DateTime      # when it last became newest; orders "earlier" in section 3.4
    built_at: DateTime          # the deploy's build stamp, if it passed one (section 3.3, Q11)
}

type ThemeObject {              # one per stored file body (section 11.8)
    sha256: String @unique
    refs: u64
    deleting: Bool
}

type ThemeActivation {          # a theme id's activation token (section 11.6)
    theme_id: String @unique
    n: u64
}

type ThemeChange {              # the audit trail (section 5.4)
    theme_id: String @indexed
    at: DateTime @indexed
    action: String              # write | delete | reset | discard | publish | revert | fork | …
    paths: Json
    revision: u64               # the revision it produced; for a draft write, set once, by the
                                # publish transaction that turned the draft into a revision
    draft: u64 @indexed         # a draft change: the ThemeDraft row's id, so a publish ties
                                # only its own draft's rows, never a discarded draft's; else 0
    author: User @on_delete(remove)
    author_name: String
    via_token: String
}
```

A first write takes two transactions, because its audit row must name the draft row's id and a
transaction cannot read back the id of a row it is still creating. The first **opens** the row at
version 0, with the live revision's tree and nothing written; the second writes to it, guarded on
version 0 and on `from_revision`. An opened row is no draft: every read and write treats it as
absent. If the second transaction never lands, the row stays opened, and the next first write
takes it over, first bringing it up to the live revision if live has moved. It can hold no audit
rows (a row is only written with a write that takes the row past version 0), so taking it over
never ties one draft's rows to another. A write that cannot apply to the live tree is refused
before a row is opened for it.

The draft is its own row so that typing in the editor does not touch `ThemeState`: the regen loop
rebuilds a live theme only when `ThemeState` changes, so a draft write costs no instance a
rebuild.

`changes` is computed once, at publish, from the parent's tree and the new tree, so the
timeline lists what each revision changed without loading two trees per row.

### 11.3 Numbering under concurrent writers

Two admins, an admin and an agent, or two server instances booting the same deploy can all try
to publish at once. Numbers must stay dense (no gaps, no duplicates) and the parent must be the
revision that was really live. Every operation that creates a revision runs as one rhypedb
transaction (the guarded `transaction` verb P0 adds, section 2.2):

1. Read `ThemeState` (its `rev`, `head` and `live`), and the draft's `version` when publishing
   a draft.
2. Build the revision with `number = head + 1` and `parent = live`, and `key =
   "<theme_id>/<head + 1>"`.
3. Commit, in one transaction guarded on `ThemeState.rev` (and the draft's `version`): create the
   revision, set `head` and `live` to the new number, bump `rev`, delete the draft if one was
   published, and adjust the blob reference counts.

The loser of a race fails the guard and gets `conflict`. The automatic deploy rebase re-reads
and retries (another instance has usually already done the work, which it then finds). A
person's or an agent's publish is refused, because `live` moved under their draft: they bring
the draft up to date (`rebase_theme`) and publish again (section 4.1). Since the number is
allocated inside the committing transaction, a failed attempt leaves no gap. The unique `key` is
a second guard: a code path that forgot the `rev` guard still could not create two revision 37s.

A **new theme's** first revision is created in the same transaction as its `ThemeState`, whose
`theme_id` is unique, so two instances booting together cannot both create revision 1.

### 11.4 Reverting

Reverting to revision *r* publishes a **new** revision whose content is *r*'s. From revision 36,
"revert to 32" makes revision 37, with `parent` 36, `source` revert, `reverted_to` 32, and the
message "Reverted to r32" unless the caller gives one. Revisions 33 to 36 stay in history, and
reverting to 36 later works the same way.

The content question is the files. Say a deploy brought new files from git after r32 (as a
`deploy` revision, or as a person's publish that resolved its conflicts, or a person's choice of
other files, section 3.4, step 5). Then r32 sits on a different file base from the newest, its
tree holds the other base's versions of those files, and the next boot of the newest image
would rebase it. So the test is the bases, not the sources of the revisions in between:

- ***r*'s base is the newest base** (the usual case: undo some edits): the new revision's tree
  equals *r*'s exactly, on the same base. `revert_mode` is `exact`.
- ***r*'s base is not the newest base:** the caller must choose, and the admin asks.
  - **Keep the newer files** (`edits_only`, the default the admin offers): *r*'s own edits are
    re-applied on top of the newest files, by rebasing *r*'s tree from *r*'s base onto the newest
    base with the file-level rule of section 3.4, directly, however many deploys lie between. So
    every file *r* had not changed from its base takes the newest files' version, every file *r*
    had changed keeps *r*'s version where the newest files did not change it, and a file *r* had
    changed that the newest files also changed is a conflict. Edits made after *r* are gone,
    which is the point of the revert. With conflicts, the result goes into the draft (with
    `revert: {to, mode}`) to resolve, and its publish records the revert. Such a conflict stands
    until a person resolves it, through any later rebase of the draft (section 3.4, step 4). No "older version"
    hold applies: every file not taken from *r* comes from the newest base.
  - **Exactly r32** (`exact`): the tree equals *r*'s, on *r*'s older base. Publishing it makes
    that base the newest again, in the same guarded transaction, as publishing a person's choice
    of older files does (section 3.4, step 5). The newer image's instances then see their files as
    "a different version than the newest" and change nothing on their own, so the revert holds;
    the admin offers "rebase onto these files" on them, as for any older image. If a rebase onto
    another base was pending (section 3.4, step 4), the same transaction clears it: that base is
    no longer the newest, so there is nothing to retry, and its instances are "older files" like
    the rest. Without this, the retry after the revert could publish a `deploy` revision on the
    other base and undo the revert at once.
  - Either way, a revert that ends on the newest base (`edits_only`, or `exact` once it has made
    *r*'s base newest) leaves no rebase pending, as any publish on the newest base does.
- Every revert runs the validation gate (section 4.2) again, because Ferropress itself may have
  changed since *r* was published. A revert that fails the gate is refused with the problems,
  and the person can bring *r* into the draft (`revert_theme` with `into_draft: true`) to fix it.

**With a draft open.** A direct revert publishes like any publish and leaves the draft alone;
the draft's `from_revision` is then stale, so its own publish waits for `rebase_theme` (section
4.1), as after any other publish. A revert `into_draft` requires that no draft exists: otherwise it is refused
with `conflict`, naming the draft's version, rather than mixing a revert into someone's work in
progress; discard or publish the draft first.

The MCP tool takes `mode` and refuses with `invalid_input`, naming *r*'s base, the newest base
and the revisions that moved it, if the bases differ and `mode` is absent. It never guesses.

### 11.5 How each event appears in the lineage

| Event | Revision? | Record |
| --- | --- | --- |
| A file theme's first boot | r1, `deploy` | the files as shipped; `deploy.merged` false |
| A deploy changes an unedited theme (live tree equals its base) | yes, `deploy` | the new files exactly; goes live like today (section 3.4) |
| A deploy changes an edited theme, no conflicts | yes, `deploy` | the edits merged onto the new files; `deploy.merged` true |
| A deploy conflicts with live edits | **not yet** | the timeline shows a "pending deploy" marker with its conflicts; the publish that resolves it is an `admin` or `mcp` revision on the new base |
| An older image restarts, or a git revert brings back an earlier tree | no | nothing shared changes (section 3.3); its instances report "older files" |
| A person chooses older files (section 3.4, step 5) | yes, `admin`/`mcp` | sits on the chosen base, which becomes newest |
| Publish of a draft | yes, `admin`/`mcp` | the draft |
| Revert | yes, `revert` | section 11.4 |
| Fork | r1 of the new theme, `fork` | `forked_from` = the source theme, revision and tree hash |
| Reset of files to the base | no | it only changes the draft; the publish that follows is the revision |

A rollback in the old sense ("serve the previous revision again") is a revert to the parent. The
runtime fallback (section 4.4) serves the parent for a failing request without creating a
revision, because nobody decided anything.

### 11.6 Lineage across themes

- **Ancestors** follow `forked_from` from the theme's revision 1 to the theme and revision it
  came from, then on from that theme's revision 1, to the root: a file theme, or the built-in
  `letterpress` (recorded with the Ferropress version it came from, since the built-in has no
  revisions of its own).
- **Descendants** are the themes whose revision 1 has `forked_from_theme` equal to this theme,
  each with the revision it forked at, found by that index.
- **A deleted store-owned theme** keeps its `ThemeState` (with `deleted_at`) and its revisions, so
  the lineage of its forks stays readable and a delete can be undone. Its id stays reserved: a
  new fork or import cannot take it, and a folder with that id is skipped with a warning, as for
  a live store-owned theme (section 3.7). Its blobs stay referenced. Permanent deletion is
  not part of this design (Q12). The site can never name a deleted theme. Each theme id has
  an activation token (a `ThemeActivation` row: the id, unique, and a count). A delete reads
  the token, then refuses the active theme; a settings save that makes a theme active reads
  its token, then refuses a deleted one. Each commits with the token bumped, guarded on the
  count it read (or creates it, which only one writer can), so of a delete and a save of the
  same theme racing, the second loses. A delete writes nothing to `appearance.theme`, and
  loses to no save of another theme; the token covers a theme with no `ThemeState` too.
- **Diff across themes:** `diff_theme` accepts `<theme>@<number>` on either side, so a fork can be
  compared with the revision it came from, or with that theme's live revision today.

### 11.7 What history costs

Every revision is kept (Q7). A revision row holds its tree as JSON (a path, a hash and a size
per file: about 100 bytes a file) and its change lists. File bodies are content-addressed blobs
shared by every revision that has them, so a revision that changes one stylesheet costs one
blob. A theme of 200 files with 1,000 revisions is about 20 MB of rows at worst; trees could be
stored as deltas against their parent if that ever matters, without changing the model.

### 11.8 Blobs and their references

Bytes are content-addressed, so a new file can name a blob an old draft left behind, and a naive
"delete unreferenced blobs" sweep could delete it in the instant between the check and the new
reference. To make that impossible, each blob has a `ThemeObject`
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
  live can lack bytes. A `deploy` revision of an unedited theme is not validated, so its
  instance follows the writer rule in order: it commits the base record and the revision with
  their reference counts, then writes the bytes, and only then reports the revision loaded. Until
  the bytes are there, instances that need them (those whose folder differs) keep serving the
  previous live revision, as for any revision that does not load (section 2.5), and the next
  boot on that base repairs them. No sweep can take a blob in between, because its count was
  raised in the commit.
