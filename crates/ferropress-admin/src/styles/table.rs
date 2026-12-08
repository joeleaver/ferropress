//! The revamp's full-width table (`design/revamp/screens.css`): a raised sheet
//! with hairline rows, a display-face title over its mono slug, quiet meta
//! columns, right-set counts, and a highlighted row for the one being edited.
//! Used by the Terms and Menus screens; the Posts/Pages lists share it.
//!
//! `.t-title` may be a `<button>` (the row's name that opens it): it is reset
//! to read as text.

pub(super) const TABLE_CSS: &str = r#"
.table {
  width: 100%; border-collapse: separate; border-spacing: 0;
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: var(--radius-lg);
}
.table th {
  padding: .55rem .75rem; text-align: left; font-size: .78rem; font-weight: 500; color: var(--steel);
  border-bottom: 1px solid var(--rule);
}
.table td { padding: .6rem .75rem; border-bottom: 1px solid var(--rule); vertical-align: middle; }
.table tr:last-child td { border-bottom: 0; }
.table tbody tr:hover td { background: var(--paper-hover); }
.table tbody tr.is-selected td { background: var(--minium-wash); }
.t-title { display: block; font: 600 1.02rem/1.3 var(--ff-display); color: var(--ink); }
.t-title:hover { color: var(--minium); }
button.t-title {
  padding: 0; border: 0; background: none; text-align: left; cursor: pointer; overflow-wrap: anywhere;
}
button.t-title:focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; border-radius: 2px; }
.t-slug { display: block; font: .76rem var(--ff-mono); color: var(--steel); }
.t-meta { color: var(--ink-2); font-size: .86rem; }
.table .t-num {
  width: 6rem; text-align: right; white-space: nowrap;
  font-variant-numeric: tabular-nums; color: var(--ink-2); font-size: .9rem;
}
/* `.table th` sets left alignment; a count's heading sits over its right-set figures. */
.table th.t-num { font-size: .78rem; color: var(--steel); }

@media (max-width: 900px) {
  .t-slug { display: none; }
  .table .t-num { width: 1%; }
}
"#;
