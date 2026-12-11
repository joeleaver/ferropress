//! The admin's design tokens and the parts every screen shares
//! (`design/revamp/layout.css`): the palette, light and dark; the base type;
//! buttons, fields, status pills and stamps; the toast.
//!
//! Every colour in the admin goes through a token here, so dark mode is a token
//! swap. The dark set applies when the viewer chose it (`data-theme="dark"` on
//! the root, `app/scheme.rs`), or when they chose nothing and the system is
//! dark; `data-theme="light"` keeps the light set whatever the system says. The
//! two dark blocks hold the same values: CSS can't share a declaration block
//! between a media query and a selector.

pub(super) const FOUNDATION_CSS: &str = r#"
@import url('https://fonts.googleapis.com/css2?family=Zilla+Slab:wght@400;500;600;700&family=IBM+Plex+Sans:wght@400;500;600&family=IBM+Plex+Mono:wght@400;500&display=swap');

:root {
  --paper: #EEEFEA; --paper-raise: #F7F8F4; --paper-sink: #E5E6E0; --paper-hover: #E8E9E3;
  --ink: #17191C; --ink-2: #383B40; --steel: #6B6F76; --steel-2: #9CA0A6; --steel-tag: #566069;
  --rule: #D9DAD3; --rule-strong: #C6C7C0; --rule-ink: #2C2F34;
  --minium: #C23A18; --minium-hi: #D6431E; --minium-deep: #9A2E11;
  --focus-ring: rgba(194, 58, 24, .35);
  --minium-wash: #F3E7E2; --minium-wash-2: #EAD2C8; --minium-line: #D8C4BC;
  --on-accent: #FCF6F2; --on-accent-dim: #F3D9CD;
  --ochre: #8A6412; --ochre-wash: #F1E9D3; --ochre-line: #C6B27A;
  --green: #2E6A4E; --green-wash: #E1ECE5;
  --blue: #2F5E8C; --blue-wash: #E3EAF1;
  --knob: #FCFCF9;
  --chrome: #17191C; --chrome-2: #111316; --chrome-hover: #22252A; --chrome-text: #E7E8E2;
  --chrome-dim: #9A9EA4; --chrome-rule: #2A2D32;
  --code-bg: #F8F8F4; --code-gutter: #EFEFEA; --code-ln: #A3A69E; --code-line: #ECEDE6; --code-sel: #DCE3EA;
  --syn-tag: #9A2E11; --syn-attr: #8A6412; --syn-str: #2E6A4E; --syn-jinja: #2F5E8C; --syn-kw: #6D3F8C;
  --syn-prop: #2F5E8C; --syn-num: #9A2E11; --syn-comment: #8C9088; --syn-punct: #6B6F76;
  --diff-add: #E2EDE6; --diff-add-ink: #1F5039; --diff-del: #F3E2DC; --diff-del-ink: #8A2A10;
  --shadow: 0 1px 0 var(--rule), 0 12px 32px -20px rgba(23,25,28,.4);
  --shadow-lg: 0 24px 60px -18px rgba(0,0,0,.55);
  --scrim: rgba(23,25,28,.5);
  --radius: 4px; --radius-lg: 8px;
  --measure: 34rem;
  --side-w: 15rem;
  --ff-display: "Zilla Slab", Georgia, serif;
  --ff-ui: "IBM Plex Sans", system-ui, sans-serif;
  --ff-mono: "IBM Plex Mono", ui-monospace, monospace;
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --paper: #1B1D20; --paper-raise: #222529; --paper-sink: #16181B; --paper-hover: #262A2E;
    --ink: #ECEDE8; --ink-2: #C8CAC4; --steel: #8F939A; --steel-2: #6A6E75; --steel-tag: #9AA6B0;
    --rule: #2F3237; --rule-strong: #3A3E44; --rule-ink: #9CA0A6;
    --minium: #E0532E; --minium-hi: #EA6440; --minium-deep: #F08A68;
    --focus-ring: rgba(224, 83, 46, .45);
    --minium-wash: #3A2219; --minium-wash-2: #4A2A20; --minium-line: #5A3226;
    --on-accent: #1B0D08; --on-accent-dim: #4A1E10;
    --ochre: #D3A64A; --ochre-wash: #352B16; --ochre-line: #6E5A2A;
    --green: #6DBB93; --green-wash: #1C3328;
    --blue: #7FA9D4; --blue-wash: #1D2A38;
    --knob: #E7E8E2;
    --chrome: #111316; --chrome-2: #08090A; --chrome-hover: #1B1E22; --chrome-rule: #24272C;
    --code-bg: #131518; --code-gutter: #181B1F; --code-ln: #4F545B; --code-line: #1C2025; --code-sel: #24384D;
    --syn-tag: #F08A68; --syn-attr: #D4A84E; --syn-str: #8CC7A6; --syn-jinja: #8FB8E2; --syn-kw: #C59AE0;
    --syn-prop: #8FB8E2; --syn-num: #F08A68; --syn-comment: #6A7078; --syn-punct: #8E939A;
    --diff-add: #18301F; --diff-add-ink: #9ED7B5; --diff-del: #3A1D16; --diff-del-ink: #F3A68C;
    --shadow: 0 1px 0 #000, 0 12px 32px -18px rgba(0,0,0,.8);
    --shadow-lg: 0 24px 60px -18px rgba(0,0,0,.85);
    --scrim: rgba(0,0,0,.6);
    color-scheme: dark;
  }
}
:root[data-theme="dark"] {
  --paper: #1B1D20; --paper-raise: #222529; --paper-sink: #16181B; --paper-hover: #262A2E;
  --ink: #ECEDE8; --ink-2: #C8CAC4; --steel: #8F939A; --steel-2: #6A6E75; --steel-tag: #9AA6B0;
  --rule: #2F3237; --rule-strong: #3A3E44; --rule-ink: #9CA0A6;
  --minium: #E0532E; --minium-hi: #EA6440; --minium-deep: #F08A68;
  --focus-ring: rgba(224, 83, 46, .45);
  --minium-wash: #3A2219; --minium-wash-2: #4A2A20; --minium-line: #5A3226;
  --on-accent: #1B0D08; --on-accent-dim: #4A1E10;
  --ochre: #D3A64A; --ochre-wash: #352B16; --ochre-line: #6E5A2A;
  --green: #6DBB93; --green-wash: #1C3328;
  --blue: #7FA9D4; --blue-wash: #1D2A38;
  --knob: #E7E8E2;
  --chrome: #111316; --chrome-2: #08090A; --chrome-hover: #1B1E22; --chrome-rule: #24272C;
  --code-bg: #131518; --code-gutter: #181B1F; --code-ln: #4F545B; --code-line: #1C2025; --code-sel: #24384D;
  --syn-tag: #F08A68; --syn-attr: #D4A84E; --syn-str: #8CC7A6; --syn-jinja: #8FB8E2; --syn-kw: #C59AE0;
  --syn-prop: #8FB8E2; --syn-num: #F08A68; --syn-comment: #6A7078; --syn-punct: #8E939A;
  --diff-add: #18301F; --diff-add-ink: #9ED7B5; --diff-del: #3A1D16; --diff-del-ink: #F3A68C;
  --shadow: 0 1px 0 #000, 0 12px 32px -18px rgba(0,0,0,.8);
  --shadow-lg: 0 24px 60px -18px rgba(0,0,0,.85);
  --scrim: rgba(0,0,0,.6);
  color-scheme: dark;
}

