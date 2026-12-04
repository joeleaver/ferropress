# OFSCP publishing: compose on OFSCP, publish on the blog

Status: **design, decision-ready** (2026-12-03). Nothing here is built yet.

Owner directive (2026-12-03): *"I want to be able to compose on OFSCP and have the blog publish my
articles."*

This doc decides how a Ferropress site learns about `article` messages its owner writes on OFSCP,
how it turns them into posts, how it keeps them in step with edits and deletes, and how it refuses
everything else. Every protocol claim cites the OFSCP spec (`/home/joe/dev/ofscp/docs/ofscp_spec.md`,
v0.1) by section, or the OFSCP oracle session's answer (quoted in [Appendix A](#appendix-a-oracle-answers)).
Spec sections are written **§N**; this doc's own sections are written "section N".

## Summary of decisions

| Question | Recommendation |
| --- | --- |
| Ingest | **WebSocket subscription with a persisted `since` cursor** (§7.1 *Resuming*) for live changes, **REST history** (§7.2) for first sync and truncation backfill, and a **periodic reconciliation sweep** as the correctness backstop. OFSCP has no usable push feed: no provider-to-provider push (§8.4), and §10's notification endpoints carry no edits or deletes. |
| Identity | A **dedicated reader account** with its own **Ed25519 device key** held by the blog (§4.3), never the owner's account. The owner's account is only **pinned** (canonical actor, §2.2) and proves consent with a **verification post**. Public channels also work with **no identity at all** (anonymous REST, §4.5), at poll latency. |
| Trust | Accept only `type: "article"` messages whose `author` equals the pinned actor, in the pinned `(provider, group, channel)`, and only channels on the author's **home provider**: messages carry no author signature, so the channel's host could otherwise forge `author` (§4.5). |
| Mapping | Markdown → block tree via a new generic `ferropress-markdown` crate; `title`/first-H1 → title; `summary` → excerpt; `cover` → featured image; attachments copied into Ferropress media, deduplicated by Ferropress's own SHA-256; edits → post update + revision; tombstone → post to trash. |
| Publish | Per binding: new articles **publish immediately** (default) or land as **drafts**. No extra "publish to blog" step by default. |
| Direction | One-way ingest first. Later: a "follow on OFSCP" affordance (§7.6) and OFSCP replies shown as a read-only discussion. The blog does **not** become an OFSCP provider. |
| Code | Core gets a protocol-neutral `syndication` service and port; a new `ferropress-ofscp` adapter crate holds all OFSCP I/O, on `ofscp-core` pinned by git rev. |

---

## 1. Ingest model

### 1.1 What OFSCP offers

- **WebSocket** (§7.1): after a signed `authenticate` handshake, a client `subscribe`s to channels and
  receives `message.created`, `message.updated` and `message.deleted`. Each timeline event
  **SHOULD** carry an opaque `cursor`, in the same space as REST history (§7.1 *Resuming after a
  disconnect*).
- **Resume** (§7.1): `subscribe` takes `since: { <channelId>: <cursor> }`; the provider **MUST** replay
  every timeline event after it before live events. Every edit and delete takes a **new timeline
  position of its own** (§7.1 *Positions*), so a resume replays every edit and delete made after the
  cursor, including those to articles created long before it. Replay sends each message's
  **current** state (an edited message replays edited; a deleted one replays as a tombstone
  followed by `message.deleted`). A cursor taken from a `message.updated`/`message.deleted` event is
  also valid for REST history, which pages past positions that hold no message.
- **Truncation** (§7.1 *Truncation*): a provider **MAY** limit replay. When it will not replay the
  whole gap (or cannot place the cursor), the `subscribed` ack **MUST** list the channel in
  `truncated`, and for that channel it replays **none** of the gap, only live events. When nothing
  was truncated `truncated` is omitted, so an absent field means a full replay. A client that sees
  a channel in `truncated` **MUST NOT** store a live event's cursor as its resume point until it has
  backfilled the gap.
- **REST history** (§7.2): `GET /api/groups/{g}/channels/{c}/messages` with `cursor`, `direction`
  (`forward`/`backward`) and `limit` ≤ 100. Items are messages only, tombstones included, in timeline
  order. Public-tier channels are readable **unsigned**, as an anonymous viewer (§4.5 *Anonymous
  viewers*, §11).
- **Delivery** is at-least-once, ordered per channel by cursor; clients de-duplicate by message `id`
  (§7.1 *Delivery, ordering & limits*).
- **No usable server push.** There is no provider-to-provider feed push (§8.4). §10's notification
  endpoints deliver only `{id, channel}`, have no edit or delete events, and do not define which
  channels trigger them (oracle, Q1). Web Push (§10.3) notifies a user agent. None of these is a
  content feed for a server.
- **Spec status.** The two bullets above are the spec as merged in lost-conn/ofscp#60 (ofscp main
  `375c663`, 2026-12-03; our S1–S3, oracle Q101–Q103). Before it, `truncated` was only RECOMMENDED
  and not in `ws/subscribed.json`, and edits were not guaranteed their own positions (oracle, Q1).
  The spec is still "Draft v0.1" and its `protocolVersion` was not bumped, so a client **cannot
  tell** from discovery (§3.1) whether a provider implements the fix. There is no minimum replay
  window. See section 1.2 for how the design copes.

### 1.2 The decision

Three cooperating mechanisms, each needed for correctness:

1. **Live: WebSocket + resume.** The ingest worker keeps one connection per bound provider,
   subscribes to the bound channel with `since` = the last applied cursor, and applies events in
   order. This is the only mechanism that sees **edits to old articles** incrementally: REST history
   is in creation order and has no "changed since" query (§7.2), so a poller cannot find an edit
   without re-reading everything.
