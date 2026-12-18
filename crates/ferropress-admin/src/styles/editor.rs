//! The post and page editor (`design/revamp/editor.css`), inside the shell with
//! the sidebar folded to a rail: the top bar and the formatting toolbar (sticky
//! together), the writing sheet — no card, the text column at a reading measure
//! in the display serif — its word-count foot line, and the settings panel at the
//! right. Below 1100px the panel slides over the sheet; below 900px the bar drops
//! its button words and the toolbar wraps.
//!
//! Also the old one-line meta strip (`.editor__meta`, `.metaitem`), which the menu
//! editor still uses.

pub(super) const EDITOR_CSS: &str = r#"
/* ── Layout: the work column and the settings panel ──────────────── */
.ed { --ed-col: 42rem; display: grid; grid-template-columns: minmax(0, 1fr) auto; min-height: calc(100vh - 1rem); }
.ed__work { min-width: 0; display: flex; flex-direction: column; }

/* The top bar and the toolbar stick together at the top of the panel. */
.ed__top {
  position: sticky; top: 0; z-index: 20; background: var(--paper);
  border-radius: var(--radius-lg) 0 0 0;
}
.ed__top .masthead { position: static; background: transparent; }
.ed .masthead__bar {
  flex-wrap: nowrap; gap: .5rem; min-height: 3.5rem; padding: .55rem 1.25rem .55rem 1.5rem;
  border-bottom: 1px solid var(--rule);
}
.ed .masthead__bar .btn { width: auto; }
.ed__toggle[aria-pressed="true"] { background: var(--paper-hover); color: var(--ink); }

/* ── Toolbar: one quiet row, grouped, starting where the text column does.
   It may run on past the column's right edge, and wraps when the space ends. ── */
.tb { position: relative; display: flex; padding: .35rem .75rem .35rem max(1.5rem, (100% - var(--ed-col)) / 2); border-bottom: 1px solid var(--rule); }
.tb__row { display: flex; flex-wrap: wrap; align-items: center; gap: .15rem .1rem; min-width: min(100%, var(--ed-col)); }
.tb__sep { width: 1px; height: 1.2rem; margin: 0 .35rem; background: var(--rule-strong); flex: none; }
.tb__right { margin-left: auto; display: flex; align-items: center; gap: .1rem; }
.tool {
  display: inline-grid; place-items: center; min-width: 2rem; height: 2rem; padding: 0 .4rem; flex: none;
  border: 0; border-radius: var(--radius); background: transparent; color: var(--ink-2);
  font-family: var(--ff-ui); font-size: .92rem; line-height: 1;
}
.tool:hover { background: var(--paper-hover); color: var(--ink); }
.tool:disabled { color: var(--steel-2); background: transparent; cursor: default; }
.tb .tool.is-on { background: var(--paper-sink); color: var(--minium); }
.tool b { font-weight: 700; }
.tool--italic i { font-family: var(--ff-display); font-size: 1rem; }
.tool--mono { font-family: var(--ff-mono); font-size: .8rem; font-weight: 600; }
.tool .icon { width: 16px; height: 16px; stroke-width: 1.8; }
/* The text-colour button: an A over a bar in the colour of the text at the caret. */
.colorpick { display: contents; }
.tool--color { gap: 1px; align-content: center; }
.tool--color b { font-weight: 600; font-size: .9rem; }
.tool__bar { display: block; width: 14px; height: 3px; border-radius: 1px; box-shadow: inset 0 0 0 1px var(--rule-strong); }
.tool__bar--none { background: transparent; }
.blocktype {
  height: 2rem; padding: 0 1.6rem 0 .55rem; flex: none; border: 1px solid transparent; border-radius: var(--radius);
  background: transparent; color: var(--ink); font: inherit; font-size: .86rem; cursor: pointer;
  appearance: none; -webkit-appearance: none;
  background-image: linear-gradient(45deg, transparent 50%, var(--steel) 50%), linear-gradient(135deg, var(--steel) 50%, transparent 50%);
  background-position: right .75rem top 55%, right .5rem top 55%;
  background-size: .25rem .25rem; background-repeat: no-repeat;
}
.blocktype:hover { background-color: var(--paper-hover); }
.blocktype:disabled { opacity: .45; cursor: default; background-color: transparent; }
.blocktype--size { max-width: 12rem; text-overflow: ellipsis; }
.blocktype--size[data-missing="true"] { color: var(--minium-deep); }
.blocktype option { background: var(--paper-raise); color: var(--ink); }

