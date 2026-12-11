//! The theme screens' styles, part one (`app/themes`), drawn in the admin
//! revamp's look (`design/revamp/screens.css`): the global page bar, buttons,
//! status pills and the Posts `.table` density, every rule scoped under the
//! screens' root `.te`.
//!
//! Scoped because these screens reuse class names the rest of the admin
//! already styles (`.panel`, `.tab`, `.stamp`, …) with small differences. The
//! colours are the admin's own tokens (`foundation.rs`), which carry the code
//! editor's and the diffs' too, so these screens follow the admin's light/dark
//! choice like every other. The keyframes are named `te-*` for the same
//! reason. [`super::themes_editor`] holds the rest: file marks, the editor,
//! diffs, file lists, dialogs, and the phone rules.
//!
//! This part: the page bar's breadcrumb, the few button variants the global
//! `.btn` lacks, the summary line under the bar, panels, stamps and tags,
//! banners, the import slip and the export's zip choice, the theme list, the
//! revision plate, the history head, the compare bar and the timeline.

pub(super) const THEMES_CSS: &str = r#"
/* The breadcrumb in the page bar: Appearance / Theme editor / theme / screen. */
/* The way there is set smaller than the screen it leads to, so a long trail
   still fits the bar. */
.te .masthead__here .masthead__crumb,.te .masthead__here .masthead__slash{font-size:.72em}
.te .masthead__crumb{color:var(--steel);font-weight:500}
.te .masthead__crumb:hover{color:var(--ink)}
.te .masthead__crumb--theme{color:var(--ink-2)}
.te .masthead__slash{color:var(--steel-2);font-weight:400}
.te .masthead__here b{color:var(--ink);font-weight:600}
/* A link's slot: no box of its own, so a link hidden on this theme leaves no gap. */
.te .masthead__link{display:contents}
/* A link drawn as a button keeps the button's colour over the admin's `a{color:inherit}`. */
.te a.btn--primary{color:var(--on-accent)}
.te a.btn--ghost{color:var(--ink)}
.te a.btn--quiet{color:var(--ink-2)}
.te a.btn--quiet:hover{color:var(--ink)}
.te .btn--sm{min-height:1.85rem;padding:.25rem .6rem;font-size:.82rem}
.te .btn[disabled],.te .btn[aria-disabled="true"]{opacity:.5;cursor:not-allowed;box-shadow:none}
.te .btn--primary[disabled]:hover{background:var(--minium)}
.te .btn--danger-solid{background:var(--minium);color:var(--on-accent);border-color:var(--minium)}
.te .btn--danger-solid:hover{background:var(--minium-hi);border-color:var(--minium-hi)}
.te .btn--danger-solid:disabled{opacity:.6;cursor:progress}
.te .linkbtn{background:none;border:0;padding:0;font:inherit;text-align:left;font-weight:600;color:var(--minium-deep);text-decoration:underline;text-underline-offset:.18em;text-decoration-thickness:1px;cursor:pointer}
.te .linkbtn:hover{color:var(--minium)}
/* The summary line under the page bar (the bar already names the screen). */
.te .te-lede{margin:0 0 1rem;max-width:52rem;color:var(--steel);font-size:.92rem}
.te .te-lede:empty{display:none}
.te .te-lede strong{color:var(--ink);font-weight:600}
.te .te-head{display:flex;align-items:center;justify-content:space-between;gap:.75rem 1.5rem;flex-wrap:wrap;margin-bottom:1rem}
.te .te-head .te-lede{margin:0}
.te .te-head__actions{display:flex;gap:.5rem;flex-wrap:wrap}
.te .panel{background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius-lg);box-shadow:none;padding:1.1rem 1.25rem;margin-bottom:1.25rem}
.te .panel__title{font-family:var(--ff-display);font-weight:600;font-size:1.1rem;color:var(--ink);margin:0 0 .75rem}
.te .muted{color:var(--steel)}
.te .small{font-size:.84rem}
/* Status: the global pill look (sentence case, a dot), one wash per state. */
.te .stamp--live{background:var(--green-wash);color:var(--green)}
.te .stamp--draft{background:var(--ochre-wash);color:var(--ochre)}
.te .stamp--conflict{background:var(--minium-wash);color:var(--minium-deep)}
.te .stamp--behind{background:var(--ochre-wash);color:var(--ochre)}
.te .stamp--quiet{background:var(--paper-sink);color:var(--steel)}
.te .tag{display:inline-flex;align-items:center;gap:.35rem;font-size:.8rem;font-weight:500;color:var(--ink-2);white-space:nowrap}
.te .tag::before{content:"";width:.5rem;height:.5rem;border-radius:50%;background:var(--tag, var(--steel-2))}
.te .tag--file{--tag:var(--steel-tag)}
.te .tag--store{--tag:var(--blue)}
.te .tag--builtin{--tag:var(--rule-ink)}
.te .src--admin{--tag:var(--ink-2)}
.te .src--mcp{--tag:var(--blue)}
.te .src--cli{--tag:var(--ink-2)}
.te .src--deploy{--tag:var(--green)}
.te .src--revert{--tag:var(--minium)}
.te .src--fork{--tag:var(--ochre)}
.te .src--import{--tag:var(--steel-tag)}
.te .tag small{font-weight:400;color:var(--steel)}
.te .banner{display:flex;gap:.75rem 1rem;align-items:center;flex-wrap:wrap;padding:.7rem 1rem;margin-bottom:1rem;border:1px solid var(--rule);border-radius:var(--radius-lg);background:var(--paper-raise)}
.te .banner__body{flex:1;min-width:min(16rem, 100%)}
.te .banner__body strong{color:var(--ink)}
.te .banner__body p{margin:.1rem 0 0;font-size:.88rem;color:var(--ink-2)}
.te .banner--conflict{border-color:var(--minium-line);background:var(--minium-wash)}
.te .banner--warn{border-color:var(--ochre-line);background:var(--ochre-wash)}
.te .banner--ok{border-color:var(--green-wash);background:var(--green-wash)}
.te .banner--info{border-color:var(--blue-wash);background:var(--blue-wash)}
.te .slip{border:1px solid var(--rule);border-radius:var(--radius-lg);background:var(--paper-raise);margin-bottom:1.25rem;overflow:hidden}
.te .slip--ok .slip__body > strong{color:var(--green)}
.te .slip--refused{border-color:var(--minium-line)}
.te .slip--refused .slip__body > strong{color:var(--minium-deep)}
.te .slip__file{display:flex;align-items:baseline;gap:.75rem;padding:.55rem 1rem;border-bottom:1px solid var(--rule);font-size:.84rem}
.te .slip__name{font-family:var(--ff-mono);font-weight:600;color:var(--ink);overflow-wrap:anywhere}
.te .slip__status{margin:0;padding:.75rem 1rem;font-size:.9rem;color:var(--ink-2)}
.te .slip__body{padding:.75rem 1rem}
.te .slip__body > strong{color:var(--ink);font-family:var(--ff-display);font-size:1.05rem;font-weight:600}
.te .slip__body > p{margin:.2rem 0 0;font-size:.88rem;color:var(--steel)}
.te .slip__ledger{display:grid;grid-template-columns:max-content minmax(0, 1fr);gap:.3rem 1rem;margin:.8rem 0 0;font-size:.86rem}
.te .slip__ledger dt{color:var(--steel)}
.te .slip__ledger dd{margin:0;color:var(--ink-2);overflow-wrap:anywhere}
.te .slip__acts{display:flex;gap:.5rem;flex-wrap:wrap;margin-top:.9rem}
.te .slip .problems{max-height:none}
.te .slip .problem__where{text-decoration:none}
.te .zipchoice{display:grid;gap:1rem;margin:.2rem 0 0}
.te .zipchoice__row{display:grid;gap:.35rem;justify-items:start}
.te .zipchoice__row .small{margin:0}
/* The theme list: a dense table, like Posts'. */
.te .themes{background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius-lg);overflow:hidden}
.te .trow{display:grid;grid-template-columns:minmax(0, 1.4fr) minmax(0, 1fr) minmax(0, 1fr) 19.5rem;gap:.25rem 1.25rem;align-items:center;padding:.6rem .75rem;border-top:1px solid var(--rule)}
.te .themes > .trow:first-child{border-top:0}
.te .trow:hover{background:var(--paper-hover)}
.te .trow--head{padding:.55rem .75rem;font-size:.78rem;font-weight:500;color:var(--steel)}
.te .trow--head:hover{background:none}
.te .trow__name{font:600 1.02rem/1.3 var(--ff-display);color:var(--ink);display:flex;gap:.5rem;align-items:center;flex-wrap:wrap;overflow-wrap:anywhere}
.te .trow__id{display:block;font-family:var(--ff-mono);font-size:.76rem;color:var(--steel);margin-top:.1rem;overflow-wrap:anywhere}
.te .trow__meta{display:flex;flex-direction:column;gap:.2rem;align-items:flex-start;font-size:.84rem;min-width:0}
.te .trow__rev{font-size:.84rem;color:var(--steel)}
.te .trow__rev .plate--sm{margin-right:.35rem}
.te .trow__actions{display:flex;gap:.3rem;flex-wrap:wrap;justify-content:flex-end}
.te .trow--deleted .trow__name{color:var(--steel)}
.te .trow__note{grid-column:1 / -1;font-size:.84rem;color:var(--steel);margin:0}
.te .trow__note--warn{color:var(--ochre)}
.te .trow__note--ok{color:var(--green)}
.te .trow__note .linkbtn{margin-left:.5rem}
.te .trow__err{grid-column:1 / -1;margin:0}
/* A note and its detail box, laid out as the row's own grid items. */
.te .trow__group{display:contents}
.te .deleted{margin-top:2rem}
.te .deleted__title{font:600 1.1rem/1.3 var(--ff-display);color:var(--ink);margin:0}
.te .deleted__sub{margin:.15rem 0 .6rem;font-size:.86rem;color:var(--steel)}
.te .delconfirm__lead{margin:0 0 1rem;color:var(--ink-2);font-size:.94rem}
.te .delconfirm__forks{padding:.75rem 1rem;border:1px solid var(--ochre-line);border-radius:var(--radius-lg);background:var(--ochre-wash);font-size:.88rem;color:var(--ink-2)}
.te .delconfirm__forks strong{color:var(--ink)}
.te .delconfirm__forks ul{margin:.5rem 0;padding-left:1.1rem}
.te .delconfirm__forks li{margin:.15rem 0}
.te .delconfirm__forks p{margin:0;color:var(--steel)}
.te .plate{font-family:var(--ff-display);font-weight:700;color:var(--ink);letter-spacing:-.01em;font-variant-numeric:lining-nums tabular-nums}
.te .plate i{font-style:normal;font-weight:500;color:var(--steel);margin-right:.04em}
.te .plate--xl{font-size:2.6rem;line-height:1}
.te .plate--sm{font-size:1.05rem}
.te .plate--live{color:var(--green)}
/* The history's head: the live revision, then its facts. */
.te .hhead{display:flex;align-items:center;gap:.5rem 1.25rem;flex-wrap:wrap;margin-bottom:1rem}
.te .hhead > div{min-width:0}
.te .hhead__facts{margin:0;color:var(--steel);font-size:.9rem;display:flex;flex-wrap:wrap;gap:.2rem 1.1rem}
.te .hhead__facts b{color:var(--ink-2);font-weight:600}
.te .filters{display:flex;flex-wrap:wrap;gap:.4rem;align-items:center;margin-bottom:.75rem}
.te .filters__label{font-size:.84rem;color:var(--steel);margin-right:.25rem}
.te .chipbtn{border:1px solid var(--rule-strong);background:transparent;color:var(--ink-2);border-radius:999px;padding:.2rem .7rem;font-size:.82rem;font-weight:500;cursor:pointer}
.te .chipbtn:hover{border-color:var(--steel-2)}
.te .chipbtn[aria-pressed="true"]{background:var(--ink);color:var(--paper);border-color:var(--ink)}
/* The compare bar rides in the sticky page bar, directly under its title row. */
.te .comparebar{display:flex;gap:.5rem 1rem;align-items:center;flex-wrap:wrap;background:var(--chrome);color:var(--chrome-text);padding:.45rem .9rem;border-radius:var(--radius-lg);margin:0 2rem .6rem}
.te .comparebar__what{font-size:.88rem;min-width:0;overflow-wrap:anywhere}
.te .comparebar .plate{color:var(--chrome-text)}
.te .comparebar .plate i{color:var(--chrome-dim)}
.te .comparebar .btn--ghost{background:transparent;color:var(--chrome-text);border-color:var(--chrome-rule)}
.te .comparebar .btn--ghost:hover{background:var(--chrome-hover);border-color:var(--chrome-dim)}
.te .comparebar .btn--quiet{color:var(--chrome-dim)}
.te .comparebar .btn--quiet:hover{color:var(--chrome-text);background:var(--chrome-hover)}
.te .comparebar__spacer{flex:1}
/* The timeline: a clean list, one row per revision. */
.te .tl{list-style:none;margin:0;padding:0;background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius-lg);overflow:hidden}
.te .tl__row{display:grid;grid-template-columns:1.4rem 3rem minmax(0, 1fr) 9rem 21rem;gap:.2rem 1rem;align-items:start;padding:.6rem .75rem;border-top:1px solid var(--rule)}
.te .tl > :first-child{border-top:0}
.te .tl__row:hover{background:var(--paper-hover)}
.te .tl__row--selected,.te .tl__row--selected:hover{background:var(--minium-wash)}
.te .tl__row--new{background:var(--green-wash)}
.te .tl__check{padding-top:.15rem}
.te .tl__check input{width:1rem;height:1rem;accent-color:var(--minium)}
.te .tl__num{font:700 1.15rem/1.35 var(--ff-display);color:var(--ink);text-align:right;font-variant-numeric:tabular-nums}
.te .tl__num i{font-style:normal;font-weight:500;font-size:.8em;color:var(--steel)}
.te .tl__main{min-width:0}
.te .tl__line1{display:flex;flex-wrap:wrap;gap:.3rem .8rem;align-items:center}
.te .tl__line1 .tag{white-space:normal}
.te .tl__msg{color:var(--ink);margin:.15rem 0 0;overflow-wrap:anywhere}
.te .tl__files{margin:.25rem 0 0;font-size:.84rem}
.te .tl__files summary{cursor:pointer;color:var(--steel);width:max-content;max-width:100%}
.te .tl__files summary:hover{color:var(--ink)}
.te .tl__files ul{list-style:none;margin:.4rem 0 0;padding:0;display:grid;gap:.15rem}
.te .tl__who{font-size:.85rem;color:var(--ink-2);min-width:0;overflow-wrap:anywhere}
.te .tl__who small{display:block;color:var(--steel);font-size:.78rem}
.te .tl__when{display:block;font-size:.82rem;color:var(--steel);margin-top:.1rem}
/* A row's actions show while it is hovered, focused or selected. */
.te .tl__acts{display:flex;gap:.1rem;flex-wrap:wrap;justify-content:flex-end;opacity:0;transition:opacity .12s}
.te .tl__row:hover .tl__acts,.te .tl__row:focus-within .tl__acts,.te .tl__row--selected .tl__acts{opacity:1}
.te .tl__acts .btn--quiet{min-height:0;font-size:.82rem;padding:.2rem .45rem}
.te .tl__acts .btn--quiet:hover{color:var(--minium-deep)}
.te .tl__marker{padding:.6rem .75rem;border-top:1px solid var(--rule);background:var(--minium-wash)}
.te .tl__marker strong{color:var(--minium-deep)}
.te .tl__gap{padding:.5rem .75rem;border-top:1px solid var(--rule);color:var(--steel);font-size:.86rem}
.te .pager{display:flex;justify-content:space-between;align-items:center;gap:1rem;flex-wrap:wrap;padding:1rem 0;color:var(--steel);font-size:.85rem}
"#;
