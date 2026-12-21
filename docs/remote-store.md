# Running Ferropress on a remote rhypedb server

By default Ferropress keeps its data in an embedded rhypedb database in its own
process (`--data-dir`, default `./data/db`). It can instead use a separate
`rhypedb-server` over the network, such as the managed database jkbase gives the
apps it hosts. This page says how to select one and what that server must be.

## Selecting the remote store

The remote store is used only when asked for, never as a fallback:

| Flag | Environment | Meaning |
| --- | --- | --- |
| `--store remote` | `FERROPRESS_STORE=remote` | Use a remote rhypedb server. |
| `--rhypedb-addr host:port` | `JKBASE_DB_TCP_ADDR` | The server's binary TCP address. |
| `--rhypedb-http URL` | `JKBASE_DB_HTTP_URL` | The same server's HTTP base URL, e.g. `http://db.internal:7000`. |
| `--rhypedb-feed-canary-secs N` | `FERROPRESS_RHYPEDB_FEED_CANARY_SECS` | Seconds between change-feed canary rounds (default 30). |
| `--rhypedb-feed-canary-timeout-secs N` | `FERROPRESS_RHYPEDB_FEED_CANARY_TIMEOUT_SECS` | Seconds a canary heartbeat may take to come back on the feed (default 10). |

Both addresses are required, and both must reach the same `rhypedb-server`
process: the HTTP address is used to check the schema, and the binary protocol
cannot say which server is behind it. jkbase injects both environment variables
into the apps it hosts, so they may be set while the store is embedded; they are
then unused (and logged as such).

Keep the canary interval below the idle timeout of every NAT or load balancer
between Ferropress and the server (an AWS NLB drops idle flows after 350 s,
HAProxy setups often after 50 s): each round writes a heartbeat that must come
back on the change feed's own subscription, which proves the feed still delivers
and keeps its flow busy. A heartbeat that takes longer than the canary timeout
means the feed is taken as cut off: it resubscribes, and the site rebuilds what
it derives from the feed. If bursts of writes delay events on the server long
enough to cause that needlessly, raise the timeout.

**When heartbeats cannot be written**, for whatever reason (the server
unreachable, or refusing the write), the feed cannot check that it still
delivers. A failed write is logged as a warning and retried the next round; from
the third failure in a row, each one is logged as an error with the fields
`liveness="unchecked"` and `consecutive_failures`, which is what to alert on.
When a write succeeds again, an info line with `liveness="checked"` says the
checks resumed.