/* The error banner: what the last save refused. The menu and term editors
   share the class and keep its plain look; the post editor boxes it above
   the text. */
.editor__error { max-width: calc(var(--measure) + 6rem); margin: 0 auto 1rem; color: var(--minium-deep); font-size: .88rem; text-align: center; }
.ed .editor__error {
  text-align: left;
  max-width: var(--ed-col); width: calc(100% - 3rem); margin: 1.25rem auto 0; padding: .6rem .8rem;
  border: 1px solid var(--minium-line); border-radius: var(--radius); background: var(--minium-wash);
  color: var(--minium-deep); font-size: .88rem;
}

/* The banner's message, repeated in the panel that may cover it. */
.panelx__notice {
  margin: .9rem 1.1rem 0; padding: .55rem .7rem; border: 1px solid var(--minium-line);
  border-radius: var(--radius); background: var(--minium-wash); color: var(--minium-deep); font-size: .84rem;
}

/* ── The writing surface ──────────────────────────────────────────── */
.sheet { flex: 1; padding: 3rem 1.5rem 6rem; }
.sheet__col { max-width: var(--ed-col); margin: 0 auto; }
/* The document, when the last failed save named it. */
.sheet--invalid .sheet__col { outline: 2px solid var(--minium); outline-offset: 1rem; border-radius: var(--radius); }
/* The title: a one-row textarea that wraps a long title and grows with it.
   Its wrapper mirrors the text (`data-value`) into an invisible twin in the
   same grid cell; the twin sets the cell's height, so the field is always as
   tall as its lines. Both are set alike, so they wrap at the same places. */
.sheet__title-wrap { display: grid; grid-template-columns: minmax(0, 1fr); }
.sheet__title-wrap::after { content: attr(data-value) " "; visibility: hidden; }
.sheet__title, .sheet__title-wrap::after {
  grid-area: 1 / 1; display: block; width: 100%; border: 0; padding: 0; margin: 0;
  font: 700 2.5rem/1.12 var(--ff-display); letter-spacing: -.005em;
  white-space: pre-wrap; overflow-wrap: break-word;
}
.sheet__title { background: transparent; color: var(--ink); resize: none; overflow: hidden; }
.sheet__title::placeholder { color: var(--steel-2); }
.sheet__title:focus { outline: none; }

/* The entry's address under the title, its slug editable in place. */
.permalink {
  display: flex; flex-wrap: wrap; align-items: center; gap: .35rem; margin: .7rem 0 2.2rem;
  font-size: .84rem; color: var(--steel);
}
.permalink code { font: .82rem var(--ff-mono); color: var(--ink-2); overflow-wrap: anywhere; }
.permalink button {
  border: 0; background: none; padding: .1rem .3rem; border-radius: 3px; color: var(--steel); font-size: .82rem;
}
.permalink button:hover { background: var(--paper-hover); color: var(--ink); }
.permalink__link { min-width: 0; color: inherit; text-decoration: none; overflow-wrap: anywhere; }
.permalink__link:hover code { color: var(--minium); text-decoration: underline; text-underline-offset: 3px; }
.permalink__edit { display: inline-flex; align-items: center; gap: .1rem; min-width: 0; }
.permalink__input {
  /* As wide as the slug (where the browser can size a field to its text). */
  field-sizing: content; min-width: 12rem; max-width: 100%;
  height: 1.7rem; padding: 0 .4rem; border: 1px solid var(--rule-strong); border-radius: var(--radius);
  background: var(--paper-raise); color: var(--ink); font: .82rem var(--ff-mono);
}
.permalink__input:focus { outline: 2px solid var(--minium); outline-offset: 0; border-color: transparent; }
.permalink .permalink__done { margin-left: .3rem; color: var(--minium); font-weight: 500; }

/* The top bar's saved state: a dot and a few words, from the real save state. */
.savestate { display: inline-flex; align-items: center; gap: .45rem; color: var(--steel); font-size: .84rem; white-space: nowrap; }
.savestate::before { content: ""; flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--green); }
.savestate--dirty::before { background: var(--ochre); }
.savestate--saving::before { background: var(--steel-2); }
.savestate--new::before { background: transparent; box-shadow: inset 0 0 0 1.5px var(--steel-2); }

/* The editor's own content (rinch-editor-view's `[data-pm-editor]`): set in the
   reading serif on the page itself. Scoped under .sheet so these out-specify the
   editor's injected defaults, every colour of which is replaced by a token here. */