2. **Backfill: REST history.** Used at first bind (walk `forward` from the start), and whenever
   `subscribed` lists the channel in `truncated`. A truncated channel gets **no** replay, and
   history lists messages only at their creation positions, so the backfill has two parts. When
   the truncation ack arrives, the worker first snapshots the ids of every message this binding
   has a record for (linked, or recorded as `failed`, section 1.3); live events applied later do
   not enter the snapshot.
   - **New articles in the gap:** a `forward` walk from the stored cursor, or, when the provider
     could not place it, a `backward` walk from the newest item that stops only at an item **in
     the snapshot** (an article that arrived live during the backfill does not stop it). If no
     snapshot item is met, the walk reads to the start of the channel.
   - **Edits and deletes in the gap:** a re-read of every message in the snapshot with the
     single-message `GET …/messages/{messageId}` (§7.2 *A single message*). A `200` is applied
     like any incoming version (a tombstone as a delete). A `404` is **never** applied as a delete
     here, because it is ambiguous: §7.2 gives it for a reaped message, but also for a channel the
     reader can no longer see, and a provider that predates the route answers it for everything.
     After the pass, if any re-read was `404`, the worker reads one history page: a `404` puts the
     binding in `access_lost` (section 1.3) and changes nothing; otherwise it schedules the full
     sweep (item 3), whose complete-walk rule is the only thing that treats a message as reaped.
     Against a provider without the route the sweep thus does the re-reads' job.
   - **Resume point:** live events arriving meanwhile are applied as usual, but per §7.1 their
     cursors are **not** stored as the resume point until both parts have finished. Then the
     resume point is the cursor of the last live event of the channel processed (applied or
     ignored as not an article by the pinned author: every event moves the cursor), if one was; otherwise it is
     taken with the `prevCursor` method below. Either is safe once the gap is covered.
   A provider that predates lost-conn/ofscp#60 may truncate without saying so, and discovery does
   not reveal which providers do (section 1.1), so each provider entry carries a
   `trusts_truncation_signal` setting, **off by default**: while it is off, a reconnect after an
   outage longer than a configured window (default 1 hour) also runs the full sweep (item 3). The
   scheduled sweep stays either way, for reaped tombstones and as a backstop. Pages are applied in order. A finished forward walk has no
   cursor past its last item (§7.2: `nextCursor` is present only when more items exist, and
   `prevCursor` marks a page's *first* item), so the resume point is taken afterwards: read
   `backward` pages from the newest item, applying each (idempotently), until a page reaches an item
   the walk before it already saw (the forward walk, or the truncation backfill), so nothing posted meanwhile is skipped; then store the first
   page's `prevCursor`, which marks the newest item; that cursor is valid as `since` because the cursor
   spaces are shared (§7.2). An empty channel has no cursor yet and is read from the start next
   time. (S7 in section 5.2 asks for a simpler way.)
3. **Reconciliation sweep.** A scheduled job (the `Scheduler` port; default every 6 hours, plus
   on demand) walks the channel's **whole** history `backward`. It ingests every `article` by the
   pinned author it finds, **linked or not** (so an article skipped by an unsignalled truncation is
   still picked up), and compares every linked article's `editedAt`/`deletedAt` and content hash
   with what the blog holds (an unlinked tombstone is ignored, as in section 1.3). It repairs anything missed (a provider that omitted a cursor, a silent
   truncation, a bug, a reaped tombstone that the blog never saw deleted). A linked article that is
   **absent** from a **complete** walk was reaped (§7.1: providers **MAY** reap tombstones) and is
   treated as deleted. A walk that ends in an error, or in a `404` (the channel became unreadable,
   §11.3), is **not** complete: it changes nothing and, for a `404`, puts the binding in
   `access_lost` (below).
4. **Verification triggers a full backfill.** While a binding is `unverified` the worker only looks
   for the verification message (section 2.2) and ingests nothing. When it is verified, the worker
   runs a full backfill from the start of the channel (item 2), so articles posted before the
   verification are imported.

**Public channels without a key** run mode 2+3 only: the sweep doubles as the poller (a forward
walk from the saved cursor every N minutes for new articles, the full sweep for edits/deletes). This
needs no identity and no secrets, so it is the first phase to ship (section 7).

### 1.3 Failure and catch-up semantics

- **Exactly-once effect from at-least-once delivery.** Applying an event is an idempotent upsert
  keyed by `(binding, provider authority, message id)`. A tombstone (`deletedAt` set) always wins
  and is terminal: a tombstone cannot be edited (§7.1). Otherwise an incoming version is applied only
  if its `editedAt` (or `createdAt` when never edited) is ≥ the stored source version **and** its
  content hash differs; else it is a no-op. OFSCP has no revision number, only the latest `editedAt`
  (oracle, Q5), so `editedAt` is the ordering token. It is not enough on its own: §2.5 allows
  one-second timestamps, so two edits within a second share an `editedAt`. Ordering therefore comes
  from **serialisation**: the sweep and backfill run inside the binding's single worker (the lease
  holder, below). Before each REST read (a history page, or a single-message re-read) is fetched,
  already-queued live events are applied; then live-event application is paused while that read
  is fetched and applied, so any edit made after
  the read arrives later as an event and is applied after it. Cursors are opaque (§7.2) and cannot
  be compared, so one transient remains: an event for an older same-second edit that arrives while
  the page is being fetched is applied after it and briefly rolls the post back; the newer edit's
  event follows it in channel order (§7.1) and restores the post. The cost is one extra revision,
  never a stale end state.
  Duplicates and replays are therefore harmless.
- **Deletes are matched through the link.** A `message.deleted` event carries only group, channel,
  message id, cursor and `deletedAt` (§7.1), with no author or type, so it acts only on a message
  already linked in this binding's channel. A tombstone for a message never linked (a replayed
  `message.created` that is already deleted) is ignored; it never creates a trashed post.
- **Cursor advances only after the effect is durable.** The post write and the binding's cursor
  update commit in **one rhypedb transaction**. A crash between them replays the event, which is a
  no-op by the rule above. A cursor is never advanced past an event that failed.
- **Event without a cursor** (it is only SHOULD, §7.1): apply it, do not move the cursor, and request
  a sweep soon. Correlated copies of our own commands never arise: the blog sends no timeline
  commands.
