//! The admin's look for the rinch components it uses (popovers and the form
//! fields). Two layers:
//!
//! 1. rinch's theme variables, re-pointed at the admin's own tokens under
//!    `.fp-admin`, so every component part that reads them (borders, text, focus
//!    rings, the primary colour) speaks the admin palette.
//! 2. Per-part rules where the admin's design differs from rinch's defaults in
//!    shape, not just colour: the sentence-case field labels, the sunk field with its
//!    heavier bottom rule, the compact mono `Select`, the composing-stick switch.
//!
//! Component `class:` props are additive and land on the component's root, so these
//! rules reach the parts inside through rinch's own BEM class names, under
//! `.fp-admin` so they out-specify the theme's single-class defaults.

pub(super) const RINCH_SKIN_CSS: &str = r#"
/* ── rinch theme variables → admin tokens ──────────────────────────── */
.fp-admin {
  --rinch-color-text: var(--ink);
  --rinch-color-dimmed: var(--steel);
  --rinch-color-placeholder: var(--steel-2);
  --rinch-color-border: var(--rule);
  --rinch-color-body: var(--paper-sink);
  --rinch-color-surface: var(--paper-raise);
  --rinch-color-default: var(--paper-sink);
  --rinch-color-filled: var(--paper-sink);
  --rinch-color-option-hover: var(--paper-sink);
  --rinch-color-option-selected: var(--paper-sink);
  --rinch-color-focus-ring: var(--focus-ring);
  --rinch-primary-color: var(--minium);
  --rinch-primary-color-contrast: var(--on-accent);
  --rinch-radius-default: var(--radius);
  --rinch-font-family: var(--ff-ui);
}

/* ── toolbar on-state + the popover forms ───────────────────────────── */
.tool.is-on { background: var(--paper-sink); border-color: var(--rule); color: var(--minium-deep); }
.fp-admin .rinch-popover__dropdown {
  background: var(--paper-raise); border: 1px solid var(--rule);
  border-radius: var(--radius); box-shadow: var(--shadow); padding: .9rem;
}
.popform { display: flex; flex-direction: column; gap: .6rem; }
.popform__heading { margin: 0; font-family: var(--ff-mono); font-size: .8rem; color: var(--steel); overflow-wrap: anywhere; }
.popform__check { display: inline-flex; align-items: center; gap: .35rem; align-self: flex-start; font-size: .86rem; color: var(--ink-2); cursor: pointer; }
.popform__check input { accent-color: var(--minium); margin: 0; }
.popform__error { margin: 0; font-size: .82rem; color: var(--minium-deep); }
.popform__actions { display: flex; align-items: center; gap: .4rem; }
.popform__spacer { flex: 1; }
/* The text-colour menu, inside a Popover (design/revamp/color.html). */
.colormenu { display: flex; flex-direction: column; }
.colormenu button { display: flex; align-items: center; gap: .55rem; padding: .38rem .5rem; border: 0; background: none; border-radius: var(--radius); font: .86rem var(--ff-ui); color: var(--ink-2); text-align: left; cursor: pointer; }
.colormenu button:hover, .colormenu button:focus-visible { background: var(--paper-hover); color: var(--ink); outline: none; }
.colormenu button[aria-checked="true"] { color: var(--ink); font-weight: 600; }
.colormenu button[aria-checked="true"]::after { content: "\2713"; margin-left: auto; color: var(--minium); }
.colormenu button[data-missing="true"] { color: var(--minium-deep); }
.colormenu__chip { flex: none; width: 1rem; height: 1rem; border-radius: 3px; box-shadow: inset 0 0 0 1px rgb(0 0 0 / .18); }
.colormenu__chip--none { background: linear-gradient(135deg, transparent 45%, var(--steel-2) 45% 55%, transparent 55%), var(--paper); }
.colormenu__note { margin: .3rem 0 0; padding: .3rem .5rem 0; border-top: 1px solid var(--rule); font-size: .76rem; color: var(--steel); }

