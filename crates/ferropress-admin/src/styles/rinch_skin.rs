//! The admin's look for the rinch components it uses (the link popover, the form
//! fields). Component `class:` props are additive and land on the component's root,
//! so these rules reach the parts inside through rinch's own BEM class names, under
//! `.fp-admin` so they out-specify the theme's single-class defaults.

pub(super) const RINCH_SKIN_CSS: &str = r#"
/* ── toolbar on-state + the link popover ───────────────────────────── */
.tool.is-on { background: var(--paper-sink); border-color: var(--rule); color: var(--minium-deep); }
.fp-admin .rinch-popover__dropdown {
  background: var(--paper-raise); border: 1px solid var(--rule);
  border-radius: var(--radius); box-shadow: var(--shadow); padding: .9rem;
}
.linkpop { display: flex; flex-direction: column; gap: .6rem; }
.linkpop__error { margin: 0; font-size: .82rem; color: var(--minium-deep); }
.linkpop__actions { display: flex; align-items: center; gap: .4rem; }
.linkpop__spacer { flex: 1; }

/* ── rinch text fields wear `.field > label` + `.input` ────────────── */
.fp-admin .rinch-text-input__label {
  display: block; font-size: .72rem; font-weight: 600; letter-spacing: .1em;
  text-transform: uppercase; color: var(--steel); margin-bottom: .4rem;
}
.fp-admin .rinch-text-input__input {
  width: 100%; padding: .6rem .7rem; background: var(--paper-sink);
  border: 1px solid var(--rule); border-bottom: 2px solid #C6C7C0;
  border-radius: var(--radius); color: var(--ink); font-family: var(--ff-ui);
  font-size: .95rem; height: auto; transition: border-color .15s, background .15s;
}
.fp-admin .rinch-text-input__input::placeholder { color: var(--steel-2); }
.fp-admin .rinch-text-input__input:focus {
  outline: none; background: var(--paper-raise);
  border-color: var(--steel); border-bottom-color: var(--minium);
}
.linkpop__field .rinch-text-input__input { font-family: var(--ff-mono); font-size: .88rem; }
"#;
