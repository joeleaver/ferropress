//! The form screens (`.formpage`: Settings, Appearance, Profile, a user's and a
//! redirect's editor) and the schema-driven form's parts (sections of label-left,
//! control-right rows, with a theme option's provenance line), the MediaPicker
//! control, and the media and link pickers' modal.

pub(super) const FORMS_CSS: &str = r#"
/* ── Form screens (Settings, Appearance, Profile, a user, a redirect) ── */
/* A form reads at a comfortable width, left-aligned in the panel: sections are
   separated by whitespace and a hairline, not boxed (`.formpage`). */
.wrap.formpage { max-width: 48rem; }
.formpage__lede { margin: .1rem 0 1.1rem; font-size: .92rem; color: var(--steel); }

/* A schema section (and each block of a form screen). Outside a form screen it
   keeps its card, until that screen is ported. */
.panel {
  background: var(--paper-raise); border: 1px solid var(--rule);
  border-radius: var(--radius); box-shadow: var(--shadow);
  padding: 1.4rem 1.6rem .4rem; margin-bottom: 1.5rem;
}
.panel__title {
  font-family: var(--ff-display); font-weight: 600; font-size: 1.2rem;
  color: var(--ink); margin: 0 0 .2rem; padding-bottom: .7rem;
  border-bottom: 2px solid var(--ink);
}
.panel__note { margin: .6rem 0 0; font-size: .85rem; color: var(--steel); }
.formpage .panel {
  background: none; border: 0; border-top: 1px solid var(--rule); border-radius: 0;
  box-shadow: none; padding: 1.4rem 0 .6rem; margin: 0;
}
/* The untitled block that opens a form (a user's name, email and role). */
.formpage .panel--lead { border-top: 0; padding-top: .2rem; }
.formpage .panel__title { font-size: 1.15rem; border-bottom: 0; padding-bottom: 0; margin: 0 0 .35rem; }
.formpage .panel__note { margin: .2rem 0 .6rem; max-width: 40rem; line-height: 1.45; }
/* A section's own action (Save name, Set password, Delete…). */
.formpage .panel__actions { display: flex; align-items: center; gap: .6rem; margin: .5rem 0 .4rem; }
.formpage .panel__actions .btn { width: auto; }

/* One field = a set line: label left, control (and its help) right. */
.setrow {
  display: grid; grid-template-columns: 11rem minmax(0, 1fr); gap: .3rem 1.5rem;
  align-items: start; padding: .7rem 0;
}
.setrow.is-hidden { display: none; }
.setrow__label { font-size: .9rem; font-weight: 500; color: var(--ink-2); padding-top: .55rem; }
.setrow__control { min-width: 0; }
/* The set line's left column names the field, so the control's own label is for
   assistive tech only (`rinch_skin` hides the others the same way). */
.fp-admin .setrow__control .rinch-password-input__label {
  position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px;
  overflow: hidden; clip: rect(0, 0, 0, 0); white-space: nowrap; border: 0;
}
.setrow__control .rinch-password-input { max-width: 28rem; }
/* rinch puts a password field's help above its input; a form screen reads help
   under the control, as every other field has it. */
.formpage .rinch-password-input__description { order: 2; }
.formpage .rinch-password-input__error { order: 3; }
.setrow__help {
  grid-column: 2; margin: .1rem 0 0; font-size: .82rem; line-height: 1.45;
  color: var(--steel); max-width: 34rem;
}
.setrow__value { margin: 0; padding-top: .55rem; font-family: var(--ff-mono); font-size: .88rem; color: var(--ink); }
/* A theme option's provenance line (design/appearance-reset-mockup.html): the theme's
   default or the owner's saved value, an unsaved edit in ochre, and Reset. */
.setstate {
  grid-column: 2; display: flex; flex-wrap: wrap; align-items: baseline; gap: .1rem .8rem;
  margin: .1rem 0 0; font-size: .8rem; line-height: 1.4; color: var(--steel);
}
.setstate:focus { outline: none; }
.setstate:focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; border-radius: 2px; }
.setstate__mark {
  display: inline-block; width: .5rem; height: .5rem; border-radius: 50%;
  border: 1.5px solid var(--steel-2); margin-right: .35rem;
}
.setstate--saved { color: var(--ink-2); }
.setstate--saved .setstate__mark { background: var(--ink-2); border-color: var(--ink-2); }
.setstate__edit { color: var(--ochre); font-weight: 600; }
.setstate__default b { font-weight: 600; color: var(--ink-2); }
.setstate__reset {
  background: none; border: 0; padding: .1rem 0; font: inherit; font-weight: 600;
  color: var(--minium-deep); text-decoration: underline; text-underline-offset: .18em;
  text-decoration-thickness: 1px; cursor: pointer;
}
.setstate__reset:hover { color: var(--minium); }
.setstate__reset:focus-visible { outline: 2px solid var(--minium); outline-offset: 2px; border-radius: 2px; }
.setstate__reset:disabled { color: var(--steel-2); cursor: default; text-decoration: none; }
/* Why a site-settings Save was refused, under the field the server named. */
.seterr {
  grid-column: 2; margin: .15rem 0 0; padding-left: .6rem; max-width: 34rem;
  border-left: 2px solid var(--minium); font-size: .82rem; line-height: 1.45;
  color: var(--minium-deep); font-weight: 600;
}