/* ── field labels wear `.field > label` ─────────────────────────────── */
.fp-admin :is(.rinch-text-input__label, .rinch-password-input__label, .rinch-textarea__label,
              .rinch-number-input__label, .rinch-select__label) {
  display: block; font-size: .86rem; font-weight: 500; color: var(--ink-2); margin-bottom: .2rem;
}

/* ── text fields wear `.input` ─────────────────────────────────────── */
.fp-admin :is(.rinch-text-input__input, .rinch-textarea__input, .rinch-number-input__input),
.fp-admin .rinch-password-input__wrapper {
  width: 100%; padding: .6rem .7rem; background: var(--paper-sink);
  border: 1px solid var(--rule); border-bottom: 2px solid var(--rule-strong);
  border-radius: var(--radius); color: var(--ink); font-family: var(--ff-ui);
  font-size: .95rem; height: auto; min-height: 0; transition: border-color .15s, background .15s;
}
.fp-admin :is(.rinch-text-input__input, .rinch-textarea__input, .rinch-number-input__input,
              .rinch-password-input__input)::placeholder { color: var(--steel-2); }
.fp-admin :is(.rinch-text-input__input, .rinch-textarea__input, .rinch-number-input__input):focus,
.fp-admin .rinch-password-input__wrapper:focus-within {
  outline: none; background: var(--paper-raise);
  border-color: var(--steel); border-bottom-color: var(--minium);
}
.fp-admin .rinch-textarea__input { line-height: 1.45; }
/* The password field's box is its wrapper (the input + show/hide toggle). */
.fp-admin .rinch-password-input__wrapper { display: flex; padding: 0 0 0 .7rem; min-width: 0; }
.fp-admin .rinch-password-input__input {
  padding: .6rem 0; height: auto; font-size: .95rem; color: var(--ink); background: transparent;
}
.fp-admin .rinch-password-input__toggle { color: var(--steel); }
.field__mono :is(.rinch-text-input__input, .rinch-textarea__input),
.popform__url .rinch-text-input__input { font-family: var(--ff-mono); font-size: .88rem; }

/* ── NumberInput: a short right-set mono figure (was `.input--number`) ─ */
.fp-admin .rinch-number-input__wrapper { min-width: 0; align-items: baseline; gap: .5rem; }
.fp-admin .rinch-number-input__input { width: 5.5rem; flex: none; text-align: right; font-family: var(--ff-mono); }
.fp-admin .rinch-number-input__suffix {
  border: 0; background: none; padding: 0; font-family: var(--ff-mono);
  font-size: .82rem; letter-spacing: .06em; color: var(--steel);
}

/* ── Select: the compact mono picker (was `.select`) ──────────────── */
.fp-admin .rinch-select__input {
  height: auto; padding: .35rem .5rem .35rem .6rem; font-family: var(--ff-mono); font-size: .82rem;
  background: var(--paper-sink); border: 1px solid var(--rule); border-radius: var(--radius); color: var(--ink);
}
.fp-admin .rinch-select__input:hover { border-color: var(--steel-2); }
.fp-admin .rinch-select__input:focus { outline: none; border-color: var(--minium); }
.fp-admin .rinch-select__chevron { width: 14px; height: 14px; color: var(--steel); }
.fp-admin .rinch-select__dropdown {
  background: var(--paper-raise); border: 1px solid var(--rule); box-shadow: var(--shadow); max-height: 16rem;
}
.fp-admin .rinch-select__option { font-family: var(--ff-mono); font-size: .82rem; color: var(--ink); border-radius: 2px; }
.fp-admin .rinch-select__option--selected { color: var(--minium-deep); }

/* ── the meta strip: label and control on one line (`.metaitem`) ───── */
.editor__metagroup { display: contents; }
.metaitem :is(.rinch-text-input, .rinch-select, .rinch-number-input) {
  flex-direction: row; align-items: center; gap: .55rem;
}
.metaitem :is(.rinch-text-input__label, .rinch-select__label, .rinch-number-input__label) {
  font-size: .7rem; margin: 0; white-space: nowrap;
}
.metaitem .rinch-text-input__input { flex: 1; min-width: 0; }
/* A meta field the last failed save named (see `app/editor_fields.rs`): its
   label and control in minium, like the banner that explains it. */
