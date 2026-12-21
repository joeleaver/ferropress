# The public-site islands, and how a theme styles them

Ferropress's public pages are static HTML. Two parts of them are live **islands**,
small rinch apps compiled to WebAssembly (`crates/ferropress-islands`) that mount
into placeholder elements the page chrome emits:

| Island   | Mounts into                                         | What it does                              |
|----------|-----------------------------------------------------|-------------------------------------------|
| Comments | `#fp-comments`                                      | lists approved comments, posts a new one; on an entry whose comments are closed (by its own setting or the site's), says so instead of showing the form |
| Search   | `#fp-search` and every `[data-fp-island="search"]` | searches published posts and pages as you type: by meaning where the store offers semantic search, by keyword everywhere else |

The comments island finds its entry by the page's URL path. At `/` the path names nothing, so
it reads the page's id from the `<meta name="fp-comments-page">` core puts in a static front
page's head; without one, `/` has no thread and the island doesn't mount.

The server writes each comment's date the way the site shows its other dates, in the site's
timezone and date format (Settings › General); the island prints it as it comes.

## What an island leaves alone

An island is a guest in a page your theme styled. It injects three `<style>`
elements into `<head>`, and none of them restyles your page:

- `#fp-islands-style`, the islands' own sheet. Every rule in it is scoped to an
  `.fp-*` class on the islands' own markup.
- `[data-rinch-theme]`, which rinch injects for every mounted app. The islands
  configure it (`BaseStyles::Off`) to hold only rinch's `:root` custom
  properties (`--rinch-*`) and rules scoped to rinch's own `rinch-*` classes,
  which nothing on your page carries.
- `[data-rinch-editor-web]`, which rinch-web injects once per page. It holds one
  rule, scoped to `[data-pm-editor]` (rinch's rich-text editor, which no island
  uses), so it matches nothing on your page.

Your `html`, `body`, headings, links, code and form controls keep exactly the
computed styles your stylesheet gives them, on a page with an island and on one
without. The first two sheets are tested
(`crates/ferropress-islands/src/styles/tests.rs`). The third is a private
constant inside rinch-web, so the tests can't read it.

## How an island looks by default

The islands take their look from your theme:

- Font family and text colour are inherited from the placeholder element they
  mount into. The island sets its own size (`0.95rem`) and line height (`1.55`).
- Muted text (dates, counts, labels), borders and the confirmation box's tint
  are mixed from that inherited text colour, so they read on light and dark
  themes alike. Error messages are a red mixed a quarter of the way toward the
  text colour: darker on a light page, lighter on a dark one.
- With no `--fp-*` set, every island text meets WCAG AA (4.5:1) on core's
  built-in theme and on a dark theme of comparable contrast. Muted text keeps
  AA as long as your body text is about 9:1 or better against a light page
  (7:1 against a dark one); if yours is lower, set `--fp-muted` (and
  `--fp-danger`) yourself. The check is
  `crates/ferropress-islands/src/styles/tests/contrast.rs`.
- Links (comment authors, search results) are left to your theme's own `a`
  rules.
- The heading is an `h2`, so your `h2` rules apply, with the island's size and
  margin on top (class `fp-h2`).
- Inputs have a transparent background and inherit your text colour. Their
  placeholder text is the muted colour at full opacity; the browsers' own
  placeholder styles (Chromium's `#757575`, Firefox's text colour at 54%
  opacity) miss AA on a light page, so the islands replace them. The submit
  and search buttons are outlined in the text colour, and on hover take a light
  tint of it, so the label stays readable.

## Theming the islands

Set any of these custom properties on the placeholder element, on a parent of
it, or on `:root`. Every one is optional.

| Property             | Used for                                    | Default                               |
|----------------------|---------------------------------------------|---------------------------------------|
| `--fp-fg`            | the island's text colour                    | the inherited colour                  |
| `--fp-muted`         | dates, counts, labels, status lines, the "comments are closed" line, input placeholders | text colour at 75%                    |
| `--fp-border`        | input borders, reply rail, form divider and the "comments are closed" rule | text colour at 20% (inputs 28%)       |
| `--fp-surface`       | input and textarea background               | `transparent`                         |
| `--fp-surface-2`     | the "awaiting moderation" box background    | text colour at 6%                     |
| `--fp-accent`        | button fill and border, input focus ring    | none: outlined button, text-coloured focus ring |
| `--fp-on-accent`     | button text                                 | with an accent, black or white, whichever reads on it; with none, the inherited colour |
| `--fp-accent-hover`  | button fill on hover                        | `--fp-accent` moved 15% away from its label (toward white for a black label, black for a white one); with no accent, the text colour at 8.5% |
| `--fp-on-accent-hover` | button text on hover                      | `--fp-on-accent`; with neither, black or white, whichever reads on the hover fill |
| `--fp-danger`        | error messages                              | `#d1453b` mixed 75% with the text colour |
| `--fp-radius`        | input, button and box corner radius         | `8px`                                 |

### The button label when you set only `--fp-accent`

You may set `--fp-accent` alone. The button label is then chosen by contrast:
white on an accent whose luminance is below 0.17913, black on one at or above
it. That is where black and white tie, at 4.58:1, so the label meets WCAG AA
(4.5:1) on any opaque accent. The hover fill moves the accent 15% further
from the label's colour, which only raises the contrast. The hovered label is
picked the same way against the hover fill actually painted, so if you also
set `--fp-accent-hover` (and no label), the label reads on that colour too,
even when it sits on the other side of the crossover from your accent. The
pick uses CSS relative colour syntax (`color(from var(--fp-accent) xyz-d65 …)`,
in every current browser); a browser without it keeps the label in the
inherited colour, as before.

The islands pick rather than ask you to pair the two because a missing pair
fails silently: a dark accent under a theme's dark text is unreadable, and
nothing warns the theme author. `crates/ferropress-islands/src/styles/tests/contrast.rs`
checks the pick against a sweep of the whole sRGB cube, at rest and hovered,
on a light and a dark page, and the hovered pick against the same sweep as a
theme-set `--fp-accent-hover`. A translucent accent is blended with the page, so
the guarantee holds only for an opaque one.

Set `--fp-on-accent` yourself when you want a brand colour instead of black or
white; it always wins, and you then own its contrast (set `--fp-accent-hover`
too if your label is not on the side the hover moves away from). For example, a
dark theme with an amber accent:

```css
#fp-comments, #fp-search, [data-fp-island] {
  --fp-accent: #f0b45a;
  --fp-on-accent: #10182f;
  --fp-surface: rgb(255 255 255 / 4%);
}
```

The islands fit whatever width the theme's content column gives them, down to a
phone's: nothing in them sets a minimum width. The comment form puts the name
and email fields side by side only while each gets at least 12rem, and stacks
them otherwise; long words and links in comments and results wrap. If you
restyle the islands' grids or form fields in your own rules, keep that true:
give a grid column a zero minimum (`minmax(0, 1fr)`, not a bare `1fr`, whose
minimum is its content's width) and a field `min-width: 0`.

The islands render into the page's own DOM (no shadow root), so for anything the
properties don't cover, write ordinary rules against the islands' classes, for
example `.fp-island a { text-decoration: underline; }` or
`.fp-comment .fp-author { font-variant: small-caps; }`. The classes are listed
in `crates/ferropress-islands/src/styles.rs`. They are the islands' markup, not a
stable contract the way the custom properties above are.

Don't style rinch's `--rinch-*` properties for the islands: they don't read
them.
