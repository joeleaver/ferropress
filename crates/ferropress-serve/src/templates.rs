//! The built-in public theme's MiniJinja templates + stylesheet, ported from the
//! HTML-first design mockup (`crates/ferropress-theme/design/mockup.html`,
//! CLAUDE.md §2) — the reading counterpart to the admin's letterpress
//! "composing room" language.
//!
//! Three templates share one chrome: [`BASE_SRC`] holds the `<head>`, the
//! masthead (site title/tagline + island search mount), the colophon footer, the
//! inline stylesheet, and the island boot script; [`SINGLE_SRC`] and
//! [`HOME_SRC`] `{% extends %}` it and fill the `main` block. The chrome reads
//! **live** site settings (`site.*`) so a settings change needs no page
//! regeneration.
//!
//! The stylesheet is wrapped in `{% raw %}` so its CSS braces are never mistaken
//! for MiniJinja delimiters. The block body arrives already rendered by
//! `ferropress-render`; the template only frames it (marked `| safe`).

/// Template name for the shared chrome.
pub const BASE_TEMPLATE: &str = "base.html";
/// Template name for a single post/page (the default).
pub const SINGLE_TEMPLATE: &str = "single.html";
/// Template name for the front-page galley (post list).
pub const HOME_TEMPLATE: &str = "home.html";
/// Template name for the full-width **page** template (an alternate a Page may select).
pub const PAGE_WIDE_TEMPLATE: &str = "page-wide.html";
/// Template name for the not-found page. OPTIONAL for a disk theme: one that ships no
/// `404.html` gets core's minimal fallback document (see [`crate::render_not_found`]).
pub const NOT_FOUND_TEMPLATE: &str = "404.html";

/// The page templates a Page author may choose from, as `(value, label)`. The empty value is
/// the default (the shared [`SINGLE_TEMPLATE`]); each other value is a registered alternate.
/// The admin editor renders these in its Template `<select>`, the page save validates the
/// submitted value against this set, and [`template_name_for`] maps a stored value to the
/// MiniJinja template to render. Adding a theme template means adding a row here + registering
/// it in [`default_theme`](crate::content::default_theme) + mapping it in [`template_name_for`].
pub fn page_templates() -> &'static [(&'static str, &'static str)] {
    &[("", "Default"), ("page-wide", "Full width")]
}

/// Map a stored Page `template` value to the registered MiniJinja template NAME to render.
/// The empty value, `None`, OR an unknown value all fall back to the default single template —
/// so a theme change that drops a template degrades gracefully (a stale `template` scalar
/// becomes a harmless dead reference) rather than erroring at compose time.
pub fn template_name_for(value: Option<&str>) -> &'static str {
    match value {
        Some("page-wide") => PAGE_WIDE_TEMPLATE,
        _ => SINGLE_TEMPLATE,
    }
}

/// The shared chrome: `<head>` (title/description/robots/canonical + the `meta.*` Open Graph /
/// Twitter card tags), the letterpress
/// masthead (live `site.title`/`site.tagline` + the `#fp-search` island mount when `features.search`), the
/// colophon, the inline stylesheet, and the island boot script. Child templates fill
/// `{% block main %}`. The `sidebar` widget area renders as a rail beside the main column
/// (`{% block rail %}`, with `{% block gauge_mod %}` switching the grid on), and the `footer`
/// area as a row above the colophon nav; a template that must span the page (page-wide)
/// empties both rail blocks.
pub const BASE_SRC: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="alternate" type="application/rss+xml" title="RSS feed" href="/feed.xml">
<link rel="alternate" type="application/atom+xml" title="Atom feed" href="/feed.atom">
<link rel="alternate" type="application/rss+xml" title="Comments feed" href="/comments/feed">
{% if archive and archive.feed %}<link rel="alternate" type="application/rss+xml" title="{{ archive.name }} — RSS feed" href="{{ archive.feed.rss }}">
<link rel="alternate" type="application/atom+xml" title="{{ archive.name }} — Atom feed" href="{{ archive.feed.atom }}">
{% endif %}<title>{{ page_title }}</title>
{% if page_description %}<meta name="description" content="{{ page_description }}">
{% endif %}{% if site.noindex %}<meta name="robots" content="noindex, nofollow">
{% endif %}{% if canonical %}<link rel="canonical" href="{{ canonical }}">
{% endif %}{% if meta %}<meta property="og:type" content="{{ meta.type }}">
<meta property="og:title" content="{{ meta.title }}">
<meta property="og:site_name" content="{{ meta.site_name }}">
{% if meta.description %}<meta property="og:description" content="{{ meta.description }}">
{% endif %}{% if meta.url %}<meta property="og:url" content="{{ meta.url }}">
{% endif %}{% if meta.image %}<meta property="og:image" content="{{ meta.image }}">
{% endif %}<meta name="twitter:card" content="{{ meta.twitter_card }}">
<meta name="twitter:title" content="{{ meta.title }}">
{% if meta.description %}<meta name="twitter:description" content="{{ meta.description }}">
{% endif %}{% if meta.image %}<meta name="twitter:image" content="{{ meta.image }}">
{% endif %}{% endif %}<style>{% raw %}
@import url('https://fonts.googleapis.com/css2?family=Zilla+Slab:ital,wght@0,400;0,500;0,600;0,700;1,400;1,500&family=IBM+Plex+Sans:wght@400;500;600&family=IBM+Plex+Mono:wght@400;500&display=swap');
:root {
  --paper: #EEEFEA; --paper-sink: #E5E6E0; --paper-raise: #F5F6F1;
  --ink: #17191C; --ink-2: #383B40; --steel: #6B6F76; --steel-2: #9CA0A6;
  --rule: #D3D4CD; --rule-ink: #2C2F34;
  --minium: #C23A18; --minium-hi: #D6431E; --minium-deep: #9A2E11;
  --measure: 34rem; --radius: 3px;
  --shadow: 0 1px 0 var(--rule), 0 12px 32px -20px rgba(23,25,28,.4);
  --ff-display: "Zilla Slab", Georgia, serif;
  --ff-ui: "IBM Plex Sans", system-ui, sans-serif;
  --ff-mono: "IBM Plex Mono", ui-monospace, monospace;
}
* { box-sizing: border-box; }
html { -webkit-text-size-adjust: 100%; }
body {
  margin: 0; background: var(--paper); color: var(--ink-2);
  font-family: var(--ff-ui); font-size: 16px; line-height: 1.5;
  -webkit-font-smoothing: antialiased; text-rendering: optimizeLegibility;
}
a { color: inherit; }
.ruler { height: 6px; opacity: .5;
  background-image: repeating-linear-gradient(90deg, var(--rule-ink) 0 1px, transparent 1px 12px); }