- **A failing event** (an attachment fetch that times out, a body over the size limit): the worker
  stops applying events (it unsubscribes, keeping the last applied cursor) and retries the article
  with backoff, then resubscribes with `since` that cursor; after N attempts (default 5) the article is
  recorded as `failed` (visible in admin and MCP), which is itself a durable outcome, so the cursor
  moves past it and one bad article cannot wedge the channel. The sweep retries failed articles.
- **Connection loss**: reconnect with exponential backoff and jitter, resubscribe with `since`.
  Close codes (§7.1 *Close codes*): `4003` = the key was revoked → binding goes to `revoked`, no
  reconnect, admin is alerted; `4001` = authentication failed or key unconfirmed → backoff and
  retry (the spec says the key was not revoked); `1013` with `retryAfter` → wait that long; `1001`,
  `1000` → reconnect.
- **Losing access**: an unsolicited `unsubscribed` with `reason: "access_revoked"` (§7.1 *Losing
  access*), a `not_found` error on subscribe, or a `404` from history (§11.3: hidden channels answer
  as missing, including to an anonymous reader after the owner adds a `view` permission) puts the
  binding in `access_lost`. Existing posts are **kept as they are**: losing read access is not a
  delete.
- **Single writer**: exactly one ingest worker per binding across server instances, held by a lease
  record in rhypedb (renewed on heartbeat, taken over after expiry).

## 2. Identity binding

### 2.1 What is bound

A **binding** (`SyndicationBinding` entity) pins, all in canonical form (§2.2):

- the channel's provider **authority**, `groupId` and `channelId`;
- the **author actor** (`handle@domain`) whose articles the blog publishes. The channel's provider
  authority **must equal the author's home domain** (section 6, item 2 explains why);
- the transport: `anonymous` (REST only, public channels) or `keyed` (a reader identity, below);
- publishing settings (section 3) and sync state (cursor, lease, status, last error).

### 2.2 Proving the author consents

Without a check, any site admin could pin someone else's public channel and author and present
their articles as the blog's own. The binding stays `unverified` (nothing publishes) until the
**pinned author posts a verification message** in the bound channel: the admin UI (and MCP) issues a
random token, the author posts a message of any type they may post there (a `memo`, an `article`,
or a reply; a channel may refuse memos, `post:memo`, §5.2.1) containing `ferropress-verify:<token>`,
the worker sees a message whose `author` is the pinned actor carrying the token, and marks the
binding `verified`. The provider sets `author` from the authenticated signer (§4.5, §7.1), and
because the channel lives on the **author's home provider** (section 2.1), the only party that could
fake it is the provider that already controls the author's account. So the message proves control
of the account and consent for this site. The author may delete it afterwards; verification is
recorded, not re-checked. A message that carries the token is never imported as a post, even if
it is an article.

### 2.3 The reader identity (keyed transport)

The WebSocket needs an authenticated actor (§7.1 *Authentication*: the first command **MUST** be a
signed `authenticate`). Options:

| Option | Blast radius if the blog server is compromised | Verdict |
| --- | --- | --- |
| A device key on the **owner's** account (§4.3) | The attacker *is* the owner across the whole federation: post, DM, delete, and revoke the owner's other keys (§4.7). | **Rejected.** |
| A **dedicated reader account** (e.g. `myblog-reader@provider`), for a non-public channel joined to the group with a custom role that holds no `post` grant (§5.2 `roles`, §5.2.1; oracle, Q2) | Read access to what that account can read; it cannot post in that group. Its key still has full power over the reader account itself. | **Recommended.** |
| A scoped/read-only key on the owner's account | Would be ideal, but OFSCP v0.1 has no scoped keys (§4.2: the only scoped credential is the bootstrap token). | Upstream proposal (section 5.2, issue S5). |

Enrolment of the reader account's key:

1. Ferropress generates an Ed25519 keypair (§4.3.1, §4.3.3) in the server; the private key never
   leaves it.
2. It obtains a **bootstrap token** (§4.2) by logging in as the reader account (`POST
   /api/auth/login`, §4.1.2) with the password the admin types into the enrolment form (or passes to
   the MCP tool). The password is used for that one request and never stored or logged.
3. It registers the public key (`POST /api/auth/device-keys`, bearer bootstrap token, §4.3.1), with
   `device_name` = `"Ferropress: <site origin>"`, and stores the returned `key_id`.
4. If the channel is not readable by non-members (a `group`- or `private`-tier group or channel,
   or a channel with a `view` permission, §11.3), the reader account must be a member, as §8.5
   *Remote subscribe flow* step 1 requires: the owner invites it (§5.6) or approves its join
   (§5.7), assigns it the no-`post` role (§5.7), and, where the channel has a `view` list, adds that
   role to it (§5.2.1). Setup checks read access with one signed history read and says which step is
   missing.
5. Every later request is signed per §4.4; the WebSocket signs the challenge per §7.1.

If upstream adds **device pairing** (issue S4 in section 5.2: an existing signed client mints a bootstrap
token for its own handle), step 2 becomes "paste a pairing token" and Ferropress never sees a
password. That is the preferred end state.

### 2.4 Where the key lives

`SecretStore` today is read-only (`ferropress-core/src/ports.rs`), but enrolment must **write** a
private key at runtime, from the admin or MCP. Add a `SecretWriter` port (`put`, `delete`) beside
it. Baseline adapter: secrets sealed with XChaCha20-Poly1305 under a key-encryption key read from the
environment (`FERROPRESS_SECRET_KEK`), stored as opaque records; the DB holds only a `SecretRef`.
Without a KEK configured, keyed enrolment is refused with a clear error (anonymous bindings still
work). A host with a real vault implements the same port.

### 2.5 Revocation

- **From Ferropress** ("disconnect"): sign `DELETE /api/auth/device-keys/{keyId}` with the key itself
  (§4.7, §4.7.2), then delete the local private key (§4.7.2 **MUST**). Posts already published stay.
