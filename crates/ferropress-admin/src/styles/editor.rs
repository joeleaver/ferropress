//! The post and page editor: the meta line, the toolbar, the sheet with the
//! title and the document, and the taxonomy panels (Categories/Tags) beside or
//! below it.

pub(super) const EDITOR_CSS: &str = r#"
.editor__meta {
  display: flex; align-items: center; gap: 1.5rem; flex-wrap: wrap;
  padding-bottom: 1rem; margin-bottom: 1rem; border-bottom: 1px solid var(--rule);
}
.metaitem { display: flex; align-items: center; gap: .55rem; }
.metaitem > label { font-size: .7rem; font-weight: 600; letter-spacing: .1em; text-transform: uppercase; color: var(--steel); }
.featured { display: inline-flex; align-items: center; gap: .5rem; }
.featured__thumb { width: 56px; height: 56px; object-fit: cover; display: block; border: 1px solid var(--rule); border-radius: 2px; }
.slugbox {
  display: inline-flex; align-items: center; background: var(--paper-sink);
  border: 1px solid var(--rule); border-radius: var(--radius); padding: .3rem .5rem;
  font-family: var(--ff-mono); font-size: .85rem; color: var(--ink);
}
.slugbox__host { color: var(--steel-2); }
.slugbox input { border: 0; background: transparent; font: inherit; color: var(--ink); width: 16ch; padding: 0; }
.slugbox input:focus { outline: none; }
.slugbox--invalid { border-color: var(--minium); box-shadow: 0 0 0 1px var(--minium); }
/* The publish date: a date/time control in the slug box's frame, then the site zone. */
.pubdate {
  display: inline-flex; align-items: center; gap: .5rem; background: var(--paper-sink);
  border: 1px solid var(--rule); border-radius: var(--radius); padding: .2rem .5rem;
  font-family: var(--ff-mono); font-size: .85rem; color: var(--ink);
}
.pubdate input { border: 0; background: transparent; font: inherit; color: var(--ink); padding: 0; }
.pubdate input:focus { outline: none; }
.pubdate__zone { color: var(--steel-2); font-size: .75rem; }
.pubdate__now { font-size: .85rem; color: var(--ink); }
.metaitem--invalid .pubdate { border-color: var(--minium); box-shadow: 0 0 0 1px var(--minium); }

.toolbar {
  display: flex; align-items: center; gap: .15rem; flex-wrap: wrap;
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius);
  padding: .3rem; margin: 0 auto 1rem; max-width: calc(var(--measure) + 4rem);
  position: sticky; top: .75rem; z-index: 5; box-shadow: var(--shadow);
}
.tool {
  min-width: 32px; height: 32px; padding: 0 .5rem; display: inline-flex; align-items: center; justify-content: center; gap: .3rem;
  background: transparent; border: 1px solid transparent; border-radius: 2px; color: var(--ink-2); font-size: .85rem; font-weight: 600;
}
.tool:hover { background: var(--paper-sink); }
.tool--label { font-family: var(--ff-mono); font-size: .78rem; }
.tool--i b { font-weight: 700; }
.tool--i i { font-style: italic; font-family: var(--ff-display); }
.toolbar__sep { width: 1px; height: 20px; background: var(--rule); margin: 0 .3rem; }
.toolbar__spacer { flex: 1; }
.toolbar__measure { font-family: var(--ff-mono); font-size: .68rem; letter-spacing: .1em; text-transform: uppercase; color: var(--steel-2); padding-right: .4rem; display: inline-flex; align-items: center; gap: .35rem; }

.sheet {
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius);
  box-shadow: var(--shadow); padding: 3rem; max-width: calc(var(--measure) + 6rem); margin: 0 auto;
}
.sheet__inner { max-width: var(--measure); margin: 0 auto; }
.editor__error { max-width: calc(var(--measure) + 6rem); margin: 0 auto 1rem; color: var(--minium-deep); font-size: .88rem; text-align: center; }
/* The document or the taxonomy panels, when the last failed save named them. */
.sheet--invalid { border-color: var(--minium); box-shadow: 0 0 0 1px var(--minium), var(--shadow); }
.editor__below--invalid { outline: 1px solid var(--minium); outline-offset: .75rem; border-radius: var(--radius); }