.regmark { display: inline-flex; align-items: center; color: var(--minium); }
.regmark svg { display: block; }
.gauge { width: 100%; max-width: 52rem; margin: 0 auto; padding: 0 1.5rem; }
.skip { position: absolute; left: -999px; top: 0; }
.skip:focus { left: 1rem; top: .6rem; background: var(--ink); color: var(--paper);
  padding: .5rem .8rem; border-radius: var(--radius); z-index: 60; }
/* Draft-preview banner (authenticated new-tab preview only) */
.preview-bar { position: sticky; top: 0; z-index: 70; display: flex; align-items: center;
  justify-content: center; gap: .7rem; flex-wrap: wrap; padding: .5rem 1rem;
  background: var(--minium); color: #fff; font-family: var(--ff-mono); font-size: .72rem;
  letter-spacing: .1em; text-transform: uppercase; }
.preview-bar__tag { font-weight: 600; letter-spacing: .18em;
  border: 1px solid rgba(255,255,255,.55); padding: .12rem .45rem; border-radius: 2px; }
.preview-bar__msg { color: rgba(255,255,255,.9); letter-spacing: .07em; }
/* Masthead */
.masthead { padding: 2.6rem 0 0; text-align: center; }
.masthead__mark { display: flex; justify-content: center; margin-bottom: .9rem; }
.nameplate { font-family: var(--ff-display); font-weight: 700;
  font-size: clamp(2rem, 6vw, 3.1rem); line-height: 1; letter-spacing: .04em;
  text-transform: uppercase; color: var(--ink); margin: 0; text-decoration: none; display: inline-block; }
.nameplate:hover { color: var(--minium-deep); }
.nameplate--logo { padding: 0; line-height: 0; }
.nameplate--logo img { display: block; width: auto; height: auto;
  max-height: 4.5rem; max-width: min(100%, 22rem); }
.tagline { font-family: var(--ff-mono); font-size: .74rem; letter-spacing: .26em;
  text-transform: uppercase; color: var(--steel); margin: .85rem 0 0; }
.tagline::before, .tagline::after { content: "—"; margin: 0 .6rem; color: var(--steel-2); }
.mastnav { display: flex; align-items: center; justify-content: center; flex-wrap: wrap;
  gap: 1.2rem; margin: 1.5rem 0 1.3rem; }
.mastnav a { font-family: var(--ff-ui); font-size: .78rem; font-weight: 600;
  letter-spacing: .09em; text-transform: uppercase; color: var(--steel); text-decoration: none;
  padding: .15rem 0; border-bottom: 1.5px solid transparent; transition: color .14s, border-color .14s; }
.mastnav a:hover { color: var(--ink); border-bottom-color: var(--minium); }
.mastnav a[aria-current="page"] { color: var(--ink); border-bottom-color: var(--ink); }
/* Nav menus (masthead primary + footer) — a flat bar of links with hover/focus submenus. */
.mastnav .navtree { list-style: none; margin: 0; padding: 0; display: flex; flex-wrap: wrap;
  align-items: center; justify-content: center; gap: 1.2rem; }
.mastnav .navtree li { position: relative; display: inline-flex; align-items: center; gap: .1rem; }
.navtree__label { font-family: var(--ff-ui); font-size: .78rem; font-weight: 600;
  letter-spacing: .09em; text-transform: uppercase; color: var(--steel-2); padding: .15rem 0; }
button.navtree__label { border: 0; background: none; cursor: pointer; }
/* Disclosure toggle for a submenu parent (APG Disclosure Navigation). >=24px hit target (WCAG 2.5.8). */
.navsub-toggle { display: inline-flex; align-items: center; justify-content: center; min-width: 24px;
  min-height: 24px; padding: 0; background: none; border: 1px solid transparent; border-radius: 3px;
  color: var(--steel); cursor: pointer; }
.navsub-toggle:hover { color: var(--ink); }
.navsub-toggle:focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; }
.navsub-toggle svg { transition: transform .15s; }
.navsub-toggle[aria-expanded="true"] svg { transform: rotate(180deg); }
.mastnav .navtree .navtree { position: absolute; top: 100%; left: 50%; transform: translateX(-50%);
  flex-direction: column; align-items: flex-start; gap: .6rem; min-width: 11rem; margin-top: .55rem;
  padding: .75rem .95rem; background: var(--paper-raise); border: 1px solid var(--rule);
  border-radius: var(--radius); box-shadow: var(--shadow); display: none; z-index: 50; }
/* No-JS fallback: reveal on hover / keyboard focus-within. With JS, the controller adds `fp-js` to
   <html>, disabling these so aria-expanded (kept truthful by the controller) is the sole reveal —
   letting Escape close a submenu while focus stays on its in-<li> button. */
html:not(.fp-js) .mastnav .navtree li:hover > .navtree,
html:not(.fp-js) .mastnav .navtree li:focus-within > .navtree { display: flex; }
.mastnav .navtree li > .navsub-toggle[aria-expanded="true"] + .navtree { display: flex; }
.colophon-nav .navtree { list-style: none; margin: 0; padding: 0; display: flex; flex-wrap: wrap;
  align-items: center; justify-content: center; gap: 1.3rem; }
.colophon-nav .navtree a { font-family: var(--ff-mono); font-size: .72rem; font-weight: 500;
  letter-spacing: .1em; text-transform: uppercase; color: var(--steel); text-decoration: none; }
.colophon-nav .navtree a:hover { color: var(--minium-deep); }
.colophon-nav .navtree .navtree { gap: .5rem; }
#fp-search:not(:empty) { display: inline-flex; }
/* Front page — the galley */
main { padding: 2.4rem 0 3rem; }
.eyebrow { font-family: var(--ff-mono); font-size: .7rem; font-weight: 500;
  letter-spacing: .22em; text-transform: uppercase; color: var(--steel-2);
  display: flex; align-items: center; gap: .8rem; margin: 0 0 1.6rem; }
