//! The Widgets screen's styles (`design/widgets-mockup.html`, revamped): the area list
//! beside the open area's widgets — one sheet of hairline rows that open in place into
//! their editors — and the tray of kinds below. Scoped under `.wscreen` / `.wlayout`
//! so the row controls don't restyle other screens.

pub(super) const WIDGETS_CSS: &str = r#"
.wscreen__count { font-size: .86rem; color: var(--steel); margin-left: .75rem; align-self: center; }
.wlayout { display: grid; grid-template-columns: 14rem minmax(0, 1fr); gap: 2rem; align-items: start; padding-top: .5rem; }

/* ── the area list: a quiet column, the open one raised ──────────── */
.wlayout .case { list-style: none; margin: 0; padding: 0; display: grid; gap: .15rem; }
.wlayout .case__item {
  display: grid; grid-template-columns: 1fr auto; align-items: baseline; gap: .5rem; width: 100%;
  padding: .55rem .7rem; background: transparent; border: 0; border-radius: var(--radius);
  text-align: left; font: inherit; color: var(--ink-2); cursor: pointer;
}
.wlayout .case__item:hover { background: var(--paper-hover); }
.wlayout .case__item[aria-current="true"] { background: var(--paper-raise); color: var(--ink); box-shadow: inset 2px 0 0 var(--minium); }
.wlayout .case__item:focus-visible { outline: 2px solid var(--minium); outline-offset: -2px; }
.wlayout .case__name { font-weight: 500; font-size: .95rem; }
.wlayout .case__key { display: block; font-family: var(--ff-mono); font-size: .72rem; color: var(--steel); margin-top: .1rem; }
.wlayout .case__sub { display: block; font-size: .78rem; color: var(--steel); margin-top: .1rem; }
.wlayout .case__count { font-size: .84rem; color: var(--steel); min-width: 1.6rem; text-align: right; font-variant-numeric: tabular-nums; }
.wlayout .case__item--system .case__name { color: var(--steel); }
.wlayout .case__item--stranded .case__name { color: var(--ochre); }
.wlayout .case__note { margin: .9rem .7rem 0; font-size: .8rem; line-height: 1.45; color: var(--steel); }

/* ── the open area ───────────────────────────────────────────────── */
.wlayout .stack__head { display: flex; align-items: baseline; gap: .75rem; margin-bottom: .2rem; }
.wlayout .stack__title { font: 600 1.25rem/1.25 var(--ff-display); color: var(--ink); margin: 0; }
.wlayout .stack__head .galley__count { font-size: .86rem; color: var(--steel); }
.wlayout .stack__hint { font-size: .85rem; color: var(--steel); margin: 0 0 .9rem; }
.wlayout .stack__hint--warn { color: var(--ochre); }
.wlayout .emptytree {
  padding: 1.4rem; text-align: center; color: var(--steel);
  border: 1px dashed var(--rule-strong); border-radius: var(--radius-lg);
}

/* One sheet, hairline rows; an open row grows its editor in place. */
.wlayout .wlist {
  list-style: none; margin: 0; padding: 0;
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius-lg);
}
.wlayout .wlist:empty { display: none; }
.wlayout .wrow { border-bottom: 1px solid var(--rule); }
.wlayout .wrow:last-child { border-bottom: 0; }
.wlayout .wrow__line { display: grid; grid-template-columns: auto 1fr auto; gap: .75rem; align-items: center; padding: .55rem .75rem; }
.wlayout .wrow:not(.is-open) .wrow__line:hover { background: var(--paper-hover); }
.wlayout .wrow__reorder { display: inline-flex; gap: 2px; }
.wlayout .wrow__body { min-width: 0; display: flex; align-items: baseline; gap: .6rem; flex-wrap: wrap; }
.wlayout .wrow__title { font: 600 1rem/1.3 var(--ff-display); color: var(--ink); }
.wlayout .wrow__title--none { font-family: var(--ff-ui); font-weight: 400; font-size: .92rem; color: var(--steel); font-style: italic; }
.wlayout .wrow__warn { font-size: .8rem; color: var(--ochre); }
.wlayout .wrow__actions { display: inline-flex; align-items: center; gap: .4rem; }
.wlayout .tag {
  font-size: .74rem; font-weight: 500; line-height: 1.3;
  padding: .05rem .45rem; border-radius: 3px; border: 1px solid var(--rule-strong); white-space: nowrap;
}
.wlayout .tag--kind { color: var(--ink-2); }
.wlayout .rbtn, .wlayout .xbtn {
  width: 26px; height: 26px; display: inline-flex; align-items: center; justify-content: center;
  background: transparent; border-radius: var(--radius); line-height: 1; cursor: pointer;
}
.wlayout .rbtn { border: 1px solid var(--rule); color: var(--ink-2); font-size: .7rem; }
.wlayout .rbtn:hover:not(.is-off) { background: var(--paper-hover); border-color: var(--steel-2); }
.wlayout .rbtn.is-off { color: var(--steel-2); border-color: transparent; opacity: .4; cursor: default; }
.wlayout .xbtn { border: 1px solid transparent; color: var(--steel); font-size: .95rem; }
.wlayout .xbtn:hover:not(:disabled) { color: var(--minium-deep); border-color: var(--minium-line); background: var(--minium-wash); }