/* ── TAXONOMY PANELS (Categories/Tags, Post-only) ────────────────────
   SF5: ONE copy of the panel markup, always in the same DOM position
   (right after .sheet) — repositioned into a sticky right-hand rail at
   >=1280px by CSS Grid alone (grid-column/row placement), never a second
   copy of the markup and never a JS-tracked viewport signal. .editor__body
   is the sheet+panels' shared grid parent; below 1280px it stays a plain
   block flow (the panels render in normal DOM order, below the sheet). */
.editor__body { display: block; }
.editor__below { max-width: calc(var(--measure) + 6rem); margin: 1.5rem auto 0; }
@media (min-width: 1280px) {
  .editor__body {
    display: grid; grid-template-columns: 1fr 19rem; gap: 1.75rem; align-items: start;
    max-width: calc(var(--measure) + 6rem + 19rem + 1.75rem); margin: 0 auto;
  }
  .editor__body .sheet { grid-column: 1; grid-row: 1; max-width: none; margin: 0; }
  .editor__body .editor__below {
    grid-column: 2; grid-row: 1; max-width: none; margin: 0;
    position: sticky; top: 1rem;
  }
}

.chipline { display: flex; flex-wrap: wrap; gap: .4rem; margin: 0 0 .7rem; min-height: 1.9rem; }
.chip {
  display: inline-flex; align-items: center; gap: .4rem; padding: .28rem .35rem .28rem .7rem;
  background: var(--paper-sink); border: 1px solid var(--rule); border-radius: 999px;
  font-family: var(--ff-ui); font-size: .88rem; color: var(--ink-2); line-height: 1.2; max-width: 100%;
}
.chip small { font-family: var(--ff-mono); font-size: .64rem; letter-spacing: .03em; color: var(--steel); white-space: nowrap; }
.chip--new { border-style: dashed; border-color: var(--ochre-line); color: var(--ochre); background: transparent; }
.chip--new small { color: var(--ochre); }
.chip--oov { border-style: dashed; border-color: var(--steel-2); color: var(--steel); background: transparent; }
.chip--oov small { color: var(--steel-2); }
.chip--rejected { border-color: var(--minium); color: var(--minium-deep); background: var(--minium-wash); }
.chip--rejected small { color: var(--minium-deep); }
.chip__x {
  width: 16px; height: 16px; flex: none; display: inline-flex; align-items: center; justify-content: center;
  border: 0; background: transparent; border-radius: 50%; color: var(--steel); font-size: .82rem; line-height: 1; padding: 0;
}
.chip__x:hover { background: var(--paper); color: var(--minium-deep); }
.chip--rejected .chip__x:hover { background: var(--minium-wash-2); }

.termcheck { border: 0; margin: 0; padding: 0; }
.termcheck__legend { font-size: .78rem; font-weight: 600; letter-spacing: .06em; text-transform: uppercase; color: var(--steel); padding: 0; margin: 0 0 .7rem; }
.termcheck__search { margin-bottom: .7rem; }
.termcheck__scroll { max-height: 16rem; overflow-y: auto; border: 1px solid var(--rule); border-radius: var(--radius); background: var(--paper-sink); padding: .35rem; }
.termcheck__row { display: flex; align-items: center; gap: .55rem; padding: .42rem .5rem; border-radius: 2px; cursor: pointer; font-size: .92rem; color: var(--ink-2); }
.termcheck__row:hover { background: var(--paper-raise); }
.termcheck__row:has(input:focus-visible) { outline: 2px solid var(--minium); outline-offset: -2px; background: var(--paper-raise); }
.termcheck__row--ctx { color: var(--steel); font-style: italic; }
.termcheck__box { accent-color: var(--minium); width: 1rem; height: 1rem; margin: 0; flex: none; cursor: pointer; }
.termcheck__name { white-space: normal; }
.termcheck__row--ctx .termcheck__name { font-style: italic; color: var(--steel); }
.termcheck__row--match .termcheck__name { font-weight: 500; color: var(--ink); }
/* "+ New category" under the checklist, and the small form it opens. */
.newterm { margin: .6rem 0 .9rem; }
.newterm__open { padding-left: 0; padding-right: 0; }
.newterm__form { display: grid; gap: .6rem; padding: .8rem; border: 1px solid var(--rule); border-radius: var(--radius); background: var(--paper-sink); }
.newterm__actions { display: flex; gap: .4rem; align-items: center; }
.newterm__actions .btn { width: auto; }