/* MediaPicker widget — a proof thumbnail + Choose/Replace/Remove (mirrors the
   editor's featured control at a larger size). */
.mediapick { display: inline-flex; align-items: center; gap: .9rem; flex-wrap: wrap; }
.mediapick__thumb { width: 72px; height: 72px; object-fit: cover; display: block;
  border: 1px solid var(--rule); border-radius: 2px; background: var(--paper-sink); }
.mediapick__thumb.is-empty { display: grid; place-items: center; border-style: dashed;
  border-color: var(--rule-strong); color: var(--steel-2); font-size: 1.4rem; }
.mediapick__actions { display: inline-flex; align-items: center; gap: .4rem; }

/* Media library modal — a paper plate over an ink scrim, ruled like a forms drawer. */
.media-modal { position: fixed; inset: 0; z-index: 80; display: grid; place-items: center;
  padding: 2rem; background: var(--scrim); }
.media-modal__plate { width: 100%; max-width: 46rem; max-height: 82vh; display: flex;
  flex-direction: column; background: var(--paper-raise); border: 1px solid var(--rule);
  border-radius: var(--radius); box-shadow: var(--shadow-lg); }
.media-modal__head { display: flex; align-items: baseline; justify-content: space-between;
  gap: 1rem; padding: 1.2rem 1.4rem .7rem; border-bottom: 2px solid var(--ink); }
.media-modal__title { font-family: var(--ff-display); font-weight: 600; font-size: 1.3rem;
  color: var(--ink); margin: 0; }
.media-modal__body { padding: 1.2rem 1.4rem; overflow: auto; }
.media-modal__foot { display: flex; align-items: center; justify-content: flex-end;
  gap: .6rem; padding: .9rem 1.4rem; border-top: 1px solid var(--rule); }
.media-modal__state { padding: 2.4rem .25rem; text-align: center; font-family: var(--ff-mono);
  font-size: .8rem; letter-spacing: .08em; text-transform: uppercase; color: var(--steel-2); }

/* the link-candidate picker (reuses .media-modal chrome) */
.tabs { display: inline-flex; gap: .3rem; margin-bottom: .8rem; }
.tab {
  padding: .35rem .8rem; border: 1px solid var(--rule); border-radius: 2px; background: transparent;
  font-family: var(--ff-mono); font-size: .72rem; letter-spacing: .06em; text-transform: uppercase; color: var(--steel);
}
.tab.is-on { background: var(--ink); color: var(--paper); border-color: var(--ink); }
.candidate {
  display: flex; align-items: center; gap: .6rem; width: 100%;
  text-align: left; padding: .5rem .6rem; background: transparent; border: 0; border-bottom: 1px solid var(--rule); color: inherit; font: inherit; cursor: pointer;
}
.candidate:hover { background: var(--paper-sink); }
.candidate.is-selected { background: var(--paper-sink); }
.candidate.is-added { cursor: default; opacity: .55; }
.candidate__check { flex: 0 0 auto; width: 1.15rem; font-size: 1rem; line-height: 1; color: var(--steel); }
.candidate.is-selected .candidate__check { color: var(--minium-deep); }
.candidate.is-added .candidate__check { color: var(--green); }
.candidate__title { flex: 1 1 auto; font-family: var(--ff-display); font-size: 1rem; color: var(--ink); }
.candidate__href { flex: 0 0 auto; font-family: var(--ff-mono); font-size: .72rem; color: var(--steel); }
.truncnote { font-family: var(--ff-mono); font-size: .72rem; color: var(--ochre); padding: .5rem .6rem; }
.pickerfield { margin-bottom: .9rem; }

@media (max-width: 640px) {
  .setrow { grid-template-columns: minmax(0, 1fr); gap: .3rem; }
  .setrow__label, .setrow__value { padding-top: 0; }
  .setrow__help, .setstate, .seterr { grid-column: 1; }
}
"#;