html { background: var(--chrome); }
#rinch-body, .fp-admin { min-height: 100vh; }
.fp-admin * { box-sizing: border-box; }
.fp-admin {
  background: var(--paper);
  color: var(--ink-2);
  font-family: var(--ff-ui);
  font-size: 15px;
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
}
.fp-admin a { color: inherit; }
.fp-admin button { font-family: inherit; cursor: pointer; }
.fp-admin :focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; }
.fp-admin .is-hidden { display: none !important; }
/* An inline icon (`app/icons.rs`): a stroked outline in the text's colour. */
.icon {
  width: 16px; height: 16px; flex: none; fill: none; stroke: currentColor;
  stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round;
}

.ruler {
  height: 6px;
  background-image: repeating-linear-gradient(90deg, var(--rule-ink) 0 1px, transparent 1px 12px);
  opacity: .5;
}
.regmark { display: inline-flex; align-items: center; color: var(--minium); }
.regmark svg { display: block; }

/* C15: visually hidden but still reachable by assistive tech (display:none would
   pull an aria-live region from the accessibility tree too). */
.sr-only {
  position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px;
  overflow: hidden; clip: rect(0, 0, 0, 0); white-space: nowrap; border: 0;
}

/* ── Buttons ─────────────────────────────────────────────────────── */
.btn {
  display: inline-flex; align-items: center; justify-content: center; gap: .45rem;
  min-height: 2.15rem; padding: .4rem .95rem; border: 1px solid transparent; border-radius: var(--radius);
  font-weight: 600; font-size: .9rem; white-space: nowrap;
  transition: background .15s, transform .06s, box-shadow .15s, color .15s, border-color .15s;
}
.btn:active { transform: translateY(1px); }
.btn .icon { width: 15px; height: 15px; stroke-width: 1.8; }
.btn--primary {
  width: 100%; background: var(--minium); color: var(--on-accent);
  box-shadow: inset 0 1px 0 rgba(255,255,255,.18), 0 1px 0 var(--minium-deep);
}
.btn--primary:hover { background: var(--minium-hi); }
.btn--primary[disabled] { opacity: .65; }
.btn--ghost { background: var(--paper-raise); color: var(--ink); border-color: var(--rule-strong); }
.btn--ghost:hover { background: var(--paper-raise); border-color: var(--steel-2); }
.btn--quiet { background: transparent; color: var(--ink-2); padding: .4rem .6rem; }
.btn--quiet:hover { color: var(--ink); background: var(--paper-hover); }
.btn--danger { background: transparent; color: var(--minium-deep); border-color: var(--minium-line); }
.btn--danger:hover { background: var(--minium-wash); border-color: var(--minium); }
/* A disabled button looks it, whatever its kind: after the hovers, so hovering one
   changes nothing. */