.eyebrow::after { content: ""; flex: 1; height: 1px; background: var(--rule); }
/* Term-archive heading (replaces the eyebrow-only line on a category/tag listing) */
.archive-head { margin: 0 0 2rem; }
.archive-head__title { font-family: var(--ff-display); font-weight: 700;
  font-size: clamp(1.9rem, 5vw, 2.6rem); line-height: 1.15; letter-spacing: .003em;
  color: var(--ink); margin: 0 0 .6rem; }
.archive-head__desc { font-family: var(--ff-ui); font-size: 1rem; line-height: 1.6;
  color: var(--steel); margin: 0; max-width: var(--measure); }
.galley { list-style: none; margin: 0; padding: 0; }
.proof { padding: 1.9rem 0; border-bottom: 1px solid var(--rule); }
.proof:first-child { padding-top: 0; }
/* A row with a featured image: text column + thumbnail; the thumbnail leads on narrow screens. */
.proof--figure { display: grid; grid-template-columns: minmax(0, 1fr) 10rem; gap: 1.6rem;
  align-items: start; }
.proof__thumb { display: block; aspect-ratio: 4 / 3; overflow: hidden;
  border: 1px solid var(--rule); border-radius: var(--radius); }
.proof__thumb img { width: 100%; height: 100%; object-fit: cover; display: block;
  transition: transform .3s ease; }
.proof__thumb:hover img { transform: scale(1.03); }
@media (max-width: 36rem) {
  .proof--figure { grid-template-columns: minmax(0, 1fr); gap: 1rem; }
  .proof__thumb { order: -1; }
}
/* Categories ("filed under") — set apart from tag chips: an inked mono line, not pills. */
.filed { font-family: var(--ff-mono); font-size: .7rem; font-weight: 500; letter-spacing: .12em;
  text-transform: uppercase; color: var(--steel-2); margin: 0 0 .45rem; }
.filed a { color: var(--minium-deep); text-decoration: none; }
.filed a:hover { text-decoration: underline; text-underline-offset: 3px; }
.article__head .filed { margin: .9rem 0 0; }
.slugline { font-family: var(--ff-mono); font-size: .72rem; font-weight: 500;
  letter-spacing: .12em; text-transform: uppercase; color: var(--steel);
  display: inline-flex; align-items: center; gap: .55rem; margin-bottom: .6rem; }
.slugline b { color: var(--minium-deep); font-weight: 500; }
.slugline .dot { width: 3px; height: 3px; border-radius: 50%; background: var(--steel-2); }
.proof__title { margin: 0 0 .5rem; }
.proof__title a { font-family: var(--ff-display); font-weight: 600; font-size: 1.72rem;
  line-height: 1.16; letter-spacing: .003em; color: var(--ink); text-decoration: none;
  background-image: linear-gradient(var(--minium), var(--minium)); background-size: 0% 2px;
  background-position: 0 100%; background-repeat: no-repeat; transition: background-size .22s ease; }
.proof__title a:hover { background-size: 100% 2px; color: var(--minium-deep); }
.proof__excerpt { font-family: var(--ff-ui); font-size: 1rem; line-height: 1.6;
  color: var(--ink-2); margin: 0; max-width: var(--measure); }
.proof__more { display: inline-block; margin-top: .7rem; font-family: var(--ff-mono);
  font-size: .74rem; font-weight: 500; letter-spacing: .1em; text-transform: uppercase;
  color: var(--steel); text-decoration: none; }
.proof__more:hover { color: var(--minium-deep); }
.leaf { display: flex; align-items: center; justify-content: space-between;
  margin-top: 2.2rem; padding-top: 1.4rem; }
.leaf a, .leaf span { font-family: var(--ff-mono); font-size: .76rem; font-weight: 500;
  letter-spacing: .1em; text-transform: uppercase; text-decoration: none; }
.leaf a { color: var(--ink-2); }
.leaf a:hover { color: var(--minium-deep); }
.leaf .spent { color: var(--steel-2); }
.empty { padding: 3rem 0; text-align: center; font-family: var(--ff-mono);
  font-size: .8rem; letter-spacing: .1em; text-transform: uppercase; color: var(--steel-2); }
/* Single post — the proof */
.article { max-width: var(--measure); margin: 0 auto; }
/* Full-width page template: the article breaks out of the reading gauge to span the
   viewport, then re-centers its body at a wider comfortable measure. */
.article--wide { width: 100vw; max-width: 100vw; margin-left: calc(50% - 50vw);
  margin-right: calc(50% - 50vw); padding: 0 1.5rem; }
.article--wide .article__head, .article--wide .figure, .article--wide .proof-body,
.article--wide .article__foot { max-width: 60rem; margin-left: auto; margin-right: auto; }
.article__head { margin-bottom: 1.8rem; }
.article__title { font-family: var(--ff-display); font-weight: 700;
  font-size: clamp(2rem, 5vw, 2.7rem); line-height: 1.1; letter-spacing: .004em;
  color: var(--ink); margin: .7rem 0 0; }
.byline { display: flex; align-items: center; gap: .6rem; margin-top: 1.1rem;
  font-family: var(--ff-mono); font-size: .74rem; letter-spacing: .08em;
  text-transform: uppercase; color: var(--steel); }
.byline__avatar { width: 26px; height: 26px; border-radius: 50%; background: var(--minium);
  color: #fff; display: grid; place-items: center; font-weight: 600; font-size: .74rem;
  font-family: var(--ff-ui); letter-spacing: 0; }
/* Term chips — a post's flat-taxonomy (tag) membership, resolved live. */
.chips { list-style: none; display: flex; flex-wrap: wrap; gap: .5rem; margin: .9rem 0 0; padding: 0; }
.chip { display: inline-flex; align-items: center; font-family: var(--ff-mono); font-size: .7rem;
  font-weight: 500; letter-spacing: .07em; text-transform: uppercase; color: var(--steel);
  text-decoration: none; padding: .22rem .6rem; border: 1px solid var(--rule); border-radius: 999px;
  transition: color .14s, border-color .14s; }
.chip:hover { color: var(--minium-deep); border-color: var(--minium); }
.proof .chips { margin: .7rem 0 0; }
.figure { margin: 0 0 2rem; }
.figure img { width: 100%; height: auto; display: block;
  border: 1px solid var(--rule); border-radius: var(--radius); }
