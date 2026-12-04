# Ferropress

A Rust-powered, WordPress-style CMS — familiar block-based authoring, modern static-first delivery.

> **Status:** early scaffolding. The architecture is settled; the workspace and content model are being built out.

## What it is

Ferropress aims to give you WordPress's authoring experience (a block editor, themes, plugins) without
WordPress's biggest weaknesses — security surface, performance, and plugin sprawl. It is a single,
self-contained Rust server that owns its HTTP serving, rendering, plugin runtime, and (by default) its
database engine, all in-process.

## Architecture at a glance

- **Content model:** a typed JSON block tree (Portable Text / Editor.js style) with a stable schema
  version, stored in **rhypedb** — a typed object database with first-class relationships and native
  vector / semantic search.
- **Delivery:** *static-first hybrid* — pages are pre-rendered to static HTML and regenerated only when
  content changes (driven off the database's change-subscription stream); interactive bits (semantic
  search, live comments) are mounted as islands.
- **One shared renderer:** a single `block-tree → HTML` crate renders both the editor preview and the
  public site, so what you see is what you publish.
- **Admin / interactive UI:** **rinch**, a Rust reactive GUI framework that renders to the browser DOM.
- **Extensibility:** plugins run in an embedded, capability-sandboxed WebAssembly runtime —
  deny-by-default, with structural capabilities.
- **Portable by construction:** the core carries no hosting-vendor lock-in; self-hostable as a single binary.
- **Agents welcome:** every site serves MCP at `/mcp`, so an AI agent holding one of your API tokens
  can do what you can do in the admin, with your role. See [docs/mcp.md](docs/mcp.md).

## Install

Each release ships a prebuilt archive for x86_64 Linux. It contains the server
binary, the browser bundles and the reference plugins, so you don't compile
anything. [docs/releases.md](docs/releases.md) covers the archive's layout, how
to verify a download, a Dockerfile and how a release is cut.

The server keeps its data in an embedded database by default. To use a separate
rhypedb server instead (jkbase's managed database, for one), see
[docs/remote-store.md](docs/remote-store.md), which also says which server versions work.

## Themes

A theme is a folder of templates, a `theme.toml` and its static assets, with no build
step. [docs/themes.md](docs/themes.md) covers the layout, every template variable, assets
and hot reload, and points to a complete example theme.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
