//! The theme screens' styles, part three (`app/themes`; see [`super::themes`] for
//! why every rule is scoped under `.te`): what P2 adds to the mockup's stylesheet
//! (`docs/design/mockups/theme-editing/theme-editing.css`, the two "P2" blocks).
//!
//! - **Side by side** (history's compare panel): the Unified / Side by side switch in
//!   the dark compare bar, and the `.sl` rows, old file left and new file right, a
//!   hatched blank facing the longer run's extra lines.
//! - **Three panes** (conflicts): base, ours and theirs aligned on the base (`.tri`,
//!   `.t3` rows), ours' changes in ochre and theirs' in blue as their headings, the
//!   lines both changed ruled in minium, folded unchanged runs, a non-text file's
//!   three sizes, and the key under the panes.

pub(super) const THEMES_DIFF_CSS: &str = r#"
.te .diffmode{margin-left:.2rem}
.te .comparebar .diffmode{border-color:var(--chrome-rule)}
.te .comparebar .diffmode button{color:var(--chrome-text);border-right-color:var(--chrome-rule);padding:.25rem .65rem;font-size:.8rem}
.te .comparebar .diffmode button:hover{background:var(--chrome-hover)}
.te .comparebar .diffmode button[aria-pressed="true"]{background:var(--chrome-text);color:var(--chrome)}
.te .sl{display:grid;grid-template-columns:2.8rem minmax(0, 1fr) 2.8rem minmax(0, 1fr)}
.te .sl > b{font-weight:400;color:var(--code-ln);text-align:right;padding-right:.5rem;user-select:none}
.te .sl > span{white-space:pre-wrap;overflow-wrap:anywhere;padding-right:.8rem}
.te .sl > b:nth-of-type(2){border-left:1px solid var(--rule)}
.te .sl .is-del{background:var(--diff-del);color:var(--diff-del-ink)}
.te .sl .is-add{background:var(--diff-add);color:var(--diff-add-ink)}
.te .sl .is-gap{background:repeating-linear-gradient(135deg, transparent 0 5px, var(--rule) 5px 6px)}
.te .sl--hunk{background:var(--blue-wash);color:var(--blue)}
.te .sl--hunk > span{grid-column:1 / -1;padding-left:.8rem}
.te .tri{border:1px solid var(--rule);border-radius:var(--radius);background:var(--code-bg);margin:.5rem 0 .9rem;overflow-x:auto}
.te .tri__inner{min-width:54rem}
.te .tri__head,.te .t3{display:grid;grid-template-columns:repeat(3, 2.6rem minmax(0, 1fr))}
.te .tri__head{background:var(--paper-sink);border-bottom:1px solid var(--rule)}
.te .tri__head > div{grid-column:span 2;padding:.5rem .8rem .45rem;border-left:1px solid var(--rule);border-top:3px solid var(--rule-strong)}
.te .tri__head > div:first-child{border-left:0}
.te .tri__head > .is-ours{border-top-color:var(--ochre)}
.te .tri__head > .is-theirs{border-top-color:var(--blue)}
.te .tri__head h4{margin:0;font-size:.85rem;color:var(--ink)}
.te .tri__head p{margin:.05rem 0 0;font-size:.76rem;color:var(--steel)}
.te .tri__body{font-family:var(--ff-mono);font-size:.76rem;line-height:1.55}
.te .t3 > b{font-weight:400;color:var(--code-ln);text-align:right;padding-right:.45rem;user-select:none;border-left:1px solid var(--rule)}
.te .t3 > b:first-child{border-left:3px solid transparent}
.te .t3 > span{white-space:pre-wrap;overflow-wrap:anywhere;padding-right:.7rem}
.te .t3 .is-ours{background:var(--ochre-wash);color:var(--ink)}
.te .t3 .is-theirs{background:var(--blue-wash);color:var(--ink)}
.te .t3 .is-gap{background:repeating-linear-gradient(135deg, transparent 0 5px, var(--rule) 5px 6px)}
.te .t3--conflict > b:first-child{border-left-color:var(--minium)}
.te .t3--conflict .is-ours,.te .t3--conflict .is-theirs{background:var(--minium-wash)}
.te .t3fold{display:flex;align-items:center;gap:.6rem;padding:.2rem .8rem;background:var(--paper-sink);color:var(--steel);font-family:var(--ff-ui);font-size:.78rem;border-top:1px solid var(--rule);border-bottom:1px solid var(--rule)}
.te .t3fold button{background:none;border:0;padding:0;color:var(--blue);font:inherit;text-decoration:underline;text-underline-offset:.15em;cursor:pointer}
.te .tri__binary{display:grid;grid-template-columns:repeat(3, minmax(0, 1fr));font-family:var(--ff-mono);font-size:.8rem;color:var(--steel)}
.te .tri__binary > div{padding:.7rem .8rem;border-left:1px solid var(--rule)}
.te .tri__binary > div:first-child{border-left:0}
.te .trikey{display:flex;flex-wrap:wrap;gap:.3rem 1.1rem;font-size:.78rem;color:var(--steel);margin:0 0 .9rem}
.te .trikey i{display:inline-block;width:.8rem;height:.8rem;vertical-align:-1px;margin-right:.35rem;border:1px solid var(--rule-strong)}
.te .trikey .k-ours{background:var(--ochre-wash)}
.te .trikey .k-theirs{background:var(--blue-wash)}
.te .trikey .k-both{background:var(--minium-wash);border-left:3px solid var(--minium)}
.te .trikey .k-gap{background:repeating-linear-gradient(135deg, transparent 0 3px, var(--rule-strong) 3px 4px)}
"#;
