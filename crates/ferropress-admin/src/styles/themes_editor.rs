//! The theme screens' styles, part two (`app/themes`; see [`super::themes`] for
//! why every rule is scoped under `.te`): file status marks, the editor shell
//! (tree, tabs, the code area, problems, an image or a font), diffs, the file lists of the modified,
//! conflicts and export screens, dialogs, the empty/loading/error states and the
//! responsive rules, all from the mockup; then [`THEMES_PORT_CSS`], what the port
//! itself needs.

pub(super) const THEMES_EDITOR_CSS: &str = r#"
.te .fs{display:inline-grid;place-items:center;width:1.15rem;height:1.15rem;border-radius:2px;font-family:var(--ff-mono);font-size:.68rem;font-weight:600;color:var(--paper-raise);background:var(--steel);flex:none}
.te .fs--m{background:var(--ochre)}
.te .fs--a{background:var(--green)}
.te .fs--d{background:var(--steel-tag)}
.te .fs--c{background:var(--minium)}
.te .fs--o{background:transparent;color:var(--ochre);border:1.5px solid var(--ochre)}
.te .fileline{display:flex;align-items:center;gap:.5rem;font-family:var(--ff-mono);font-size:.82rem;color:var(--ink-2)}
.te .fileline a{text-decoration:none}
.te .fileline a:hover{text-decoration:underline;color:var(--minium-deep)}
.te .fileline .delta{margin-left:auto;font-size:.76rem}
.te .delta .add{color:var(--green)}
.te .delta .del{color:var(--minium-deep)}
.te .ed{display:grid;grid-template-columns:16rem minmax(0, 1fr);grid-template-rows:auto 1fr;min-height:30rem}
.te .ed__bar{grid-column:1 / -1;display:flex;align-items:center;gap:.6rem;flex-wrap:wrap;padding:.55rem 1rem;background:var(--paper-raise);border-bottom:1px solid var(--rule)}
.te .ed__status{display:flex;align-items:center;gap:.6rem;flex-wrap:wrap;font-size:.88rem;color:var(--steel)}
.te .ed__status b{color:var(--ink);font-weight:600}
.te .ed__spacer{flex:1}
.te .ed__side{border-right:1px solid var(--rule);background:var(--paper);display:flex;flex-direction:column;min-height:0}
.te .ed__main{display:flex;flex-direction:column;min-width:0;min-height:0}
.te .tree{list-style:none;margin:0;padding:.5rem 0;font-size:.86rem;flex:1;overflow:auto}
.te .tree ul{list-style:none;margin:0;padding:0 0 0 .9rem}
.te .tree__item{display:flex;align-items:center;gap:.45rem;padding:.22rem .75rem;color:var(--ink-2);text-decoration:none;border-left:2px solid transparent;font-family:var(--ff-mono);font-size:.8rem}
.te .tree__item:hover{background:var(--paper-sink)}
.te .tree__item.is-open{background:var(--paper-raise);border-left-color:var(--minium);color:var(--ink);font-weight:500}
.te .tree__item--dir{font-family:var(--ff-ui);font-size:.82rem;color:var(--steel);font-weight:600}
.te .tree__item--deleted span:first-of-type{text-decoration:line-through;color:var(--steel)}
.te .tree__item .fs{margin-left:auto}
.te .tree__dot{width:.45rem;height:.45rem;border-radius:50%;background:var(--ochre);flex:none}
.te .tree__head{display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:.1rem .5rem;padding:.7rem .75rem .3rem;font-size:.8rem;color:var(--steel);font-weight:600}
.te .tree__head>span:first-child{flex-basis:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.te .tree__head>span:last-child{margin-left:-.5rem;white-space:nowrap}
.te .legend{border-top:1px solid var(--rule);padding:.6rem .75rem;display:grid;gap:.25rem;font-size:.76rem;color:var(--steel)}
.te .legend span{display:flex;gap:.45rem;align-items:center}
.te .tabs{display:flex;border-bottom:1px solid var(--rule);background:var(--paper-sink);overflow-x:auto}
.te .tab{display:flex;align-items:center;gap:.45rem;padding:.5rem .85rem;font-family:var(--ff-mono);font-size:.8rem;color:var(--steel);border-right:1px solid var(--rule);background:transparent;border-top:2px solid transparent;white-space:nowrap}
.te .tab.is-active{background:var(--code-bg);color:var(--ink);border-top-color:var(--minium)}
.te .tab__x{color:var(--steel-2);font-size:.9rem;line-height:1}
.te .tab__err{width:.5rem;height:.5rem;border-radius:50%;background:var(--minium)}
.te .code{flex:1;background:var(--code-bg);font-family:var(--ff-mono);font-size:.82rem;line-height:1.6;overflow:auto;padding:.4rem 0;tab-size:2}
.te .code__ln{display:grid;grid-template-columns:3.4rem 1fr}
.te .code__ln > b{font-weight:400;color:var(--code-ln);text-align:right;padding-right:1rem;background:var(--code-gutter);user-select:none}
.te .code__ln > span{white-space:pre;padding-left:1rem;color:var(--ink-2)}
.te .code__ln--cur{background:var(--code-line)}
.te .code__ln--cur > b{color:var(--ink)}
.te .code__ln--err{background:var(--diff-del)}
.te .code__ln--err > b{color:var(--on-accent);background:var(--minium)}
.te .code__ln--add{background:var(--diff-add)}
.te .code__squiggle{text-decoration:underline wavy var(--minium);text-underline-offset:3px}
.te .code__caret{display:inline-block;width:2px;height:1.1em;background:var(--minium);vertical-align:text-bottom;margin:0 -1px;animation:te-blink 1.1s steps(1) infinite}
@keyframes te-blink{50% { opacity: 0; }}
.te .code__sel{background:var(--code-sel)}
.te .code__inline-err{display:block;margin:.1rem 0 .2rem 4.4rem;padding:.2rem .6rem;font-family:var(--ff-ui);font-size:.8rem;color:var(--minium-deep);border-left:2px solid var(--minium)}
.te .t{color:var(--syn-tag)}
.te .at{color:var(--syn-attr)}
.te .s{color:var(--syn-str)}
.te .j{color:var(--syn-jinja)}
.te .k{color:var(--syn-kw)}
.te .p{color:var(--syn-prop)}
.te .n{color:var(--syn-num)}
.te .c{color:var(--syn-comment);font-style:italic}
.te .pu{color:var(--syn-punct)}
.te .code--ro{position:relative}
.te .ro-strip{display:flex;align-items:center;gap:.75rem;flex-wrap:wrap;padding:.45rem 1rem;background:var(--blue-wash);border-bottom:1px solid var(--rule);font-size:.85rem;color:var(--ink-2)}
.te .ro-strip b{color:var(--ink)}
.te .problems{border-top:1px solid var(--rule);background:var(--paper-raise);max-height:15rem;overflow:auto}
.te .problems__head{display:flex;align-items:center;gap:.75rem;padding:.5rem 1rem;border-bottom:1px solid var(--rule);font-size:.85rem;position:sticky;top:0;background:var(--paper-raise)}
.te .problems__head strong{color:var(--ink)}
.te .problem{display:grid;grid-template-columns:1.2rem minmax(10rem, 14rem) 1fr auto;gap:.75rem;align-items:baseline;padding:.45rem 1rem;border-bottom:1px solid var(--rule);text-decoration:none;color:inherit;font-size:.86rem}
.te .problem:hover{background:var(--paper-sink)}
.te .problem__where{font-family:var(--ff-mono);font-size:.8rem;color:var(--minium-deep);text-decoration:underline;text-underline-offset:.15em}
.te .problem--warn .problem__where{color:var(--ochre)}
.te .problem__check{font-family:var(--ff-mono);font-size:.72rem;color:var(--steel)}
.te .sev{width:.8rem;height:.8rem;border-radius:50%;background:var(--minium);align-self:center}
.te .sev--warn{background:transparent;border:2px solid var(--ochre);border-radius:1px;transform:rotate(45deg);width:.65rem;height:.65rem}
.te .diff{border:1px solid var(--rule);border-radius:var(--radius-lg);overflow:hidden;margin:.5rem 0 1rem;background:var(--code-bg)}
.te .diff__head{display:flex;align-items:center;gap:.6rem;flex-wrap:wrap;padding:.5rem .8rem;background:var(--paper-sink);border-bottom:1px solid var(--rule);font-size:.84rem}
.te .diff__head .fileline{font-weight:600;color:var(--ink)}
.te .diff__spacer{flex:1}
.te .diff__body{font-family:var(--ff-mono);font-size:.78rem;line-height:1.55;overflow-x:auto}
.te .dl{display:grid;grid-template-columns:2.8rem 2.8rem 1.2rem 1fr}
.te .dl > b{font-weight:400;color:var(--code-ln);text-align:right;padding-right:.5rem;user-select:none}
.te .dl > i{font-style:normal;color:var(--steel-2);text-align:center}
.te .dl > span{white-space:pre;padding-right:1rem}
.te .dl--add{background:var(--diff-add)}
.te .dl--add > span,.te .dl--add > i{color:var(--diff-add-ink)}
.te .dl--del{background:var(--diff-del)}
.te .dl--del > span,.te .dl--del > i{color:var(--diff-del-ink)}
.te .dl--hunk{background:var(--blue-wash);color:var(--blue)}
.te .dl--hunk > span{grid-column:1 / -1;padding-left:.8rem}
.te .diff__binary{padding:.8rem;font-size:.85rem;color:var(--steel);font-family:var(--ff-mono)}
.te .flist{background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius-lg);overflow:hidden}
.te .fitem{border-top:1px solid var(--rule)}
.te .flist > .fitem:first-child{border-top:0}
.te .fitem__row{display:flex;align-items:center;gap:.5rem .9rem;flex-wrap:wrap;padding:.6rem .75rem}
.te .fitem__row .fileline{font-size:.88rem}
.te .fitem__what{color:var(--steel);font-size:.85rem;flex:1;min-width:min(12rem, 100%)}
.te .fitem__acts{display:flex;gap:.4rem;flex-wrap:wrap}
.te .fitem__body{padding:0 .75rem .75rem;min-width:0}
.te .fitem--done{background:var(--green-wash)}
.te .fitem__done{font-size:.85rem;color:var(--green);font-weight:600}
.te .choice{display:inline-flex;border:1px solid var(--rule-strong);border-radius:var(--radius);overflow:hidden}
.te .choice button{background:transparent;border:0;border-right:1px solid var(--rule-strong);padding:.35rem .8rem;font-size:.84rem;font-weight:500;color:var(--ink-2);cursor:pointer}
.te .choice button:last-child{border-right:0}
.te .choice button:hover{background:var(--paper-hover)}
.te .choice button[disabled]{color:var(--steel-2);cursor:not-allowed;background:transparent}
.te .choice button[aria-pressed="true"]{background:var(--ink);color:var(--paper)}
.te .steps{list-style:none;counter-reset:step;margin:0 0 1.5rem;padding:0;display:grid;grid-template-columns:repeat(4, 1fr);gap:.75rem}
.te .steps li{counter-increment:step;border-top:3px solid var(--rule-strong);padding-top:.5rem;font-size:.85rem;color:var(--steel)}
.te .steps li::before{content:counter(step);font-family:var(--ff-display);font-weight:700;font-size:1.3rem;color:var(--steel-2);margin-right:.45rem}
.te .steps li.is-done{border-top-color:var(--green);color:var(--ink-2)}
.te .steps li.is-done::before{color:var(--green)}
.te .steps li.is-now{border-top-color:var(--minium);color:var(--ink);font-weight:600}
.te .steps li.is-now::before{color:var(--minium)}
.te .scrim{position:fixed;inset:0;background:var(--scrim);display:grid;place-items:center;padding:1.25rem;z-index:50;overflow:auto}
.te .dialog{background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius-lg);box-shadow:var(--shadow-lg);width:min(44rem, 100%);max-height:calc(100vh - 2.5rem);overflow:auto}
.te .dialog__head{padding:1.1rem 1.4rem .8rem;border-bottom:1px solid var(--rule)}
.te .dialog__title{font-family:var(--ff-display);font-size:1.4rem;font-weight:600;color:var(--ink);margin:0}
.te .dialog__body{padding:1.1rem 1.4rem}
.te .dialog__foot{display:flex;gap:.6rem;justify-content:flex-end;align-items:center;flex-wrap:wrap;padding:.9rem 1.4rem;border-top:1px solid var(--rule);background:var(--paper)}
.te .dialog__foot .muted{margin-right:auto;font-size:.84rem}
.te .field{margin-bottom:1rem}
.te .field label,.te .field__label{display:block;font-size:.84rem;font-weight:600;color:var(--ink);margin-bottom:.3rem}
.te .textarea{width:100%;padding:.55rem .7rem;background:var(--paper-sink);border:1px solid var(--rule);border-bottom:2px solid var(--rule-strong);border-radius:var(--radius);color:var(--ink);font:inherit;font-size:.92rem}
.te .textarea:focus{outline:none;border-bottom-color:var(--minium);background:var(--paper-raise)}
.te .radio{display:grid;grid-template-columns:1.2rem minmax(0, 1fr);gap:.2rem .6rem;padding:.8rem .9rem;border:1px solid var(--rule-strong);border-radius:var(--radius-lg);margin-bottom:.6rem;cursor:pointer}
.te .radio:has(input:checked:not([hidden])){border-color:var(--minium);box-shadow:0 0 0 1px var(--minium);background:var(--paper)}
.te .radio input{margin:.25rem 0 0;accent-color:var(--minium)}
.te .radio strong{color:var(--ink)}
.te .radio p{grid-column:2;margin:0;font-size:.85rem;color:var(--steel)}
.te .result{display:grid;grid-template-columns:auto minmax(0, 1fr);gap:.2rem 1.1rem;align-items:center;padding:.9rem 1rem;border:1px solid var(--green-wash);border-radius:var(--radius-lg);background:var(--green-wash);margin:.5rem 0 1rem}
.te .result .plate{grid-row:span 2;font-size:2.6rem;color:var(--green);line-height:1}
.te .result p{margin:0;font-size:.88rem;color:var(--ink-2)}
.te .empty{text-align:center;padding:3rem 1rem;color:var(--steel)}
.te .empty h3{font-family:var(--ff-display);font-weight:600;color:var(--ink);font-size:1.3rem;margin:0 0 .4rem}
.te .empty p{margin:0 auto 1rem;max-width:32rem}
.te .skel{display:block;max-width:100%;height:.9rem;border-radius:2px;background:linear-gradient(90deg, var(--paper-sink), var(--rule), var(--paper-sink));background-size:200% 100%;animation:te-shimmer 1.4s linear infinite}
@keyframes te-shimmer{to { background-position: -200% 0; }}
.te .spinner{width:1rem;height:1rem;border:2px solid var(--rule-strong);border-top-color:var(--minium);border-radius:50%;animation:te-spin .8s linear infinite;display:inline-block;vertical-align:-2px}
@keyframes te-spin{to { transform: rotate(360deg); }}
.te .errorbox{border:1px solid var(--minium-line);background:var(--minium-wash);border-radius:var(--radius-lg);padding:1rem 1.2rem;color:var(--ink-2)}
.te .errorbox strong{color:var(--minium-deep)}
.te .errorbox p{margin:.25rem 0 .75rem;font-size:.9rem}
.te .cmd{background:var(--code-bg);border:1px solid var(--rule);border-radius:var(--radius-lg);padding:.65rem .85rem;font-family:var(--ff-mono);font-size:.8rem;color:var(--ink);overflow-x:auto;white-space:pre;margin:.4rem 0 .9rem}
.te .cmd .c{font-style:normal}
.te .two{display:grid;grid-template-columns:minmax(0, 1fr) minmax(0, 1fr);gap:1.5rem}
.te .kv{display:grid;grid-template-columns:max-content 1fr;gap:.3rem 1rem;font-size:.88rem;margin:0}
.te .kv dt{color:var(--steel)}
.te .kv dd{margin:0;color:var(--ink-2)}
/* A middling window: the actions take their own line under the facts. */
@media (max-width: 1279px){
  .te .trow{grid-template-columns:minmax(0, 1.3fr) minmax(0, 1fr) minmax(0, 1fr)}
  .te .trow--head > :last-child{display:none}
  .te .trow__actions{grid-column:1 / -1;justify-content:flex-start}
  .te .tl__row{grid-template-columns:1.4rem 3rem minmax(0, 1fr) 9rem}
  .te .tl__acts{grid-column:3 / -1;justify-content:flex-start}
}
/* Phones and narrow windows (the shell's own breakpoint): one column, nothing
   wider than the screen; the editor's tree and code stack, and a diff scrolls
   inside its own box. */