.proof-body { font-family: var(--ff-display); color: var(--ink); }
.proof-body h2 { font-size: 1.4rem; font-weight: 600; margin: 2.2rem 0 .6rem; color: var(--ink); }
.proof-body h3 { font-size: 1.15rem; font-weight: 600; margin: 1.6rem 0 .5rem; color: var(--ink); }
.proof-body p { font-size: 1.14rem; line-height: 1.66; margin: 0 0 1.15rem; color: var(--ink-2); }
.proof-body a { color: var(--minium-deep); text-underline-offset: 2px; text-decoration-thickness: 1px; }
.proof-body strong { font-weight: 700; color: var(--ink); }
.proof-body em { font-style: italic; }
.proof-body blockquote { margin: 1.7rem 0; padding: .3rem 0 .3rem 1.4rem;
  border-left: 3px solid var(--minium); font-size: 1.24rem; font-style: italic; color: var(--ink); }
.proof-body ul, .proof-body ol { margin: 0 0 1.15rem; padding-left: 1.4rem; }
.proof-body li { font-size: 1.14rem; line-height: 1.6; margin-bottom: .35rem; }
.proof-body li::marker { color: var(--minium); }
.proof-body img { max-width: 100%; height: auto; border: 1px solid var(--rule); border-radius: var(--radius); }
.proof-body code { font-family: var(--ff-mono); font-size: .86em; background: var(--paper-sink);
  padding: .12em .38em; border-radius: 2px; }
.proof-body pre { background: var(--ink); color: #E7E8E2; padding: 1.1rem 1.2rem;
  border-radius: var(--radius); overflow: auto; font-size: .86rem; line-height: 1.6; margin: 0 0 1.3rem; }
.proof-body pre code { background: transparent; padding: 0; color: inherit; }
.proof-body hr { border: 0; border-top: 1px solid var(--rule); margin: 2rem 0; }
.proof-body .fp-image { margin: 1.7rem 0; }
.proof-body .fp-image img { display: block; }
.proof-body figcaption { margin-top: .5rem; font-size: .9rem; line-height: 1.5; color: var(--steel); }
.proof-body .fp-align-left { float: left; max-width: 50%; margin: .3rem 1.4rem 1rem 0; }
.proof-body .fp-align-right { float: right; max-width: 50%; margin: .3rem 0 1rem 1.4rem; }
.proof-body .fp-align-center { text-align: center; }
.proof-body .fp-align-center img { margin: 0 auto; }
.proof-body .fp-align-wide img, .proof-body .fp-align-full img { width: 100%; }
.proof-body .fp-gallery { display: grid; gap: .8rem; margin: 1.7rem 0; clear: both;
  grid-template-columns: repeat(var(--fp-columns, 3), minmax(0, 1fr)); }
.proof-body .fp-gallery .fp-image { margin: 0; }
.proof-body .fp-gallery img { width: 100%; }
.fp-gallery[data-columns="1"] { --fp-columns: 1; }
.fp-gallery[data-columns="2"] { --fp-columns: 2; }
.fp-gallery[data-columns="3"] { --fp-columns: 3; }
.fp-gallery[data-columns="4"] { --fp-columns: 4; }
.fp-gallery[data-columns="5"] { --fp-columns: 5; }
.fp-gallery[data-columns="6"] { --fp-columns: 6; }
.fp-gallery[data-columns="7"] { --fp-columns: 7; }
.fp-gallery[data-columns="8"] { --fp-columns: 8; }
/* Layouts: a row of cells, each sized by the block (docs/themes.md, "Layouts").
   The block sets --fp-gap / --fp-row-gap on the layout and --fp-cell-flex(-medium,-narrow)
   on a cell only when it has them; the defaults below fill in the rest. They are set on
   each element, not inherited, so a nested layout never takes its parent's values. */
.fp-layout {
  --fp-gap: 1.6rem; --fp-row-gap: var(--fp-gap);
  display: flex; gap: var(--fp-row-gap) var(--fp-gap); margin: 1.7rem 0; clear: both;
}
.fp-layout[data-wrap] { flex-wrap: wrap; }
.fp-layout[data-justify="center"] { justify-content: center; }
.fp-layout[data-justify="end"] { justify-content: flex-end; }
.fp-layout[data-justify="space-between"] { justify-content: space-between; }
.fp-layout[data-justify="space-around"] { justify-content: space-around; }
.fp-layout[data-justify="space-evenly"] { justify-content: space-evenly; }
.fp-layout[data-align="start"] { align-items: flex-start; }
.fp-layout[data-align="center"] { align-items: center; }
.fp-layout[data-align="end"] { align-items: flex-end; }
.fp-cell {
  --fp-cell-flex: 1 1 0%;
  --fp-cell-flex-medium: var(--fp-cell-flex);
  --fp-cell-flex-narrow: var(--fp-cell-flex-medium);
  flex: var(--fp-cell-flex); min-width: 0;
}
.fp-cell[data-align="start"] { align-self: flex-start; }
.fp-cell[data-align="center"] { align-self: center; }
.fp-cell[data-align="end"] { align-self: flex-end; }
.fp-cell[data-align="stretch"] { align-self: stretch; }
.fp-cell > :first-child { margin-top: 0; }
.fp-cell > :last-child { margin-bottom: 0; }
.fp-spacer { height: var(--fp-spacer-height, 2rem); }
/* Breakpoints: `medium` is 900px wide or less, `narrow` 640px or less. */
@media (max-width: 900px) {
  .fp-cell { flex: var(--fp-cell-flex-medium); }
  .fp-layout[data-stack="medium"] { flex-direction: column; }
  .fp-layout[data-stack="medium"] > .fp-cell { flex: 0 0 auto; align-self: stretch; }
}
@media (max-width: 640px) {
  .fp-cell { flex: var(--fp-cell-flex-narrow); }
  .fp-layout[data-stack="medium"], .fp-layout[data-stack="narrow"] { flex-direction: column; }
  .fp-layout[data-stack="medium"] > .fp-cell,
  .fp-layout[data-stack="narrow"] > .fp-cell { flex: 0 0 auto; align-self: stretch; }
}
.article__foot { max-width: var(--measure); margin: 2.6rem auto 0; }
.press-rule { height: 6px; margin-bottom: 1.6rem; opacity: .4;
  background-image: repeating-linear-gradient(90deg, var(--rule-ink) 0 1px, transparent 1px 12px); }
