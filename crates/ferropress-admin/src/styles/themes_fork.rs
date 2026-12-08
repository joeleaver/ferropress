//! The theme screens' styles for forks and lineage (P3; see [`super::themes`] for why
//! every rule is scoped under `.te`), ported from the mockup's "Fork and lineage"
//! section (`docs/design/mockups/theme-editing/theme-editing.css`): a field's hint and
//! refusal, the fork dialog's source box, and the lineage panel above the timeline.

pub(super) const THEMES_FORK_CSS: &str = r#"
.te .field__hint{margin:.3rem 0 0;font-size:.8rem;color:var(--steel)}
.te .field__err{margin:.3rem 0 0;font-size:.84rem;font-weight:600;color:var(--minium-deep)}
.te .input[aria-invalid="true"]{border-bottom-color:var(--minium);background:var(--minium-wash)}
.te .input--id{font-family:var(--ff-mono);font-size:.88rem}
.te .forkfrom{display:grid;grid-template-columns:auto 1fr;gap:.15rem 1rem;align-items:center;padding:.8rem 1rem;border:1px solid var(--rule);border-left:4px solid var(--ochre);border-radius:var(--radius);background:var(--paper);margin-bottom:1.1rem}
.te .forkfrom .plate{grid-row:span 2;font-size:2.2rem;line-height:1}
.te .forkfrom .tag{grid-row:span 2}
.te .forkfrom p{margin:0;font-size:.88rem;color:var(--ink-2)}
.te .forkfrom__src{font-weight:600;color:var(--ink)}
.te .lineage{padding:.9rem 1.1rem 1rem}
.te .lineage__head{display:flex;align-items:baseline;gap:.8rem;margin:0 0 .7rem}
.te .lineage__head h2{font-family:var(--ff-display);font-size:1.1rem;font-weight:600;color:var(--ink);margin:0}
.te .lineage__chain{list-style:none;margin:0;padding:0;display:flex;flex-wrap:wrap;align-items:center;gap:.5rem 0}
.te .lineage__node{display:flex;align-items:center;gap:.55rem;padding:.35rem .7rem .35rem 0}
.te .lineage__node--joined::before{content:"";width:1.6rem;height:2px;background:var(--rule-strong);margin-right:.2rem}
.te .lineage__node .plate{font-size:1.25rem}
.te .lineage__name{display:block;font-weight:600;color:var(--ink);line-height:1.2}
.te .lineage__name .linkbtn{color:inherit}
.te .lineage__meta{display:block;font-size:.78rem;color:var(--steel)}
.te .lineage__node--here{background:var(--minium-wash);border-radius:var(--radius);padding-left:.7rem}
.te .lineage__node--here .lineage__name{font-family:var(--ff-display);font-size:1.05rem}
.te .lineage__node--gone .lineage__name{color:var(--steel);text-decoration:line-through;text-decoration-thickness:1px}
.te .lineage__forks{list-style:none;margin:.9rem 0 0;padding:.7rem 0 0;border-top:1px solid var(--rule)}
.te .lineage__fork{display:flex;flex-wrap:wrap;align-items:baseline;gap:.2rem .8rem;padding:.3rem 0 .3rem calc(1.2rem + var(--depth, 0) * 1.4rem);position:relative;font-size:.9rem}
.te .lineage__fork::before{content:"";position:absolute;left:calc(.3rem + var(--depth, 0) * 1.4rem);top:0;height:1.05rem;width:.6rem;border-left:2px solid var(--rule-strong);border-bottom:2px solid var(--rule-strong)}
.te .lineage__forks .lineage__name{display:inline}
.te .lineage__forks .lineage__acts{margin-left:auto;display:flex;gap:.4rem}
.te .lineage__none{margin:.9rem 0 0;padding-top:.7rem;border-top:1px solid var(--rule);font-size:.88rem;color:var(--steel)}
"#;
