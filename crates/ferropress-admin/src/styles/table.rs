//! The full-width data table (`design/revamp/screens.css`): a hairline-ruled
//! sheet on the raised paper, a display-face title per row with its mono slug
//! under it, quiet meta columns, and row actions that show on hover or focus.
//! Used by every list screen (Users, Redirects, Plugins, API tokens, …).
//!
//! The base rules (the first block, verbatim from the mockup) belong to the
//! Posts/Pages lists port, which carries them in `lists.rs`; this copy stands
//! in until that port lands, and the merge that brings `lists.rs`'s `.table`
//! in removes it here. The rules after it are this module's own: the parts the
//! settings-area tables add (row count, warning line, button titles, the
//! actions column, and the phone fallback).

pub(super) const TABLE_CSS: &str = r#"
/* ── base table (interim copy of lists.rs; see the module docs) ──── */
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
.table .check { width: 2.5rem; padding-right: 0; }
.table input[type="checkbox"] { accent-color: var(--minium); width: 15px; height: 15px; }
.t-title { display: block; font: 600 1.02rem/1.3 var(--ff-display); color: var(--ink); }
.t-title:hover { color: var(--minium); }
.t-slug { display: block; font: .76rem var(--ff-mono); color: var(--steel); }
.t-meta { color: var(--ink-2); font-size: .86rem; }
.t-meta small { display: block; color: var(--steel); font-size: .78rem; }
.t-date { white-space: nowrap; color: var(--ink-2); font-size: .86rem; font-variant-numeric: tabular-nums; }
.t-date small { display: block; color: var(--steel); font-size: .78rem; }
.t-row-actions { opacity: 0; display: flex; gap: .15rem; justify-content: flex-end; }
.table tbody tr:hover .t-row-actions, .table tbody tr:focus-within .t-row-actions { opacity: 1; }
.t-row-actions .btn { height: 1.8rem; padding: 0 .5rem; font-size: .8rem; }

/* ── settings-area additions ─────────────────────────────────────── */
/* The line over a table that counts its rows, and a cell's warning line. */
.t-count { margin: 0 0 .6rem; font-size: .84rem; color: var(--steel); }
.t-warn { display: block; color: var(--ochre); font-size: .78rem; }

/* A row's title that opens it, drawn as the title text. */
button.t-title {
  padding: 0; border: 0; background: none; text-align: left; cursor: pointer; overflow-wrap: anywhere;
}
/* The actions column hugs its buttons; a table on a phone drops its secondary
   columns (`.t-wide`) rather than scroll sideways. */
.table .t-actions { width: 1%; white-space: nowrap; text-align: right; }
@media (hover: none) { .t-row-actions { opacity: 1; } }
@media (max-width: 899px) {
  .table .t-wide { display: none; }
  .table td, .table th { padding-left: .6rem; padding-right: .6rem; }
}
"#;
