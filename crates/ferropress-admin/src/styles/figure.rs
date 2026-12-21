//! The figure and gallery cards in the writing sheet (`design/revamp/figure.css`):
//! an image block drawn with its caption, alignment, link and width, and a gallery
//! with its images and columns, and a button (`design/revamp/button.css`). Drawn by the editor's node views (`app/figure_card`).

pub(super) const FIGURE_CSS: &str = r#"
/* A figure is drawn above the editor's selection layer: rinch paints a selected
   node's wash over it (an opaque token colour that would hide the card), and the
   card shows its own selected ring instead. */
.sheet [data-pm-editor] > [data-fp-figure] { position: relative; z-index: 2; }
.figcard { margin: 1.4rem 0; border: 1px solid transparent; border-radius: var(--radius-lg);
  padding: .5rem; transition: border-color .12s; font-family: var(--ff-ui); }
.figcard:hover, .figcard:focus-within, .figcard[data-selected="true"] { border-color: var(--rule-strong); }
.figcard[data-selected="true"] { border-color: var(--minium); box-shadow: 0 0 0 2px var(--minium-wash); }
/* A node-selected card shows its ring; the browser's text-selection tint would
   paint over the pictures. Fields inside keep theirs. */
.figcard *:not(textarea):not(input)::selection { background: transparent; }
.figcard__frame { display: flex; justify-content: flex-start; }
.figcard--center .figcard__frame { justify-content: center; }
.figcard--right .figcard__frame { justify-content: flex-end; }
.figcard__frame img { display: block; max-width: 100%; height: auto; border-radius: var(--radius);
  background: var(--paper-sink); }
.figcard--wide .figcard__frame img, .figcard--full .figcard__frame img { width: 100%; }
.figcard--left .figcard__frame img, .figcard--right .figcard__frame img { max-width: 50%; }
.figcard__caption { display: block; width: 100%; margin-top: .45rem; padding: .3rem .4rem;
  border: 1px dashed transparent; border-radius: var(--radius); resize: none; background: transparent;
  font: italic .95rem/1.45 var(--ff-display); color: var(--steel); text-align: center; field-sizing: content; }
.figcard__caption:hover { border-color: var(--rule); }
.figcard__caption:focus { outline: none; border-color: var(--rule-strong); background: var(--paper-raise); color: var(--ink-2); }
.figcard__bar { display: flex; flex-wrap: wrap; align-items: center; gap: .35rem .6rem; margin-top: .45rem;
  padding-top: .45rem; border-top: 1px solid var(--rule); font-size: .8rem; color: var(--steel); }
.figcard__group { display: inline-flex; border: 1px solid var(--rule); border-radius: var(--radius); overflow: hidden; }
.figcard__group button { border: 0; border-right: 1px solid var(--rule); background: transparent; color: var(--ink-2);
  font: 500 .76rem/1 var(--ff-ui); padding: .38rem .55rem; cursor: pointer; }
.figcard__group button:last-child { border-right: 0; }
.figcard__group button:hover { background: var(--paper-hover); }
.figcard__group button[aria-pressed="true"] { background: var(--paper-sink); color: var(--minium); }
.figcard__spacer { flex: 1; }
.figcard__link { border: 0; background: transparent; color: var(--ink-2); font: 500 .78rem/1 var(--ff-ui);
  padding: .38rem .45rem; border-radius: var(--radius); cursor: pointer; }
.figcard__link:hover { background: var(--paper-hover); color: var(--ink); }
.figcard__link--danger:hover { color: var(--minium); }
.figcard__link:disabled { color: var(--steel-2); background: transparent; cursor: default; opacity: .55; }
.figcard__fields { display: grid; grid-template-columns: 1fr 1fr 6.5rem; gap: .5rem; margin-top: .5rem; }
.figcard__fields label { display: grid; gap: .2rem; font: 600 .68rem/1 var(--ff-ui); letter-spacing: .06em;
  text-transform: uppercase; color: var(--steel); }
.figcard__fields input, .figcard__fields select { font: .85rem/1.3 var(--ff-ui); color: var(--ink); background: var(--paper-raise);
  border: 1px solid var(--rule); border-radius: var(--radius); padding: .38rem .5rem; min-width: 0; }
.figcard__fields input:focus, .figcard__fields select:focus { outline: 2px solid var(--minium-wash); border-color: var(--minium); }
/* The block style: one of the active theme's, by name (`design/revamp/figure.css`).
   Shown only when the theme declares one for the block's kind, or the block wears one. */
.figcard__style { display: inline-flex; align-items: center; gap: .4rem; }
.figcard__style select { font: 500 .76rem/1 var(--ff-ui); color: var(--ink-2); background: var(--paper-raise);
  border: 1px solid var(--rule); border-radius: var(--radius); padding: .32rem .4rem; max-width: 14rem; }
