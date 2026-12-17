# Typography: curly quotes as WordPress shows them

Status: **built** (issue #258, design option (a), approved 2026-12-16).

WordPress shows `"quotes"`, apostrophes and `--` dashes curled when it displays content
(`wptexturize`); it stores them as typed. A site migrated from WordPress that Ferropress
showed as typed would differ from the old site on every page, in its quotes and dashes. So
Ferropress curls them the same way, and at the same point: when text is shown, never when it
is stored.

## What was decided

- **Display time only.** Stored content, the editor, the admin API and MCP all keep what was
  typed. Turning the setting off shows text as typed again, with nothing to undo.
- **One site setting**, `formatting.texturize` (Settings › Formatting › Typography, and MCP's
  `update_settings`). It is a plain schema field, so `get_settings` lists it and MCP needs no
  new tool.
- **The rules are WordPress's**, implemented independently in Rust
  (`ferropress_render::texturize`) from reading `wptexturize`, and checked against the real
  function: a table-driven corpus written for this (synthetic, no third-party data), and
  differential fuzzing of random HTML and text against WordPress run in PHP. Every case
  matches but one deliberate deviation: text inside `<samp>` stays as typed (the issue lists
  it among the exclusions; WordPress itself curls it).
- **Where it runs.** Bodies are baked curled (the pages, listing rows and feed items the
  prerender cache stores), since they are HTML the renderer writes. Titles and excerpts are
  curled when a page is composed, from the live setting: WordPress cuts an excerpt before it
  curls it, and the compose step is where the cut happens. Attribute values (`<meta>`
  tags, `og:title`) stay as typed everywhere.
- **A form follows the same rule.** The text its author wrote is part of the page's body and
  curls with it: its prose, field labels, help lines, choice labels, the submit button and the
  closed message. On a form's result page the form's title and the message are curled when the
  page is composed, like any title. Never curled: field names, values and placeholders, which
  are attributes; what a visitor typed, shown again in an invalid form; and the errors and
  status shown with it, which may quote it. A message sent to the forms script as JSON must be
  curled by whoever sends it, so a form answers the same with and without the script.

## The default

Off on a site made in Ferropress, which shows text as its author typed it. On for a site
imported from WordPress, which was showing curled text before:
`ferropress_core::typography::curl_for_wordpress_import` stores `true` when the key has never
been stored and an import record from a `wp:` source exists. Two callers:

- the importer, after a run (a cancelled one too, since it may have imported content). It
  reports `typography_curled`; a dry run reports that it would, and stores nothing;
- the server, on every start, so a site imported before the setting existed is covered.

The schema default stays `false` and the row is written only when absent, so an owner who
turns it off keeps it off: no later import or start changes a stored value.

A settings save must not store the default on its own account: the admin's Settings form
sends every field, so saving the site title before an import would otherwise store `false`
and keep the import from turning curling on. So a save never creates a row for a key whose
value is its schema default (site and plugin settings alike). Readers fall back to the
default anyway, so nothing they see changes, and only a value the owner actually chose,
or a change to a row that exists, is written.

## The cache

A body baked as typed must not be served once the setting is on, or the reverse. Two guards:

- `BODY_FORMAT` went from 2 to 3 in 0.13.0, so every envelope baked before it is rebuilt on
  first read. Feed items now record their body format too (they had none).
- A change of the setting evicts the whole prerender cache at the change's commit (the regen
  loop's typography gate). The loop refreshes its settings snapshot first, so the pages rebuild
  with the new setting.

## Not curled yet

WordPress also curls the site title and tagline, menu items, widget text, comments and term
names. They show as typed here; each is a follow-up of its own.