.tokenfield { border: 1px solid transparent; border-radius: var(--radius); padding: .25rem; margin: 0 -.25rem; position: relative; }
.tokenfield:focus-within { outline: 2px solid var(--minium); outline-offset: 1px; }
.tokenfield__input { max-width: 100%; }
.combobox__list { list-style: none; margin: .35rem 0 0; padding: .3rem; background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius); box-shadow: var(--shadow); max-height: 13rem; overflow-y: auto; }
.combobox__opt { padding: .42rem .6rem; border-radius: 2px; font-size: .9rem; color: var(--ink-2); cursor: pointer; display: flex; align-items: center; justify-content: space-between; gap: .6rem; }
.combobox__opt.is-active { background: var(--minium); color: var(--on-accent); }
.combobox__opt.is-active .combobox__hint { color: var(--on-accent-dim); }
.combobox__hint { font-family: var(--ff-mono); font-size: .68rem; letter-spacing: .04em; text-transform: uppercase; color: var(--steel); }

.panelstate { padding: .9rem .2rem; color: var(--steel); font-family: var(--ff-mono); font-size: .8rem; letter-spacing: .03em; }
.panelerror { padding: .65rem .75rem; margin: 0; color: var(--minium-deep); background: var(--minium-wash); border: 1px solid var(--minium-line); border-radius: var(--radius); font-size: .85rem; line-height: 1.5; }

/* The title is the headline on the sheet — a borderless input set in the display
   serif, matching the editor's own h1 so it reads as one continuous proof. */
.sheet__title {
  width: 100%; border: 0; background: transparent; padding: 0; margin: 0 0 1.25rem;
  font-family: var(--ff-display); font-weight: 700; font-size: 2.1rem; line-height: 1.12;
  letter-spacing: .005em; color: var(--ink);
}
.sheet__title::placeholder { color: var(--steel-2); font-weight: 700; }
.sheet__title:focus { outline: none; }

/* editor content — set in the reading serif, like a proof on paper. Scoped under
   .sheet so these out-specify rinch-editor-view's own injected defaults (its white
   page among them: the sheet is the page here, in both schemes). */
.sheet [data-pm-editor] { font-family: var(--ff-display); color: var(--ink); outline: none; min-height: 12rem; background: transparent; border-color: transparent; box-shadow: none; }
.sheet [data-pm-editor] h1 { font-size: 2.1rem; font-weight: 700; line-height: 1.12; margin: 0 0 1rem; }
.sheet [data-pm-editor] h2 { font-size: 1.4rem; font-weight: 600; margin: 2rem 0 .6rem; }
.sheet [data-pm-editor] h3 { font-size: 1.15rem; font-weight: 600; margin: 1.5rem 0 .5rem; }
.sheet [data-pm-editor] p { font-size: 1.12rem; line-height: 1.62; margin: 0 0 1.1rem; color: var(--ink-2); }
.sheet [data-pm-editor] a { color: var(--minium-deep); text-underline-offset: 2px; }
.sheet [data-pm-editor] blockquote {
  margin: 1.6rem 0; padding: .2rem 0 .2rem 1.3rem; border-left: 3px solid var(--minium);
  font-size: 1.22rem; font-style: italic; color: var(--ink);
}
.sheet [data-pm-editor] ul, .sheet [data-pm-editor] ol { margin: 0 0 1.1rem; padding-left: 1.3rem; }
.sheet [data-pm-editor] li { font-size: 1.12rem; line-height: 1.55; margin-bottom: .3rem; }
.sheet [data-pm-editor] code { font-family: var(--ff-mono); font-size: .88em; background: var(--paper-sink); padding: .1em .35em; border-radius: 2px; }
.sheet [data-pm-editor] pre { background: var(--paper-sink); padding: 1rem; border-radius: var(--radius); overflow: auto; }
.sheet [data-pm-editor] pre code { background: transparent; padding: 0; }
/* An inserted image keeps its stored size, but never draws wider than the column
   (a 1600px photo otherwise pushes the whole admin sideways). */
.sheet [data-pm-editor] img { max-width: 100%; height: auto; }

@media (max-width: 640px) {
  .sheet { padding: 1.5rem; }
  .sheet__title { font-size: 1.7rem; }
  .sheet [data-pm-editor] h1 { font-size: 1.7rem; }
}
"#;