.metaitem--invalid > label,
.metaitem--invalid :is(.rinch-select__label, .rinch-number-input__label) { color: var(--minium-deep); }
.fp-admin .metaitem--invalid :is(.rinch-select__input, .btn) {
  border-color: var(--minium); box-shadow: 0 0 0 1px var(--minium);
}

/* ── set lines: the left column shows the label, the control keeps its
      own for assistive tech (visually hidden, like `.sr-only`) ──────── */
.setrow__control :is(.rinch-text-input__label, .rinch-textarea__label, .rinch-number-input__label,
                     .rinch-select__label, .rinch-radio-group__label) {
  position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px;
  overflow: hidden; clip: rect(0, 0, 0, 0); white-space: nowrap; border: 0;
}
.setrow__control :is(.rinch-text-input, .rinch-textarea, .rinch-select) { max-width: 28rem; }

/* ── Switch: the composing-stick lever (was `.switch`) ──────────────── */
.fp-admin .rinch-switch { gap: .7rem; }
.fp-admin .rinch-switch__input { width: 42px; height: 23px; }
.fp-admin .rinch-switch__track {
  width: 42px; height: 23px; background: var(--paper-sink);
  border: 1px solid var(--rule-strong); border-radius: 999px; transition: background .15s, border-color .15s;
}
.fp-admin .rinch-switch--checked .rinch-switch__track { background: var(--minium); border-color: var(--minium-deep); }
.fp-admin .rinch-switch__thumb {
  top: 2px; left: 2px; width: 17px; height: 17px; background: var(--knob);
  box-shadow: 0 1px 2px rgba(23,25,28,.35); transition: transform .18s cubic-bezier(.3,.7,.3,1);
}
.fp-admin .rinch-switch--checked .rinch-switch__thumb { transform: translateX(19px); }
.fp-admin .rinch-switch__input:focus + .rinch-switch__track { box-shadow: none; }
.fp-admin .rinch-switch__input:focus-visible + .rinch-switch__track { outline: 2px solid var(--minium); outline-offset: 2px; }
.fp-admin .rinch-switch__label { font-size: .92rem; color: var(--ink-2); white-space: normal; }
/* A switch with no text of its own (`switch--bare`): the field's label names it
   for assistive tech, visually hidden since the row already shows it. */
.fp-admin .switch--bare .rinch-switch__label {
  position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px;
  overflow: hidden; clip: rect(0, 0, 0, 0); white-space: nowrap; border: 0;
}

/* ── Checkbox + Radio: small, minium when on ───────────────────────── */
.fp-admin .rinch-checkbox__input { width: 1rem; height: 1rem; }
.fp-admin .rinch-checkbox__box {
  width: 1rem; height: 1rem; border: 1px solid var(--rule-strong); border-radius: 2px; background: var(--paper-raise);
}
.fp-admin .rinch-checkbox--checked .rinch-checkbox__box { background: var(--minium); border-color: var(--minium-deep); }
.fp-admin .rinch-checkbox__input:focus + .rinch-checkbox__box { box-shadow: none; }
.fp-admin .rinch-radio-group__radios { gap: .55rem; }
.fp-admin .rinch-radio { align-items: center; gap: .6rem; }
.fp-admin .rinch-radio__input { width: 1rem; height: 1rem; }
.fp-admin .rinch-radio__indicator {
  width: 1rem; height: 1rem; border: 1px solid var(--rule-strong); background: var(--paper-raise);
}
.fp-admin .rinch-radio--checked .rinch-radio__indicator { background: var(--minium); border-color: var(--minium-deep); }
.fp-admin .rinch-radio__dot { width: .4rem; height: .4rem; background: var(--knob); }
.fp-admin .rinch-radio__input:focus + .rinch-radio__indicator { box-shadow: none; }
.fp-admin .rinch-radio__input:focus-visible + .rinch-radio__indicator { outline: 2px solid var(--minium); outline-offset: 2px; }
.fp-admin .rinch-radio__label { font-size: .95rem; color: var(--ink-2); white-space: normal; }
"#;
