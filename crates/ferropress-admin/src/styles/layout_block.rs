//! The layout and spacer cards in the writing sheet, the cell editor that opens
//! over it to write one cell's blocks, and the "+" menu's layout choices
//! (`design/revamp/layout-block.css`). On the figure card chrome ([`figure`]
//! module's). Drawn by `app/figure_card`'s layout and spacer cards and
//! `app/cell_editor`.
//!
//! The card's row is the layout itself, drawn to scale: each cell takes the flex
//! share its size gives it on the page, the gutters are the layout's gap, and the
//! size sits on the cell's top edge like a measure on a galley proof.

pub(super) const LAYOUT_BLOCK_CSS: &str = r#"
/* ── the layout card ─────────────────────────────────────────────── */
.lycard__head { display: flex; align-items: baseline; gap: .6rem; margin-bottom: .55rem; }
.lycard__title { font: 600 .95rem/1.2 var(--ff-display); color: var(--ink); }
.lycard__sum { font-size: .78rem; color: var(--steel); }

/* The row, to scale. `--ly-gap` is the layout's gap (a preview default when the
   theme's), `--ly-justify`/`--ly-align` its options. */
.lycard__row { display: flex; gap: var(--ly-gap, 1rem); justify-content: var(--ly-justify, flex-start);
  align-items: var(--ly-align, stretch); padding: .9rem .5rem .5rem; border-radius: var(--radius);
  background:
    repeating-linear-gradient(135deg, transparent 0 5px, var(--rule) 5px 6px) var(--paper-sink); }
.lycard__row[data-wrap="true"] { flex-wrap: wrap; }
/* Each cell sits in a slot carrying its flex share and alignment (the card
   redraws a slot when its cell changes); the cell fills it. */
.lycard__slot { display: flex; flex: var(--cell-flex, 1 1 0%); align-self: var(--cell-align, auto); min-width: 3.5rem; }
.lycard__cell { position: relative; flex: 1; min-width: 0; min-height: 5.5rem; display: flex; flex-direction: column; gap: .3rem;
  padding: .7rem .65rem .6rem; text-align: left; cursor: pointer;
  background: var(--paper-raise); border: 1px solid var(--rule-strong); border-radius: var(--radius);
  color: var(--ink-2); font: .8rem/1.35 var(--ff-ui); transition: border-color .12s, box-shadow .12s; }
.lycard__cell:hover { border-color: var(--steel-2); }
.lycard__cell[aria-pressed="true"] { border-color: var(--minium); box-shadow: inset 0 3px 0 var(--minium); }
/* The measure on the cell's top edge. */
.lycard__size { position: absolute; top: -.62rem; left: .5rem; padding: .05rem .35rem; border-radius: 3px;
  background: var(--paper-raise); border: 1px solid var(--rule-strong);
  font: 500 .7rem/1.2 var(--ff-mono); color: var(--steel); }
.lycard__cell[aria-pressed="true"] .lycard__size { border-color: var(--minium); color: var(--minium); }
.lycard__line { display: flex; gap: .4rem; min-width: 0; }
.lycard__kind { flex: none; width: 1.3rem; font: 600 .66rem/1.5 var(--ff-ui); color: var(--steel-2); }
.lycard__text { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.lycard__line--heading .lycard__text { font: 600 .9rem/1.3 var(--ff-display); color: var(--ink); }
.lycard__more { font-size: .72rem; color: var(--steel); }
.lycard__empty { margin: auto 0; color: var(--steel-2); font-style: italic; }
.lycard__addcell { flex: none; align-self: stretch; width: 2rem; border: 1.5px dashed var(--rule-strong);
  border-radius: var(--radius); background: transparent; color: var(--steel); font: 500 1.1rem/1 var(--ff-ui); }
.lycard__addcell:hover:not(:disabled) { border-color: var(--minium); color: var(--minium); }
.lycard__addcell:disabled { opacity: .4; cursor: default; }

/* The selected cell's inspector, and the layout's own options. */
.lycard__panel { margin-top: .55rem; padding-top: .55rem; border-top: 1px solid var(--rule); }
.lycard__panel-head { display: flex; flex-wrap: wrap; align-items: center; gap: .35rem .5rem; margin-bottom: .5rem;
  font-size: .8rem; color: var(--steel); }
.lycard__panel-head strong { font-weight: 600; color: var(--ink); }
.lycard__grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(11rem, 1fr)); gap: .55rem .75rem; }
.lyfield { display: grid; gap: .25rem; align-content: start; min-width: 0;
  font: 500 .74rem/1.2 var(--ff-ui); color: var(--steel); }
.lyfield input[type="text"], .lyfield select { font: .85rem/1.3 var(--ff-ui); color: var(--ink);
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius);
  padding: .38rem .5rem; min-width: 0; width: 100%; }