/* Widget areas — the sidebar rail beside the reading column, and a row above the colophon.
   The theme frames each widget (`.widget` + heading); the body arrives pre-rendered. */
.gauge--rail { max-width: 70rem; display: grid; grid-template-columns: minmax(0, 1fr) 15rem;
  gap: 3rem; align-items: start; }
.rail { display: flex; flex-direction: column; gap: 2rem; padding-top: .4rem; }
.widget__title { font-family: var(--ff-mono); font-size: .72rem; font-weight: 600;
  letter-spacing: .16em; text-transform: uppercase; color: var(--steel); margin: 0 0 .8rem;
  padding-bottom: .45rem; border-bottom: 1px solid var(--rule); }
.widget { font-size: .92rem; color: var(--ink-2); }
.widget p { margin: 0 0 .7rem; line-height: 1.55; }
.widget a { color: var(--ink); text-decoration: none; }
.widget a:hover { color: var(--minium-deep); }
.fp-widget-list, .fp-widget-menu ul, .fp-widget-pages ul { list-style: none; margin: 0; padding: 0; }
.fp-widget-list li, .fp-widget-menu li, .fp-widget-pages li { padding: .32rem 0; }
.fp-widget-menu ul ul, .fp-widget-pages ul ul { padding-left: .9rem; }
.fp-widget-list time { display: block; font-family: var(--ff-mono);
  font-size: .68rem; letter-spacing: .08em; text-transform: uppercase; color: var(--steel-2); }
.fp-widget-count { font-family: var(--ff-mono); font-size: .68rem; color: var(--steel-2); }
.fp-tag-cloud { display: flex; flex-wrap: wrap; gap: .3rem .7rem; align-items: baseline; margin: 0; }
.fp-widget-comment__author { font-weight: 600; color: var(--ink); }
.fp-widget-image { margin: 0; }
.fp-widget-image img { display: block; width: 100%; height: auto; border-radius: var(--radius); }
.fp-widget-image figcaption { font-family: var(--ff-mono); font-size: .7rem; color: var(--steel); margin-top: .4rem; }
.fp-newsletter__headline { font-weight: 600; color: var(--ink); }
.fp-newsletter__label { display: block; font-family: var(--ff-mono); font-size: .7rem; color: var(--steel); }
.fp-newsletter input { display: block; width: 100%; box-sizing: border-box; font: inherit; margin-top: .3rem;
  padding: .45rem .55rem; border: 1px solid var(--rule); border-radius: var(--radius); background: var(--paper-raise); }
.fp-newsletter button { margin-top: .5rem; font: inherit; font-size: .8rem; padding: .4rem .8rem;
  border: 1px solid var(--rule); border-radius: var(--radius); background: var(--paper-sink); color: var(--steel); }
.fp-newsletter__status, .fp-newsletter__privacy { font-family: var(--ff-mono); font-size: .68rem;
  color: var(--steel-2); margin: .5rem 0 0; }
.colophon-widgets { display: grid; grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
  gap: 2rem; padding: 1.8rem 0 .6rem; }
/* Colophon */
.colophon { margin-top: 3rem; padding: 2rem 0 3rem; }
.colophon__inner { display: flex; align-items: center; justify-content: space-between;
  flex-wrap: wrap; gap: 1rem; padding-top: 1.6rem; font-family: var(--ff-mono);
  font-size: .72rem; letter-spacing: .1em; text-transform: uppercase; color: var(--steel); }
.colophon a { color: var(--steel); text-decoration: none; }
.colophon a:hover { color: var(--minium-deep); }
.colophon__mark { display: inline-flex; align-items: center; gap: .5rem; }
@media (max-width: 900px) {
  .gauge--rail { grid-template-columns: minmax(0, 1fr); max-width: 52rem; }
  .rail { border-top: 1px solid var(--rule); padding-top: 2rem; }
}
@media (max-width: 640px) {
  .mastnav { gap: 1rem; }
  .proof__title a { font-size: 1.45rem; }
  .colophon__inner { justify-content: center; text-align: center; }
}
@media (prefers-reduced-motion: reduce) { * { transition: none !important; } }
{% endraw %}</style>
</head>
<body>
{%- macro widget_area(items) -%}{% for w in items %}<section class="widget widget--{{ w.kind }}">{% if w.title %}<h2 class="widget__title">{{ w.title }}</h2>{% endif %}{{ w.html | safe }}</section>{% endfor %}{%- endmacro -%}
{%- macro navtree(items, listid, flyout) -%}<ul class="navtree"{% if listid and flyout %} id="{{ listid }}"{% endif %}>{% for item in items %}{% set subid = listid ~ "-" ~ loop.index %}<li{% if item.children and flyout %} class="has-sub"{% endif %}>{% if item.href %}<a href="{{ item.href }}"{% if item.aria_current %} aria-current="page"{% endif %}{% if item.new_tab %} target="_blank" rel="noopener noreferrer"{% endif %}>{{ item.label }}</a>{% if item.children and flyout %}<button type="button" class="navsub-toggle" aria-expanded="false" aria-controls="{{ subid }}" aria-label="Show submenu for {{ item.label }}"><svg width="9" height="9" viewBox="0 0 10 10" aria-hidden="true"><path d="M1 3l4 4 4-4" stroke="currentColor" stroke-width="1.5" fill="none"/></svg></button>{% endif %}{% elif flyout and item.children %}<button type="button" class="navtree__label navsub-toggle" aria-expanded="false" aria-controls="{{ subid }}">{{ item.label }}<svg width="9" height="9" viewBox="0 0 10 10" aria-hidden="true" style="margin-left:.3rem"><path d="M1 3l4 4 4-4" stroke="currentColor" stroke-width="1.5" fill="none"/></svg></button>{% else %}<span class="navtree__label">{{ item.label }}</span>{% endif %}{% if item.children %}{{ navtree(item.children, subid, flyout) }}{% endif %}</li>{% endfor %}</ul>{%- endmacro -%}
<a class="skip" href="#main">Skip to content</a>
{% if preview_status %}<div class="preview-bar" role="status"><span class="preview-bar__tag">Preview</span><span class="preview-bar__msg">{{ preview_status }} &middot; a private draft, not the public page</span></div>
{% endif %}<div class="ruler" aria-hidden="true"></div>
<header class="masthead">
  <div class="gauge">
    <div class="masthead__mark" aria-hidden="true">
      <span class="regmark"><svg width="20" height="20" viewBox="0 0 20 20" fill="none"><circle cx="10" cy="10" r="6.2" stroke="currentColor" stroke-width="1.4"/><path d="M10 0v6.2M10 13.8V20M0 10h6.2M13.8 10H20" stroke="currentColor" stroke-width="1.4"/></svg></span>
    </div>
    {% if site.logo %}<a href="/" class="nameplate nameplate--logo"><img src="{{ site.logo }}" alt="{{ site.title }}"></a>
    {% else %}<a href="/" class="nameplate">{{ site.title }}</a>
    {% endif %}{% if site.tagline %}<p class="tagline">{{ site.tagline }}</p>{% endif %}
    <nav class="mastnav" aria-label="Primary" data-fp-disclosure>
      {% if nav.primary %}{{ navtree(nav.primary, "nav-primary", true) }}{% else %}<a href="/" {% if is_home %}aria-current="page"{% endif %}>Front page</a>{% endif %}
      {% if features.search %}<div id="fp-search"></div>{% endif %}
    </nav>
  </div>
