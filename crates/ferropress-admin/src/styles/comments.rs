//! The Comments screen's styles: the status tabs with their counts, the moderation
//! queue as one dense list (hairline rows, actions shown on hover or focus, always
//! on touch screens), and the pager. Follows `design/revamp/screens.css`'s `.tabs`
//! and `.table`.

pub(super) const COMMENTS_CSS: &str = r#"
/* Status tabs: the four queues, each with its count. */
.cstatus{display:flex;gap:1.25rem;margin:0 0 .9rem;padding:0;list-style:none;border-bottom:1px solid var(--rule)}
.cstatus__tab{display:inline-flex;align-items:baseline;gap:.3rem;padding:.5rem 0 .6rem;margin-bottom:-1px;
  background:none;border:0;border-bottom:2px solid transparent;font:inherit;font-size:.88rem;color:var(--steel);cursor:pointer}
.cstatus__tab:hover{color:var(--ink)}
.cstatus__tab[aria-current="true"]{color:var(--ink);border-bottom-color:var(--minium);font-weight:500}
.cstatus__n{color:var(--steel-2);font-variant-numeric:tabular-nums}
.cstatus__tab--waiting .cstatus__n{color:var(--minium-deep);font-weight:600}

/* The queue: one surface, a hairline between comments. */
.clist{list-style:none;margin:0;padding:0;background:var(--paper-raise);border:1px solid var(--rule);
  border-radius:var(--radius-lg);overflow:hidden}
.crow{display:grid;grid-template-columns:minmax(0,13rem) minmax(0,1fr);gap:1.25rem;padding:.75rem 1rem .6rem;
  border-bottom:1px solid var(--rule)}
.crow:last-child{border-bottom:0}
.crow:hover{background:var(--paper-hover)}
.crow.is-busy{opacity:.55}
.crow__who{min-width:0}
.crow__name{font-weight:600;font-size:.92rem;color:var(--ink);overflow-wrap:anywhere}
.crow__contact{display:block;font-size:.78rem;color:var(--steel);overflow-wrap:anywhere;text-decoration:none}
.crow__contact:hover{color:var(--ink);text-decoration:underline}
.crow__main{min-width:0}
.crow__meta{display:flex;flex-wrap:wrap;align-items:baseline;gap:.25rem .7rem;font-size:.8rem;color:var(--steel);margin-bottom:.25rem}
.crow__on a{color:var(--ink-2);font-weight:500;text-decoration:none}
.crow__on a:hover{color:var(--minium);text-decoration:underline}
.crow__reply{padding:0 .4rem;border:1px solid var(--rule-strong);border-radius:3px;font-size:.74rem;color:var(--ink-2)}
.crow__date{font-variant-numeric:tabular-nums}
.crow__body{margin:0;color:var(--ink);font-size:.92rem;line-height:1.5;white-space:pre-wrap;overflow-wrap:anywhere;max-width:46rem}
.crow__actions{display:flex;flex-wrap:wrap;gap:.15rem .25rem;margin:.3rem 0 0 -.5rem}
.crow__act{background:transparent;border:0;padding:.2rem .5rem;font:inherit;font-size:.82rem;font-weight:500;color:var(--steel);
  border-radius:var(--radius);cursor:pointer}
.crow__act:hover{color:var(--ink);background:var(--paper-sink)}
.crow__act--go{color:var(--green)}
.crow__act--go:hover{color:var(--green);background:var(--green-wash)}
.crow__act--danger{color:var(--minium-deep)}
.crow__act--danger:hover{color:var(--minium-deep);background:var(--minium-wash)}
.crow__act[disabled]{opacity:.45;cursor:default}
/* With a pointer that hovers, a row's actions show on hover or keyboard focus. */
@media (hover:hover){
  .crow__actions{opacity:0}
  .crow:hover .crow__actions,.crow:focus-within .crow__actions{opacity:1}
}

.cempty{padding:2.5rem 1.6rem;text-align:center;color:var(--steel);border:1px dashed var(--rule-strong);border-radius:var(--radius-lg)}
.cpager{display:flex;align-items:center;justify-content:space-between;gap:1rem;margin-top:.9rem}
.cpager__where{font-size:.84rem;color:var(--steel);font-variant-numeric:tabular-nums}
.cnote{margin:.4rem 0 1rem;font-size:.85rem;color:var(--minium-deep)}

@media (max-width:899px){
  .crow{grid-template-columns:minmax(0,1fr);gap:.15rem}
  .crow__who{display:flex;flex-wrap:wrap;align-items:baseline;gap:0 .6rem}
  .crow__contact{display:inline}
  .cstatus{overflow-x:auto;scrollbar-width:none}
  .cstatus__tab{flex:0 0 auto;white-space:nowrap}
}
"#;
