//! The preview page's stylesheet: the admin's identity (paper and ink, minium for the one
//! action, ochre for "not yet live", Zilla Slab for the revision plate, IBM Plex for the UI),
//! light and dark. The mockup `docs/design/mockups/theme-editing/preview.html` carries the
//! same rules; change both together.

pub(super) const CSS: &str = r#"
:root {
  --paper: #EEEFEA; --paper-sink: #E5E6E0; --ink: #17191C; --ink-2: #383B40; --steel: #6B6F76;
  --rule-strong: #C6C7C0; --minium: #C23A18; --minium-hi: #D6431E; --minium-deep: #9A2E11;
  --ochre: #8A6412; --proof: #B8892A; --green: #2E6A4E;
  --chrome: #17191C; --chrome-2: #111316; --chrome-text: #E7E8E2; --chrome-dim: #A9ADB2;
  --chrome-field: #24272B; --chrome-rule: #3A3D42; --on-accent: #FCF6F2;
  --ff-display: "Zilla Slab", "Roboto Slab", Rockwell, Georgia, serif;
  --ff-ui: "IBM Plex Sans", system-ui, -apple-system, "Segoe UI", sans-serif;
  --ff-mono: "IBM Plex Mono", ui-monospace, "SFMono-Regular", "DejaVu Sans Mono", monospace;
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root {
    --paper: #17191C; --paper-sink: #111316; --ink: #EEEFEA; --ink-2: #C9CCD0; --steel: #8E939A;
    --rule-strong: #3A3F45; --minium: #D9502A; --minium-hi: #E66540; --minium-deep: #F08A68;
    --ochre: #D4A84E; --proof: #D4A84E; --green: #6BB592;
    --chrome: #0D0E10; --chrome-2: #08090A; --chrome-field: #1B1D21; --chrome-rule: #33363B;
    color-scheme: dark;
  }
}
* { box-sizing: border-box; }
html, body { height: 100%; }
body {
  margin: 0; display: flex; flex-direction: column; background: var(--paper); color: var(--ink-2);
  font: 15px/1.5 var(--ff-ui); -webkit-font-smoothing: antialiased;
}
a { color: inherit; }
:focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; }
.pv-bar {
  display: flex; flex-wrap: wrap; align-items: center; gap: .5rem 1.25rem;
  padding: .55rem 1.25rem; background: var(--chrome-2); color: var(--chrome-text);
  border-bottom: 1px solid #000;
}
.pv-what { display: flex; align-items: baseline; gap: .6rem; min-width: 0; }
.stamp {
  display: inline-block; padding: .05rem .4rem; border: 1px dashed var(--proof); border-radius: 3px;
  font-size: .72rem; font-weight: 600; letter-spacing: .06em; color: var(--proof);
}
.pv-theme { font-family: var(--ff-display); font-weight: 700; font-size: 1.15rem; color: #F3F4EE; }
.pv-state { font-family: var(--ff-display); font-weight: 500; font-size: 1.15rem; color: var(--chrome-dim); }
.pv-state b { font-weight: 700; color: #F3F4EE; font-variant-numeric: lining-nums tabular-nums; }
.pv-addr { display: flex; flex: 1 1 22rem; max-width: 36rem; }
.pv-addr label {
  display: flex; flex: 1; align-items: center; min-width: 0;
  background: var(--chrome-field); border: 1px solid var(--chrome-rule); border-right: 0;
  border-radius: 3px 0 0 3px; padding-left: .6rem;
}
.pv-addr label:focus-within { outline: 2px solid var(--minium); outline-offset: 1px; }
.pv-origin { font: .85rem var(--ff-mono); color: var(--chrome-dim); white-space: nowrap; }
.pv-addr input {
  flex: 1; min-width: 0; padding: .4rem .5rem .4rem .1rem; border: 0; background: transparent;
  color: var(--chrome-text); font: .85rem var(--ff-mono); outline: none;
}
.btn {
  display: inline-flex; align-items: center; padding: .4rem .85rem; border: 1px solid transparent;
  border-radius: 3px; font: 600 .85rem var(--ff-ui); cursor: pointer; text-decoration: none;
}
.btn--primary { background: var(--minium); color: var(--on-accent); }
.btn--primary:hover { background: var(--minium-hi); }
.pv-addr .btn { border-radius: 0 3px 3px 0; }
.btn--ghost { color: var(--chrome-text); border-color: var(--chrome-rule); }
.btn--ghost:hover { background: var(--chrome-field); }
.pv-note { flex: 1 1 16rem; margin: 0; font-size: .8rem; color: var(--chrome-dim); }
.pv-proof { flex: 1; display: flex; padding: .6rem; min-height: 0; }
.pv-proof iframe {
  flex: 1; width: 100%; min-height: 24rem; border: 1px dashed var(--proof); border-radius: 3px;
  background: #fff;
}
.pv-msg { max-width: 36rem; margin: 3rem auto; padding: 0 1.25rem; }
.pv-msg h1 { margin: 0 0 .6rem; font: 700 1.6rem/1.2 var(--ff-display); color: var(--ink); }
.pv-msg a { color: var(--minium-deep); }
@media (max-width: 40rem) {
  .pv-bar { padding: .55rem .75rem; }
  .pv-proof { padding: .35rem; }
}
"#;