.wlayout .wedit {
  border-top: 1px solid var(--rule); padding: 1rem 1.1rem 1.1rem; background: var(--paper);
  display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: .9rem 1.2rem;
}
.wlayout .wrow:last-child .wedit { border-radius: 0 0 var(--radius-lg) var(--radius-lg); }
.wlayout .wedit .field--wide, .wlayout .wedit__form { grid-column: 1 / -1; }
.wlayout .wedit textarea { min-height: 6rem; resize: vertical; font-family: var(--ff-mono); font-size: .82rem; }
.wlayout .wedit__foot { grid-column: 1 / -1; display: flex; align-items: center; flex-wrap: wrap; gap: .6rem; }
.wlayout .wedit__foot .btn--primary { width: auto; }
.wlayout .wedit__note { font-size: .8rem; color: var(--steel); }
/* The kind's settings are the shared schema form (`forms.rs`); inside the editor they
   are part of the same sheet, not a card within it. An untitled section has no rule. */
.wlayout .wedit .panel { background: none; border: 0; box-shadow: none; border-radius: 0; padding: 0; margin: 0; }
.wlayout .wedit .panel__title { font-size: 1rem; border-bottom: 1px solid var(--rule); }
.wlayout .wedit .panel__title:empty { display: none; }

/* ── the tray of kinds ───────────────────────────────────────────── */
.wlayout .tray { margin-top: 2rem; }
.wlayout .tray__head { font: 600 1.05rem/1.25 var(--ff-display); color: var(--ink); margin: 0 0 .6rem; }
.wlayout .tray__grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(13rem, 1fr)); gap: .5rem; }
.wlayout .kind {
  display: flex; flex-direction: column; gap: .2rem; padding: .65rem .75rem; text-align: left;
  font: inherit; color: inherit; background: transparent; border: 1px solid var(--rule);
  border-radius: var(--radius); cursor: pointer;
}
.wlayout .kind:hover:not(:disabled) { background: var(--paper-raise); border-color: var(--minium-line); }
.wlayout .kind:focus-visible { outline: 2px solid var(--minium); outline-offset: 1px; }
.wlayout .kind:disabled { opacity: .55; cursor: default; }
.wlayout .kind__name { font-weight: 600; color: var(--ink); font-size: .9rem; }
.wlayout .kind__name::before { content: "+ "; color: var(--minium); }
.wlayout .kind__desc { font-size: .8rem; color: var(--steel); line-height: 1.4; }

@media (max-width: 900px) {
  .wlayout { grid-template-columns: minmax(0, 1fr); gap: 1.2rem; }
  .wlayout .case { display: flex; overflow-x: auto; gap: .25rem; scrollbar-width: none; }
  .wlayout .case__item { flex: 0 0 auto; width: auto; }
  .wlayout .case__item[aria-current="true"] { box-shadow: inset 0 -2px 0 var(--minium); }
  .wlayout .case__note { display: none; }
  .wlayout .wedit { grid-template-columns: minmax(0, 1fr); }
  .wscreen__count { display: none; }
}
"#;
