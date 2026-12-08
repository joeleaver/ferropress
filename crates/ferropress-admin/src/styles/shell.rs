//! The frame around every signed-in screen (`design/revamp/layout.css`): the
//! dark sidebar (`app/nav_bar.rs`), the paper content panel beside it, each
//! screen's page bar, and the content area under it. Below 900px wide the
//! sidebar is a drawer; in the post editor it folds to an icon rail.
//!
//! The page bar is the screens' `header.masthead`: a sticky strip on the
//! paper, the screen's name set as its title in the display serif, its actions
//! at the right.

pub(super) const SHELL_CSS: &str = r#"
.shell { display: grid; grid-template-columns: var(--side-w) minmax(0, 1fr); min-height: 100vh; background: var(--chrome); }

/* ── Sidebar ─────────────────────────────────────────────────────── */
.side {
  position: sticky; top: 0; height: 100vh; overflow-y: auto; z-index: 50;
  display: flex; flex-direction: column; gap: .25rem;
  padding: 1rem 0 .75rem .75rem; background: var(--chrome); color: var(--chrome-text);
  font-size: .9rem;
}
.side .brand, .shell__top { display: flex; align-items: center; gap: .5rem; }
.side .brand { padding: .25rem .6rem .9rem; margin: 0; justify-content: flex-start; }
.side .brand__mark, .shell__top .brand__mark { color: var(--minium-hi); font-size: 1.15rem; line-height: 1; }
.side .brand__word, .shell__top .brand__word {
  font: 700 1.05rem/1 var(--ff-display); letter-spacing: .06em; text-transform: uppercase;
  color: inherit; margin: 0;
}
.side__site {
  display: flex; align-items: center; justify-content: space-between; gap: .5rem;
  margin: 0 .75rem .5rem 0; padding: .45rem .6rem; border-radius: var(--radius);
  color: var(--chrome-dim); font-size: .84rem; text-decoration: none;
}
.fp-admin .side__site { color: var(--chrome-dim); }
.side__site:hover { background: var(--chrome-hover); }
.fp-admin .side__site:hover { color: var(--chrome-text); }
.side__site .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.side__site .icon { width: 14px; height: 14px; }
.side__nav { display: flex; flex-direction: column; }
.group { margin-top: .6rem; }
.group__name { margin: 0 0 .2rem; padding: 0 .6rem; font-size: .76rem; color: var(--chrome-dim); }
.side .nav, .side .sub { list-style: none; margin: 0; padding: 0; }
.nav__link {
  position: relative; display: flex; align-items: center; gap: .6rem; width: 100%;
  padding: .42rem .6rem; border: 0; border-radius: var(--radius) 0 0 var(--radius);
  background: transparent; color: var(--chrome-text); opacity: .82;
  font: inherit; font-size: .9rem; text-align: left;
}
.nav__link:hover { opacity: 1; background: var(--chrome-hover); }
.nav__link .label { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.nav__link .count {
  margin-left: auto; margin-right: .6rem; min-width: 1.35rem; padding: 0 .35rem;
  border-radius: 99px; background: var(--minium); color: var(--on-accent);
  font-size: .72rem; font-weight: 600; line-height: 1.35rem; text-align: center;
}
/* The tab: the current entry takes the page's paper and joins the content panel. */
.nav__link[aria-current="page"] { opacity: 1; background: var(--paper); color: var(--ink); font-weight: 600; }
.nav__link[aria-current="page"]::before, .nav__link[aria-current="page"]::after {
  content: ""; position: absolute; right: 0; width: 10px; height: 10px; pointer-events: none;
}
.nav__link[aria-current="page"]::before {
  top: -10px; background: radial-gradient(circle at 0 0, transparent 10px, var(--paper) 10.5px);
}
.nav__link[aria-current="page"]::after {
  bottom: -10px; background: radial-gradient(circle at 0 100%, transparent 10px, var(--paper) 10.5px);
}
.nav__link[aria-current="page"] .icon { color: var(--minium); }
.side .sub { margin: .1rem 0 .3rem; padding-left: 1.75rem; }
.sub .nav__link { padding: .28rem .6rem; font-size: .85rem; opacity: .7; }
.sub .nav__link[aria-current="page"] { opacity: 1; }
.side__foot {
  margin-top: auto; padding: .75rem .75rem 0 .1rem; border-top: 1px solid var(--chrome-rule);
  display: flex; align-items: center; gap: .25rem;
}
.side__me {
  display: flex; align-items: center; gap: .55rem; flex: 1; min-width: 0;
  padding: .25rem .35rem; border: 0; border-radius: var(--radius);
  background: transparent; color: var(--chrome-text); font: inherit; text-align: left;
}
.side__me:hover, .side__me[aria-current="page"] { background: var(--chrome-hover); }
.avatar {
  display: grid; place-items: center; flex: none; width: 1.9rem; height: 1.9rem; border-radius: 50%;
  background: var(--minium); color: var(--on-accent); font-weight: 600; font-size: .82rem;
}
.who { display: flex; flex-direction: column; min-width: 0; line-height: 1.25; font-size: .86rem; }
.who__name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.side__me[aria-current="page"] .who__name { text-decoration: underline; text-decoration-color: var(--minium); text-underline-offset: 3px; }
.who small { color: var(--chrome-dim); font-size: .76rem; }
.iconbtn {
  display: grid; place-items: center; flex: none; width: 2rem; height: 2rem;
  border: 0; border-radius: var(--radius); background: transparent; color: var(--chrome-dim);
}
.iconbtn:hover { background: var(--chrome-hover); color: var(--chrome-text); }
.iconbtn .icon { width: 17px; height: 17px; }

/* ── Content panel ───────────────────────────────────────────────── */
.main {
  min-width: 0; background: var(--paper); color: var(--ink-2);
  border-radius: var(--radius-lg) 0 0 var(--radius-lg); margin: .5rem 0;
  min-height: calc(100vh - 1rem);
}
.shell__top, .scrim { display: none; }
/* Focused by "Skip to content": the region itself takes no ring. */
.fp-admin .main:focus { outline: none; }

/* "Skip to content": off screen until a keyboard reaches it, then a paper
   slip over the dark sidebar's corner, ruled in minium. */
.skip-link {
  position: fixed; top: .75rem; left: .75rem; z-index: 300;
  padding: .55rem .95rem; border: 0; border-left: 3px solid var(--minium); border-radius: var(--radius);
  background: var(--paper-raise); color: var(--ink); box-shadow: var(--shadow-lg);
  font: 600 .9rem/1.2 var(--ff-ui);
  transform: translateY(calc(-100% - 1.5rem));
}
.skip-link:focus { transform: none; }
.fp-admin .skip-link:focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; }

