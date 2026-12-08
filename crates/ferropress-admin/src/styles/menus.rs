//! The Menus screens' styles. The cabinet (`.menuscreen`): the count over the shared
//! menus `.table` (`table.rs`), then the Locations form at a readable width. The menu
//! editor (`design/menus-mockup.html`, scoped under `.menued`, the editor view's root,
//! so the row controls don't restyle other screens): the item tree, its rows and drop
//! gaps, and the bar above it.
//!
//! The tree is a `role=list` of div rows. The drop gaps between rows are plain divs:
//! spacing, plus an insertion line while a drag hovers one. A row's indent comes from the
//! `--depth` it sets (narrower on a phone).

pub(super) const MENUS_CSS: &str = r#"
.menuscreen__count { margin: .5rem 0 .6rem; font-size: .86rem; color: var(--steel); min-height: 1.3em; }
.menuscreen__state { margin: 0; padding: 1.2rem 0; color: var(--steel); }
.menuscreen__state.err { color: var(--minium-deep); }
.menutable .col-shows { width: 40%; }
.menulocs { max-width: 44rem; margin-top: 2.25rem; }
.menulocs__title { margin: 0; font: 600 1.15rem/1.25 var(--ff-display); color: var(--ink); }
.menulocs__note { margin: .35rem 0 .4rem; font-size: .84rem; color: var(--steel); }
.menulocs .setrow { grid-template-columns: 12rem minmax(0, 1fr); }
@media (max-width: 900px) {
  .menutable .col-shows { display: none; }
}

.menued .menucfg { margin: 1rem 0 .25rem; }
/* A save refused because the menu changed elsewhere: the message, then its reload action. */
.menued .menued__stale p { margin: 0 0 .5rem; }
.menued .menubar {
  display: flex; align-items: center; justify-content: space-between; gap: 1rem;
  margin-top: 1rem; padding-bottom: .6rem; border-bottom: 1px solid var(--rule);
}
.menued .emptytree {
  margin-top: .9rem; padding: 1.6rem; text-align: center; color: var(--steel);
  border: 1px dashed var(--rule); border-radius: var(--radius);
}

.menued .tree { margin: .9rem 0 0; padding: 0; }
.menued .dropgap { height: .45rem; position: relative; }
.menued .dropgap.is-hint::after {
  content: ""; position: absolute; left: 0; right: 0; top: 50%; height: 2px; margin-top: -1px;
  background: var(--minium); border-radius: 1px;
}
.menued .dropgap--end { height: 1.4rem; }

.menued .menurow {
  --indent: 1.75rem;
  display: grid; grid-template-columns: auto minmax(0, 1fr) auto auto; gap: .4rem .9rem; align-items: center;
  margin-left: calc(var(--depth, 0) * var(--indent));
  padding: .5rem .7rem .5rem .35rem; position: relative;
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius);
}
.menued .menurow:hover { border-color: var(--steel-2); }
/* The elbow from the parent row down to a nested one. */
.menued .menurow.is-child::before {
  content: ""; position: absolute; left: -1.05rem; top: -.5rem; width: .8rem; height: calc(50% + .5rem);
  border-left: 1px solid var(--steel-2); border-bottom: 1px solid var(--steel-2); border-bottom-left-radius: 3px;
}
.menued .menurow.is-dragging { opacity: .45; }
.menued .menurow.is-droptarget { outline: 2px dashed var(--minium); outline-offset: 2px; }