- **From OFSCP**: the §4.7 endpoints act only on the caller's own keys, so the key is revoked by
  whoever signs in as the **reader account** and revokes it (§4.7), or by a password reset of that
  account, which **MUST** revoke all its keys (§4.1.3). Either way the provider closes our socket
  with `4003` (§4.7.1) and REST requests answer `401` once the key is gone (§4.5 step 6). Over REST a
  revoked key is indistinguishable from a bad signature or clock skew (oracle, Q2; issue S6), so a
  REST `401` makes the worker check its clock and retry with backoff, and after repeated `401`s it
  checks `GET /.well-known/ofscp/users/{handle}/keys` (§4.6): if our `key_id` is absent, the key was
  revoked. The binding moves to `revoked`; the admin dashboard and the MCP status tool show it; nothing retries with that
  key. Re-enrolment generates a new key.
- **Key rotation**: enrol a new key, switch, revoke the old one. No overlap problem: each request is
  signed with exactly one key.

## 3. Mapping an article onto a post

The article object is defined in §5.3 (*Article*, *Article fields*, *Content formats*, *Inline
attachments*); attachments in §5.8.

### 3.1 Fields

| OFSCP (§5.3) | Ferropress `Post` | Rule |
| --- | --- | --- |
| `id` (+ binding) | `SyndicationLink` row → post | The identity of the link. Ids are unique only per provider (§7.1 *Delivery*), so the key is `(binding, provider authority, message id)`, the same key as section 1.3. Two bindings on one channel are refused at creation, so one message never yields two posts. |
| `title` | `title` | Plain text, never interpreted (§5.3). |
| no `title`, body's **first block** is a level-1 heading (Markdown ATX or Setext; `<h1>` in `text/html`) | `title` = that heading's text; the heading block is **dropped** from the block tree | §5.3 says the title comes from that heading and a renderer **MAY** hide it; the theme shows `title`, so keeping it would print it twice. |
| no title at all | `title` = "Untitled" + date; flagged in admin | See open question Q4. |
| `summary` | `excerpt` | Absent → the existing excerpt derivation from plaintext. |
| `content` (`text/markdown`) | `block_tree` | Section 3.2. |
| `content` (`text/plain`) | `block_tree` of paragraphs split on blank lines | Bare URLs become links (§5.3 permits). |
| `content` (`text/html`) | sanitised with the §5.3 allow-list, then mapped like Markdown's HTML-free AST | OPTIONAL in the spec; supported so a valid article is never refused. |
| `cover` | `featured_media` | The attachment it names, after section 3.3. Absent → no featured image (we do **not** apply the §5.3 "first image" fallback automatically; the binding has a setting for it). |
| `tags` (`["#intro"]`) | `terms` in the `post_tag` taxonomy | Strip the leading `#`, slugify, create missing terms. Per-binding switch. |
| — (OFSCP has no categories) | `terms` in `category` | The binding's **default category**. |
| `author` | `author` = the binding's mapped Ferropress user | Set at bind time. |
| `createdAt` | `published_at` (first publish) | Keeps the OFSCP date, so the archive is chronological. |
| `editedAt` | `updated_at`; stored as the link's source version | Drives the idempotency rule of section 1.3. |
| `mentions` | not mapped | `@handle@domain` stays as text; there is no web profile URL in v0.1. |
| `reference` (reply) | — | Replies are not articles and are never ingested as posts. |

### 3.2 Markdown → block tree

> **Update (2026-12-03):** the separate `ferropress-markdown` crate this section planned was
> built for MCP and then dropped. MCP now reads and writes Markdown through
> `ferropress-editor-bridge`'s `markdown` feature (rinch-editor-core's Markdown I/O, the admin
> editor's own dialect), which is **strict**: it refuses raw HTML, tables and the rest rather than
> keep them as text. OFSCP ingestion must follow §5.3 (raw HTML as literal text, attachments,
> remote images) below, so this unit decides whether that is a lenient mode on the same reader or
> its own pass; the mentions of `ferropress-markdown` in this document mean that converter.

A Markdown converter (CommonMark with the GFM table, strikethrough and autolink extensions that
§5.3 permits) converts Markdown into `BlockTree`. It is generic: the MCP tools and imports share it.

- **Raw HTML** (blocks and inline) becomes **literal text**: §5.3 says renderers **MUST NOT**
  interpret it.
- **Links** are active only for `http`, `https`, `mailto` (and `attachment:`, below); any other
  scheme or a relative reference becomes plain text (§5.3).
- **`![caption](attachment:<id>)`** → `Image { media, alt }` for an image attachment; for audio and
  video, a media block (below); for anything else, a file link. **`[text](attachment:<id>)`** → a
  link to the media's URL. An id not in the message's `attachments` renders as its caption/text
  only (§5.3 *Inline attachments*).
- **Remote images** `![alt](https://…)`: §5.3 says clients **SHOULD NOT** load them automatically
  (it tells the host who read the message). The blog renders them as links by default; a binding
  setting re-hosts them (fetched under section 6's outbound rules, then deduplicated like attachments).
- **Attachments the body does not reference**, other than the cover, are appended after the body in
  `attachments` order (§5.3).

**Block model gaps** (prerequisite unit P0): today's `BlockKind` has no table, no thematic break,
no audio/video and no file block, and `Image` has no caption. A faithful mapping needs `Table`,
`Separator`, `Media { media, kind: audio|video }`, `File { media, label }` and an optional
`caption` on `Image`, added to core, the renderer, the editor bridge and the admin editor together.
Mapping them to `Custom` blocks or dropping them would be a shortcut.

**Stable block uids across edits.** Block uids must stay stable (`block.rs`). On an edit, the new
tree is aligned with the old one (longest common subsequence over `(kind, content hash)`); matched
blocks keep their uid, new ones get a fresh UUIDv7.

### 3.3 Attachments → media

- Fetch each attachment's `url` **unsigned** (§5.8 *Serving attachments*: clients **MUST NOT** sign
  attachment GETs), under the outbound rules of section 6.
- Compute Ferropress's own SHA-256 of the bytes. If the attachment carries `hash` (`sha-256:…`,
  §5.8), it **must match** or the attachment is rejected; a `hash` with an algorithm other than
  `sha-256` is ignored (we still compute our own) and logged (§5.8: clients **SHOULD** verify `hash`;
  attachments are untrusted).
