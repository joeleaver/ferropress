//! The Profile screen's "Your API tokens" section (`design/api-tokens-mockup.html`):
//! the make-a-token row, the one-time secret slip (minium-ruled, the secret in mono on
//! a sunk field, Copy beside it), and the token rows with their inline revoke confirm.

pub(super) const TOKENS_CSS: &str = r#"
.tok__title{display:flex;align-items:baseline;justify-content:space-between;gap:1rem}
.tok__heading{margin:0;font:inherit;color:inherit}
.tok__make{display:flex;gap:.8rem;align-items:flex-start}
.tok__make>:first-child{flex:1;min-width:0}
.tok__make .btn{flex:none;width:auto;margin-top:.05rem}
.tok__secret{margin:1rem 0 .4rem;padding:1rem 1.1rem 1.05rem;background:var(--minium-wash);border:1px solid var(--minium-line);border-left:4px solid var(--minium);border-radius:var(--radius)}
.tok__secret-title{margin:0;font-weight:600;color:var(--ink);font-size:.95rem}
.tok__secret-note{margin:.15rem 0 .75rem;font-size:.85rem;color:var(--minium-deep)}
.tok__secret-line{display:flex;gap:.6rem;align-items:stretch}
.tok__secret-line .btn{width:auto}
.tok__secret-value{flex:1;min-width:0;padding:.55rem .7rem;background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius);font-family:var(--ff-mono);font-size:.86rem;color:var(--ink);overflow-wrap:anywhere;user-select:all}
.tok__secret-foot{display:flex;align-items:center;gap:.8rem;margin-top:.7rem}
.tok__secret-foot .btn{width:auto}
.tok__copied{font-size:.82rem;color:var(--green)}
.tok__copied--err{color:var(--minium-deep)}
.tok__list{margin:.4rem 0 1rem}
.row.tok{display:block;cursor:default}
.row.tok:hover{background:transparent}
.tok__cells{display:grid;grid-template-columns:minmax(0,1fr) 9rem 9rem auto;gap:1rem;align-items:center}
.tok__cells .btn,.tok__ask .btn{width:auto}
.tok__name{color:var(--ink);font-weight:500;overflow-wrap:anywhere}
.tok__hint{display:block;font-family:var(--ff-mono);font-size:.8rem;color:var(--steel)}
.tok__when{font-size:.84rem;color:var(--ink-2)}
.tok__when small{display:block;font-size:.74rem;color:var(--steel)}
.tok__never{color:var(--steel)}
.row.tok--confirm,.row.tok--confirm:hover{background:var(--minium-wash)}
.tok__ask{display:flex;flex-wrap:wrap;align-items:center;gap:.6rem 1rem;font-size:.88rem;color:var(--minium-deep)}
.tok__ask span{flex:1;min-width:14rem}
.tok__empty{padding:1.4rem 1.2rem;margin:.6rem 0 1rem;text-align:center;color:var(--steel);border:1px dashed var(--rule);border-radius:var(--radius)}
@media (max-width:820px){.tok__cells{grid-template-columns:minmax(0,1fr) auto}.tok__when{display:none}.tok__make{flex-direction:column}}
"#;
