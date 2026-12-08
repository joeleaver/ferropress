//! The Widgets screen's styles (`design/widgets-mockup.html`): the area list beside
//! the open area's widget rows, their inline editors, and the tray of kinds. Scoped
//! under `.wlayout` so the row controls don't restyle other screens.

pub(super) const WIDGETS_CSS: &str = r#"
.wlayout { display: grid; grid-template-columns: 15rem minmax(0, 1fr); gap: 2rem; align-items: start; }
.wlayout .case { list-style: none; margin: 0; padding: 0; border-top: 2px solid var(--ink); }
.wlayout .case__item {
  display: grid; grid-template-columns: 1fr auto; align-items: baseline; gap: .5rem; width: 100%;
  padding: .7rem .6rem; background: transparent; border: 0; border-bottom: 1px solid var(--rule);
  text-align: left; font: inherit; color: var(--ink-2); cursor: pointer; position: relative;
}
.wlayout .case__item:hover { background: var(--paper-raise); }
.wlayout .case__item[aria-current="true"] { background: var(--paper-raise); color: var(--ink); }
.wlayout .case__item[aria-current="true"]::before {
  content: ""; position: absolute; left: 0; top: 0; bottom: 0; width: 3px; background: var(--minium);
}
.wlayout .case__name { font-family: var(--ff-display); font-weight: 500; font-size: 1.05rem; }
.wlayout .case__key { display: block; font-family: var(--ff-mono); font-size: .7rem; color: var(--steel); margin-top: .1rem; }
.wlayout .case__count { font-family: var(--ff-mono); font-size: .78rem; color: var(--steel); min-width: 1.6rem; text-align: right; }
.wlayout .case__item--system .case__name { color: var(--steel); }
.wlayout .case__item--stranded .case__name { color: var(--ochre); }
.wlayout .case__note { margin: .8rem 0 0; font-size: .8rem; color: var(--steel); }

.wlayout .stack__head {
  display: flex; align-items: baseline; justify-content: space-between; gap: 1rem;
  border-bottom: 2px solid var(--ink); padding-bottom: .55rem; margin-bottom: .9rem;
}
.wlayout .stack__title { font-family: var(--ff-display); font-weight: 600; font-size: 1.45rem; color: var(--ink); margin: 0; }
.wlayout .stack__hint { font-size: .85rem; color: var(--steel); margin: -.4rem 0 .9rem; }
.wlayout .stack__hint--warn { color: var(--ochre); }
.wlayout .emptytree {
  padding: 1.6rem; text-align: center; color: var(--steel);
  border: 1px dashed var(--rule); border-radius: var(--radius); margin-bottom: .45rem;
}

.wlayout .wlist { list-style: none; margin: 0; padding: 0; }
.wlayout .wrow { background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius); margin-bottom: .45rem; }
.wlayout .wrow.is-open { border-color: var(--steel-2); box-shadow: var(--shadow); }
.wlayout .wrow__line { display: grid; grid-template-columns: auto 1fr auto; gap: .75rem; align-items: center; padding: .55rem .65rem; }
.wlayout .wrow__reorder { display: inline-flex; gap: 2px; }
.wlayout .wrow__body { min-width: 0; display: flex; align-items: baseline; gap: .6rem; flex-wrap: wrap; }
.wlayout .wrow__title { font-family: var(--ff-display); font-weight: 500; font-size: 1.02rem; color: var(--ink); }
.wlayout .wrow__title--none { color: var(--steel); font-style: italic; }
.wlayout .wrow__warn { font-size: .8rem; color: var(--ochre); }
.wlayout .wrow__actions { display: inline-flex; align-items: center; gap: .4rem; }
.wlayout .tag {
  font-family: var(--ff-mono); font-size: .64rem; font-weight: 500; letter-spacing: .1em; text-transform: uppercase;
  padding: .12rem .4rem; border-radius: 2px; border: 1.5px solid currentColor; white-space: nowrap;
}
.wlayout .tag--kind { color: var(--steel-tag); }
.wlayout .rbtn, .wlayout .xbtn {
  width: 26px; height: 26px; display: inline-flex; align-items: center; justify-content: center;
  background: transparent; border-radius: 2px; line-height: 1; cursor: pointer;
}
.wlayout .rbtn { border: 1px solid var(--rule); color: var(--ink-2); font-size: .8rem; }
.wlayout .rbtn:hover:not(.is-off) { background: var(--paper-sink); border-color: var(--steel-2); }
.wlayout .rbtn.is-off { color: var(--steel-2); border-color: transparent; opacity: .4; cursor: default; }
.wlayout .xbtn { border: 1px solid transparent; color: var(--steel); font-size: 1rem; }
.wlayout .xbtn:hover:not(:disabled) { color: var(--minium-deep); border-color: var(--minium-line); background: var(--minium-wash); }

.wlayout .wedit {
  border-top: 1px solid var(--rule); padding: 1rem 1.1rem 1.1rem;
  display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 0 1.2rem;
}
.wlayout .wedit .field--wide, .wlayout .wedit__form { grid-column: 1 / -1; }
.wlayout .wedit textarea { min-height: 6rem; resize: vertical; font-family: var(--ff-mono); font-size: .82rem; }
.wlayout .wedit__foot { grid-column: 1 / -1; display: flex; align-items: center; flex-wrap: wrap; gap: .6rem; margin-top: .3rem; }
.wlayout .wedit__note { font-size: .8rem; color: var(--steel); }
.wlayout .dirty { font-family: var(--ff-mono); font-size: .72rem; color: var(--ochre); }

.wlayout .tray { margin-top: 1.6rem; }
.wlayout .tray__head { font-family: var(--ff-display); font-weight: 600; font-size: 1.1rem; color: var(--ink); margin: 0 0 .6rem; }
.wlayout .tray__grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(13rem, 1fr)); gap: .5rem; }
.wlayout .kind {
  display: flex; flex-direction: column; gap: .2rem; padding: .65rem .75rem; text-align: left;
  font: inherit; color: inherit; background: transparent; border: 1px dashed var(--steel-2);
  border-radius: var(--radius); cursor: pointer;
}
.wlayout .kind:hover:not(:disabled) { background: var(--paper-raise); border-style: solid; border-color: var(--minium); }
.wlayout .kind:disabled { opacity: .55; cursor: default; }
.wlayout .kind__name { font-weight: 600; color: var(--ink); font-size: .92rem; }
.wlayout .kind__name::before { content: "+ "; color: var(--minium); }
.wlayout .kind__desc { font-size: .8rem; color: var(--steel); line-height: 1.35; }

@media (max-width: 820px) {
  .wlayout { grid-template-columns: minmax(0, 1fr); gap: 1.2rem; }
  .wlayout .case { display: flex; overflow-x: auto; border-top: 0; border-bottom: 2px solid var(--ink); }
  .wlayout .case__item { flex: 0 0 auto; width: auto; border-bottom: 0; border-right: 1px solid var(--rule); }
  .wlayout .case__item[aria-current="true"]::before { top: auto; right: 0; width: auto; height: 3px; }
  .wlayout .wedit { grid-template-columns: minmax(0, 1fr); }
}
"#;