.sheet [data-pm-editor] {
  --rinch-editor-bg: transparent;
  --rinch-editor-caret-color: var(--ink);
  --rinch-editor-selection-bg: var(--minium-wash);
  --rinch-editor-node-selection-bg: var(--minium-wash);
  --rinch-editor-node-outline: var(--minium);
  --rinch-editor-placeholder-color: var(--steel-2);
  --rinch-editor-drop-caret-color: var(--minium);
  --rinch-editor-preedit-bg: var(--paper-sink);
  --rinch-editor-preedit-underline: var(--ink-2);
  font-family: var(--ff-display); font-size: 1.15rem; line-height: 1.7; color: var(--ink-2);
  min-height: 14rem; padding: 0; border: 0; border-radius: 0; box-shadow: none; outline: none;
}
.sheet [data-pm-editor] p { margin: 0 0 1.15rem; }
.sheet [data-pm-editor] :is(h1, h2, h3, h4) { color: var(--ink); line-height: 1.2; }
.sheet [data-pm-editor] h1 { font-size: 2rem; font-weight: 700; margin: 2.2rem 0 .8rem; }
.sheet [data-pm-editor] h2 { font-size: 1.5rem; font-weight: 600; margin: 2.2rem 0 .7rem; }
.sheet [data-pm-editor] h3 { font-size: 1.25rem; font-weight: 600; margin: 1.8rem 0 .6rem; }
.sheet [data-pm-editor] h4 { font-size: 1.1rem; font-weight: 600; margin: 1.5rem 0 .5rem; }
.sheet [data-pm-editor] :is(h5, h6) { color: var(--steel); font-size: 1rem; }
.sheet [data-pm-editor] a { color: var(--minium); text-underline-offset: 3px; }
.sheet [data-pm-editor] blockquote {
  margin: 1.8rem 0; padding: .1rem 0 .1rem 1.3rem; border-left: 3px solid var(--minium);
  font-size: 1.28rem; font-style: italic; color: var(--ink);
}
.sheet [data-pm-editor] blockquote p { margin: 0; }
.sheet [data-pm-editor] :is(ul, ol) { margin: 0 0 1.15rem; padding-left: 1.3rem; }
.sheet [data-pm-editor] li { margin-bottom: .3rem; }
.sheet [data-pm-editor] li p { margin: 0; }
.sheet [data-pm-editor] code {
  font-family: var(--ff-mono); font-size: .86em; padding: .1em .35em; border-radius: 3px;
  background: var(--paper-sink); color: var(--ink);
}
.sheet [data-pm-editor] pre {
  margin: 1.4rem 0; padding: 1rem 1.1rem; border-radius: var(--radius-lg); background: var(--paper-sink);
  font: .86rem/1.6 var(--ff-mono); color: var(--ink); overflow-x: auto;
}
.sheet [data-pm-editor] pre code { padding: 0; background: none; font-size: inherit; }
.sheet [data-pm-editor] mark { background: var(--ochre-wash); color: var(--ink); }
.sheet [data-pm-editor] hr { border-top-color: var(--rule-strong); }
.sheet [data-pm-editor] :is(table, th, td) { border-color: var(--rule-strong); }
.sheet [data-pm-editor] th { background: var(--paper-sink); color: var(--ink); }
.sheet [data-pm-editor] [data-pm-type="embed"]:empty { border-color: var(--rule-strong); }
.sheet [data-pm-placeholder] { color: var(--steel-2); }
/* An inserted image keeps its stored size, but never draws wider than the column
   (a 1600px photo otherwise pushes the whole admin sideways). */
.sheet [data-pm-editor] img { max-width: 100%; height: auto; border-radius: var(--radius); }

/* The foot line: how long the text is. */
.ed__foot {
  position: sticky; bottom: 0; display: flex; justify-content: center; gap: 1.25rem;
  padding: .45rem 1.5rem; border-top: 1px solid var(--rule); background: var(--paper);
  color: var(--steel); font-size: .8rem; font-variant-numeric: tabular-nums;
}

