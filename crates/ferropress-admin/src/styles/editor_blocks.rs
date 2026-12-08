//! The editor's block handle (`design/revamp/editor.css`'s `.blk__handle`):
//! the "+" and the grip in the margin beside a block, their menus, and the line
//! where a dragged block will land. All of it is drawn in the editor's overlay
//! slot, whose origin is the text's top-left corner, so the handle sits at a
//! negative left. Below 900px there is no margin for it, and it is not shown.

pub(super) const EDITOR_BLOCKS_CSS: &str = r#"
.blkbar { position: absolute; left: 0; top: 0; }
.blk__handle {
  position: absolute; left: -3.6rem; display: none; align-items: center; gap: .1rem;
  font: .86rem var(--ff-ui);
}
.blk__handle.is-on { display: flex; }
.blk__handle button.blk__add, .blk__handle button.blk__grip {
  display: grid; place-items: center; width: 1.6rem; height: 1.6rem; padding: 0; border: 0; border-radius: 3px;
  background: transparent; color: var(--steel-2);
}
.blk__handle button.blk__add:hover, .blk__handle button.blk__grip:hover,
.blk__handle button[aria-expanded="true"] { background: var(--paper-hover); color: var(--ink); }
.blk__handle :is(.blk__add, .blk__grip):focus-visible { outline: 2px solid var(--minium); outline-offset: 1px; }
.blk__handle .icon { width: 15px; height: 15px; stroke-width: 1.8; }
.blk__grip { cursor: grab; }
.blk__handle.is-dragging .blk__grip { cursor: grabbing; }

/* The handle's menus: what to add below, and what to do with this block. */
.fp-admin .blk__handle .rinch-popover__dropdown {
  padding: .3rem; border-color: var(--rule-strong); border-radius: var(--radius-lg); box-shadow: var(--shadow-lg);
}
.blkmenu { display: grid; }
.blkmenu button {
  display: flex; align-items: center; gap: .55rem; width: 100%; height: auto; padding: .38rem .55rem;
  border: 0; border-radius: var(--radius); background: none; color: var(--ink-2); font: inherit;
  text-align: left; white-space: nowrap;
}
.blkmenu button:hover, .blkmenu button:focus-visible { background: var(--paper-hover); color: var(--ink); outline: none; }
.blkmenu button:disabled { background: none; color: var(--steel-2); cursor: default; }
.blkmenu button.danger { color: var(--minium); }
.blkmenu kbd { margin-left: auto; font: .72rem var(--ff-mono); color: var(--steel-2); }
.blkmenu__sep { height: 1px; margin: .25rem .3rem; background: var(--rule); }

/* Where a dragged block will land. */
.dropline {
  position: absolute; left: 0; height: 2px; margin-top: -1px; border-radius: 1px;
  background: var(--minium); pointer-events: none;
}

@media (max-width: 899px) {
  .blkbar { display: none; }
}
"#;