.btn[disabled] { cursor: not-allowed; }
.btn[disabled]:active { transform: none; }
.btn--ghost[disabled], .btn--danger[disabled] { color: var(--steel-2); border-color: var(--rule);
  background: none; }
.btn--quiet[disabled] { color: var(--steel-2); background: transparent; }

/* ── Fields ──────────────────────────────────────────────────────── */
.card {
  background: var(--paper-raise); border: 1px solid var(--rule);
  border-radius: var(--radius-lg); box-shadow: var(--shadow); padding: 1.75rem;
}
.field { margin-bottom: 1.1rem; }
.field:last-of-type { margin-bottom: 1.5rem; }
.input {
  width: 100%; padding: .6rem .7rem; background: var(--paper-sink);
  border: 1px solid var(--rule); border-bottom: 2px solid var(--rule-strong);
  border-radius: var(--radius); color: var(--ink); font-family: var(--ff-ui);
  font-size: .95rem; transition: border-color .15s, background .15s;
}
.input--mono { font-family: var(--ff-mono); }
.input::placeholder { color: var(--steel-2); }
.input:focus {
  outline: none; background: var(--paper-raise);
  border-color: var(--steel); border-bottom-color: var(--minium);
}
.note { margin: .2rem 0 1rem; font-size: .84rem; color: var(--minium-deep); }
/* The foot of an edit form: its destructive action, and the unsaved-changes mark. */
.savebar {
  display: flex; align-items: center; gap: 1rem; flex-wrap: wrap;
  margin-top: 1.5rem; padding-top: 1rem; border-top: 1px solid var(--rule);
}
.savebar:empty { display: none; }
.dirtydot { font-size: .84rem; font-weight: 500; color: var(--ochre); }

