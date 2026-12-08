//! What the settings-area tables (Users, Redirects, Plugins, API tokens) add to
//! the shared list table in `lists.rs`: a cell's warning line, an actions column
//! that hugs its buttons, row actions always shown on touch screens, and
//! secondary columns (`.t-wide`) that a phone drops rather than scroll sideways.

pub(super) const SETTINGS_TABLES_CSS: &str = r#"
/* A cell's warning line. */
.t-warn { display: block; color: var(--ochre); font-size: .78rem; }

/* The actions column hugs its buttons; a table on a phone drops its secondary
   columns (`.t-wide`) rather than scroll sideways. */
.table .t-actions { width: 1%; white-space: nowrap; text-align: right; }
@media (hover: none) { .t-row-actions { opacity: 1; } }
@media (max-width: 899px) {
  .table .t-wide { display: none; }
  .table td, .table th { padding-left: .6rem; padding-right: .6rem; }
}
"#;
