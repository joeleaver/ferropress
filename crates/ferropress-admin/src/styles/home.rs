//! The Home screen's styles (`design/revamp/screens.css`, Home): two columns of
//! panels (one on a phone), the short post lists, the pending comments, the
//! Quick draft form and the site summary.

pub(super) const HOME_CSS: &str = r#"
.home { display: grid; grid-template-columns: minmax(0, 1.6fr) minmax(0, 1fr); gap: 1.5rem; align-items: start; }
.home__col { display: grid; gap: 1.5rem; min-width: 0; }
.home .panel { padding: 0; margin: 0; border-radius: var(--radius-lg); box-shadow: none; }
.panel__head { display: flex; align-items: baseline; justify-content: space-between; gap: 1rem; padding: .9rem 1.1rem .5rem; }
.panel__head h2 { margin: 0; font: 600 1.12rem/1.2 var(--ff-display); color: var(--ink); }
.panel__n {
  display: inline-block; margin-left: .45rem; padding: 0 .4rem; border-radius: 2px; vertical-align: .1rem;
  background: var(--minium); color: var(--on-accent); font: 500 .72rem/1.25rem var(--ff-mono);
}
.panel__link { padding: 0; border: 0; background: none; font: inherit; font-size: .84rem; color: var(--steel); cursor: pointer; }
.panel__link:hover { color: var(--minium); text-decoration: underline; }
.panel__empty { margin: 0; padding: .2rem 1.1rem 1rem; font-size: .88rem; color: var(--steel); }

.list { list-style: none; margin: 0; padding: 0 0 .4rem; }
.list:empty { display: none; }
.list li { display: flex; align-items: center; gap: .9rem; padding: .6rem 1.1rem; border-top: 1px solid var(--rule); }
.list li:hover { background: var(--paper-hover); }
.list .grow { flex: 1; min-width: 0; }
.list .t-title { font-size: 1rem; }
.sub-line { display: block; font-size: .8rem; color: var(--steel); }
.comment p { margin: .15rem 0 0; font-size: .88rem; color: var(--ink-2); overflow-wrap: anywhere; }
.comment .sub-line b { color: var(--ink); font-weight: 500; }

.quick { padding: .25rem 1.1rem 1.1rem; }
.quick input, .quick textarea {
  display: block; width: 100%; border: 1px solid var(--rule-strong); border-radius: var(--radius);
  background: var(--paper); color: var(--ink); font: inherit; padding: .55rem .65rem;
}
.quick input:focus, .quick textarea:focus { outline: 2px solid var(--minium); outline-offset: -1px; }
.quick input { font: 600 1.05rem var(--ff-display); margin-bottom: .5rem; }
.quick textarea { min-height: 5.5rem; resize: vertical; font-family: var(--ff-display); line-height: 1.6; }
.quick__problem { margin: .5rem 0 0; font-size: .85rem; color: var(--minium-deep); }
.quick__foot { display: flex; align-items: center; justify-content: flex-end; gap: .75rem; margin-top: .6rem; }
.quick__saved { margin-right: auto; font-size: .85rem; color: var(--green); }

.site-state { margin: 0; padding: .2rem 1.1rem 1rem; display: grid; gap: .55rem; font-size: .86rem; }
.site-state div { display: flex; justify-content: space-between; gap: 1rem; }
.site-state dt { color: var(--steel); }
.site-state dd { margin: 0; color: var(--ink); text-align: right; }

@media (max-width: 900px) {
  .home { grid-template-columns: minmax(0, 1fr); }
}
"#;