- **Dedup**: add `content_sha256` (indexed) to `Media`. An identical file reuses the existing media
  row. A `SyndicationAsset` link `(provider, attachment id) → media` avoids re-fetching on every edit.
- Sniff the real type; store only image/audio/video/document types the media library already
  accepts. Never serve a fetched file as an active document (§5.8 last paragraph); the existing
  media route's headers apply.
- `width`/`height` from OFSCP are hints only (§5.8 *Dimensions*); Ferropress measures images itself.
- **Copy, don't hotlink.** Attachment URLs are capability URLs that stop working when the message is
  deleted or edited to drop them (§5.8 *Revocation*), and short-lived URLs expire (`expiresAt`). A
  `403`/`404`/`410` or a passed `expiresAt` before we copied it → re-read the message with the single-message `GET …/messages/{messageId}`
  (§7.2 *A single message*, merged in lost-conn/ofscp#60; it mints a fresh `url` and `expiresAt`
  each time; against a provider that predates it and answers `404`/`405`, the worker walks
  history to find the message, or uses a `message.updated` that arrived meanwhile), then retry.
- Unreferenced media (an edit dropped an attachment) is **not** deleted automatically; the media
  library's usage view shows it as unused.

### 3.4 Edits (§7.1 *Editing & deleting messages*)

An edit replaces any of `content`, `attachments`, `tags`, `mentions`, `title`, `summary`, `cover`
(`null` removes an article field); `type` and `reference` never change; a successful edit sets
`editedAt`. On `message.updated`, the blog re-maps the **full** message (events carry the full
`Message`, §7.1) and updates the post through the same post service the admin uses, which writes a
revision (author: the binding's user, note: "OFSCP edit"). The slug does not change (section 3.7).

**Who owns the content.** A linked post's synced fields (title, body, excerpt, featured image,
tags) are **read-only in the admin and MCP** while linked: OFSCP is their source of truth, and a
local edit would be overwritten by the next OFSCP edit. Ferropress-only fields (slug, categories,
SEO, status, template) stay editable. **Detach** (admin and MCP) cuts the link, after which the post
is an ordinary Ferropress post and OFSCP edits no longer reach it.

### 3.5 Deletes

A tombstone (`message.deleted`, or a replayed message with `deletedAt`; §7.1: content cleared, id
kept) or a reaped article found by the sweep moves the post to **trash** (`deleted_at`), which the
admin can restore. The binding can instead be set to **unpublish to draft**. A delete by a group
moderator (§7.1 allows it) is treated the same: the article is gone from its source.

### 3.6 Draft vs publish

OFSCP has no draft state: posting to a channel publishes to everyone who can read it (§5.3, §7.1).
So:

- Per binding, `on_new_article`: **`publish`** (default; the directive is "have the blog publish my
  articles") or **`draft`** (lands as a draft for a final look in the admin).
- No separate "publish to blog" step by default. An owner who wants a private staging area binds a
  **private-tier channel** (§11) in `draft` mode, or uses `draft` mode on the public one.
- Edits to a published article update the published post; edits to a draft update the draft.
  Unpublishing on the blog does not touch OFSCP.

### 3.7 Slugs

Generated once from the title at first ingest by the existing unique-slug service, then **frozen**:
an OFSCP retitle does not change the URL (WordPress semantics; links don't break). An admin slug
change goes through the existing redirects machinery.

## 4. Direction

- **The OFSCP channel is already followable.** Readers on any provider follow the owner's channel
  (§7.6) and read it live from its provider (§8.4). The blog does not need to be a provider for
  that; it should **advertise** it: a theme hook that renders a "Follow on OFSCP" link with the
  channel's object URI (§2.2), and `<link rel="alternate">` to it.
- **The blog is not an OFSCP provider.** Being one means implementing the provider MUSTs of §12
  (accounts, keys, replay store, WebSocket, federation): a second product. Rejected.
- **Comments.** Replies to the article in its channel (§7.2 *Replies*) are a natural discussion
  thread. Phase 4 shows them, read-only, under the post as a "Discussion on OFSCP" island fed by the
  blog server (which reads the reply listing and caches it), not by the reader's browser calling the
  provider directly (that would tell the provider who reads the blog, the concern §5.3 raises for
  remote content). Replying stays on OFSCP. Ferropress's own comments remain separate and can be
  switched off per post. Posting replies from the blog would need an OFSCP identity per reader
  (an in-browser client on the wasm-safe `ofscp-core`) and is not planned.

## 5. Code layout

### 5.1 Crates and ports

- **`ferropress-core`** (no OFSCP knowledge):
  - `syndication` module: the protocol-neutral `ExternalArticle` (title, summary, body + format,
    cover ref, attachment refs, tags, timestamps, source version), `ExternalRef`, and the
    `SyndicationService` that applies upserts/deletes/checkpoints through the shared post and media
    services (the same ones admin and MCP use).
  - port `SyndicationSource`: `run(binding, resume_cursor, sink)` / `sweep(binding, sink)` /
    `fetch_attachment(ref)`; the sink is core's `SyndicationSink` (`upsert`, `delete`, `checkpoint`,
    `verified`).
  - port `SecretWriter` (section 2.4).
  - entities: `SyndicationBinding`, `SyndicationLink`, `SyndicationAsset`; `Media.content_sha256`.
- **`ferropress-markdown`** (new): Markdown/plain/sanitised-HTML → `BlockTree` (section 3.2).
- **`ferropress-ofscp`** (new adapter): implements `SyndicationSource` for OFSCP — discovery (§3.1),
  signed REST (§4.4), WebSocket client with resume (§7.1), history paging (§7.2), enrolment (section 2.3),
  outbound-request guard (section 6). Depends on `ofscp-core` as a **git dependency pinned by `rev`**,
  never a path dependency (CLAUDE.local.md).
- **`ferropress-secrets-sealed`** (new adapter): the `SecretWriter` baseline.
- **`ferropress-server`**: spawns the ingest supervisor; **`ferropress-http`** and the MCP crate expose
  the binding service (section 7).

The dependency-graph lint keeps `ferropress-core` free of the adapter and of `ofscp-core`.

### 5.2 What `ofscp-core` has, what it lacks, and the upstream drafts

Pin: re-ofscp `origin/main` **`b9ff8f2`** (the oracle's survey, Q9; quoted in Appendix A). There
`ofscp-core` is a pure types-and-crypto crate (no tokio, no HTTP, no clock or RNG of its own; time
and a `CryptoRngCore` are passed in; wasm-safe). It already has what the adapter needs at the
protocol level:

- **Ids** (`ids`): `LocalId`, `ObjectUri`, `ObjectRef` (§2.2), with strict canonical parsing of
  actors and authorities (§2.2). A binding can be entered as one pasted channel object URI.
- **Client signing** (`signing::client`): `DeviceKey` (generate, `from_seed`, zeroized `seed()`,
  `public_key_base64()`), `Signer::sign_request` producing the six §4.4.1 headers, the §4.4.2
  conforming-target check (`signing::target`), `generate_nonce`, `signing_timestamp`, and
  `Signer::sign_ws_authenticate` (§7.1).
- **Wire types** (`wire`): login, bootstrap and device-key payloads (§4.1–§4.3); `Message` with the
  article fields, `editedAt`/`deletedAt`; `MessageUpdate` with absent-vs-null `Patch`;
  `Attachment`; `MessagesPage`/`Page` (§7.2); the error registry.
- **WebSocket frames** (`ws`): the envelope, all commands and events, close codes `4001`/`4003`,
  `Subscribe.since`, `cursor` on timeline events, and `Subscribed.truncated`.

It has **no transport**: no HTTP calls (login, device-key registration, history, the bearer
header), no WebSocket session (challenge → authenticate → subscribe, ping/pong), no cursor tracking,
reconnect, replay de-duplication or page walking. The Ferropress adapter writes those (or an
upstream `ofscp-client` does; Q6). Upstream drafts, **not filed**:

**Issue R1 (re-ofscp): an `ofscp-client` crate.**
> Add a transport crate beside `ofscp-core` (which stays pure): login/register → bootstrap →
> `POST /api/auth/device-keys` (with a bearer-header helper) → signed REST calls; typed endpoint
> builders pairing requests with responses (messages list/PATCH/DELETE, replies, `POST /api/media`
> with a multipart sign-and-send path); a page walker over `Paged<T>`. Postrinch and Ferropress
> would both use it instead of each writing one.

**Issue R2 (re-ofscp): a WebSocket session with resume.**
> A state machine for challenge → `authenticate` → `subscribe`, envelope-id generation, a ping/pong
> responder, and resume: a per-channel cursor tracker fed by events, reconnect with backoff,
> `since` built from it, replay de-duplication by message id, and a backfill hook on `truncated`.

**Issue R3 (re-ofscp): document signing scope and versioned releases.**
> State which calls are signed and which are bearer (device-key registration), whether a client
> ever sends `x-ofscp-provider`, and tag releases (or publish to crates.io) so clients pin a version
> rather than a git rev.

**Issue S1 (ofscp spec): make truncation machine-readable.**
> §7.1 says a provider **MUST** signal truncation but only recommends `"truncated"` in `subscribed`,
> and `ws/subscribed.json` does not define it. Make the field normative and add it to the schema, so
> a client can rely on it instead of re-scanning after every long outage.

**Approved by the owner 2026-12-03 (oracle Q101) and merged in lost-conn/ofscp#60 (ofscp main
`375c663`): `truncated` is required and in the schema, and a truncated channel gets no replay.
Not to be filed. Left open: the spec stayed "Draft v0.1" without a `protocolVersion` bump, so a
client cannot detect a provider that implements it; that is noted with S4–S8 for the owner (Q7).**

**Issue S2 (ofscp spec): history cannot find edits or deletes; §8.5 says it can.**
> §7.2 history is in timeline order, so a REST reader sees an edit or delete of an older message
> only by re-reading the whole channel, and a reaped tombstone vanishes without a signal; §8.5
> claims REST history backfills edits "so no edit is missed". Either correct §8.5, or add a changes
> feed (`GET …/messages/changes?since=<cursor>` returning `message.updated`/`message.deleted` in
> cursor order) so a client without a socket can sync.

**Owner decision 2026-12-03 (oracle Q102), merged in lost-conn/ofscp#60: §8.5's claim is removed;
only the WebSocket resume replays edits and deletes, and every edit or delete takes its own
timeline position (§7.1 *Positions*) so a resume cannot miss one. No changes feed was added, so REST-only (anonymous) bindings keep relying
on the full sweep (section 1.2). Not to be filed; a changes feed could be proposed separately
later.**

**Issue S3 (ofscp spec): a single-message read.**
> §5.8 tells a client whose attachment URL expired to "re-read the message", but the spec defines no
> `GET …/messages/{messageId}` (only `PATCH` and `DELETE` there), so a client must walk history to
> find one message. Add the `GET`, under the §11.3 read rules.

**Approved by the owner 2026-12-03 (oracle Q103) and merged in lost-conn/ofscp#60: `GET
…/messages/{messageId}` (§7.2 *A single message*, anonymous readers allowed, tombstones answered
`200`, reaped or foreign ids `404`) and the DM equivalent. Not to be filed.**

**Issue S4 (ofscp spec): device pairing.**
> A user signed in on one device cannot enrol another without typing their password into it (§4.2:
> bootstrap tokens come only from login). Propose `POST /api/auth/bootstrap-tokens`, signed by an
> existing device key, returning a bootstrap token for the caller's own handle with the §4.2 limits
> (single use, ≤300 s, device-key registration only). Servers and headless clients then never handle
> a password.

**Issue S5 (ofscp spec): scoped device keys.**
> Every device key carries the account's full authority (§4.3; oracle, Q2), including revoking the
> account's other keys (§4.7). Propose an optional `scope` on registration (e.g. `["read"]`),
> enforced by the home provider and published by §4.6 so remote providers enforce it too. A reader
> such as a blog could then hold a key on the owner's own account safely.

**Issue S6 (ofscp spec): tell revocation apart over REST.**
> A revoked key gets a plain `401 unauthorized` over REST, the same as a bad signature or clock skew
> (§4.5 step 6); only the WebSocket close `4003` names revocation. Add an `errorCode`
> (`key_revoked`) so a REST-only client knows to re-enrol instead of retrying.
**Issue S7 (ofscp spec): a resume point after a history walk.**
> A forward walk of §7.2 history ends with no cursor past its last item (`nextCursor` is absent and
> `prevCursor` marks the page's first item), so a client that backfilled must make an extra
> `backward` read to get a `since` cursor for §7.1. Return a `tailCursor` (the position after the
> last item) on every page, valid as `since`.

**Issue S8 (ofscp spec): author signatures on messages.**
> Messages carry no author signature, so a channel's provider can attribute any message to any
> actor, including remote ones; a reader cannot tell a forged `author` from a real one. Propose an
> optional detached Ed25519 signature by the author's device key over a canonical form of the
> message's authored fields, verifiable through §4.6, so content can be trusted beyond its host.

## 6. Security and abuse

What stops someone else's article from landing on the blog:

1. **Pinning.** Only messages in the bound `(provider authority, group, channel)` are read, and
   only `type: "article"` whose canonical `author` (§2.2: compare canonical forms only) equals the
   pinned actor is ingested. Replies, memos, chat and other authors are ignored (apart from the verification message while
   unverified, section 2.2). A **guest** actor
   (`guest_` prefix, §2.2.1) cannot be pinned: a guest claim or merge renames its messages to a new
   actor (§4.8.1; oracle, Q7). The spec does not say whether a deleted account's handle can be
   reused (oracle, Q7), so a pin is never more trusted than the author's provider.
2. **Provider authentication, and why the channel must be on the author's home provider.** The
   channel's provider sets `author` from a request it verified (§4.5), and OFSCP messages carry no
   author signature (oracle, Q4), so whoever hosts the channel can put **any** `author` on its
   messages. If a binding could name a channel on another provider, a site admin running
   `evil.example` could host a channel there, inject articles and a verification message with
   `author = victim@real.example`, and publish them as the victim's. Requiring the channel's
   authority to equal the author's home domain (section 2.1) leaves only the author's own provider
   able to forge, and that provider already controls the account. Cross-provider channels need
   content signatures first (issue S8).
3. **Consent.** A binding is inert until the pinned author's verification message (section 2.2).
4. **Narrow posting.** Setup checks the channel's permissions and **warns** unless `post:article` is
   limited to the owner (§5.2.1); others posting there are ignored anyway (item 1).
5. **Edits are author-only** (§7.1), so an edit we accept came from the pinned author; a moderator
   can only delete, which we honour (section 3.5).
6. **Outbound requests** (attachment fetches, discovery, history) follow §8 *Outbound requests*:
   `https` only, every resolved address public (resolved once and pinned for the connection), a
   timeout (≤10 s recommended) and a response-size cap, and a per-binding rate limit. A remote
   author's attachments can live on any host (§5.8), so this is the SSRF guard. One deliberate
   difference: §8 forbids a *provider* to follow redirects, but §5.8 lets a stable attachment URL
   answer with a redirect to a fresh pre-signed URL, which browsers follow. The blog is a client, not
   a provider, so for **attachment GETs only** it follows up to 3 redirects, re-applying every check
   above to each hop. Signed API requests never follow redirects.
7. **Untrusted content.** Raw HTML in Markdown stays text, unsafe link schemes stay text (§5.3),
   attachments are hash-checked and type-sniffed (§5.8), and the block tree goes through the same
   render-side sanitising as admin-authored posts.
8. **Signing hygiene.** Fresh ≥128-bit nonce and current timestamp per request (§4.4.1); on `503`
   re-sign before retrying (§4.5 *Restarts*).
9. **Key custody.** The reader key is sealed at rest (section 2.4), never logged, revocable from both sides
   (section 2.5), and belongs to an account that can only read.

## 7. Phased plan

Each unit is one PR and ships its MCP tools in the same PR (parity rule). Tool names follow the MCP
foundation's conventions; the list below is the contract.

| # | Unit | MCP tools in the same PR |
| --- | --- | --- |
| P0 | **Block model additions**: `Table`, `Separator`, `Media`, `File`, `Image.caption` in core, renderer, editor bridge, admin editor. | Existing post tools accept the new block kinds (schema update). |
| P1 | **`ferropress-markdown`**: CommonMark+GFM/plain/HTML → `BlockTree`, with the §5.3 safety rules; uid-preserving re-map. | `post_create_from_markdown`, `post_update_from_markdown`. |
| P2 | **Media dedup**: `Media.content_sha256`, backfill migration, dedup on upload. | `media_find_by_hash`. |
| P3 | **Syndication core + anonymous OFSCP source**: entities, `SyndicationService`, `SyndicationSource` port, `ferropress-ofscp` with REST history and the sweep, verification message, attachments, edits/deletes via sweep, admin "Syndication" screen. Public channels work end to end. Pins `ofscp-core` by rev. | `syndication_binding_create`, `…_list`, `…_get`, `…_update`, `…_delete`, `…_verify_start`, `…_status`, `syndication_sync_now`, `syndication_link_detach`, `syndication_import_article`. |
| P4 | **`SecretWriter` + sealed adapter.** | (no user-facing capability; covered by P5's tools) |
| P5 | **Keyed transport**: reader-key enrolment and revocation, signed REST, WebSocket with resume, lease, close-code handling; private channels. | `syndication_identity_enroll`, `syndication_identity_revoke`, `syndication_binding_pause`, `syndication_binding_resume`. |
| P6 | **Follow affordance**: theme hook + `rel="alternate"` for bound channels. | Setting exposed through the existing settings tools. |
| P7 | **OFSCP discussion island**: server-cached reply listing under linked posts. | `syndication_replies_get` (read), per-post toggle via post tools. |

Upstream, in parallel and after the owner approves the drafts: R1–R3 against re-ofscp, S4–S8 (S1–S3 are merged, lost-conn/ofscp#60)
against the spec. The protocol types P3 and P5 need already exist in `ofscp-core` at `b9ff8f2`
(section 5.2), so no phase waits on a types change. Where the transport lives depends on Q6: with an
upstream `ofscp-client` (R1, R2), P3 and P5 each start with an upstream PR to re-ofscp, made as a
contributor (never by editing the sibling checkout), and the adapter pins its merged rev.

## 8. Open questions for the owner

| # | Question | Recommendation |
| --- | --- | --- |
| Q1 | New articles: publish immediately or land as drafts? | **Publish immediately**, with `draft` available per binding. |
| Q2 | Reader identity: dedicated reader account, or a key on your own account? | **Dedicated reader account** until scoped keys (S5) exist. |
| Q3 | A deleted article on OFSCP: trash the post, or unpublish to draft? | **Trash** (restorable). |
| Q4 | An article with no title and no leading `# heading`? | Publish with "Untitled — <date>" and flag it; or refuse and mark it `failed`? Recommend **publish and flag**. |
| Q5 | OFSCP replies as the blog's comments? | **Yes, read-only, phase P7**; keep Ferropress comments separately switchable. |
| Q6 | Write the OFSCP transport (HTTP calls, WebSocket session, resume) upstream as an `ofscp-client` crate shared with postrinch, or inside Ferropress's adapter? | **Upstream** (R1, R2), contributed by PR before P3/P5: two clients writing the same session and resume logic is duplicated protocol code that would drift. |
| Q7 | File the remaining spec drafts S4–S8 (S1–S3 were merged 2026-12-03 in lost-conn/ofscp#60)? Also ask for a `protocolVersion` bump that marks that change (section 1.1) | **Yes, all five, plus the version bump** (without it, section 1.2 must assume silent truncation). S7 is a gap this design works around; S4 removes password handling from servers; S5 makes Q2 moot; S8 would allow cross-provider channels; S6 is small. |
| Q8 | Re-host remote (`https://`) images in articles? | **Off by default** (render as links, §5.3), switchable per binding. |
| Q9 | Bind only channels on the author's home provider? | **Yes** (section 6, item 2): elsewhere the host can forge `author`. Any channel there works, including a shared group's; setup warns when others may post articles in it (section 6, item 4). Cross-provider channels wait for S8. |

## Appendix A: oracle answers

The OFSCP oracle session answered in two notes, which it keeps current; quote **those files**, not
copies:

- Q1–Q8 (spec `b5b2e33`):
  `/home/joe/.config/Claude/side-session-notes/local_6d29563a-dabb-4323-abc4-5830b6b574d1/ferropress-ofscp-answers-1-8.md`
- Q9, `ofscp-core` survey (re-ofscp `origin/main` `b9ff8f2`):
  `/home/joe/.config/Claude/side-session-notes/local_6d29563a-dabb-4323-abc4-5830b6b574d1/ferropress-ofscp-answers-9.md`

Brief quotes, as of 2026-12-03:

- **Ingest (Q1):** "Use the WebSocket." "There is no anonymous WS." On replay depth: "not in spec.
  There is no minimum replay window." On polling: "A forward read from your last cursor shows
  **new** messages only." On §10: "Not usable as an ingest feed."
- **Identity (Q2):** "Narrower credentials: not in spec. There is no read-only or scoped key, no bot
  or service-account type, and no channel read token." Workaround: "give the blog its **own** account
  and add it to the group with a custom role that has no `post`." On revocation over REST: "REST
  does **not** tell revoked apart from a bad signature or clock skew."
- **Channel (Q3):** a public channel in a public group is readable by "anyone, including
  unauthenticated"; "Anonymous live updates are impossible (WS requires auth)."
- **Article (Q4):** `text/markdown` is "**CommonMark**", with optional GFM tables, strikethrough
  and autolinks; "Raw HTML is shown as literal text". Tags: "free strings … no format or
  normalization rule". Draft: "not in spec". Authenticity: "messages carry **no** signature. The
  provider sets `author` from the authenticated actor."
- **Editing (Q5):** an edit "replaces each field present, in full"; "**No revision number**; only the
  latest `editedAt`"; delete is a "**soft tombstone**" that providers may reap.
- **Media (Q6):** "a plain **unsigned** `GET` of `url`"; "So Ferropress **must copy** the bytes, not
  hot-link."
- **Authenticity (Q7):** "Byte compare with a pinned canonical actor is the intended use." Caveat:
  "a guest claim or merge **renames** the guest's authored messages".
- **Follow-back (Q8):** "Blog as channel others follow: yes, that is the design." Ferropress as a
  provider: "possible in principle … out of scope". Replies give "a natural comments feed".
- **`ofscp-core` (Q9):** "types-and-crypto only … No HTTP or WS transport, no session logic, no
  retries: the caller does all of that." Request signing: "PRESENT, complete". Resume: "PRESENT as
  frames … Absent: cursor tracking, reconnect/backoff, replay dedupe".
- **Superseded:** the answers below predate lost-conn/ofscp#60 (ofscp main `375c663`), which
  resolved S1–S3; where they differ, #60's text wins (oracle, 2026-12-03).
- **Gaps the oracle is taking to the owner:** the truncation signal is not required or in the
  schema (S1), and REST history cannot find edits or deletes though §8.5 says it can (S2).
- **Single-message read (Q10):** "Not in spec. The only routes on `…/messages/{messageId}` are
  `PATCH` and `DELETE`"; to re-read one message a client pages history or takes the copy from a WS
  `message.updated`. "This is a real gap: it is raised with Joe as Q103" (our S3).
- **Drafts (Q11):** "posting a message is publishing it"; "out of scope rather than a gap. A blog
  that wants drafts keeps them itself, or treats a private channel … as its drafts space."
