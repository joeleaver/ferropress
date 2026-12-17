# Font sizes: named sizes a theme declares

Status: **built** (2026-12-17). Issue: joeleaver/ferropress#260.

WordPress themes name a few font sizes (`small`, `medium`, `large`, `x-large`) and the block
editor offers them on a paragraph or heading. Ferropress dropped them at import without a word,
and an author had no way to set one. This follows block styles
([`block-styles.md`](block-styles.md)): the theme declares the names and draws them, and the
content stores only the name.

## Decisions

| Question | Decision |
| --- | --- |
| Where a size lives in content | An optional `font_size` on a `paragraph` and a `heading`, beside `align`: those are the text blocks with settings of their own. A list item is a paragraph, so it has one too. A quote is one block of text without settings, as with alignment. |
| What a size's name is | The grammar of a block style's name: lowercase ASCII letters and digits in runs joined by single hyphens (`x-large`, `2xl`), at most 40 bytes. Core checks only that. Whether a theme declares the name is the theme's business, so content stays valid under any theme. |
| How it renders | One class, `fp-size-<name>`, on the `<p>` or heading, after `fp-text-*` when the text is aligned too. The renderer never looks at the theme. |
| How a theme declares one | `[[font_sizes]]` tables in `theme.toml`, each a `name` and an optional `label`, at most 32. An array, not a table by name as `[block_styles]` is: sizes have an order (small to large) the menu should keep, and TOML tables don't keep one. No `size` key: the length is in the CSS only, so the two can't disagree. |
| A size the active theme doesn't declare | Kept and rendered, and it draws nothing. The editor shows it as "huge (not in this theme)". Switching back to a theme that declares it restores it. |
| Editor | A menu beside the block type: "Default size", then the theme's sizes by label. It sets every paragraph and heading in the selection as one undo step, and reads "Mixed sizes" when they differ. Left out when the theme declares none and the text has none. Changing a block's type (a paragraph into a heading) takes the size off, since a size chosen for body text is wrong for a heading. |
| The size on screen while editing | Unchanged. How large `large` is is the theme's CSS, which the editor doesn't load, and a made-up size would be wrong under most themes. The preview shows the real one. |
| Admin API and MCP | `GET /admin/api/font-sizes` and MCP `list_font_sizes` list the active theme's sizes in order. Block JSON reads and writes `font_size` wherever a tree is read or written. The Markdown path names it in `markdown_omits`. |
| Contract check | A new step, `font-sizes`: each declared size needs a rule naming `.fp-size-<name>`. A theme that declares none passes, so **no existing theme breaks**. |
| Store | No schema change (the block tree is JSON), and no `BODY_FORMAT` bump: no stored body has a size yet, so every baked body renders as it did. |

## A custom size is reported, not matched to the nearest

WordPress also lets an author type a size (`style.typography.fontSize`, an inline
`font-size: 22px`). The importer drops it and reports `font_size_dropped`, with the size and
the block. It does not pick the nearest declared size, for three reasons:

- **There is nothing to measure against.** A theme declares names, not lengths. The lengths are
  in its CSS, often as `clamp()` or in `em`, and vary with the screen.
- **It would be a guess that looks like a fact.** 22px might be a slightly larger lead paragraph
  or the old theme's normal text. Once stored as `large`, nothing says it was guessed, and
  every `large` on the site would grow when the theme changes it.
- **Reporting loses nothing.** The report names each size once for a page, so an owner who wants
  one kept declares a size for it in the theme and picks it in the editor.

A `fontSize` whose name the theme doesn't declare is reported the same way rather than stored:
it was the old theme's name, and keeping names the new one lacks would fill the editor with
sizes that do nothing. Declaring the name and running the import again
keeps it (with `--reconvert`, if the entry still drops another size: a re-run compares the
codes an entry reported, not each size).

## Importing

`docs/import.md` (*Font sizes*) has the rules. In short: the `fontSize` attribute or the
`has-<name>-font-size` class becomes the theme's size of that name. A size set on a list,
or on a container in classic markup, is inherited by the paragraphs in it, as CSS would, but
not by a heading, which has a size of its own. One on text that became anything else (a quote, a
button, a few words in a paragraph), or on a group or column block, is reported. The importer
accounts for every piece of text a body shows: what it doesn't know to wear its size is reported,
so a kind of markup nobody thought of costs a report too many, not a size lost in silence.

### A size only in an inner block's settings

Many blocks are converted from all the HTML they saved, the blocks inside them included, so the
inner blocks' attributes are not read: those Ferropress has no mapping for, and also lists, quotes,
details, tables, paragraphs, headings, pictures and Custom HTML. WordPress nearly always writes a size into that HTML too,
as a class, and then it is kept or reported like any other. When it is only in an inner block's
attributes, the importer **leaves the HTML as it is and reports the size**.

It doesn't write the size into the HTML. An inner block can save anything: table rows, list items, a
`<summary>`, half an element, a few words in the middle of a paragraph. There is no element or
attribute that can be added around all of those without changing some page. A missing size is a line
in the report, and a page changed by the importer's own markup would not be.

The size counts as carried by the HTML only when the inner block's own HTML puts all the text it
shows under that same size. Anything less is reported, even where it may have made no difference
(the HTML sets another size, or a block further out sets the same one): a report too many is
cheap, and a size lost in silence is not. An inner block that shows no text reports nothing.

**Converter version 11**: an entry an older converter made whose body now keeps a size counts as
having reported `font_size_lost`, so a re-run converts it
again.

## What it does not do

- No lengths in content, and no size on a few words: a run has marks, not styles.
- No sizes on quotes, lists as a whole, buttons or captions.
