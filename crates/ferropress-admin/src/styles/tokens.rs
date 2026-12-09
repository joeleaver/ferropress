//! The Profile screen's "API tokens" section (`design/api-tokens-mockup.html`):
//! the make-a-token row, the one-time secret slip (minium-ruled, the secret in mono on
//! a sunk field, Copy beside it), and the token table with its inline revoke confirm;
//! and the "Connect Claude" guide (`.cc*`, `design/connect-claude-mockup.html`).

pub(super) const TOKENS_CSS: &str = r#"
.tok__make{display:flex;gap:.8rem;align-items:flex-start}
.tok__make>:first-child{flex:1;min-width:0}
.tok__make .btn{flex:none;width:auto;margin-top:.05rem}
.tok__secret{margin:1rem 0 .4rem;padding:1rem 1.1rem 1.05rem;background:var(--minium-wash);border:1px solid var(--minium-line);border-left:4px solid var(--minium);border-radius:var(--radius)}
.tok__secret-title{margin:0;font-weight:600;color:var(--ink);font-size:.95rem}
.tok__secret-note{margin:.15rem 0 .75rem;font-size:.85rem;color:var(--minium-deep)}
.tok__secret-line{display:flex;gap:.6rem;align-items:stretch}
.tok__secret-line .btn{width:auto}
.tok__secret-value{flex:1;min-width:0;padding:.55rem .7rem;background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius);font-family:var(--ff-mono);font-size:.86rem;color:var(--ink);overflow-wrap:anywhere;user-select:all}
.tok__secret-foot{display:flex;flex-wrap:wrap;align-items:center;gap:.8rem;margin-top:.7rem}
.tok__secret-foot .btn{width:auto}
.tok__copied{font-size:.82rem;color:var(--green)}
.tok__copied--err{color:var(--minium-deep)}
.tok__table{margin:0 0 1rem}
.tok__table .btn{width:auto}
.tok__name{display:block;color:var(--ink);font-weight:500;overflow-wrap:anywhere}
.tok__never{color:var(--steel)}
.table tbody tr.tok--confirm td,.table tbody tr.tok--confirm:hover td{background:var(--minium-wash)}
.tok__ask{display:flex;flex-wrap:wrap;align-items:center;gap:.6rem 1rem;font-size:.88rem;color:var(--minium-deep)}
.tok__ask span{flex:1;min-width:14rem}
.tok__empty{padding:1.4rem 1.2rem;margin:.6rem 0 1rem;text-align:center;color:var(--steel);border:1px dashed var(--rule);border-radius:var(--radius)}
.cc{margin-top:.4rem}
.cc__lead{margin:1rem 0 .5rem;padding-top:.9rem;border-top:1px solid var(--minium-line);font-weight:600;color:var(--ink);font-size:.95rem}
.cc-later{margin:.8rem 0 .2rem}
.cc-later>summary{cursor:pointer;font-weight:600;color:var(--ink);font-size:.9rem;padding:.3rem 0}
.cc-later[open]{margin-bottom:1.2rem}
.cc-later[open]>summary{margin-bottom:.4rem}
.cc__tabs{display:flex;flex-wrap:wrap;border-bottom:1px solid var(--rule);margin-bottom:.8rem}
.cc__tab{background:transparent;border:0;border-bottom:2px solid transparent;margin-bottom:-1px;padding:.45rem .8rem;font:inherit;font-size:.86rem;font-weight:600;color:var(--steel);text-align:left;cursor:pointer}
.cc__tab:hover{color:var(--ink)}
.cc__tab[aria-selected=true]{color:var(--ink);border-bottom-color:var(--minium)}
.cc__tab small{display:block;font-weight:400;font-size:.74rem;color:var(--steel)}
.cc__steps{margin:0;padding-left:1.3rem;font-size:.88rem;color:var(--ink-2)}
.cc__steps li{margin:0 0 .6rem}
.cc__steps b{color:var(--ink);font-weight:600}
.cc__steps code{font-family:var(--ff-mono);font-size:.8rem;overflow-wrap:anywhere}
.cc__field{display:flex;gap:.5rem;align-items:flex-start;margin-top:.35rem}
.cc__field .btn{width:auto;flex:none;padding:.4rem .8rem}
.cc__code{flex:1;min-width:0;margin:0;padding:.5rem .65rem;background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius);font-family:var(--ff-mono);font-size:.8rem;line-height:1.45;color:var(--ink);white-space:pre-wrap;overflow-wrap:anywhere;user-select:all}
.cc__note{margin:.2rem 0 .7rem;font-size:.82rem;color:var(--steel)}
.cc__warn{margin:0 0 .8rem;padding:.55rem .7rem;font-size:.84rem;color:var(--ochre);background:var(--ochre-wash);border:1px solid var(--ochre-line);border-radius:var(--radius)}
.cc .cc__title{margin:.6rem 0 .35rem;font-weight:600;color:var(--ink);font-size:.86rem}
.cc__asks{margin:0;padding:0;list-style:none;display:flex;flex-wrap:wrap;gap:.4rem}
.cc__asks li{font-size:.82rem;padding:.2rem .6rem;border:1px solid var(--rule);border-radius:99px;color:var(--ink-2);background:var(--paper-raise)}
@media (max-width:640px){.cc__field{flex-direction:column}.cc__tab{padding:.4rem .55rem}}
@media (max-width:640px){.tok__make{flex-direction:column}.tok__secret-line{flex-direction:column}.tok__ask span{min-width:0}}
"#;
