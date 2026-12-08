//! The list screens' styles (`design/revamp/screens.css`, Posts): the status
//! tabs with their counts, the search, the dense content table (`.table`, with
//! the `.t-*` cells and the row actions that show on hover or focus, always
//! on a touch or narrow screen, and on a line of their own at phone width) and the
//! count line under it (`.tcount`). `.ltabs`, `.tools`, `.search`
//! and `.table` (with `.t-num` counts and the `is-selected` row) are shared
//! by every list screen: Posts, Pages, Terms, Menus. The tabs are
//! `.ltabs` because `.tabs` is taken (the link picker in forms.rs, the theme
//! editor's file tabs), and the count line isn't `.pager`, which is Media's
//! paged nav.
//! The older `.row` list rows are kept for the screens still built on them
//! (terms, redirects, menus, plugins).

pub(super) const LISTS_CSS: &str = r#"
/* A primary button that sizes to its label (`.btn--primary` fills its box). */
.btn--inline { width: auto; }

/* ── Status tabs: each with its count ─────────────────────────────── */
.ltabs { display: flex; gap: 1.25rem; border-bottom: 1px solid var(--rule); margin-bottom: .9rem; }
.ltabs button {
  padding: .5rem 0 .6rem; border: 0; border-bottom: 2px solid transparent; margin-bottom: -1px;
  background: none; color: var(--steel); font: inherit; font-size: .88rem; white-space: nowrap; cursor: pointer;
}
.ltabs button:hover { color: var(--ink); }
.ltabs button[aria-selected="true"] { color: var(--ink); border-bottom-color: var(--minium); font-weight: 500; }
.ltabs .n { margin-left: .3rem; color: var(--steel-2); font-variant-numeric: tabular-nums; }

/* ── Tools: the search field ──────────────────────────────────────── */
.tools { display: flex; align-items: center; gap: .5rem; margin-bottom: .75rem; }
.search {
  display: flex; align-items: center; gap: .45rem; width: 20rem; height: 2.15rem; padding: 0 .65rem;
  border: 1px solid var(--rule-strong); border-radius: var(--radius); background: var(--paper-raise); color: var(--steel);
}
.search:focus-within { border-color: var(--steel); }
.search .icon { width: 15px; height: 15px; flex: none; }
.search input {
  flex: 1; min-width: 0; height: 100%; border: 0; outline: 0; background: transparent;
  color: var(--ink); font: inherit; font-size: .88rem;
}
.search input::placeholder { color: var(--steel-2); }

/* ── The table ────────────────────────────────────────────────────── */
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
/* The row being edited (Terms, Menus). */
.table tbody tr.is-selected td { background: var(--minium-wash); }
.table .col-thumb { width: 3.25rem; padding-right: 0; }
.table .col-actions { width: 1%; }
/* The Posts/Pages title cell: a page sits under its parent, indented by its
   tree depth (`--depth`, set on the cell). */
.table td.t-indent { padding-left: calc(.75rem + var(--depth, 0) * 1.25rem); }
.t-title {
  display: block; padding: 0; border: 0; background: none; text-align: left; cursor: pointer;
  font: 600 1.02rem/1.3 var(--ff-display); color: var(--ink); overflow-wrap: anywhere;
}
.t-title:hover { color: var(--minium); }
button.t-title:focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; border-radius: 2px; }
.t-slug { display: block; font: .76rem var(--ff-mono); color: var(--steel); overflow-wrap: anywhere; }
.t-meta { color: var(--ink-2); font-size: .86rem; }
/* Right-set counts; `.table th` sets left alignment, so the heading needs the prefix too. */
.table .t-num {
  width: 6rem; text-align: right; white-space: nowrap;
  font-variant-numeric: tabular-nums; color: var(--ink-2); font-size: .9rem;
}
.table th.t-num { font-size: .78rem; color: var(--steel); }
.t-date { white-space: nowrap; color: var(--ink-2); font-size: .86rem; font-variant-numeric: tabular-nums; }
.t-date small { display: block; color: var(--steel); font-size: .78rem; }
.t-thumb { width: 3.25rem; height: 2.25rem; border-radius: 3px; object-fit: cover; display: block; background: var(--paper-sink); }
.t-thumb--none { background: transparent; border: 1px dashed var(--rule); }
.t-row-actions { opacity: 0; display: flex; gap: .15rem; justify-content: flex-end; }
.table tbody tr:hover .t-row-actions, .table tbody tr:focus-within .t-row-actions { opacity: 1; }
/* Nothing to hover with on a touch screen: the actions always show. */
@media (hover: none) { .t-row-actions { opacity: 1; } }
.t-row-actions .btn { min-height: 1.8rem; padding: 0 .5rem; font-size: .8rem; text-decoration: none; }
/* A finger needs a full-size target wherever the screen is touched (tablets too). */
@media (pointer: coarse) { .t-row-actions .btn { min-height: 2.75rem; padding: 0 .6rem; } }
.tcount { margin: .9rem 0 0; color: var(--steel); font-size: .84rem; }
.danger { color: var(--minium); }

