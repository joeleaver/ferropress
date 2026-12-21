//! The built-in theme's stylesheet, inlined into [`super::BASE_SRC`]'s `<style>` (a
//! macro, so `concat!` can splice it into the template at compile time).

/// The stylesheet's text.
macro_rules! builtin_stylesheet {
    () => {
        r##"@import url('https://fonts.googleapis.com/css2?family=Zilla+Slab:ital,wght@0,400;0,500;0,600;0,700;1,400;1,500&family=IBM+Plex+Sans:wght@400;500;600&family=IBM+Plex+Mono:wght@400;500&display=swap');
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
.slugline a, .byline a { color: inherit; text-decoration: none; }
.slugline a:hover, .byline a:hover { color: var(--minium-deep); text-decoration: underline;
  text-underline-offset: 3px; }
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
.proof-body .fp-text-left { text-align: left; }
.proof-body .fp-text-center { text-align: center; }
.proof-body .fp-text-right { text-align: right; }
.proof-body .fp-text-justify { text-align: justify; }
.proof-body .fp-button-wrap { margin: 1.5rem 0; }
.proof-body .fp-button-center { text-align: center; }
.proof-body .fp-button-right { text-align: right; }
.proof-body .fp-button { display: inline-block; padding: .62rem 1.3rem; border-radius: var(--radius);
  background: var(--minium); color: #fff; font-family: var(--ff-ui); font-weight: 600;
  line-height: 1.3; text-decoration: none; }
.proof-body a.fp-button:hover, .proof-body a.fp-button:focus-visible { background: var(--minium-deep); color: #fff; }
.proof-body .fp-cell > .fp-button-wrap { margin: 0; }
.proof-body .fp-embed { margin: 1.7rem 0; }
.proof-body .fp-embed-video iframe { background: #000; border-radius: var(--radius); }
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
/* A layout wider than the text, centred on it (beside a sidebar there is no room to take). */
.gauge:not(.gauge--rail) .proof-body > .fp-layout[data-width] {
  --fp-layout-width: max(100%, min(60rem, 100vw - 3rem));
  width: var(--fp-layout-width); margin-left: calc(50% - var(--fp-layout-width) / 2);
}
.gauge:not(.gauge--rail) .proof-body > .fp-layout[data-width="full"] {
  --fp-layout-width: max(100%, 100vw - 3rem);
}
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
/* Forms (docs/themes.md, "Forms"): core's markup, in the letterpress palette. The help and
   error lines are paragraphs, so they are scoped to `.fp-form` to win over `.proof-body p`. */
.fp-form { position: relative; margin: 1.7rem 0; }
.fp-field { margin: 0 0 1.1rem; padding: 0; border: 0; min-width: 0; }
.fp-field__label { display: block; margin-bottom: .3rem; font-family: var(--ff-mono);
  font-size: .72rem; letter-spacing: .08em; text-transform: uppercase; color: var(--steel); }
.fp-field__required { margin-left: .2em; color: var(--minium); }
.fp-field__input { font: inherit; color: var(--ink); }
input.fp-field__input:not([type="checkbox"]):not([type="radio"]), select.fp-field__input,
textarea.fp-field__input { display: block; width: 100%; padding: .55rem .65rem;
  border: 1px solid var(--rule); border-radius: var(--radius); background: var(--paper-raise); }
.fp-field__input:focus-visible { outline: 2px solid var(--minium); outline-offset: 1px; }
.fp-field__input[aria-invalid="true"] { border-color: var(--minium-deep); }
.fp-field--checkbox { display: flex; align-items: baseline; gap: .5rem; }
.fp-field--checkbox .fp-field__label { display: inline; margin: 0; font-family: var(--ff-ui);
  font-size: 1rem; letter-spacing: 0; text-transform: none; color: var(--ink-2); }
.fp-field__options { display: grid; gap: .3rem; }
.fp-field__option { display: flex; align-items: baseline; gap: .45rem; }
.fp-form .fp-field__help { margin: .3rem 0 0; font-size: .85rem; color: var(--steel); }
.fp-form .fp-field__error { margin: .3rem 0 0; font-size: .85rem; color: var(--minium-deep); }
.fp-form__submit { font-family: var(--ff-mono); font-size: .78rem; letter-spacing: .12em;
  text-transform: uppercase; padding: .6rem 1.2rem; border: 0; border-radius: var(--radius);
  background: var(--minium-deep); color: #fff; cursor: pointer; }
.fp-form__submit:hover { background: var(--minium); }
.fp-form__submit:disabled { opacity: .55; cursor: default; }
.fp-form__status { color: var(--ink); }
.fp-form__status:not(:empty) { margin-top: .8rem; }
.fp-form--closed .fp-form__status, .fp-form--sent .fp-form__status { font-weight: 600; }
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
/* Search — the results page's box and list, and the Search widget's box: plain GET forms
   to /?s=. */
.search-form, .fp-widget-search { display: flex; gap: .45rem; margin: 0 0 1.6rem; }
.fp-widget-search { margin: 0; }
.search-form input, .fp-widget-search__input { flex: 1; min-width: 0; font: inherit; font-family: var(--ff-ui);
  font-size: 1rem; padding: .5rem .65rem; border: 1px solid var(--rule); border-radius: var(--radius);
  background: var(--paper-raise); color: var(--ink); }
.fp-widget-search__input { font-size: .9rem; padding: .4rem .55rem; }
.search-form input:focus-visible, .fp-widget-search__input:focus-visible,
.search-form button:focus-visible, .fp-widget-search__button:focus-visible {
  outline: 2px solid var(--minium); outline-offset: 1px; }
.search-form button, .fp-widget-search__button { font-family: var(--ff-mono); font-size: .72rem;
  letter-spacing: .12em; text-transform: uppercase; padding: .5rem 1rem; border: 0;
  border-radius: var(--radius); background: var(--minium-deep); color: #fff; cursor: pointer; }
.fp-widget-search__button { padding: .4rem .7rem; font-size: .66rem; }
.search-form button:hover, .fp-widget-search__button:hover { background: var(--minium); }
.search-results { list-style: none; margin: 0; padding: 0; font-family: var(--ff-ui); }
.search-results li { padding: 1rem 0; border-bottom: 1px solid var(--rule); }
/* The results sit in .proof-body: two classes outrank its `p` and `a` rules. */
.search-results .search-results__title { font-family: var(--ff-display); font-size: 1.25rem; font-weight: 600;
  color: var(--ink); text-decoration: none; }
.search-results .search-results__title:hover { color: var(--minium-deep); }
.search-results__date a { color: inherit; text-decoration: none; }
.search-results__date a:hover { color: var(--minium-deep); }
.search-results .filed { margin: .35rem 0 0; font-size: .7rem; line-height: 1.5; color: var(--steel-2); }
.search-results__date { display: block; font-family: var(--ff-mono); font-size: .68rem;
  letter-spacing: .08em; text-transform: uppercase; color: var(--steel-2); margin-top: .2rem; }
.search-results .search-results__excerpt { margin: .4rem 0 0; font-size: .95rem; color: var(--ink-2); }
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
"##
    };
}