That `liveness` field is about the change feed, and it is only logged: it changes
neither health probe. An outage shows in the probes once a rebuild it makes fail
has stalled the regen loop: `GET /readyz` answers `503 regen loop stalled` until
the rebuild succeeds, while `GET /healthz`, the liveness probe, keeps answering
`200`, since restarting during the outage would only fail at boot. See
[Health checks](releases.md#health-checks).

## What the server must be

**rhypedb-server 0.3.0 or later, with write transactions.** Ferropress commits some
changes as one guarded multi-row transaction (publishing a theme moves its live
revision, deletes the draft and adjusts reference counts, all or nothing, and
only if no one else changed the theme first). The embedded store and a remote server do
this the same way, inside the database: every write or none, decided at one
commit. A server without transactions cannot do it, and Ferropress does not fall
back to applying the writes one at a time, since a crash or a racing writer
could then leave half of a change behind.

This holds for every server, jkbase's managed database included. This build of
Ferropress is built and tested against rhypedb 0.3.1 (the pin is in the
workspace `Cargo.toml`).

**Exactly Ferropress's schema.** The server must serve Ferropress's canonical
schema, `SCHEMA_SDL` in `crates/ferropress-schema-sdl`. Ferropress reads the
server's schema from `GET {rhypedb-http}/schema` at connect and after every
reconnect, and refuses to run against a different one, printing a per-type,
per-field diff.

## Schema changes when upgrading

An embedded store adds a release's new types and fields itself the first time
the new binary opens it. A remote server does not: before you point a new
release at it, add that release's schema additions to the server, or Ferropress
refuses to connect and prints the diff. The module docs of
`crates/ferropress-schema-sdl` record each addition and the release that made it.

- **0.7.0:** a new type, `MediaAlias` (`path: String @unique`,
  `media: Media @on_delete(cascade)`), and a new back-relation on `Media`,
  `aliases: [MediaAlias] @inverse(MediaAlias.media)`. They hold the old URL paths
  a media item redirects from.
- **0.7.0:** a new type, `ImportRecord` (`key: String @unique`,
  `source: String @indexed`, `kind: String`, `target_type: String`,
  `target_id: u64`, `fingerprint: String`, `stamp: String`, `adopted: Bool`,
  `imported_at: DateTime`): what an import (`docs/import.md`) made of each object it
  read, so a re-run changes only what changed.
- **0.8.0:** a new field on `FeedHeartbeat`,
  `stale_at: DateTime @indexed`: when a change feed's heartbeat row counts as
  left behind by a dead feed. Each instance sets it from its own staleness
  window, so instances with different canary settings no longer delete each
  other's live rows. Rows written before it existed are still cleaned up. An
  older instance still running during a rolling upgrade judges rows by their
  last beat against its own window (600 s by default), which a live feed of the
  new release, beating every 30 s, never exceeds.
- **0.8.0:** the media delete guard. Three typed links to
  `Media` change their delete policy from `@on_delete(remove)` to
  `@on_delete(deny)`, so the server refuses to delete media still linked:
  `Post.featured_media`, `Page.featured_media` and `User.avatar_media`. And a
  new type, `MediaUsage` (`holder: String @unique`,
  `post: Post @on_delete(cascade)`, `page: Page @on_delete(cascade)`,
  `widget: Widget @on_delete(cascade)`, `setting: Setting @on_delete(cascade)`,
  `media: [Media] @on_delete(deny)`): the usage index, one row per post, page,
  widget or setting that uses media through plain data (an image block, a custom
  block's `fp_media`, `seo.og_image_media_id`, a media setting or widget field).
  Ferropress fills it in at its next start, for content written before it existed.
  An older instance still running during a rolling upgrade saves without the
  index, so until every instance runs this release, a new instance can delete an
  image that an old instance's save has just put into a body or a setting. Upgrade
  every instance sharing the store before relying on the guard. The next start
  after that indexes whatever the old ones wrote.

- **0.10.0:** two new fields on `ImportRecord`,
  `converter: u64` and `lossy_codes: String`: which converter made an imported post's
  or page's body, and the codes its conversion reported, so a re-run after an upgrade
  converts again what a newer converter carries over better (`docs/import.md`,
  *Re-running after an upgrade*). A record written before them reads as the oldest
  converter.
- **0.12.0:** forms (`docs/design/forms.md`), five new types.
  `Form` (`uuid: String @unique`, `title: String`, `status: String @indexed`,
  `block_tree: Json`, `settings: Json`, `actions: Json`, `definition_version: u32`,
  `rev: u64`, `created_at: DateTime @indexed`, `updated_at: DateTime`,
  `trashed_at: DateTime`, `meta: Json`, and the back-relations
  `definitions: [FormDefinition] @inverse(FormDefinition.form)` and
  `submissions: [FormSubmission] @inverse(FormSubmission.form)`).
  `FormDefinition` (`key: String @unique`, `version: u32`, `fields: Json`,
  `created_at: DateTime`, `form: Form @on_delete(cascade)`): each version of a form's
  fields, which its submissions are checked and shown against.
  `FormSubmission` (`uuid: String @unique`, `created_at: DateTime @indexed`,
  `verdict: String @indexed`, `signals: Json`, `read: Bool @indexed`, `values: Json`,
  `source_path: String`, `meta: Json`, `form: Form @on_delete(cascade)`,
  `definition: FormDefinition @on_delete(cascade)`, and
  `deliveries: [FormDelivery] @inverse(FormDelivery.submission)`).
  `FormDelivery` (`key: String @unique`, `action: String`, `kind: String`,
  `state: String @indexed`, `attempts: u32`, `next_attempt_at: DateTime @indexed`,
  `lease_until: DateTime`, `log: Json`, `updated_at: DateTime`,
  `submission: FormSubmission @on_delete(cascade)`).
  `FormUsage` (`holder: String @unique`, `post: Post @on_delete(cascade)`,
  `page: Page @on_delete(cascade)`, `widget: Widget @on_delete(cascade)`,
  `forms: [Form] @on_delete(deny)`): which forms each post, page or widget embeds, so
  the server refuses to delete a form still embedded. And a new relation on
  `MediaUsage`, `form: Form @on_delete(cascade)`: a form's body may hold images, so a
  form is a media holder like a post. Ferropress fills both indexes in at its next
  start. A form's submission body is bounded by `FORM_BODY_MAX` (1 MiB) and
  `FORM_KEYS_MAX` (1,112 keys), recorded in the schema crate's module docs; a later
  release may raise them but never lowers them, so a stored form always stays valid.
  An older instance still running during a rolling upgrade has no forms: it can't read
  a body that holds a form block, and its saves keep no form index, so upgrade every
  instance sharing the store before using forms.
  The same release adds `StoredSecret` (`slot: String @unique`, `sealed: String`,
  `updated_at: DateTime`): secrets an owner enters in the admin (a plugin's `secret`
  settings), sealed under a key derived from the server secret. Every instance sharing
  the store needs the same server secret (`FERROPRESS_ADMIN_SECRET`) to open them.
- **0.12.0:** site files (`docs/site-files.md`), one new type.
  `SiteFile` (`path: String @unique`, `blob_key: String @unique`,
  `content_type: String`, `byte_size: u64`, `sha256: String`,
  `created_at: DateTime @indexed`, `updated_at: DateTime`): a file the site owner
  publishes at a path of their own, such as `/tool.html`, its bytes in the blob store
  under `site-files/`. An older instance still running during a rolling upgrade
  doesn't serve site files and doesn't refuse content at their paths, so upgrade every
  instance sharing the store before uploading one.
- **0.13.0:** three new back-relations on `Media`,
  `used_in: [MediaUsage] @inverse(MediaUsage.media)`,
  `featured_by_posts: [Post] @inverse(Post.featured_media)` and
  `featured_by_pages: [Page] @inverse(Page.featured_media)`: what uses an image, read when
  a WordPress ID link (`docs/import.md`, *ID links*) asks for one. No row changes.
- **0.14.0:** a new back-relation on `Form`,
  `usages: [FormUsage] @inverse(FormUsage.forms)`: the posts, pages and widgets that embed
  a form, read when the form is saved so the pages showing it are rendered again. No row
  changes. Also a new field on `Post` and on `Page`, `comments_open: Bool`: `false` when
  an author closed comments on that entry. Rows written before have no value and read as
  open, so no row changes. An older instance still running during a rolling upgrade
  ignores the field and keeps accepting comments on closed entries, so upgrade every
  instance sharing the store before closing comments anywhere.
- **The release after 0.14.0:** a new field on `User`, `author_slug: String @unique`: the
  author's address, `/author/<author_slug>`. Rows written before have none; every start-up
  gives each account without one an address made from its display name, so no manual row
  change is needed. An older instance still running during a rolling upgrade creates
  accounts without one (the next start-up fills them in), so upgrade every instance
  sharing the store together.

## What happens with an older server

- **At connect.** Ferropress sends an empty transaction right after it dials. A
  server that predates transactions answers it as an unknown request, and startup
  fails with an error saying the server predates write transactions, that
  rhypedb-server 0.3.0 or later is needed, and that nothing was written.
- **If an older server replaces the one Ferropress connected to** while it runs,
  the first transaction fails with the same error (`Unavailable`), and nothing
  is written. Ordinary single-row writes keep working; the change that needed a
  transaction is refused rather than applied piecemeal. Upgrade the server and
  try again.

## Developing against a server

`cargo run --manifest-path xtask/Cargo.toml -- rhypedb-server` builds the pinned
`rhypedb-server` into `target/rhypedb-server/bin/`. The remote store conformance
suite starts its own servers from that binary:

```sh
cargo test -p ferropress-store-conformance --features remote --test remote
```