</header>
<div class="ruler" aria-hidden="true"></div>
<main id="main">
  <div class="gauge{% block gauge_mod %}{% if widgets.sidebar %} gauge--rail{% endif %}{% endblock %}">
    <div class="column">
{% block main %}{% endblock %}
    </div>
    {% block rail %}{% if widgets.sidebar %}<aside class="rail" aria-label="Sidebar" data-fp-area="sidebar">{{ widget_area(widgets.sidebar) }}</aside>{% endif %}{% endblock %}
  </div>
</main>
<footer class="colophon">
  <div class="ruler" aria-hidden="true" style="opacity:.35"></div>
  <div class="gauge">
    {% if widgets.footer %}<div class="colophon-widgets" data-fp-area="footer">{{ widget_area(widgets.footer) }}</div>{% endif %}
    {% if nav.footer %}<nav class="colophon-nav" aria-label="Footer">{{ navtree(nav.footer, "nav-footer", false) }}</nav>
    {% else %}<div class="colophon__inner">
      <span class="colophon__mark"><span class="regmark"><svg width="13" height="13" viewBox="0 0 20 20" fill="none"><circle cx="10" cy="10" r="6.2" stroke="currentColor" stroke-width="1.6"/><path d="M10 1.5v5M10 13.5v5M1.5 10h5M13.5 10h5" stroke="currentColor" stroke-width="1.6"/></svg></span> &copy; {{ site.title }}</span>
      <span>Set in Ferropress</span>
    </div>{% endif %}
  </div>
</footer>
<script>{% raw %}
/* APG "Disclosure Navigation Menu (with top-level links)" controller. Progressive enhancement:
   marks <html> `fp-js` so the stylesheet switches from the no-JS hover/focus-within fallback to
   aria-expanded being the sole reveal. A submenu opens on button ACTIVATION (click/Enter/Space) or
   mouse hover — never on plain keyboard focus (a collapsed submenu is Tab-skipped; you activate to
   enter) — and closes on focus leaving the item, Escape (refocusing the button), or an outside click. */
(function () {
  document.documentElement.classList.add('fp-js');
  function setExpanded(btn, open) {
    if (!btn || (btn.getAttribute('aria-expanded') === 'true') === open) return;
    btn.setAttribute('aria-expanded', open ? 'true' : 'false');
  }
  document.querySelectorAll('[data-fp-disclosure]').forEach(function (nav) {
    nav.querySelectorAll('.navsub-toggle').forEach(function (btn) {
      var li = btn.closest('li');
      btn.addEventListener('click', function (e) {
        e.preventDefault();
        setExpanded(btn, btn.getAttribute('aria-expanded') !== 'true');
      });
      // Hover-open is a MOUSE-only enhancement: on touch, a tap's pointerenter would open the
      // submenu and the ensuing synthetic click would immediately toggle it shut, leaving the
      // child links unreachable (aria-expanded is the sole reveal once JS is active). Touch/pen
      // fall through to the click-toggle, which opens on the first tap.
      li.addEventListener('pointerenter', function (e) { if (e.pointerType === 'mouse') setExpanded(btn, true); });
      li.addEventListener('pointerleave', function (e) {
        if (e.pointerType === 'mouse' && !li.contains(document.activeElement)) setExpanded(btn, false);
      });
      li.addEventListener('focusout', function () {
        setTimeout(function () {
          if (!li.contains(document.activeElement) && !li.matches(':hover')) setExpanded(btn, false);
        }, 0);
      });
    });
    nav.addEventListener('keydown', function (e) {
      if (e.key !== 'Escape') return;
      var open = nav.querySelectorAll('.navsub-toggle[aria-expanded="true"]');
      if (!open.length) return;
      var btn = open[open.length - 1];
      setExpanded(btn, false);
      btn.focus();
      e.stopPropagation();
    });
  });
  document.addEventListener('click', function (e) {
    if (e.target.closest('[data-fp-disclosure]')) return;
    document.querySelectorAll('[data-fp-disclosure] .navsub-toggle[aria-expanded="true"]').forEach(function (b) {
      b.setAttribute('aria-expanded', 'false');
    });
  });
})();
/* Endless-scroll enhancement (progressive enhancement over the structural /page/{n} pager
   above — that pager is BOTH the no-JS/crawler fallback and this script's fetch source; no
   separate endpoint). Works identically on the home galley and a term archive, since both
   share this template and its data-fp-* hooks. Deliberately theme-agnostic (only data-fp-*
   selectors, no theme classes): a consuming theme that wants the same enhancement can copy
   this script verbatim into its own base template and keep it in sync from there — nothing
   here is specific to the built-in theme's own markup or styling.

   An IntersectionObserver sentinel placed just above the pager fetches the OLDER page's HTML
   (same-origin, plain GET), lifts its [data-fp-rows] children into THIS page's own list, and
   advances the pager's OWN [data-fp-next] href to that fetched page's — so scrolling can walk
   arbitrarily many pages, one fetch at a time, and the pager (if later un-hidden) always
   points at the CORRECT next page, never a stale/already-shown one. The pager stays visible
   and usable through every fetch attempt; it hides ONLY once a fetch actually SUCCEEDS
   (enhancement confirmed working), and reappears if a LATER fetch fails (graceful degrade
   back to manual pagination — no retry loop). It stays hidden once the listing is legitimately
   exhausted (a fetched page carried no further [data-fp-next]). Never steals focus — appended
   rows are inert, static content, exactly like the ones already on the page.

   Hiding the pager sets an INLINE `display` style, not the `hidden` IDL attribute — `hidden`
   only works through the UA stylesheet's `[hidden] { display: none }` rule, which loses to
   ANY author `display` declaration on the same element (both themes give the pager's own
   class `display: flex`), so `pagerNav.hidden = true` was a silent no-op. An inline style wins
   the cascade regardless of what a theme's stylesheet declares; restoring it to `''` (not
   `'flex'`) hands control back to the stylesheet rather than hardcoding a value here.

   Two more corrections past the FIRST successful fetch:
   - `history.replaceState` fires at the actual PAGE BOUNDARY, not when the fetch resolves —
     a one-shot IntersectionObserver on the newly-appended batch's FIRST row flips the address
     bar only once the reader has genuinely scrolled to it. This also fixes an auto-fetch at
     load (a short page 1 whose sentinel starts within the trigger margin) from silently
     rewriting the URL before any interaction, which would destroy the "/" history entry.
   - After a successful append, the sentinel is re-checked directly (`getBoundingClientRect`)
     and another fetch is chained immediately if it's still within the trigger margin — an
     IntersectionObserver callback only fires on a THRESHOLD CROSSING, so a target that was
     already intersecting and is STILL intersecting after the DOM mutation gets no further
     callback; without this, a short appended batch (few rows, no excerpts, a tall viewport)
     could strand the observer in an always-intersecting state with nothing left to trigger it. */