@media (max-width: 899px){
  .te .trow{grid-template-columns:minmax(0, 1fr) minmax(0, 1fr)}
  .te .trow--head{display:none}
  .te .themes > .trow:nth-child(2){border-top:0}
  .te .trow__actions{justify-content:flex-start;grid-column:1 / -1}
  .te .ed{grid-template-columns:minmax(0, 1fr);grid-template-rows:auto auto minmax(0, 1fr)}
  .te .ed .code{min-height:14rem}
  .te .ed__side{border-right:0;border-bottom:1px solid var(--rule)}
  .te .tree{flex:none;max-height:9rem}
  .te .legend{display:none}
  .te .tl__row{grid-template-columns:1.4rem 2.6rem minmax(0, 1fr)}
  .te .tl__who,.te .tl__acts{grid-column:3;justify-content:flex-start}
  .te .tl__acts{opacity:1}
  .te .comparebar{margin:0 1rem .5rem}
  .te .steps,.te .two{grid-template-columns:minmax(0, 1fr)}
  .te .problem{grid-template-columns:1.2rem minmax(0, 1fr)}
  .te .problem__check,.te .problem > :last-child{grid-column:2}
}
/* A touch screen has no hover to reveal a row's actions. */
@media (hover: none){
  .te .tl__acts{opacity:1}
}
@media (max-width: 560px){
  .te .trow{grid-template-columns:minmax(0, 1fr)}
  .te .plate--xl{font-size:2.2rem}
  .te .sl{grid-template-columns:2.2rem minmax(0, 1fr) 2.2rem minmax(0, 1fr)}
}
.te .asset{position:absolute;inset:0;display:flex;flex-direction:column;background:var(--code-bg);font-family:var(--ff-ui);font-size:15px;line-height:1.5}
.te .asset__bar{display:flex;align-items:center;gap:.75rem;flex-wrap:wrap;padding:.55rem 1rem;border-bottom:1px solid var(--rule);background:var(--paper-raise)}
.te .asset__facts{display:flex;gap:.2rem .9rem;flex-wrap:wrap;align-items:baseline;font-size:.85rem;color:var(--steel)}
.te .asset__facts b{font-family:var(--ff-mono);font-size:.82rem;font-weight:600;color:var(--ink)}
.te .asset__stage{flex:1;min-height:0;display:grid;place-items:center;padding:1.5rem;overflow:auto}
.te .asset__stage--check{background-color:var(--code-bg);background-image:conic-gradient(var(--code-gutter) 25%,transparent 0 50%,var(--code-gutter) 0 75%,transparent 0);background-size:20px 20px}
.te .asset__img{max-width:100%;max-height:100%;box-shadow:0 0 0 1px var(--rule)}
.te .asset__specimen{place-items:start;align-content:center;color:var(--ink);gap:.4rem;padding:2rem 2.5rem}
.te .asset__specimen p{margin:0}
.te .asset__big{font-size:5.5rem;line-height:1}
.te .asset__line{font-size:1.7rem;line-height:1.25}
.te .asset__glyphs{font-size:1.05rem;line-height:1.6;color:var(--ink-2);max-width:46rem}
.te .asset__link{display:flex;align-items:center;gap:.75rem;flex-wrap:wrap;padding:.55rem 1rem;border-top:1px solid var(--rule);background:var(--paper-raise)}
.te .asset__link code{color:var(--ink-2)}
.te .pick{display:flex;align-items:center;gap:.75rem;flex-wrap:wrap}
.te .mono{font-family:var(--ff-mono)}
"#;