/* ── Settings panel ───────────────────────────────────────────────── */
.panelx {
  align-self: start; position: sticky; top: .5rem; width: 20rem; height: calc(100vh - 1rem); overflow-y: auto;
  border-left: 1px solid var(--rule); background: var(--paper-raise); color: var(--ink-2);
}
.panelx__head {
  display: flex; align-items: center; justify-content: space-between; min-height: 3.5rem;
  padding: .55rem .75rem .55rem 1.1rem; border-bottom: 1px solid var(--rule);
}
.panelx__head h2 { margin: 0; font: 600 1.05rem var(--ff-display); color: var(--ink); }
.fp-admin .panelx__close { color: var(--steel); }
.fp-admin .panelx__close:hover { background: var(--paper-hover); color: var(--ink); }
.sect { padding: 1rem 1.1rem 1.1rem; border-bottom: 1px solid var(--rule); }
.sect h3, .sect > .field > .field__label, .panelx .termcheck__legend {
  display: block; margin: 0 0 .7rem; padding: 0; font: 600 .86rem var(--ff-ui);
  letter-spacing: 0; text-transform: none; color: var(--ink);
}
.panelx .field { margin: 0 0 .9rem; }
.panelx .field:last-child { margin-bottom: 0; }
/* One track that may shrink below its content: a long option label (a Parent title, a
   template the theme lacks) ellipsizes in its select rather than widening the panel. */
.panelx .field-stack { display: grid; grid-template-columns: minmax(0, 1fr); gap: .9rem; }
.panelx .field-stack .field { margin: 0; }
/* Labels inside a section wear the admin's field label (sentence case,
   .86rem, ink-2), raw ones and rinch's alike: `.fp-admin` outranks the
   skin's older uppercase rule. A field that follows the section's own
   heading is one of several, so its label is a label, not a second heading. */
.panelx .field__label,
.sect h3 ~ .field > .field__label,
.fp-admin .panelx :is(.rinch-select__label, .rinch-number-input__label, .rinch-text-input__label) {
  display: block; margin: 0 0 .3rem; font-size: .86rem; font-weight: 500;
  letter-spacing: 0; text-transform: none; color: var(--ink-2);
}
.ctl {
  width: 100%; height: 2.1rem; padding: 0 .6rem; border: 1px solid var(--rule-strong); border-radius: var(--radius);
  background: var(--paper); color: var(--ink); font: inherit; font-size: .86rem;
  color-scheme: light dark;
}
.ctl:focus { outline: none; border-color: var(--minium); }
.ctl::placeholder { color: var(--steel-2); }
.ctl:disabled { color: var(--steel); background: var(--paper-sink); }
.ctl--mono { font-family: var(--ff-mono); font-size: .8rem; }
.fp-admin .panelx .rinch-select__input {
  width: 100%; height: 2.1rem; padding: 0 .6rem; font-family: var(--ff-ui); font-size: .86rem;
  background: var(--paper); border-color: var(--rule-strong);
}
.fp-admin .panelx .rinch-select__option { font-family: var(--ff-ui); font-size: .86rem; }
.fp-admin .panelx .rinch-number-input__input { width: 6rem; text-align: left; border-bottom-width: 1px; padding: .4rem .6rem; background: var(--paper); }
.hint { margin: .45rem 0 0; font-size: .78rem; line-height: 1.45; color: var(--steel); }
.ctl--area { height: auto; padding: .45rem .6rem; line-height: 1.45; resize: vertical; }
/* A hint with a count at its end (the excerpt's "N / 1000"). */
.hint--split { display: flex; justify-content: space-between; gap: .75rem; }
.count { flex: none; font-variant-numeric: tabular-nums; color: var(--steel-2); }
.count--over { color: var(--minium); }
/* The panel's last section (Move to trash) closes it without a rule. */
.sect--last { border-bottom: 0; }
.trashbtn { display: inline-flex; align-items: center; gap: .4rem; padding-left: 0; }
.pubdate { display: flex; align-items: center; gap: .75rem; min-height: 2.1rem; }
.pubdate__now { font-size: .88rem; color: var(--ink); }
.linkbtn {
  border: 0; background: none; padding: .2rem 0; color: var(--minium); font: inherit;
  font-size: .84rem; font-weight: 500;
}
.linkbtn:hover { color: var(--minium-deep); text-decoration: underline; text-underline-offset: 3px; }
.linkbtn:disabled { color: var(--steel-2); text-decoration: none; cursor: default; }
.field > .linkbtn { margin-top: .35rem; }
/* A field the last failed save named: its label and control in minium. */
.panelx .field--invalid > .field__label, .panelx .sect h3 ~ .field--invalid > .field__label,
.panelx .field--invalid :is(.rinch-select__label, .rinch-number-input__label) { color: var(--minium-deep); }
.panelx .field--invalid .ctl,
.fp-admin .panelx .field--invalid :is(.rinch-select__input, .btn) {
  border-color: var(--minium); box-shadow: 0 0 0 1px var(--minium);
}
.panelx__terms--invalid { outline: 2px solid var(--minium); outline-offset: -2px; }