(function () {
  var rows = document.querySelector('[data-fp-rows]');
  var pagerNav = document.querySelector('[data-fp-pager]');
  var nextEl = document.querySelector('[data-fp-next]');
  if (!rows || !pagerNav || !nextEl || typeof IntersectionObserver === 'undefined') return;

  var sentinel = document.createElement('div');
  pagerNav.insertAdjacentElement('beforebegin', sentinel);

  var busy = false;

  function loadNext() {
    if (busy || !nextEl) return;
    var href = nextEl.getAttribute('href');
    busy = true;
    fetch(href, { headers: { 'Accept': 'text/html' } })
      .then(function (res) {
        if (!res.ok) throw new Error('fp-scroll: ' + res.status);
        return res.text();
      })
      .then(function (html) {
        var doc = new DOMParser().parseFromString(html, 'text/html');
        var fetchedRows = doc.querySelector('[data-fp-rows]');
        var firstNewRow = null;
        if (fetchedRows) {
          Array.prototype.slice.call(fetchedRows.children).forEach(function (li) {
            var adopted = document.adoptNode(li);
            rows.appendChild(adopted);
            if (!firstNewRow) firstNewRow = adopted;
          });
        }
        if (firstNewRow) {
          // Name THIS batch's URL only once its own first row is actually in view.
          var boundary = new IntersectionObserver(function (entries) {
            if (entries.some(function (entry) { return entry.isIntersecting; })) {
              history.replaceState(null, '', href);
              boundary.disconnect();
            }
          });
          boundary.observe(firstNewRow);
        }
        pagerNav.style.display = 'none'; // this fetch succeeded — enhancement is confirmed working
        var fetchedNext = doc.querySelector('[data-fp-next]');
        busy = false;
        if (fetchedNext) {
          // Keep the (now-hidden) pager's own link truthful, so a LATER failure can
          // un-hide it pointing at the page that actually failed, not a stale one.
          nextEl.setAttribute('href', fetchedNext.getAttribute('href'));
          // The append may not have pushed the sentinel out of the trigger margin (a short
          // batch on a tall viewport) — re-check directly and keep chaining rather than
          // waiting for an IntersectionObserver callback that a still-intersecting target
          // will never receive. Only on success: a failure leaves the visible fallback pager
          // in control instead of retrying in a loop.
          var rect = sentinel.getBoundingClientRect();
          if (rect.top < window.innerHeight + 400) loadNext();
        } else {
          nextEl = null; // exhausted — nothing further to fetch
          observer.disconnect();
        }
      })
      .catch(function () {
        // A network/server fault — fall back to the visible, manual pager (pointing at
        // whichever page actually failed) rather than silently stalling with no way forward.
        pagerNav.style.display = '';
        busy = false;
        observer.disconnect();
      });
  }

  var observer = new IntersectionObserver(
    function (entries) {
      if (entries.some(function (entry) { return entry.isIntersecting; })) loadNext();
    },
    { rootMargin: '400px' },
  );
  observer.observe(sentinel);
})();
{% endraw %}</script>
<script type="module">
import init from '/_fp/islands/ferropress_islands.js';
init({ module_or_path: '/_fp/islands/ferropress_islands_bg.wasm' });
</script>
</body>
</html>
"##;

/// A single post/page: the dateline slug-line, headline, optional byline (posts
/// only) + featured image, the rendered proof body, and the comments island mount.
pub const SINGLE_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    <article>
      <header class="article__head">
        {% if dateline or kicker %}<span class="slugline">{% if dateline %}<b>{{ dateline }}</b>{% endif %}{% if dateline and kicker %}<span class="dot"></span>{% endif %}{% if kicker %}{{ kicker }}{% endif %}</span>{% endif %}
        <h1 class="article__title">{{ title }}</h1>
        {% if author %}<div class="byline"><span class="byline__avatar" aria-hidden="true">{{ author_initials }}</span> By {{ author }}</div>{% endif %}
        {% set cats = terms | selectattr("hierarchical") | list %}{% set tags = terms | rejectattr("hierarchical") | list %}
        {% if cats %}<p class="filed">Filed under {% for term in cats %}<a href="{{ term.href }}" rel="category">{{ term.name }}</a>{% if not loop.last %}, {% endif %}{% endfor %}</p>{% endif %}
        {% if tags %}<ul class="chips">{% for term in tags %}<li><a class="chip" href="{{ term.href }}" rel="tag">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}
      </header>
      {% if featured_image %}<figure class="figure"><img src="{{ featured_image }}" alt="{{ title }}" loading="lazy"></figure>{% endif %}
      <div class="proof-body">{{ body | safe }}</div>
      <div class="article__foot">
        <div class="press-rule" aria-hidden="true"></div>
        {% if not preview_status %}<div id="fp-comments"></div>{% endif %}
      </div>
    </article>
{% endblock %}
"##;