.lyfield input.is-size { font-family: var(--ff-mono); font-size: .82rem; }
.lyfield input:focus, .lyfield select:focus { outline: 2px solid var(--minium-wash); border-color: var(--minium); }
.lyfield input[aria-invalid="true"] { border-color: var(--minium); background: var(--minium-wash); }
.lyfield__hint { font-weight: 400; font-size: .72rem; color: var(--steel-2); }
.lyfield__err { font-weight: 400; font-size: .72rem; color: var(--minium); }
.lyfield--check { display: flex; align-items: center; gap: .4rem; align-self: end; padding-bottom: .4rem;
  color: var(--ink-2); font-size: .8rem; }
.lyfield--check input { accent-color: var(--minium); width: 15px; height: 15px; }
.lypicks { display: flex; flex-wrap: wrap; gap: .25rem; }
.lypicks button { border: 1px solid var(--rule); border-radius: 3px; background: transparent; color: var(--ink-2);
  font: 500 .72rem/1 var(--ff-mono); padding: .25rem .4rem; }
.lypicks button:hover:not(:disabled) { border-color: var(--steel-2); background: var(--paper-hover); }
.lypicks button[aria-pressed="true"] { border-color: var(--minium); color: var(--minium); }

/* ── the spacer card ─────────────────────────────────────────────── */
.spcard__space { display: grid; place-items: center; min-height: .75rem; height: var(--sp-h, 2rem);
  max-height: 24rem; border-radius: var(--radius);
  background: repeating-linear-gradient(135deg, transparent 0 5px, var(--rule) 5px 6px);
  border-block: 1px dashed var(--rule-strong); }
.spcard__label { padding: .05rem .4rem; border-radius: 3px; background: var(--paper);
  font: 500 .72rem/1.3 var(--ff-mono); color: var(--steel); }
.spcard .figcard__bar input { width: 6.5rem; font: .82rem/1.3 var(--ff-mono); color: var(--ink);
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius); padding: .3rem .45rem; }
.spcard .figcard__bar input[aria-invalid="true"] { border-color: var(--minium); background: var(--minium-wash); }

/* ── the cell editor ─────────────────────────────────────────────── */
.celled { position: fixed; inset: 0; z-index: 70; display: grid; place-items: center; padding: 1.5rem;
  background: var(--scrim, rgba(23,25,28,.55)); }
.celled__plate { width: 100%; max-width: 50rem; height: min(88vh, 54rem); display: flex; flex-direction: column;
  background: var(--paper); border: 1px solid var(--rule); border-radius: var(--radius-lg);
  box-shadow: 0 24px 64px rgba(0,0,0,.28); }
/* The plate doesn't clip: the toolbar's popovers (link, alt text) open past its
   edge. Its head and notice round their own corners instead. */
.celled__head { display: flex; align-items: center; gap: .75rem; padding: .7rem .9rem .7rem 1.1rem;
  border-bottom: 1px solid var(--rule); background: var(--paper-raise);
  border-radius: var(--radius-lg) var(--radius-lg) 0 0; }
.celled__titles { display: grid; gap: .1rem; min-width: 0; }
.celled__crumb { font-size: .74rem; color: var(--steel); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.celled__title { margin: 0; font: 600 1.1rem/1.2 var(--ff-display); color: var(--ink); }
.celled__spacer { flex: 1; }
.celled .tb { position: static; border-bottom: 1px solid var(--rule); }
.celled .sheet { flex: 1; overflow-y: auto; padding: 1.75rem 1rem 3rem 3.25rem; }
.celled .sheet__col { max-width: none; }
.celled__notice { margin: 0; padding: .5rem 1.1rem; border-top: 1px solid var(--rule);
  font-size: .8rem; color: var(--minium); background: var(--minium-wash);
  border-radius: 0 0 var(--radius-lg) var(--radius-lg); }
@media (max-width: 640px) {
  .celled { padding: 0; }
  .celled__plate { height: 100vh; max-width: none; border-radius: 0; }
  .celled .sheet { padding-left: 2.5rem; }
}

/* ── the "+" menu's layouts ──────────────────────────────────────── */
.blkmenu__group { padding: .3rem .55rem .15rem; font: 500 .72rem/1.2 var(--ff-ui); color: var(--steel); }
.blkmenu__layouts { display: grid; grid-template-columns: repeat(auto-fill, minmax(5.5rem, 1fr)); gap: .15rem; }
.blkmenu button.blkmenu__layout { display: grid; gap: .3rem; justify-items: stretch; text-align: left; }
.blkmenu__cells { display: flex; gap: 3px; height: 1rem; }
.blkmenu__cell { flex-basis: 0; border-radius: 2px; background: var(--rule-strong); }
.blkmenu__layout:hover .blkmenu__cell, .blkmenu__layout:focus-visible .blkmenu__cell { background: var(--minium); }
.blkmenu__layout:disabled .blkmenu__cell { background: var(--rule); }
.blkmenu__layout-label { font-size: .74rem; }
"#;
