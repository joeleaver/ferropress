//! The Import screen's styles (Tools › Import): the three stages, the export's
//! drop zone and summary, the run's seven-step bar, the report (verdict, the tally
//! table, findings by level), and the notice other roles see in its place.

pub(super) const IMPORT_CSS: &str = r#"
.imp{max-width:58rem}
.imp__intro{margin:0 0 1.2rem;font-size:.9rem;line-height:1.5;color:var(--steel);max-width:44rem}
.imp__stages{display:flex;margin:0 0 1.4rem;padding:0;list-style:none;border-bottom:1px solid var(--rule)}
.imp__stage{display:flex;align-items:baseline;gap:.5rem;padding:.55rem 1.1rem .6rem 0;margin-right:1.1rem;font-size:.88rem;color:var(--steel);border-bottom:2px solid transparent;margin-bottom:-1px}
.imp__stage b{font-family:var(--ff-display);font-weight:600;font-size:1.05rem;color:var(--steel-2)}
.imp__stage--now{color:var(--ink);border-bottom-color:var(--minium)}
.imp__stage--now b{color:var(--minium)}
.imp__stage--done{color:var(--ink-2)}
.imp__stage--done b{color:var(--green)}
.imp__drop{display:block;width:100%;font:inherit;color:inherit;position:relative;padding:2.2rem 1.5rem;text-align:center;border:1.5px dashed var(--rule-strong);border-radius:var(--radius-lg);background:var(--paper-raise);cursor:pointer}
.imp__drop:hover,.imp__drop:focus-within{border-color:var(--minium);background:var(--minium-wash)}
.imp__drop-title{display:block;font-family:var(--ff-display);font-size:1.25rem;font-weight:600;color:var(--ink)}
.imp__drop-note{display:block;margin-top:.35rem;font-size:.85rem;color:var(--steel)}
.imp__file{display:flex;flex-wrap:wrap;align-items:baseline;gap:.3rem 1rem;padding:1rem 1.1rem;background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius-lg)}
.imp__file-name{font-family:var(--ff-display);font-size:1.2rem;font-weight:600;color:var(--ink);overflow-wrap:anywhere}
.imp__file-site{font-size:.86rem;color:var(--steel);overflow-wrap:anywhere}
.imp__file .btn{margin-left:auto;width:auto}
.imp__holds{display:flex;flex-wrap:wrap;gap:.3rem 1.4rem;width:100%;margin:.5rem 0 0;padding:.6rem 0 0;border-top:1px solid var(--rule);list-style:none;font-size:.86rem;color:var(--ink-2)}
.imp__holds b{font-weight:600;color:var(--ink);font-variant-numeric:tabular-nums}
.imp__archive{margin:.8rem 0 0;padding:.8rem 1.1rem;border:1px solid var(--rule);border-radius:var(--radius-lg)}
.imp__archive-head{display:grid;grid-template-columns:1fr auto;gap:.15rem 1.2rem;align-items:center}
.imp__archive-title{font-weight:600;color:var(--ink);overflow-wrap:anywhere}
.imp__archive-note{grid-row:2;font-size:.84rem;line-height:1.45;color:var(--steel);max-width:40rem;font-variant-numeric:tabular-nums}
.imp__archive .btn{grid-column:2;grid-row:1/3;width:auto}
.imp__archive-bar{grid-column:1/-1;margin-top:.45rem}
.imp__archive .imp__err{margin:.6rem 0 0}
.imp__opts{display:flex;flex-wrap:wrap;gap:1rem 2rem;align-items:flex-start;margin:1.1rem 0}
.imp__opt{max-width:24rem;font-size:.88rem;color:var(--ink-2)}
.imp__opt label{display:flex;gap:.5rem;align-items:baseline;color:var(--ink);font-weight:500}
.imp__opt small{display:block;margin:.2rem 0 0 1.5rem;color:var(--steel);font-size:.8rem;line-height:1.4}
.imp__opt select{margin-top:.3rem}
.imp__go{display:flex;flex-wrap:wrap;gap:.6rem;align-items:center}
.imp__go .btn{width:auto}
.imp__go-note{font-size:.84rem;color:var(--steel)}
.imp__run{margin:1.4rem 0 0;padding:1rem 1.1rem 1.1rem;border:1px solid var(--rule);border-radius:var(--radius-lg);background:var(--paper-raise)}
.imp__run-head{display:flex;flex-wrap:wrap;align-items:baseline;gap:.3rem 1rem;margin-bottom:.7rem}
.imp__run-title{font-weight:600;color:var(--ink)}
.imp__run-count{margin-left:auto;font-size:.86rem;color:var(--steel);font-variant-numeric:tabular-nums}
.imp__run-head .imp__cancel{min-height:0;padding:.15rem .5rem;font-size:.84rem}
.imp__run-note{margin:.7rem 0 0;font-size:.86rem;color:var(--ink-2)}
.imp__bar{display:grid;grid-template-columns:repeat(7,1fr);gap:3px}
.imp__seg{height:6px;border-radius:2px;background:var(--paper-sink);overflow:hidden}
.imp__seg i{display:block;height:100%;width:0;background:var(--minium);transition:width .3s ease}
.imp__seg--done i{width:100%;background:var(--green)}
.imp__steps{display:grid;grid-template-columns:repeat(7,1fr);gap:3px;margin-top:.35rem;font-size:.74rem;color:var(--steel-2)}
.imp__steps span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.imp__steps .is-now{color:var(--ink);font-weight:600}
.imp__report{margin-top:1.6rem}
.imp__verdict{display:flex;flex-wrap:wrap;align-items:baseline;gap:.4rem 1rem;margin:0 0 1rem}
.imp__verdict h2{margin:0;font-family:var(--ff-display);font-size:1.45rem;font-weight:600;color:var(--ink)}
.imp__verdict p{margin:0;font-size:.88rem;color:var(--steel)}
.imp__denied{max-width:40rem;margin:1.5rem 0;padding:.9rem 1.1rem 1rem;background:var(--ochre-wash);border:1px solid var(--ochre-line);border-left:4px solid var(--ochre);border-radius:var(--radius)}
.imp__denied-title{margin:0 0 .3rem;font-weight:600;color:var(--ink)}
.imp__denied p{margin:0;font-size:.87rem;color:var(--ink-2)}
.imp__denied p+p{margin-top:.3rem}
.imp__tally{margin:0 0 1.4rem}
.imp__tally td.t-num,.imp__tally th.t-num{text-align:right;width:6.5rem}
.imp__tally .is-zero{color:var(--steel-2)}
.imp__tally .is-made{color:var(--green);font-weight:600}
.imp__tally .is-conflict{color:var(--ochre);font-weight:600}
.imp__tally .is-failed{color:var(--minium-deep);font-weight:600}
.imp__kind{font-weight:500;color:var(--ink)}
.imp__tabs{display:flex;flex-wrap:wrap;border-bottom:1px solid var(--rule);margin:0 0 .2rem}
.imp__tab{background:transparent;border:0;border-bottom:2px solid transparent;margin-bottom:-1px;padding:.45rem .9rem .5rem 0;margin-right:.9rem;font:inherit;font-size:.88rem;font-weight:600;color:var(--steel);cursor:pointer}
.imp__tab:hover{color:var(--ink)}
.imp__tab[aria-selected=true]{color:var(--ink);border-bottom-color:var(--minium)}
.imp__tab span{font-weight:400;font-variant-numeric:tabular-nums;color:var(--steel)}
.imp__codes{display:flex;flex-wrap:wrap;gap:.35rem;margin:.8rem 0}
.imp__code{display:inline-flex;gap:.4rem;align-items:baseline;padding:.2rem .6rem;border:1px solid var(--rule);border-radius:99px;background:var(--paper-raise);font-family:var(--ff-mono);font-size:.76rem;color:var(--ink-2)}
.imp__code b{font-family:var(--ff-ui);font-weight:600;color:var(--ink)}
.imp__findings{margin:0;padding:0;list-style:none}
.imp__finding{display:grid;grid-template-columns:5.2rem 1fr;gap:.2rem 1rem;padding:.7rem 0;border-bottom:1px solid var(--rule)}
.imp__lvl{align-self:start;justify-self:start;font-size:.72rem;font-weight:600;padding:.1rem .45rem;border-radius:var(--radius)}
.imp__lvl--error{background:var(--minium-wash);color:var(--minium-deep)}
.imp__lvl--warning{background:var(--ochre-wash);color:var(--ochre)}
.imp__lvl--note{background:var(--blue-wash);color:var(--blue)}
.imp__subject{font-weight:500;color:var(--ink);overflow-wrap:anywhere}
.imp__subject small{margin-left:.5rem;font-weight:400;font-size:.78rem;color:var(--steel)}
.imp__msg{grid-column:2;font-size:.87rem;line-height:1.45;color:var(--ink-2)}
.imp__detail{grid-column:2;margin:.2rem 0 0;font-family:var(--ff-mono);font-size:.76rem;color:var(--steel);overflow-wrap:anywhere}
.imp__more{display:flex;align-items:center;gap:1rem;margin:.9rem 0 0;font-size:.85rem;color:var(--steel)}
.imp__more .btn{width:auto}
.imp__empty{padding:1.4rem;text-align:center;color:var(--steel);border:1px dashed var(--rule);border-radius:var(--radius)}
.imp__err{margin:1rem 0;padding:.7rem .9rem;font-size:.88rem;color:var(--minium-deep);background:var(--minium-wash);border:1px solid var(--minium-line);border-radius:var(--radius)}
@media (max-width:640px){.imp__finding{grid-template-columns:1fr}.imp__msg,.imp__detail{grid-column:1}.imp__steps{display:none}.imp__file .btn{margin-left:0}.imp__archive-head{grid-template-columns:1fr}.imp__archive .btn{grid-column:1;grid-row:auto;justify-self:start;margin-top:.4rem}}
@media (prefers-reduced-motion:reduce){.imp__seg i{transition:none}}
"#;