/* The page bar. */
.masthead {
  position: sticky; top: 0; z-index: 20; background: var(--paper);
  border-radius: var(--radius-lg) 0 0 0; color: var(--ink-2);
}
.masthead .ruler, .masthead__sep { display: none; }
.masthead__bar {
  display: flex; flex-wrap: wrap; align-items: center; gap: .5rem 1rem;
  min-height: 4rem; padding: 1rem 2rem .8rem;
}
.masthead__here {
  min-width: 0; margin: 0; font: 600 1.65rem/1.15 var(--ff-display); color: var(--ink);
  overflow-wrap: anywhere;
}
.masthead__spacer { flex: 1; }
/* A screen's way back ("← Posts") sits before its title, quiet. */
.masthead__bar > .btn--quiet:first-child { padding-left: .4rem; color: var(--steel); }
.masthead__bar > .btn--quiet:first-child:hover { color: var(--ink); }

/* The content under the bar: the full width of the panel. */
.wrap { padding: .25rem 2rem 3rem; }
.galley__head {
  display: flex; align-items: baseline; justify-content: space-between; gap: 1rem;
  border-bottom: 1px solid var(--rule); padding-bottom: .6rem; margin-bottom: .25rem;
}
.galley__title { font-family: var(--ff-display); font-weight: 600; font-size: 1.3rem; color: var(--ink); margin: 0; }
.galley__count { font-size: .86rem; color: var(--steel); }
.galley__state { padding: 1.2rem .25rem; color: var(--steel); }
.galley__state.err { color: var(--minium-deep); }

/* ── Rail: the sidebar folds to icons while writing ──────────────── */
@media (min-width: 900px) {
  .shell--rail { grid-template-columns: 3.75rem minmax(0, 1fr); }
  .shell--rail .side { padding-left: .5rem; }
  .shell--rail .brand { padding: .25rem 0 .9rem .55rem; }
  .shell--rail .brand__word, .shell--rail .side__site, .shell--rail .group__name,
  .shell--rail .sub, .shell--rail .who, .shell--rail .nav__link .label { display: none; }
  .shell--rail .group { margin-top: .9rem; padding-top: .6rem; border-top: 1px solid var(--chrome-rule); margin-right: .5rem; }
  .shell--rail .group .nav { margin-right: -.5rem; }
  .shell--rail .nav__link { justify-content: center; padding: .55rem 0; }
  .shell--rail .nav__link .count {
    position: absolute; top: .15rem; right: .45rem; margin: 0; min-width: 0; width: 7px; height: 7px;
    padding: 0; font-size: 0; line-height: 0;
  }
  .shell--rail .side__foot { flex-direction: column; padding: .75rem .5rem 0 0; }
  .shell--rail .side__me { flex: none; padding: .25rem; }
}

/* The sidebar takes focus only so the drawer can move focus into it. */
.side:focus { outline: none; }

/* ── Narrow windows: the sidebar becomes a drawer ────────────────── */
@media (max-width: 899px) {
  .shell { grid-template-columns: minmax(0, 1fr); }
  .side {
    position: fixed; top: 0; bottom: 0; left: 0; width: min(17rem, 85vw); height: auto;
    transform: translateX(-100%); visibility: hidden;
    /* Hidden only once it has slid away, so its links take no focus while closed. */
    transition: transform .22s cubic-bezier(.2,.8,.2,1), visibility 0s linear .22s;
  }
  .side.is-open {
    transform: none; visibility: visible; box-shadow: var(--shadow-lg);
    transition: transform .22s cubic-bezier(.2,.8,.2,1);
  }
  .scrim { position: fixed; inset: 0; z-index: 45; background: var(--scrim); }
  .scrim.is-shown { display: block; }
  .main { margin: 0; border-radius: 0; min-height: 100vh; }
  .shell__top { display: flex; padding: .5rem .75rem; background: var(--chrome); color: var(--chrome-text); }
  .masthead { border-radius: 0; }
  .masthead__bar { padding: .8rem 1rem .7rem; min-height: 3.25rem; }
  .masthead__here { font-size: 1.35rem; }
  .wrap { padding: .25rem 1rem 2.5rem; }
}
"#;
