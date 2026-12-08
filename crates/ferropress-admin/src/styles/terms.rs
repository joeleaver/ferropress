//! The taxonomy term screen (`View::Terms`): the add/edit form in a readable
//! column beside the full-width term table, stacking above it on narrow
//! windows. Scoped under `.termscreen`.
//!
//! The table itself is the shared `.table` (`table.rs`).

pub(super) const TERMS_CSS: &str = r#"
.termscreen {
  display: grid; grid-template-columns: minmax(17rem, 22rem) minmax(0, 1fr);
  gap: 2rem; align-items: start; padding-top: .5rem;
}

/* ── the form column ─────────────────────────────────────────────── */
.termform { position: sticky; top: 5.5rem; }
.termform__title { margin: 0 0 .9rem; font: 600 1.15rem/1.25 var(--ff-display); color: var(--ink); }
.termform__fields { display: grid; gap: 1rem; }
.termform__help { margin: .4rem 0 0; font-size: .8rem; line-height: 1.4; color: var(--steel); }
.termform__actions { display: flex; align-items: center; gap: .5rem; margin-top: 1.25rem; flex-wrap: wrap; }
.termform__spacer { flex: 1; }
.termform__dirty { margin: .6rem 0 0; }

/* ── the table column ────────────────────────────────────────────── */
.termlist { min-width: 0; }
.termlist__count { margin: 0 0 .6rem; font-size: .86rem; color: var(--steel); min-height: 1.3em; }
.termlist__state { margin: 0; padding: 1.2rem 0; color: var(--steel); }
.termlist__state.err { color: var(--minium-deep); }
.termlist__note { margin: .7rem 0 0; font-size: .82rem; color: var(--steel); }
.termtable .col-desc { max-width: 28rem; }

@media (max-width: 1100px) {
  .termscreen { grid-template-columns: minmax(0, 1fr); gap: 1.75rem; }
  .termform { position: static; max-width: 44rem; }
}
@media (max-width: 900px) {
  .termtable .col-desc { display: none; }
}
"#;