/* ── The trash ────────────────────────────────────────────────────── */
/* A trashed entry can't be opened: its title is not a link. */
.t-title--still { cursor: default; }
.t-title--still:hover { color: var(--ink); }
/* In the trash, the actions are the point: always shown. */
.table.is-trash .t-row-actions { opacity: 1; }
.trash-note { margin: -.2rem 0 .8rem; color: var(--steel); font-size: .84rem; }
/* "Moved to the trash", with the way back. */
.flash {
  display: flex; align-items: center; gap: .75rem; margin-bottom: .9rem; padding: .45rem .5rem .45rem .9rem;
  border: 1px solid var(--rule); border-left: 3px solid var(--green); border-radius: var(--radius);
  background: var(--paper-raise); color: var(--ink-2); font-size: .88rem;
}
.flash > span { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.flash .flash__undo { min-height: 1.8rem; color: var(--minium); font-weight: 500; }
.flash .flash__close { width: 1.8rem; height: 1.8rem; color: var(--steel); font-size: 1.1rem; }
.flash .flash__close:hover { background: var(--paper-hover); color: var(--ink); }

/* ── The older list rows ──────────────────────────────────────────── */
.row {
  display: grid; grid-template-columns: 36px 1fr auto auto auto; align-items: center; gap: 1rem;
  padding: .85rem .5rem .85rem .25rem; border-bottom: 1px solid var(--rule);
  text-decoration: none; color: inherit; width: 100%; background: transparent; border-left: 0; border-right: 0; border-top: 0;
  text-align: left; font: inherit; transition: background .12s;
}
.row:hover { background: var(--paper-raise); }
.row__mark { color: var(--minium); opacity: 0; transition: opacity .12s; }
.row:hover .row__mark { opacity: 1; }
.row__thumb { width: 32px; height: 32px; object-fit: cover; display: block; border: 1px solid var(--rule); border-radius: 2px; }
.row__title { font-family: var(--ff-display); font-weight: 500; font-size: 1.12rem; color: var(--ink); line-height: 1.25; }
.row__slug { display: block; font-family: var(--ff-mono); font-size: .78rem; color: var(--steel); margin-top: .1rem; }
.row__time { font-family: var(--ff-mono); font-size: .78rem; color: var(--steel); white-space: nowrap; }
.row__edit { font-size: .82rem; font-weight: 600; color: var(--steel); display: inline-flex; align-items: center; gap: .3rem; }
.row:hover .row__edit { color: var(--minium-deep); }

/* ── Narrow: the table keeps title, status and the actions ────────── */
@media (max-width: 900px) {
  .ltabs { overflow-x: auto; scrollbar-width: none; }
  .tools { flex-wrap: wrap; }
  .search { width: auto; flex: 1; }
  .col-thumb, .col-author, .col-date, .t-slug { display: none; }
  /* No hover on most narrow screens: the actions always show. */
  .t-row-actions { opacity: 1; }
  .table .t-num { width: 1%; }
}
/* Phone width: each Posts/Pages row is a card, the title beside its status
   and the actions on a line of their own under them, each a full touch
   target. The table's own columns can't fit three buttons beside a title. */
@media (max-width: 640px) {
  .ctable, .ctable tbody { display: block; }
  .ctable thead { display: none; }
  .ctable tr {
    display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: start; column-gap: .75rem;
    padding: .7rem .75rem .45rem; border-bottom: 1px solid var(--rule);
  }
  .ctable tr:last-child { border-bottom: 0; }
  .table.ctable tbody tr:hover td { background: none; }
  .table.ctable td { display: block; padding: 0; border: 0; }
  /* Left in each row: the title (with its status beside it), then the actions. */
  .ctable td.col-thumb, .ctable td.col-author, .ctable td.col-date { display: none; }
  .table.ctable td.t-indent { padding-left: calc(var(--depth, 0) * 1.25rem); }
  .ctable td.col-actions { grid-column: 1 / -1; width: auto; margin-top: .3rem; }
  .ctable .t-row-actions { justify-content: flex-start; flex-wrap: wrap; gap: .25rem; margin-left: -.6rem; }
  .ctable .t-row-actions .btn { min-height: 2.75rem; padding: 0 .6rem; font-size: .88rem; }
  .row { grid-template-columns: 36px 1fr auto; }
  .row__time, .row__edit { display: none; }
}
"#;