/// What the port adds to the mockup's rules: the `.te` root's own page (the
/// mockup styled `body`), the rules the rest of the admin's stylesheet would
/// otherwise leak into the shared class names, buttons standing in for the
/// mockup's links, and the code area around rinch-ce's `CodeEditor` (which fills
/// its container and takes its chrome colours from the `--rce-*` properties).
pub(super) const THEMES_PORT_CSS: &str = r#"
.te{display:flow-root;background:var(--paper);color:var(--ink-2);font-family:var(--ff-ui);font-size:15px;line-height:1.5}
.te code,.te kbd{font-family:var(--ff-mono);font-size:.86em}
.te :focus-visible{outline:2px solid var(--minium);outline-offset:2px}
.te .sr-only{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap}
.te [hidden]{display:none!important}
.te .masthead__here button{background:none;border:0;padding:0;font:inherit;color:inherit;cursor:pointer}
.te .masthead__here button:hover{color:var(--ink);text-decoration:underline}
.te .btn{width:auto}
.te .btn:active{transform:none}
.te .panel__title{border-bottom:0;padding-bottom:0}
.te .tabs{gap:0;margin:0;display:flex}
.te .tab{border:0;border-right:1px solid var(--rule);border-top:2px solid transparent;border-radius:0;letter-spacing:0;text-transform:none;cursor:pointer}
.te .tab.is-active{border-top-color:var(--minium)}
.te .tab__x{background:none;border:0;padding:0 .1rem;font:inherit;cursor:pointer}
.te .tab__x:hover{color:var(--minium-deep)}
.te button.tree__item{width:100%;background:none;border:0;border-left:2px solid transparent;text-align:left;cursor:pointer}
.te button.tree__item.is-open{background:var(--paper-raise);border-left-color:var(--minium)}
.te button.problem{width:100%;background:none;border:0;border-bottom:1px solid var(--rule);text-align:left;cursor:pointer;font:inherit;font-size:.86rem}
.te .fileline button.linkbtn{font-family:var(--ff-mono);font-weight:400;color:var(--ink-2);text-decoration:none}
.te .fileline button.linkbtn:hover{text-decoration:underline;color:var(--minium-deep)}
.te .code{padding:0;overflow:hidden;position:relative;min-height:24rem;--rce-background:var(--code-bg);--rce-gutter-background:var(--code-gutter);--rce-line-number:var(--code-ln);--rce-current-line:var(--code-line);--rce-selection:var(--code-sel);--rce-caret:var(--minium)}
.te .code__fill{position:absolute;inset:0}
.te .code__over{position:absolute;inset:0;z-index:2;background:var(--code-bg);overflow:auto}
.te .code__note{padding:2rem 1.25rem;color:var(--steel);font-size:.9rem}
.te .ro-view .ed{min-height:28rem;grid-template-rows:1fr}
.te .tl__files button{font:inherit}
.te .trow__cols{display:contents}
.te .notallowed{max-width:40rem;margin:3rem auto;padding:0 1.25rem}
"#;
