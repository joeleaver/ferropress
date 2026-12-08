//! The list rows the content and term screens share (`.row`): a thumbnail or
//! mark, the title over its slug, the status and the time.

pub(super) const LISTS_CSS: &str = r#"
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


@media (max-width: 640px) {
  .row { grid-template-columns: 36px 1fr auto; }
  .row__time, .row__edit { display: none; }
}
"#;