/// The front page: a galley of published posts (newest first), each a slug-line, its
/// categories ("filed under"), headline link, excerpt, tag chips, and — when the post has a
/// featured image — a thumbnail. Falls back to an empty-state line when there are none.
pub const HOME_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    {% if archive %}
    <header class="archive-head">
      <p class="eyebrow">{% if archive.kind == "date" %}Set in type · {% endif %}{{ archive.total }} {% if archive.total == 1 %}Proof{% else %}Proofs{% endif %} on file</p>
      <h1 class="archive-head__title">{{ archive.name }}</h1>
      {% if archive.description %}<p class="archive-head__desc">{{ archive.description }}</p>{% endif %}
    </header>
    {% else %}
    <p class="eyebrow">Latest from the galley</p>
    {% endif %}
    {% if posts %}
    <ol class="galley" data-fp-rows>
      {% for post in posts %}
      {% set cats = post.terms | selectattr("hierarchical") | list %}{% set tags = post.terms | rejectattr("hierarchical") | list %}
      <li class="proof{% if post.featured_image %} proof--figure{% endif %}">
        <div class="proof__text">
        <span class="slugline">{% if post.dateline %}<b>{{ post.dateline }}</b>{% endif %}{% if post.dateline and post.author %}<span class="dot"></span>{% endif %}{% if post.author %}{{ post.author }}{% endif %}</span>
        {% if cats %}<p class="filed">Filed under {% for term in cats %}<a href="{{ term.href }}" rel="category">{{ term.name }}</a>{% if not loop.last %}, {% endif %}{% endfor %}</p>{% endif %}
        <h2 class="proof__title"><a href="{{ post.url }}">{{ post.title }}</a></h2>
        {% if post.excerpt %}<p class="proof__excerpt">{{ post.excerpt }}</p>{% endif %}
        {% if tags %}<ul class="chips">{% for term in tags %}<li><a class="chip" href="{{ term.href }}" rel="tag">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}
        <a class="proof__more" href="{{ post.url }}">Read the proof &rarr;</a>
        </div>
        {% if post.featured_image %}<a class="proof__thumb" href="{{ post.url }}" tabindex="-1" aria-hidden="true"><img src="{{ post.featured_image }}" alt="" loading="lazy"></a>{% endif %}
      </li>
      {% endfor %}
    </ol>
    {% else %}
    {% if archive %}<p class="empty">No proofs filed under {{ archive.name }} yet.</p>{% else %}<p class="empty">Nothing set in type yet.</p>{% endif %}
    {% endif %}
    {% if pager %}
    <nav class="leaf" aria-label="Pagination" data-fp-pager>
      {% if pager.newer %}<a href="{{ pager.newer }}">&larr; Newer type</a>{% else %}<span class="spent">Front of the galley</span>{% endif %}
      {% if pager.older %}<a href="{{ pager.older }}" data-fp-next>Older type &rarr;</a>{% else %}<span class="spent">End of the galley</span>{% endif %}
    </nav>
    {% endif %}
{% endblock %}
"##;

/// The full-width **page** template ([`PAGE_WIDE_TEMPLATE`]): structurally identical to
/// [`SINGLE_SRC`] and consuming the IDENTICAL `SingleCtx`, differing only in the article's
/// `article--wide` class — so a Page that selects it breaks out of the reading gauge to a
/// full-width layout while every context variable (`is_home`, `preview_status`, byline,
/// dateline, featured image) composes exactly as on the default template.
pub const PAGE_WIDE_SRC: &str = r##"{% extends "base.html" %}
{% block gauge_mod %}{% endblock %}
{% block rail %}{% endblock %}
{% block main %}
    <article class="article--wide">
      <header class="article__head">
        {% if dateline or kicker %}<span class="slugline">{% if dateline %}<b>{{ dateline }}</b>{% endif %}{% if dateline and kicker %}<span class="dot"></span>{% endif %}{% if kicker %}{{ kicker }}{% endif %}</span>{% endif %}
        <h1 class="article__title">{{ title }}</h1>
        {% if author %}<div class="byline"><span class="byline__avatar" aria-hidden="true">{{ author_initials }}</span> By {{ author }}</div>{% endif %}
        {% set cats = terms | selectattr("hierarchical") | list %}{% set tags = terms | rejectattr("hierarchical") | list %}
        {% if cats %}<p class="filed">Filed under {% for term in cats %}<a href="{{ term.href }}" rel="category">{{ term.name }}</a>{% if not loop.last %}, {% endif %}{% endfor %}</p>{% endif %}
        {% if tags %}<ul class="chips">{% for term in tags %}<li><a class="chip" href="{{ term.href }}" rel="tag">{{ term.name }}</a></li>{% endfor %}</ul>{% endif %}
      </header>
      {% if featured_image %}<figure class="figure"><img src="{{ featured_image }}" alt="{{ title }}" loading="lazy"></figure>{% endif %}
      <div class="proof-body">{{ body | safe }}</div>
      <div class="article__foot">
        <div class="press-rule" aria-hidden="true"></div>
        {% if not preview_status %}<div id="fp-comments"></div>{% endif %}
      </div>
    </article>
{% endblock %}
"##;

/// The not-found page ([`NOT_FOUND_TEMPLATE`]): the shared chrome around a short "not on file"
/// notice naming the requested `path`, with a way back to the front page. Its context is the
/// shared chrome fields plus `title` and `path` (`site.noindex` is always set — a miss is never
/// indexable).
pub const NOT_FOUND_SRC: &str = r##"{% extends "base.html" %}
{% block main %}
    <article>
      <header class="article__head">
        <span class="slugline"><b>404</b><span class="dot"></span>Not on file</span>
        <h1 class="article__title">{{ title }}</h1>
      </header>
      <div class="proof-body">
        <p>Nothing is set in type at <code>{{ path }}</code>. It may have moved, or it never existed.</p>
        <p><a href="/">Return to the front page &rarr;</a></p>
      </div>
    </article>
{% endblock %}
"##;
