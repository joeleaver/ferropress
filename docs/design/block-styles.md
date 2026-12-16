# Block styles: named looks a theme declares

Status: **built** (2026-12-15). Issue: joeleaver/ferropress#239.

Owner direction (2026-12-15): option **(b)**. Themes declare named block styles (such as
`card`) in `theme.toml`. Content picks one by name, the CSS lives in the theme, and the
importer maps the patterns it knows to a declared style or reports `style_dropped`. The
alternative, (a), was a validated set of colours, padding, radius and shadow on cells.

Why (b): presentation stays in the theme, and content stays theme-agnostic. That fits the
static-first model: a body is baked once, and a theme restyles every page without touching
it. It is also how page templates already work (`docs/themes.md`, *Page templates*).

## The problem

Page builders put the card look on the container: background colour, padding, radius, shadow.
That covers WordPress `core/column` and `core/group` with `backgroundColor` or `style`, and
Divi sections, rows and columns. Ferropress cells carry none of it, so a migrated row of three
cards loses its cards. WordPress *block styles* (`is-style-outline` on a button,
`is-style-rounded` on an image) are dropped the same way today (`style_dropped`).

## Decisions

| Question | Decision |
| --- | --- |
| Where a style lives in content | One optional `style` on the **block** (`Block { uid, kind, style, children }`), not one per kind: a style is the same idea on every kind it applies to. In JSON it is a field of the block, beside `uid` and `kind`: `{"uid": "…", "style": "card", "kind": {"type": "cell", …}, "children": […]}`. |
| What a style name is | Lowercase ASCII letters and digits in runs joined by single hyphens (`card`, `soft-card`), at most 40 bytes, like a page template name. Core validates only that grammar. Whether a theme declares the name is the theme's business, so content stays valid under any theme. |
| Which blocks take a style | `layout`, `cell`, `image`, `gallery`, `button`: the containers the issue is about, plus the blocks WordPress's own block styles cover and that have a card in the editor. Any other kind with a `style` is refused at validation. The list can grow, kind by kind, when a kind gains a style picker. |
| How it renders | One class on the block's outermost element: `fp-style-<name>` (`<div class="fp-cell fp-style-card" …>`, `<figure class="fp-image fp-style-rounded">`, `<div class="fp-button-wrap fp-style-outline">`). The renderer never looks at the theme: a body is the same under every theme. |
| How a theme declares one | `[block_styles.<name>]` in `theme.toml`, with `label` (what the editor shows) and `blocks` (the kinds it applies to, from the list above). At most 32 styles. A name or kind outside the grammar or list refuses the theme, as a bad page template does. |
| A style the active theme doesn't declare | Kept and rendered (its class is there). With no rule for it in the theme's CSS, nothing shows. The editor shows it as "Card (not in this theme)", so the author can see it and clear it. Switching back to a theme that declares it restores the look. This mirrors page templates, which keep a stored value the theme lacks. |
| Editor | Each card for those kinds (layout, cell, image, gallery, button) gets a **Style** menu: None, then the active theme's styles for that kind, then the stored one if the theme lacks it. The menu is hidden when the theme declares no style for the kind and the block wears none. It is designed in HTML first, then ported. |
| Admin API and MCP | `GET /admin/api/block-styles` lists the active theme's styles (`name`, `label`, `blocks`); MCP `list_block_styles` mirrors it, with a `parity.rs` entry. Block JSON reads and writes `style` everywhere a tree is read or written. The Markdown path names a style in `markdown_omits`. |
| Importer | Two mappings, each to a style the **active theme** declares for that kind (the same lookup page templates use at import): **1.** WordPress's own block style `is-style-<name>` becomes `<name>`. **2.** A *decorated container*, meaning a column, columns block, row or group with a background colour or gradient, border, radius or shadow, becomes `card`, the one well-known pattern name (a decorated stacked group becomes a one-cell layout to wear it). Neither declared: `style_dropped`, as now, naming what was lost. The hook is one function, `container_style(&dyn Styles, kind, &Signals) -> Option<String>`, which Divi's importer (#236) reuses for modules with backgrounds and shadows. |
| Re-running | **Converter version 7.** An entry that reported `style_dropped` and now maps to a style reports less, so the gone-codes rule converts it again with no new code. This includes the case where the theme declared the style after the first import. An entry made before 7, whose body now holds a style, counts as having reported `style_lost`, a code no converter reports (`earlier_codes`): converter 6 reported a button's block style as `style_dropped`, but not a column's look. |
| Contract check | A new step, `block-styles`, applies only to a theme that declares styles. Each declared style must have a rule naming `.fp-style-<name>` in the theme's stylesheets, because a declared style with no CSS would be offered and do nothing. A theme that declares none passes as before, so **no existing theme breaks**. |
| Store | No schema change: the block tree is JSON. No `BODY_FORMAT` bump: no stored body has a style yet, so every baked body renders as it did. |
| Example theme | `examples/themes/minimal` declares `card` (cell, layout) and `outline` (button), with CSS. These are the reference for theme authors in `docs/themes.md`. |

## What it does not do

- No colour, padding or other values in content. A site that wants a red card asks its theme
  for a `red-card` style.
- No styles on paragraphs, headings, lists or quotes yet. They have no card to hold a picker,
  and the issue is about containers. A later kind-by-kind addition needs no format change.
- No per-breakpoint styles, and no more than one style on a block. WordPress allows one block
  style per block too.

## Build order (one PR)

1. Core: `Block.style`, validation (grammar and kinds), tests.
2. Render: the `fp-style-*` class on each of the five kinds, with tests.
3. Bridge: Markdown omit; `set_style` and the layout edits for a layout's and a cell's style.
   (The editor's figure cards and cells hold their `Block` whole, so `style` rides along
   with no node attribute.)
4. Themes: `[block_styles]` parsing and limits, the handle's `block_styles()`, the contract
   step, and the example theme's declarations and CSS.
5. Admin API and MCP: the list route and tool, the parity entry, block JSON, docs/mcp.md.
6. Importer: `is-style-*` and the decorated-container mapping, converter 7, tests on a
   synthetic fixture.
7. Admin: the Style menu on the four cards (HTML first, then rinch).
8. Docs: docs/themes.md (declaring styles, markup, contract step) and docs/import.md
   (mapping, `style_dropped`, converter 7). Proof in the running app.