.figcard__style select:focus { outline: 2px solid var(--minium-wash); border-color: var(--minium); }
.figcard__style select[data-missing="true"], .lyfield select[data-missing="true"] { border-color: var(--minium); color: var(--minium); }
.figcard__error { margin: .35rem 0 0; font-size: .78rem; color: var(--minium); }
/* Gallery */
.figcard__grid { display: grid; gap: .5rem; grid-template-columns: repeat(var(--cols, 3), minmax(0, 1fr)); }
.figcard__cell { position: relative; display: grid; gap: .3rem; align-content: start; }
.figcard__tile { display: grid; gap: .3rem; }
.figcard__cell img { width: 100%; aspect-ratio: 4 / 3; object-fit: cover; border-radius: var(--radius); background: var(--paper-sink); }
.figcard__cell .figcard__caption { margin: 0; font-size: .82rem; }
.figcard__cell-tools { position: absolute; top: .3rem; right: .3rem; display: flex; gap: .2rem; opacity: 0; transition: opacity .12s; }
.figcard__cell:hover .figcard__cell-tools, .figcard__cell:focus-within .figcard__cell-tools { opacity: 1; }
.figcard__cell-tools button { width: 1.6rem; height: 1.6rem; border: 0; border-radius: var(--radius); cursor: pointer;
  background: rgba(23,25,28,.72); color: #fff; font: 600 .8rem/1 var(--ff-ui); }
.figcard__cell-tools button:hover { background: var(--minium); }
.figcard__cell-tools button:disabled { opacity: .35; cursor: default; background: rgba(23,25,28,.72); }
.figcard__add { display: grid; place-items: center; aspect-ratio: 4 / 3; border: 1.5px dashed var(--rule-strong);
  border-radius: var(--radius); background: transparent; color: var(--steel); font: 500 .8rem var(--ff-ui); cursor: pointer; }
.figcard__add:hover { border-color: var(--minium); color: var(--minium); }
.figcard__missing { display: grid; place-items: center; min-height: 6rem; border-radius: var(--radius);
  background: var(--paper-sink); color: var(--steel); font-size: .85rem; }
/* The button card (app/figure_card/button.rs): the button drawn where it will sit,
   its label typed into the button itself, the link under it, then the figure bar. */
.btcard__stage { display: flex; justify-content: flex-start; padding: .9rem .6rem;
  border-radius: var(--radius); background: var(--paper-sink); }
.btcard--center .btcard__stage { justify-content: center; }
.btcard--right .btcard__stage { justify-content: flex-end; }
.btcard__label { field-sizing: content; min-width: 4ch; max-width: 100%; padding: .6rem 1.25rem;
  border: 0; border-radius: var(--radius); background: var(--minium); color: var(--on-accent);
  font: 600 .95rem/1.3 var(--ff-ui); text-align: center; cursor: text; }
.btcard__label:hover { background: var(--minium-hi); }
.btcard__label:focus { outline: 2px solid var(--minium-wash); outline-offset: 2px; }
.btcard__label[aria-invalid="true"] { background: var(--steel-2); }
.btcard__link { display: flex; flex-wrap: wrap; align-items: center; gap: .4rem .6rem; margin-top: .5rem;
  font: 500 .8rem/1.3 var(--ff-ui); color: var(--steel); }
.btcard__link input[type="text"] { flex: 1 1 14rem; min-width: 0; font: .85rem/1.3 var(--ff-ui); color: var(--ink);
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius); padding: .38rem .5rem; }
.btcard__link input[type="text"]:focus { outline: 2px solid var(--minium-wash); border-color: var(--minium); }
.btcard__link input[aria-invalid="true"] { border-color: var(--minium); background: var(--minium-wash); }
.btcard__window { display: inline-flex; align-items: center; gap: .35rem; color: var(--ink-2); cursor: pointer; }
.btcard__window input { accent-color: var(--minium); margin: 0; }
/* The read-more card (app/figure_card/more.rs): a dashed rule across the sheet with the
   break's name on it; the link text field and Remove in the figure bar under it. */
.mrcard__rule { display: flex; align-items: center; gap: .75rem; padding: .55rem 0;
  color: var(--steel); font: 600 .72rem/1 var(--ff-ui); letter-spacing: .12em; text-transform: uppercase; }
.mrcard__rule::before, .mrcard__rule::after { content: ""; flex: 1; height: 0; border-top: 2px dashed var(--rule); }
.mrcard[data-selected="true"] .mrcard__rule::before,
.mrcard[data-selected="true"] .mrcard__rule::after { border-top-color: var(--minium); }
.mrcard__name { padding: .3rem .6rem; border-radius: 999px; background: var(--paper-sink); }
.mrcard__hint { margin: .1rem 0 .35rem; text-align: center; color: var(--steel); font: .78rem/1.35 var(--ff-ui); }
.mrcard .figcard__bar input { flex: 1 1 14rem; min-width: 0; font: .85rem/1.3 var(--ff-ui); color: var(--ink);
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius); padding: .38rem .5rem; }
.mrcard .figcard__bar input:focus { outline: 2px solid var(--minium-wash); border-color: var(--minium); }
.mrcard .figcard__bar input[aria-invalid="true"] { border-color: var(--minium); background: var(--minium-wash); }
/* Enlarge on click: a checkbox in the bar, beside the style. */
.figcard__check { display: inline-flex; align-items: center; gap: .35rem; font: 500 .76rem/1 var(--ff-ui); color: var(--ink-2); cursor: pointer; }
.figcard__check input { accent-color: var(--minium); margin: 0; }
.figcard__check input:focus-visible { outline: 2px solid var(--minium-wash); outline-offset: 2px; }
.figcard__fields input:disabled { color: var(--steel); background: transparent; }
"#;
