//! The site forms' styles (`design/revamp/forms.html` / `forms.css`, docs/design/forms.md
//! 3.3): the forms list, the form editor's field and submit cards and settings panel,
//! the form embed card in a post, and the submissions inbox and one submission.
//!
//! The one idea: a field card is a proof of the field as a visitor will meet it, set
//! like a printed form — the label in the sheet's serif, the blank drawn as a ruled
//! fill-in line, the machine name stamped in the margin like a printer's mark.
//! Everything else uses the shell's own table, tabs (`.ltabs`) and panels. (`forms`
//! is the admin's own form controls; this is the site's forms.)

pub(super) const SITE_FORMS_CSS: &str = r#"
/* ── Field and submit cards ─────────────────────────────────────── */
.fmcard { padding: .9rem 1rem .8rem; }
.fmcard__proof { display: grid; grid-template-columns: 1fr auto; column-gap: 1rem; align-items: start; }
.fmcard__label { font: 500 1.02rem/1.35 var(--ff-display); color: var(--ink); }
.fmcard__label[data-hidden="true"] { color: var(--steel); font-style: italic; }
.fmcard__req { color: var(--minium); margin-left: .15rem; }
.fmcard__mark { font: .74rem/1.6 var(--ff-mono); color: var(--steel); text-align: right; white-space: nowrap; }
.fmcard__mark b { font-weight: 500; color: var(--ink-2); }
.fmcard__help { grid-column: 1 / -1; margin: .1rem 0 0; font-size: .84rem; color: var(--steel); }
/* The blank: a fill-in line, taller for a message, a box for a tick. */
.fmcard__blank { grid-column: 1 / -1; margin-top: .45rem; height: 1.7rem; border-bottom: 1.5px solid var(--rule-strong);
  font: .9rem/1.7rem var(--ff-ui); color: var(--steel-2); }
.fmcard__blank--area { height: 4.2rem; border: 1.5px solid var(--rule-strong); border-radius: var(--radius); padding: 0 .5rem; }
.fmcard__blank--hidden { border-bottom-style: dashed; }
.fmcard__opts { grid-column: 1 / -1; display: flex; flex-wrap: wrap; gap: .3rem 1.1rem; margin: .5rem 0 0; padding: 0; list-style: none;
  font-size: .9rem; color: var(--ink-2); }
.fmcard__opts li::before { content: ""; display: inline-block; width: .8rem; height: .8rem; margin-right: .4rem; vertical-align: -.05rem;
  border: 1.5px solid var(--rule-strong); border-radius: 50%; }
.fmcard__opts[data-shape="box"] li::before { border-radius: 2px; }
.fmcard__opts[data-shape="select"] li::before { display: none; }
.fmcard__tick { display: flex; gap: .55rem; align-items: baseline; }
.fmcard__tick::before { content: ""; flex: none; width: .95rem; height: .95rem; border: 1.5px solid var(--rule-strong); border-radius: 2px; transform: translateY(.12rem); }
.fmcard__bar { display: flex; align-items: center; gap: .75rem; margin-top: .65rem; font-size: .82rem; }
.fmcard__panel { margin-top: .8rem; padding-top: .8rem; border-top: 1px solid var(--rule); }
.fmcard__options { display: grid; gap: .35rem; }
.fmcard__option.lyfield { grid-template-columns: 1fr 10rem auto; gap: .4rem; align-items: center; }
.lyfield textarea { font: .85rem/1.4 var(--ff-ui); color: var(--ink); padding: .4rem .5rem; resize: vertical;
  border: 1px solid var(--rule-strong); border-radius: var(--radius); background: var(--paper); }
.fmcard__note { margin: .35rem 0 0; font-size: .8rem; color: var(--ochre); }
/* The submit button's proof: the button itself, its label typed in place. */
.fmsubmit { display: flex; align-items: center; gap: .75rem; }
.fmsubmit__button { display: inline-flex; padding: .55rem 1.15rem; border-radius: var(--radius); background: var(--ink); color: var(--paper);
  font-weight: 600; font-size: .92rem; }
.fmsubmit input { width: 14rem; }

/* ── The form embed card in a post ──────────────────────────────── */
.fmembed { display: grid; grid-template-columns: auto 1fr auto; gap: .2rem 1rem; align-items: center; padding: .85rem 1rem; }
.fmembed__glyph { grid-row: span 2; width: 2.4rem; height: 2.4rem; display: grid; place-items: center; border-radius: var(--radius);
  background: var(--paper-sink); color: var(--ink-2); font-size: 1.15rem; }
.fmembed__title { font: 600 1.02rem/1.3 var(--ff-display); color: var(--ink); }
.fmembed__sub { font-size: .82rem; color: var(--steel); }
.fmembed__acts { grid-row: span 2; display: flex; gap: .6rem; }
.fmembed[data-state="trashed"] { border-color: var(--minium); }
.fmembed[data-state="trashed"] .fmembed__sub { color: var(--minium); }
.fmpick { display: grid; gap: .2rem; max-height: 20rem; overflow: auto; margin: .5rem 0; }
.fmpick button { display: flex; justify-content: space-between; gap: 1rem; padding: .55rem .7rem; border: 1px solid transparent; border-radius: var(--radius);
  background: none; color: var(--ink-2); text-align: left; font: inherit; }