/* Featured image. */
.feat { display: block; width: 100%; aspect-ratio: 16 / 9; object-fit: cover; border-radius: var(--radius); background: var(--paper-sink); }
.feat__actions { display: flex; gap: .4rem; margin-top: .55rem; }
.feat__actions .btn, .feat__set { padding: .35rem .7rem; font-size: .82rem; }
.btn--danger-text { color: var(--minium-deep); }
.btn--danger-text:hover { color: var(--minium-deep); background: var(--minium-wash); }

/* ── Taxonomy panels (Categories/Tags, posts only) in the settings panel ─ */
.panelx .panel { background: none; border: 0; border-radius: 0; box-shadow: none; padding: 0; margin: 0; }
.termcheck { border: 0; margin: 0; padding: 0; min-width: 0; }
.termcheck__legend { font-weight: 600; color: var(--ink); margin: 0 0 .7rem; padding: 0; }
.termcheck__search { margin-bottom: .4rem; }
.panelx .termcheck__search .input, .panelx .tokenfield__input {
  height: 2.1rem; padding: 0 .6rem; border: 1px solid var(--rule-strong); border-radius: var(--radius);
  background: var(--paper); font-family: var(--ff-ui); font-size: .86rem;
}
.panelx .termcheck__search .input:focus, .panelx .tokenfield__input:focus { border-color: var(--minium); }
.termcheck__scroll { max-height: 12rem; overflow-y: auto; display: grid; gap: .05rem; }
.termcheck__row {
  display: flex; align-items: center; gap: .55rem; padding: .3rem .25rem; border-radius: 3px;
  cursor: pointer; font-size: .88rem; color: var(--ink-2);
}
.termcheck__row:hover { background: var(--paper-hover); }
.termcheck__row:has(input:focus-visible) { outline: 2px solid var(--minium); outline-offset: -2px; }
.termcheck__row--ctx { color: var(--steel); }
.termcheck__box { accent-color: var(--minium); width: 1rem; height: 1rem; margin: 0; flex: none; cursor: pointer; }
.termcheck__name { white-space: normal; }
.termcheck__row--ctx .termcheck__name { font-style: italic; color: var(--steel); }
.termcheck__row--match .termcheck__name { color: var(--ink); }
/* One on/off setting in the panel (Discussion's Allow comments), styled like a term row. */
.optcheck {
  display: flex; align-items: center; gap: .55rem; padding: .3rem .25rem; margin-top: .25rem;
  border-radius: 3px; cursor: pointer; font-size: .88rem; color: var(--ink);
}
.optcheck:hover { background: var(--paper-hover); }
.optcheck:has(input:focus-visible) { outline: 2px solid var(--minium); outline-offset: -2px; }
.optcheck input { accent-color: var(--minium); width: 1rem; height: 1rem; margin: 0; flex: none; cursor: pointer; }
.panelx .panel__note { margin: .45rem 0 0; font-size: .78rem; line-height: 1.45; color: var(--steel); }

.chipline { display: flex; flex-wrap: wrap; gap: .35rem; margin: 0 0 .5rem; }
.chipline:empty { display: none; }
.chip {
  display: inline-flex; align-items: center; gap: .3rem; max-width: 100%; padding: .15rem .3rem .15rem .55rem;
  border: 1px solid transparent; border-radius: 99px; background: var(--paper-sink);
  font-family: var(--ff-ui); font-size: .82rem; line-height: 1.3; color: var(--ink);
}
.chip small { font-size: .72rem; color: var(--steel); white-space: nowrap; }
.chip--new { border-style: dashed; border-color: var(--ochre-line); color: var(--ochre); background: transparent; }
.chip--new small { color: var(--ochre); }
.chip--oov { border-style: dashed; border-color: var(--steel-2); color: var(--steel); background: transparent; }
.chip--oov small { color: var(--steel-2); }
.chip--rejected { border-color: var(--minium); color: var(--minium-deep); background: var(--minium-wash); }
.chip--rejected small { color: var(--minium-deep); }
.chip--pending-remove { border-color: var(--minium); }
.chip__x {
  display: grid; place-items: center; width: 1.1rem; height: 1.1rem; flex: none; padding: 0;
  border: 0; border-radius: 50%; background: none; color: var(--steel); font-size: .7rem; line-height: 1;
}
.chip__x:hover { background: var(--rule-strong); color: var(--ink); }
.chip--rejected .chip__x:hover { background: var(--minium-wash-2); }

