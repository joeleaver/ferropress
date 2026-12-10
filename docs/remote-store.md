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
| `--rhypedb-feed-canary-secs N` | `FERROPRESS_RHYPEDB_FEED_CANARY_SECS` | Seconds between change-feed canary rounds (default 60). |

Both addresses are required, and both must reach the same `rhypedb-server`
process: the HTTP address is used to check the schema, and the binary protocol
cannot say which server is behind it. jkbase injects both environment variables
into the apps it hosts, so they may be set while the store is embedded; they are
then unused (and logged as such).

Keep the canary interval below the idle timeout of every NAT or load balancer
between Ferropress and the server (an AWS NLB drops idle flows after 350 s): each
round writes a heartbeat that must come back on the change feed's own
subscription, which proves the feed still delivers and keeps its flow busy.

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