.fmpick button:hover, .fmpick button:focus-visible { background: var(--paper-hover); border-color: var(--rule); }
.fmpick small { color: var(--steel); }

/* ── Forms list ─────────────────────────────────────────────────── */
.fmlist__title { font-weight: 600; color: var(--ink); background: none; border: 0; padding: 0; font: inherit; cursor: pointer; text-align: left; }
.fmlist__title:hover { color: var(--minium); }
.fmlist__where { font-size: .82rem; color: var(--steel); }
.fmlist__where a { color: var(--ink-2); }
.fmlist__count { font-variant-numeric: tabular-nums; color: var(--ink-2); }
.fmlist__count b { margin-left: .4rem; padding: 0 .4rem; border-radius: 999px; background: var(--minium-wash); color: var(--minium); font-size: .76rem; font-weight: 600; }
.stamp--open { background: var(--green-wash); color: var(--green); }
.stamp--closed { background: var(--paper-sink); color: var(--steel); }

/* ── Inbox ──────────────────────────────────────────────────────── */
.fminbox__filters { display: flex; flex-wrap: wrap; gap: .5rem; align-items: center; margin-bottom: .75rem; }
.fminbox__filters .search { width: 18rem; }
.fminbox__filters input[type="date"] { height: 2.15rem; }
.fminbox__row { cursor: pointer; }
.fminbox__row[data-unread="true"] td { font-weight: 600; color: var(--ink); }
.fminbox__row[data-unread="true"] .fminbox__dot { background: var(--minium); }
.fminbox__dot { display: inline-block; width: .5rem; height: .5rem; border-radius: 50%; background: transparent; }
.fminbox__gist { max-width: 30rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.fminbox__gist span + span::before { content: " / "; color: var(--steel-2); font-weight: 400; }
.verdict--suspect { background: var(--ochre-wash); color: var(--ochre); }
.verdict--spam { background: var(--minium-wash); color: var(--minium); }
.fminbox__exports { display: flex; gap: .5rem; align-items: center; }
/* One submission: its values under their labels, read like a filled-in form. */
.fmsub { display: grid; gap: 1.1rem; }
.fmsub__values { display: grid; grid-template-columns: minmax(8rem, 14rem) 1fr; margin: 0; border-top: 1px solid var(--rule); }
.fmsub__values dt, .fmsub__values dd { margin: 0; padding: .6rem .25rem; border-bottom: 1px solid var(--rule); }
.fmsub__values dt { color: var(--steel); font-size: .86rem; }
.fmsub__values dd { color: var(--ink); white-space: pre-wrap; overflow-wrap: anywhere; font: 1rem/1.5 var(--ff-display); }
.fmsub__values dd.is-empty { color: var(--steel-2); font: .86rem var(--ff-ui); }
.fmsub__meta { font-size: .84rem; color: var(--steel); }
.fmsub__signals { display: flex; flex-wrap: wrap; gap: .3rem; }
.fmsub__deliveries { margin: 0; padding: 0; list-style: none; font-size: .86rem; }
.fmsub__deliveries li { padding: .4rem 0; border-bottom: 1px solid var(--rule); }

.fmsub__pair { display: contents; }
.fmsub__head { margin: 0 0 .3rem; font: 600 .9rem var(--ff-ui); color: var(--ink); }
.fmhint { margin: 0 0 1rem; font-size: .84rem; color: var(--steel); }
.fminbox__note { margin: -.25rem 0 .75rem; font-size: .8rem; color: var(--steel); }
.fminbox__day { display: inline-flex; align-items: center; gap: .35rem; font-size: .82rem; color: var(--steel); }

/* The "+" menu's line where a list is still loading or empty. */
.blkmenu__note { margin: 0; padding: .3rem .55rem; font-size: .82rem; color: var(--steel); }
.blkmenu small { color: var(--steel); }

/* ── The form editor's settings panel and notices ───────────────── */
.fmset .lycard__grid { grid-template-columns: minmax(0, 1fr); }
/* The inbox's bulk bar, over the table while rows are ticked. */
.fmbulk { display: flex; flex-wrap: wrap; align-items: center; gap: .5rem; margin-bottom: .6rem; font-size: .86rem; color: var(--ink-2); }
.fmbulk__right { margin-left: auto; }
.fminbox__row td.check, .fminbox th.check { width: 2rem; }
.fminbox__more { margin-top: .8rem; }
@media (max-width: 900px) {
  .fminbox__filters .search { width: auto; flex: 1; }
  .fminbox__gist { max-width: 14rem; }
  .fmsub__values { grid-template-columns: 1fr; }
  .fmsub__values dt { border-bottom: 0; padding-bottom: 0; }
}
"#;