/* "New category" under the checklist, and the small form it opens. */
.newterm { margin: .4rem 0 0; }
.panelx .newterm__open {
  padding: .2rem 0; background: none; color: var(--minium); font-size: .84rem; font-weight: 500;
}
.panelx .newterm__open:hover { background: none; color: var(--minium-deep); text-decoration: underline; text-underline-offset: 3px; }
.newterm__form { display: grid; gap: .6rem; padding: .75rem; border: 1px solid var(--rule); border-radius: var(--radius); background: var(--paper); }
.newterm__actions { display: flex; gap: .4rem; align-items: center; }
.newterm__actions .btn { width: auto; }

.tokenfield { position: relative; }
.tokenfield__input { width: 100%; max-width: 100%; }
.combobox__list {
  list-style: none; margin: .35rem 0 0; padding: .3rem; max-height: 13rem; overflow-y: auto;
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius); box-shadow: var(--shadow);
}
.combobox__opt {
  display: flex; align-items: center; justify-content: space-between; gap: .6rem; padding: .4rem .55rem;
  border-radius: 3px; font-size: .86rem; color: var(--ink-2); cursor: pointer;
}
.combobox__opt.is-active { background: var(--minium); color: var(--on-accent); }
.combobox__opt.is-active .combobox__hint { color: var(--on-accent-dim); }
.combobox__hint { font-size: .74rem; color: var(--steel); }

.panelstate { margin: 0; padding: .3rem 0; color: var(--steel); font-size: .84rem; }
.panelerror {
  margin: 0; padding: .6rem .7rem; color: var(--minium-deep); background: var(--minium-wash);
  border: 1px solid var(--minium-line); border-radius: var(--radius); font-size: .84rem; line-height: 1.5;
}

/* ── The old one-line meta strip (still the menu editor's) ─────────── */
.editor__meta {
  display: flex; align-items: center; gap: 1.5rem; flex-wrap: wrap;
  padding-bottom: 1rem; margin-bottom: 1rem; border-bottom: 1px solid var(--rule);
}
.metaitem { display: flex; align-items: center; gap: .55rem; }
.metaitem > label { font-size: .86rem; font-weight: 500; color: var(--ink-2); }

/* ── Narrower windows ─────────────────────────────────────────────── */
@media (max-width: 1100px) {
  /* stretch, not the wide layout's start: a fixed box aligned to start shrinks to its
     content, so it runs off the screen and never scrolls. */
  .panelx {
    position: fixed; top: 0; right: 0; bottom: 0; z-index: 40; height: auto; align-self: stretch;
    box-shadow: var(--shadow-lg);
  }
}
/* The image form hangs from the toolbar's right edge, not its button: that is so near
   the edge that the form's 22rem would run past the screen. */
@media (min-width: 900px) {
  .tb .tb__endpop { position: static; }
  .ed .tb .tb__endpop .rinch-popover__dropdown { left: auto; right: .75rem; }
}
@media (max-width: 899px) {
  .ed__top { border-radius: 0; }
  .ed .masthead__bar { padding: .5rem .75rem; }
  .ed .masthead__bar .btn-label { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0, 0, 0, 0); white-space: nowrap; }
  .tb { padding: .3rem .5rem; }
  .tb__right { margin-left: 0; }
  /* A tool's popover (link, image) spans the toolbar instead of hanging
     off its button: anchored to a button near the right edge, its 22rem
     would run past the screen, and even closed it widens the page. */
  .tb .rinch-popover { position: static; }
  .ed .tb .rinch-popover__dropdown { left: .5rem; right: .5rem; width: auto; }
  .ed .editor__error { width: calc(100% - 2rem); }
  .sheet { padding: 1.75rem 1rem 4rem; }
  .sheet__title, .sheet__title-wrap::after { font-size: 1.85rem; }
  .permalink { margin: .5rem 0 1.5rem; }
  /* Only the dot: the words are its accessible name. */
  .savestate { font-size: 0; gap: 0; }
  .sheet [data-pm-editor] { font-size: 1.08rem; }
  .sheet [data-pm-editor] h1 { font-size: 1.7rem; }
  .ed__foot span + span { display: none; }
  .panelx { width: min(22rem, 100vw); }
}
"#;
