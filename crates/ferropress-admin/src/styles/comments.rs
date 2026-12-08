//! The Comments screen's styles (`design/comments-mockup.html`): the nav's pending
//! badge, the status tabs, the comment rows with their actions, and the pager.

pub(super) const COMMENTS_CSS: &str = r#"
/* The nav's pending badge: a small minium slug, only when something waits. */
.adminnav__badge{display:inline-block;min-width:1.25rem;margin-left:.35rem;padding:0 .3rem;border-radius:2px;
  background:var(--minium);color:var(--on-accent);font-family:var(--ff-mono);font-size:.7rem;font-weight:500;line-height:1.25rem;text-align:center}

/* Status strip: the four queues, each with its count. */
.cstatus{display:flex;flex-wrap:wrap;gap:0;margin:0 0 1.1rem;padding:0;list-style:none;border-bottom:1px solid var(--rule)}
.cstatus__tab{display:inline-flex;align-items:baseline;gap:.45rem;padding:.55rem .9rem;background:transparent;border:0;
  font:inherit;font-size:.92rem;color:var(--steel);position:relative}
.cstatus__tab:hover{color:var(--ink)}
.cstatus__tab[aria-current="true"]{color:var(--ink);font-weight:600}
.cstatus__tab[aria-current="true"]::after{content:"";position:absolute;left:.6rem;right:.6rem;bottom:-1px;height:3px;background:var(--minium)}
.cstatus__n{font-family:var(--ff-mono);font-size:.75rem;color:var(--steel)}
.cstatus__tab--waiting .cstatus__n{color:var(--minium-deep);font-weight:500}

.clist{list-style:none;margin:0;padding:0}
.crow{display:grid;grid-template-columns:13rem minmax(0,1fr);gap:1.2rem;padding:.9rem 1rem .8rem;margin-bottom:.45rem;
  background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius);position:relative}
/* A comment nobody has approved yet carries the ochre "held" rule. */
.crow--pending::before{content:"";position:absolute;left:-1px;top:-1px;bottom:-1px;width:3px;background:var(--ochre);border-radius:var(--radius) 0 0 var(--radius)}
.crow.is-busy{opacity:.55}
.crow__who{min-width:0}
.crow__name{font-family:var(--ff-display);font-weight:600;font-size:1.05rem;color:var(--ink);overflow-wrap:anywhere}
.crow__contact{display:block;font-family:var(--ff-mono);font-size:.72rem;color:var(--steel);overflow-wrap:anywhere;text-decoration:none}
.crow__contact:hover{color:var(--ink);text-decoration:underline}
.crow__main{min-width:0}
.crow__meta{display:flex;flex-wrap:wrap;align-items:baseline;gap:.3rem .7rem;font-size:.82rem;color:var(--steel);margin-bottom:.35rem}
.crow__on a{color:var(--ink-2);font-weight:500}
.crow__on a:hover{color:var(--minium-deep)}
.crow__date{font-family:var(--ff-mono);font-size:.74rem}
.tag--reply{color:var(--steel-tag)}
.crow__body{margin:0;color:var(--ink);white-space:pre-wrap;overflow-wrap:anywhere;max-width:44rem}
.crow__actions{display:flex;flex-wrap:wrap;gap:.15rem .4rem;margin-top:.45rem;margin-left:-.5rem}
.crow__act{background:transparent;border:0;padding:.25rem .5rem;font:inherit;font-size:.84rem;font-weight:600;color:var(--steel);border-radius:2px}
.crow__act:hover{color:var(--ink);background:var(--paper-sink)}
.crow__act--go{color:var(--green)}
.crow__act--go:hover{color:var(--green);background:var(--green-wash)}
.crow__act--danger{color:var(--minium-deep)}
.crow__act--danger:hover{color:var(--minium-deep);background:var(--minium-wash)}
.crow__act[disabled]{opacity:.45;cursor:default}

.cempty{padding:2rem 1.6rem;text-align:center;color:var(--steel);border:1px dashed var(--rule);border-radius:var(--radius)}
.cpager{display:flex;align-items:center;justify-content:space-between;gap:1rem;margin-top:1rem}
.cpager__where{font-family:var(--ff-mono);font-size:.78rem;color:var(--steel)}
.cnote{margin:.4rem 0 1rem;font-size:.85rem;color:var(--minium-deep)}

@media (max-width:820px){
  .crow{grid-template-columns:minmax(0,1fr);gap:.4rem}
  .cstatus{flex-wrap:nowrap;overflow-x:auto}
  .cstatus__tab{flex:0 0 auto}
}
"#;
