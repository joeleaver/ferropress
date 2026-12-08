//! The theme screens' styles, part four (`app/themes`; see [`super::themes`] for
//! why every rule is scoped under `.te`): the proposed merge under a conflict's
//! three panes, from the mockup's stylesheet
//! (`docs/design/mockups/theme-editing/theme-editing.css`, the "proposed merge (P3)"
//! block; mockup `conflicts-merge.html`).
//!
//! One sheet whose top rule says the state, green for a clean merge and minium
//! while it holds markers. Marker lines are a ruled band, a clash's sides take ours'
//! ochre and theirs' blue as the panes do, and the lines a clean merge brought in
//! take theirs' blue. Editing swaps the lines for a text area, with the markers left
//! listed under it as buttons.

pub(super) const THEMES_MERGE_CSS: &str = r#"
.te .merge{border:1px solid var(--rule);border-top:3px solid var(--green);border-radius:var(--radius);background:var(--code-bg);margin:0 0 .9rem}
.te .merge--marked{border-top-color:var(--minium)}
.te .merge__head{display:flex;align-items:baseline;flex-wrap:wrap;gap:.2rem .8rem;padding:.5rem .8rem .45rem;background:var(--paper-sink);border-bottom:1px solid var(--rule)}
.te .merge__head h4{margin:0;font-size:.85rem;color:var(--ink)}
.te .merge__head p{margin:0;font-size:.76rem;color:var(--steel)}
.te .merge__body{font-family:var(--ff-mono);font-size:.76rem;line-height:1.55;overflow-x:auto;max-height:24rem;overflow-y:auto}
.te .m1{display:grid;grid-template-columns:2.6rem minmax(0, 1fr)}
.te .m1 > b{font-weight:400;color:var(--code-ln);text-align:right;padding-right:.45rem;user-select:none;border-left:3px solid transparent}
.te .m1 > span{white-space:pre-wrap;overflow-wrap:anywhere;padding-right:.7rem}
.te .m1--theirs > span,.te .m1--theirs > b{background:var(--blue-wash)}
.te .m1--ours > span,.te .m1--ours > b{background:var(--ochre-wash)}
.te .m1--theirs.m1--in > b,.te .m1--ours.m1--in > b{border-left-color:var(--minium)}
.te .m1--marker > b{border-left-color:var(--minium);background:var(--minium-wash)}
.te .m1--marker > span{background:var(--minium-wash);color:var(--minium-deep);font-weight:600}
.te .merge__edit{display:block;width:100%;min-height:16rem;margin:0;padding:.5rem .8rem;border:0;border-bottom:1px solid var(--rule);background:var(--code-bg);color:var(--ink);font-family:var(--ff-mono);font-size:.76rem;line-height:1.55;resize:vertical;tab-size:2}
.te .merge__edit:focus-visible{outline:2px solid var(--minium);outline-offset:-2px}
.te .merge__foot{display:flex;align-items:center;flex-wrap:wrap;gap:.5rem .9rem;padding:.55rem .8rem;border-top:1px solid var(--rule)}
.te .merge__left{flex:1;min-width:14rem;font-size:.8rem;color:var(--steel);margin:0}
.te .merge__left strong{color:var(--minium-deep)}
.te .merge__left--clean strong{color:var(--green)}
.te .merge__marks{display:inline-flex;flex-wrap:wrap;gap:.3rem;margin-left:.3rem;vertical-align:1px}
.te .merge__marks button{background:var(--minium-wash);border:1px solid var(--rule-strong);border-left:3px solid var(--minium);border-radius:var(--radius);padding:0 .4rem;font-family:var(--ff-mono);font-size:.74rem;color:var(--minium-deep);cursor:pointer}
.te .merge__marks button:hover{border-color:var(--minium)}
"#;