.menued .menurow__grip {
  width: 1.1rem; align-self: stretch; display: flex; align-items: center; justify-content: center;
  color: var(--steel-2); cursor: grab; font-size: 1rem; user-select: none;
}
.menued .menurow__grip:hover { color: var(--ink-2); }
.menued .menurow__body { min-width: 0; display: flex; flex-direction: column; gap: .2rem; }
.menued .menurow__labelinput {
  width: 100%; max-width: 26rem; padding: .2rem .35rem; margin-left: -.35rem;
  background: transparent; border: 1px solid transparent; border-radius: 2px;
  font-family: var(--ff-display); font-weight: 500; font-size: 1.05rem; color: var(--ink);
}
.menued .menurow__labelinput:hover { border-color: var(--rule); }
.menued .menurow__labelinput:focus {
  outline: none; background: var(--paper-sink); border-color: var(--steel); border-bottom-color: var(--minium);
}
.menued .menurow__labelinput::placeholder { color: var(--steel-2); font-style: italic; }
.menued .menurow__meta {
  display: flex; align-items: center; gap: .55rem; flex-wrap: wrap; min-width: 0;
  font-size: .8rem; color: var(--ink-2);
}
.menued .menurow__target { display: inline-flex; align-items: center; gap: .55rem; flex-wrap: wrap; min-width: 0; }
.menued .menurow__title { font-weight: 500; }
.menued .menurow__href {
  font-family: var(--ff-mono); font-size: .74rem; color: var(--steel);
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0;
}
.menued .menurow__warn { font-size: .78rem; color: var(--minium-deep); }
.menued .menurow__urlinput {
  width: 16rem; max-width: 100%; padding: .15rem .4rem;
  background: var(--paper-sink); border: 1px solid var(--rule); border-radius: 2px;
  font-family: var(--ff-mono); font-size: .76rem; color: var(--ink);
}
.menued .menurow__urlinput:focus { outline: none; border-color: var(--steel); border-bottom-color: var(--minium); }

.menued .tag {
  font-size: .74rem; font-weight: 500; line-height: 1.3;
  padding: .05rem .45rem; border-radius: 3px; border: 1px solid currentColor; white-space: nowrap;
}
.menued .tag--page { color: var(--green); }
.menued .tag--post { color: var(--steel-tag); }
.menued .tag--custom { color: var(--ochre); }
.menued .tag--term { color: var(--minium-deep); border-style: dashed; }

/* The reorder controls: one joined, segmented group. */
.menued .menurow__reorder { display: inline-flex; border: 1px solid var(--rule); border-radius: 2px; overflow: hidden; }
.menued .rbtn {
  width: 28px; height: 26px; display: inline-flex; align-items: center; justify-content: center;
  background: transparent; border: 0; border-right: 1px solid var(--rule);
  color: var(--ink-2); font-size: .8rem; line-height: 1; cursor: pointer;
}
.menued .rbtn:last-child { border-right: 0; }
.menued .rbtn:hover:not(.is-off) { background: var(--paper-sink); color: var(--ink); }
.menued .rbtn.is-off { color: var(--steel-2); opacity: .45; cursor: default; }

.menued .menurow__actions { display: inline-flex; align-items: center; gap: .5rem; }
.menued .xbtn {
  width: 26px; height: 26px; display: inline-flex; align-items: center; justify-content: center;
  background: transparent; border: 1px solid transparent; border-radius: 2px;
  color: var(--steel); font-size: 1rem; cursor: pointer;
}
.menued .xbtn:hover { color: var(--minium-deep); border-color: var(--minium-line); background: var(--minium-wash); }

/* The row's new-tab switch: the admin lever, small, with a quiet caption. */
.fp-admin .menued .menurow__newtab { gap: .45rem; }
.fp-admin .menued .menurow__newtab .rinch-switch__input,
.fp-admin .menued .menurow__newtab .rinch-switch__track { width: 34px; height: 19px; }
.fp-admin .menued .menurow__newtab .rinch-switch__thumb { width: 13px; height: 13px; }
.fp-admin .menued .menurow__newtab.rinch-switch--checked .rinch-switch__thumb { transform: translateX(15px); }
.fp-admin .menued .menurow__newtab .rinch-switch__label {
  font-size: .78rem; color: var(--steel); white-space: nowrap;
}

@media (max-width: 640px) {
  .menued .menurow { --indent: 1.1rem; grid-template-columns: auto minmax(0, 1fr) auto; }
  .menued .menurow__reorder { grid-column: 2; grid-row: 2; justify-self: start; }
  .menued .menurow__actions { grid-column: 3; grid-row: 1; }
}
"#;