/* ── Status: pills (sentence case, a dot, one wash per state) ────── */
.pill {
  display: inline-flex; align-items: center; gap: .35rem; padding: .1rem .5rem;
  border-radius: 99px; font-size: .78rem; font-weight: 500; white-space: nowrap;
}
.pill::before { content: ""; width: 6px; height: 6px; border-radius: 50%; background: currentColor; }
.pill--published { background: var(--green-wash); color: var(--green); }
.pill--draft { background: var(--ochre-wash); color: var(--ochre); }
.pill--scheduled { background: var(--blue-wash); color: var(--blue); }
.pill--pending, .pill--private { background: var(--paper-sink); color: var(--steel); }
.pill--trashed { background: var(--minium-wash); color: var(--minium); }
/* The older status stamp, drawn the same way as a pill. */
.stamp {
  display: inline-flex; align-items: center; gap: .35rem; padding: .1rem .5rem;
  border-radius: 99px; font-size: .78rem; font-weight: 500; white-space: nowrap;
  background: var(--paper-sink); color: var(--steel);
}
.stamp::before { content: ""; width: 6px; height: 6px; border-radius: 50%; background: currentColor; }
.stamp--published { background: var(--green-wash); color: var(--green); }
.stamp--draft { background: var(--ochre-wash); color: var(--ochre); }
.stamp--private { color: var(--steel-tag); }

/* ── Toast ───────────────────────────────────────────────────────── */
/* Hidden (not only moved off screen) until shown, so nothing of it peeks out
   while a view settles. */
.toast {
  position: fixed; left: 50%; bottom: 1.5rem; transform: translateX(-50%) translateY(1rem);
  opacity: 0; visibility: hidden;
  background: var(--ink); color: var(--paper); font-size: .88rem; font-weight: 500;
  padding: .55rem 1rem; border-radius: var(--radius);
  display: inline-flex; align-items: center; gap: .55rem; box-shadow: var(--shadow-lg);
  transition: transform .25s cubic-bezier(.2,.8,.2,1), opacity .2s, visibility 0s linear .25s; z-index: 90;
}
.toast.is-shown {
  transform: translateX(-50%) translateY(0); opacity: 1; visibility: visible;
  transition: transform .25s cubic-bezier(.2,.8,.2,1), opacity .2s;
}
.toast .regmark { color: var(--minium-hi); }

/* ── Reports ─────────────────────────────────────────────────────── */
/* The outcome of a write whose screen is gone (app/reports.rs): stacked over the
   bottom right corner, above the "Saved" toast's line, over any view. A failure stays
   until dismissed; many scroll. */
.reports {
  position: fixed; right: 1.5rem; bottom: 4.5rem; z-index: 91;
  display: flex; flex-direction: column; align-items: flex-end; gap: .5rem;
  max-width: min(28rem, calc(100vw - 3rem)); max-height: calc(100vh - 5rem);
  overflow-y: auto; pointer-events: none;
}
/* Flex boxes, not `display: contents`: some browsers drop a box-less element, and its
   live-region role with it, from the accessibility tree. */
.reports__list { display: flex; flex-direction: column; align-items: flex-end; gap: .5rem; }
.report {
  pointer-events: auto;
  background: var(--ink); color: var(--paper); font-size: .88rem; font-weight: 500;
  padding: .55rem .75rem .55rem 1rem; border-radius: var(--radius); box-shadow: var(--shadow-lg);
  display: flex; align-items: flex-start; gap: .55rem; line-height: 1.4;
}
.report .regmark { color: var(--minium-hi); }
.report--failed { background: var(--paper); color: var(--ink); border: 1px solid var(--minium); border-left-width: 4px; }
.report__text { flex: 1; }
.report__close {
  flex: none; border: 0; background: transparent; color: inherit; cursor: pointer;
  font-size: 1.1rem; line-height: 1; padding: .1rem .3rem; border-radius: var(--radius);
}
.report__close:hover { background: var(--paper-sink); }
.report__close:focus-visible { outline: 2px solid var(--minium); outline-offset: 1px; }

@media (prefers-reduced-motion: reduce) {
  .fp-admin *, .toast { transition: none !important; }
}
"#;

#[cfg(test)]
mod tests {
    use super::FOUNDATION_CSS;

    /// Every kind of button has a disabled look of its own, so a disabled one never
    /// reads as one to click (the quiet kind had none).
    #[test]
    fn every_button_kind_looks_disabled_when_it_is() {
        for kind in ["primary", "ghost", "quiet", "danger"] {
            let rule = format!(".btn--{kind}[disabled]");
            assert!(FOUNDATION_CSS.contains(&rule), "no {rule} rule");
        }
        assert!(FOUNDATION_CSS.contains(".btn[disabled] { cursor: not-allowed; }"));
    }
}
