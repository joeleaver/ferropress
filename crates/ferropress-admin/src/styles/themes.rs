//! The theme screens' styles, part one (`app/themes`): ported from the approved
//! mockup's stylesheet (`docs/design/mockups/theme-editing/theme-editing.css`),
//! every rule scoped under the screens' root `.te`.
//!
//! Scoped because the mockup reuses class names the rest of the admin already
//! styles (`.btn`, `.masthead`, `.panel`, `.tab`, …) with small differences, and
//! because it brings the dark scheme the admin has none of yet: the `.te` root
//! carries the design tokens, light by default and dark under
//! `prefers-color-scheme: dark`, so only the theme screens change. The keyframes
//! are renamed `te-*` for the same reason. [`super::themes_editor`] holds the rest:
//! file marks, the editor, diffs, file lists, dialogs, and what the port adds.
//!
//! This part: the tokens (both schemes), the masthead, buttons, headings and
//! panels, stamps and tags, banners, the import slip and the export's zip choice,
//! the theme list, the revision plate and the history timeline.

pub(super) const THEMES_CSS: &str = r#"
.te{--paper:#EEEFEA;--paper-sink:#E5E6E0;--paper-raise:#F5F6F1;--ink:#17191C;--ink-2:#383B40;--steel:#6B6F76;--steel-2:#9CA0A6;--rule:#D3D4CD;--rule-strong:#C6C7C0;--rule-ink:#2C2F34;--minium:#C23A18;--minium-hi:#D6431E;--minium-deep:#9A2E11;--minium-wash:#F3E7E2;--ochre:#8A6412;--ochre-wash:#F3ECD9;--green:#2E6A4E;--green-wash:#E2EDE6;--steel-tag:#566069;--blue:#2F5E8C;--blue-wash:#E3EAF1;--chrome:#17191C;--chrome-2:#111316;--chrome-text:#E7E8E2;--chrome-dim:#A9ADB2;--on-accent:#FCF6F2;--code-bg:#F8F8F4;--code-gutter:#EFEFEA;--code-ln:#A3A69E;--code-line:#ECEDE6;--code-sel:#DCE3EA;--syn-tag:#9A2E11;--syn-attr:#8A6412;--syn-str:#2E6A4E;--syn-jinja:#2F5E8C;--syn-kw:#6D3F8C;--syn-prop:#2F5E8C;--syn-num:#9A2E11;--syn-comment:#8C9088;--syn-punct:#6B6F76;--diff-add:#E2EDE6;--diff-add-ink:#1F5039;--diff-del:#F3E2DC;--diff-del-ink:#8A2A10;--radius:3px;--shadow:0 1px 0 var(--rule), 0 12px 32px -20px rgba(23,25,28,.4);--scrim:rgba(23,25,28,.45);--ff-display:"Zilla Slab", "Roboto Slab", Rockwell, Georgia, serif;--ff-ui:"IBM Plex Sans", system-ui, -apple-system, "Segoe UI", sans-serif;--ff-mono:"IBM Plex Mono", ui-monospace, "SFMono-Regular", "DejaVu Sans Mono", monospace;color-scheme:light}
@media (prefers-color-scheme: dark){
  .te{--paper:#17191C;--paper-sink:#111316;--paper-raise:#1E2125;--ink:#EEEFEA;--ink-2:#C9CCD0;--steel:#8E939A;--steel-2:#62676E;--rule:#2E3237;--rule-strong:#3A3F45;--rule-ink:#9CA0A6;--minium:#D9502A;--minium-hi:#E66540;--minium-deep:#F08A68;--minium-wash:#3A2019;--ochre:#D4A84E;--ochre-wash:#332A17;--green:#6BB592;--green-wash:#1A2C23;--steel-tag:#9AA6B0;--blue:#7FAAD6;--blue-wash:#1B2633;--chrome:#0D0E10;--chrome-2:#08090A;--code-bg:#131518;--code-gutter:#181B1F;--code-ln:#4F545B;--code-line:#1C2025;--code-sel:#24384D;--syn-tag:#F08A68;--syn-attr:#D4A84E;--syn-str:#8CC7A6;--syn-jinja:#8FB8E2;--syn-kw:#C59AE0;--syn-prop:#8FB8E2;--syn-num:#F08A68;--syn-comment:#6A7078;--syn-punct:#8E939A;--diff-add:#18301F;--diff-add-ink:#9ED7B5;--diff-del:#3A1D16;--diff-del-ink:#F3A68C;--shadow:0 1px 0 #000, 0 12px 32px -18px rgba(0,0,0,.8);--scrim:rgba(0,0,0,.6);color-scheme:dark}
}
.te .masthead{background:var(--chrome);color:var(--chrome-text);border-bottom:1px solid #000}
.te .masthead__bar{min-height:52px;padding-top:.5rem;padding-bottom:.5rem}
.te .masthead__here{color:var(--chrome-dim);font-weight:500;font-size:.9rem}
.te .masthead__here a{text-decoration:none}
.te .masthead__here a:hover{color:#fff;text-decoration:underline}
.te .masthead__here b{color:#F3F4EE;font-weight:600}
.te .masthead__spacer{flex:1}
/* A link's slot: no box of its own, so a link hidden on this theme leaves no gap. */
.te .masthead__link{display:contents}
.te .masthead .btn--quiet{color:var(--chrome-dim)}
.te .masthead .btn--quiet:hover{color:#fff}
.te .masthead .btn--ghost{color:var(--chrome-text);border-color:#3A3D42}
.te .masthead .btn--ghost:hover{background:#24272B;border-color:#55595F}
.te .wrap{max-width:68rem;margin:0 auto;padding:2rem 1.25rem 4rem}
.te .btn{display:inline-flex;align-items:center;justify-content:center;gap:.45rem;padding:.55rem 1rem;border:1px solid transparent;border-radius:var(--radius);font-weight:600;font-size:.9rem;letter-spacing:.01em;text-decoration:none;white-space:nowrap;transition:background .15s, border-color .15s, color .15s}
.te .btn--primary{background:var(--minium);color:var(--on-accent);box-shadow:inset 0 1px 0 rgba(255,255,255,.18), 0 1px 0 var(--minium-deep)}
.te .btn--primary:hover{background:var(--minium-hi)}
.te .btn--ghost{background:transparent;color:var(--ink-2);border-color:var(--rule-strong)}
.te .btn--ghost:hover{background:var(--paper-sink);border-color:var(--steel-2)}
.te .btn--quiet{background:transparent;color:var(--steel);padding:.4rem .5rem}
.te .btn--quiet:hover{color:var(--ink)}
.te .btn--danger{background:transparent;color:var(--minium-deep);border-color:var(--rule-strong)}
.te .btn--danger:hover{background:var(--minium-wash);border-color:var(--minium)}
.te .btn--sm{padding:.3rem .6rem;font-size:.82rem}
.te .btn[disabled],.te .btn[aria-disabled="true"]{opacity:.5;cursor:not-allowed;box-shadow:none}
.te .btn--primary[disabled]:hover{background:var(--minium)}
.te .linkbtn{background:none;border:0;padding:0;font:inherit;text-align:left;font-weight:600;color:var(--minium-deep);text-decoration:underline;text-underline-offset:.18em;text-decoration-thickness:1px}
.te .linkbtn:hover{color:var(--minium)}
.te .galley__head{display:flex;align-items:baseline;justify-content:space-between;gap:1rem;flex-wrap:wrap;border-bottom:2px solid var(--ink);padding-bottom:.6rem;margin-bottom:1.25rem}
.te .galley__title{font-family:var(--ff-display);font-weight:600;font-size:1.7rem;color:var(--ink);margin:0;line-height:1.15}
.te .galley__sub{color:var(--steel);font-size:.9rem;margin:.25rem 0 0}
.te .galley__actions{display:flex;gap:.5rem;flex-wrap:wrap}
.te .panel{background:var(--paper-raise);border:1px solid var(--rule);border-radius:var(--radius);box-shadow:var(--shadow);padding:1.2rem 1.4rem;margin-bottom:1.5rem}
.te .panel__title{font-family:var(--ff-display);font-weight:600;font-size:1.15rem;color:var(--ink);margin:0 0 .75rem}
.te .muted{color:var(--steel)}
.te .small{font-size:.84rem}
.te .phase{font-family:var(--ff-mono);font-size:.7rem;color:var(--steel);border:1px dashed var(--steel-2);border-radius:2px;padding:0 .3rem;white-space:nowrap}
.te .stamp{display:inline-flex;align-items:center;gap:.3rem;font-family:var(--ff-mono);font-size:.68rem;font-weight:500;letter-spacing:.1em;text-transform:uppercase;padding:.12rem .45rem;border-radius:2px;border:1.5px solid currentColor;white-space:nowrap;line-height:1.5}
.te .stamp--live{color:var(--green)}
.te .stamp--draft{color:var(--ochre);border-style:dashed}
.te .stamp--conflict{color:var(--minium-deep);background:var(--minium-wash)}
.te .stamp--behind{color:var(--ochre)}
.te .stamp--quiet{color:var(--steel-tag)}
.te .tag{display:inline-flex;align-items:center;gap:.35rem;font-size:.8rem;font-weight:600;color:var(--ink-2);white-space:nowrap}
.te .tag::before{content:"";width:.55rem;height:.55rem;border-radius:1px;background:var(--tag, var(--steel-2))}
.te .tag--file{--tag:var(--steel-tag)}
.te .tag--store{--tag:var(--blue)}
.te .tag--builtin{--tag:var(--rule-ink)}
.te .src--admin{--tag:var(--ink-2)}
.te .src--mcp{--tag:var(--blue)}
.te .src--deploy{--tag:var(--green)}
.te .src--revert{--tag:var(--minium)}
.te .src--fork{--tag:var(--ochre)}
.te .src--import{--tag:var(--steel-tag)}
.te .tag small{font-weight:400;color:var(--steel)}
.te .banner{display:flex;gap:1rem;align-items:center;flex-wrap:wrap;padding:.8rem 1rem;margin-bottom:1.25rem;border:1px solid var(--rule-strong);border-left:4px solid var(--steel);border-radius:var(--radius);background:var(--paper-raise)}
.te .banner__body{flex:1;min-width:16rem}
.te .banner__body strong{color:var(--ink)}
.te .banner__body p{margin:.1rem 0 0;font-size:.88rem;color:var(--steel)}
.te .banner--conflict{border-left-color:var(--minium);background:var(--minium-wash)}
.te .banner--warn{border-left-color:var(--ochre);background:var(--ochre-wash)}
.te .banner--ok{border-left-color:var(--green);background:var(--green-wash)}
.te .banner--info{border-left-color:var(--blue);background:var(--blue-wash)}
.te .slip{border:1px solid var(--rule-strong);border-left:4px solid var(--steel);border-radius:var(--radius);background:var(--paper-raise);margin-bottom:1.25rem;overflow:hidden}
.te .slip--ok{border-left-color:var(--green)}
.te .slip--refused{border-left-color:var(--minium)}
.te .slip__file{display:flex;align-items:baseline;gap:.75rem;padding:.55rem 1rem;border-bottom:1px dashed var(--rule-strong);font-size:.84rem}
.te .slip__name{font-family:var(--ff-mono);font-weight:600;color:var(--ink);overflow-wrap:anywhere}
.te .slip__status{margin:0;padding:.75rem 1rem;font-size:.9rem;color:var(--ink-2)}
.te .slip__body{padding:.75rem 1rem}
.te .slip__body > strong{color:var(--ink);font-family:var(--ff-display);font-size:1.05rem;font-weight:600}
.te .slip__body > p{margin:.2rem 0 0;font-size:.88rem;color:var(--steel)}
.te .slip__ledger{display:grid;grid-template-columns:max-content 1fr;gap:.3rem 1rem;margin:.8rem 0 0;font-size:.86rem}
.te .slip__ledger dt{color:var(--steel)}
.te .slip__ledger dd{margin:0;color:var(--ink-2)}
.te .slip__acts{display:flex;gap:.5rem;flex-wrap:wrap;margin-top:.9rem}
.te .slip .problems{max-height:none}
.te .slip .problem__where{text-decoration:none}
.te .zipchoice{display:grid;gap:1rem;margin:.2rem 0 0}
.te .zipchoice__row{display:grid;gap:.35rem;justify-items:start}
.te .zipchoice__row .small{margin:0}
.te .themes{border-top:0}
.te .trow{display:grid;grid-template-columns:minmax(12rem, 1.3fr) minmax(11rem, 1fr) minmax(12rem, 1.1fr) 16rem;gap:.4rem 1.5rem;align-items:start;padding:1.05rem .25rem;border-bottom:1px solid var(--rule)}
.te .trow__name{font-family:var(--ff-display);font-weight:500;font-size:1.2rem;color:var(--ink);line-height:1.2;display:flex;gap:.5rem;align-items:baseline;flex-wrap:wrap}
.te .trow__id{display:block;font-family:var(--ff-mono);font-size:.78rem;color:var(--steel);margin-top:.15rem}
.te .trow__meta{display:flex;flex-direction:column;gap:.35rem;align-items:flex-start;font-size:.85rem}
.te .trow__rev{font-size:.85rem;color:var(--steel)}
.te .trow__rev .plate--sm{margin-right:.35rem}
.te .trow__actions{display:flex;gap:.35rem;flex-wrap:wrap;justify-content:flex-end}
.te .trow--deleted{opacity:.72}
.te .trow--deleted .trow__name{color:var(--steel)}
.te .deleted{margin-top:2.25rem;border-top:2px solid var(--ink);padding-top:.9rem}
.te .deleted__title{font-family:var(--ff-display);font-size:1.15rem;font-weight:600;color:var(--ink);margin:0}
.te .deleted__sub{margin:.2rem 0 .6rem;font-size:.86rem;color:var(--steel)}
.te .btn--danger-solid{background:var(--minium);color:var(--on-accent);border-color:var(--minium)}
.te .btn--danger-solid:hover{background:var(--minium-hi);border-color:var(--minium-hi)}
.te .btn--danger-solid:disabled{opacity:.6;cursor:progress}
.te .delconfirm__lead{margin:0 0 1rem;color:var(--ink-2);font-size:.94rem}
.te .delconfirm__forks{padding:.75rem 1rem;border:1px solid var(--rule);border-left:4px solid var(--ochre);border-radius:var(--radius);background:var(--paper);font-size:.88rem;color:var(--ink-2)}
.te .delconfirm__forks strong{color:var(--ink)}
.te .delconfirm__forks ul{margin:.5rem 0;padding-left:1.1rem}
.te .delconfirm__forks li{margin:.15rem 0}
.te .delconfirm__forks p{margin:0;color:var(--steel)}
.te .trow__note{grid-column:1 / -1;font-size:.85rem;color:var(--steel);margin:0}
.te .trow__note--warn{color:var(--ink-2);border-left:3px solid var(--ochre);padding-left:.6rem}
.te .trow__note--ok{color:var(--ink-2);border-left:3px solid var(--green);padding-left:.6rem}
.te .trow__note .linkbtn{margin-left:.5rem}
.te .trow__err{grid-column:1 / -1;margin:0}
.te .plate{font-family:var(--ff-display);font-weight:700;color:var(--ink);letter-spacing:-.01em;font-variant-numeric:lining-nums tabular-nums}
.te .plate i{font-style:normal;font-weight:500;color:var(--steel);margin-right:.04em}
.te .plate--xl{font-size:3.6rem;line-height:.9}
.te .plate--sm{font-size:1.05rem}
.te .plate--live{color:var(--green)}
.te .hhead{display:grid;grid-template-columns:auto 1fr auto;gap:.25rem 1.5rem;align-items:end;border-bottom:2px solid var(--ink);padding-bottom:.9rem;margin-bottom:1.25rem}
.te .hhead > div{min-width:0}
.te .hhead__theme{font-family:var(--ff-display);font-size:1.7rem;font-weight:600;color:var(--ink);margin:0;line-height:1.1}
.te .hhead__facts{margin:.35rem 0 0;color:var(--steel);font-size:.9rem;display:flex;flex-wrap:wrap;gap:.2rem 1.1rem}
.te .hhead__facts b{color:var(--ink-2);font-weight:600}
.te .hhead__actions{display:flex;gap:.5rem;flex-wrap:wrap;align-self:center}
.te .filters{display:flex;flex-wrap:wrap;gap:.4rem;align-items:center;margin-bottom:.75rem}
.te .filters__label{font-size:.84rem;color:var(--steel);margin-right:.25rem}
.te .chipbtn{border:1px solid var(--rule-strong);background:transparent;color:var(--ink-2);border-radius:999px;padding:.2rem .7rem;font-size:.82rem;font-weight:500}
.te .chipbtn[aria-pressed="true"]{background:var(--ink);color:var(--paper);border-color:var(--ink)}
.te .comparebar{position:sticky;top:0;z-index:4;display:flex;gap:1rem;align-items:center;flex-wrap:wrap;background:var(--chrome);color:var(--chrome-text);padding:.55rem 1rem;border-radius:var(--radius);margin-bottom:.75rem}
.te .comparebar .plate{color:#F3F4EE}
.te .comparebar .plate i{color:var(--chrome-dim)}
.te .comparebar .btn--ghost{color:var(--chrome-text);border-color:#3A3D42}
.te .comparebar .btn--ghost:hover{background:#24272B;border-color:#55595F}
.te .comparebar .btn--quiet{color:var(--chrome-dim)}
.te .comparebar .btn--quiet:hover{color:#fff}
.te .comparebar__spacer{flex:1}
.te .tl{list-style:none;margin:0;padding:0;position:relative}
.te .tl::before{content:"";position:absolute;left:6.95rem;top:0;bottom:0;width:2px;background:var(--rule)}
.te .tl__row{position:relative;display:grid;grid-template-columns:1.6rem 3.5rem minmax(0, 1fr) 11rem 20rem;gap:.3rem 1.25rem;align-items:start;padding:.9rem .25rem .9rem 0;border-bottom:1px solid var(--rule)}
.te .tl__row::before{content:"";position:absolute;left:calc(6.95rem - 4px);top:1.35rem;width:10px;height:10px;border-radius:50%;background:var(--paper);border:2px solid var(--steel-2)}
.te .tl__row:has(.tl__main .stamp--live:not([hidden]))::before{background:var(--green);border-color:var(--green)}
.te .tl__row--revert::before{border-color:var(--minium)}
.te .tl__row--selected{background:var(--paper-raise);box-shadow:inset 3px 0 0 var(--minium)}
.te .tl__row--new{background:var(--green-wash)}
.te .tl__check{padding-top:.45rem;padding-left:.25rem}
.te .tl__check input{width:1rem;height:1rem;accent-color:var(--minium)}
.te .tl__num{font-family:var(--ff-display);font-weight:700;font-size:1.55rem;color:var(--ink);line-height:1;padding-top:.15rem;text-align:right;font-variant-numeric:tabular-nums}
.te .tl__num i{font-style:normal;font-weight:500;font-size:.75em;color:var(--steel)}
.te .tl__main{min-width:0;padding-left:.5rem}
.te .tl__line1{display:flex;flex-wrap:wrap;gap:.3rem .8rem;align-items:center}
.te .tl__msg{color:var(--ink);font-weight:500;margin:.2rem 0 0}
.te .tl__files{margin:.3rem 0 0;font-size:.84rem}
.te .tl__files summary{cursor:pointer;color:var(--steel);width:max-content}
.te .tl__files summary:hover{color:var(--ink)}
.te .tl__files ul{list-style:none;margin:.4rem 0 0;padding:0;display:grid;gap:.15rem}
.te .tl__who{font-size:.85rem;color:var(--ink-2)}
.te .tl__who small{display:block;color:var(--steel);font-family:var(--ff-mono);font-size:.74rem}
.te .tl__when{display:block;font-size:.82rem;color:var(--steel);margin-top:.15rem}
.te .tl__acts{display:flex;gap:.1rem;flex-wrap:wrap;justify-content:flex-end}
.te .tl__acts .btn--quiet{font-size:.82rem;font-weight:600;padding:.25rem .45rem}
.te .tl__acts .btn--quiet:hover{color:var(--minium-deep)}
.te .tl__marker{padding:.8rem 1rem .8rem 7.9rem;border-bottom:1px solid var(--rule);background:var(--minium-wash);position:relative}
.te .tl__marker::before{content:"";position:absolute;left:calc(6.95rem - 6px);top:1.1rem;width:14px;height:14px;transform:rotate(45deg);background:var(--minium)}
.te .tl__marker strong{color:var(--minium-deep)}
.te .tl__gap{padding:.6rem 0 .6rem 7.9rem;border-bottom:1px solid var(--rule);color:var(--steel);font-size:.86rem}
.te .pager{display:flex;justify-content:space-between;align-items:center;padding:1rem 0;color:var(--steel);font-size:.85rem}
"#;
