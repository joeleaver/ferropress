//! The media library's styles: the Media screen (toolbar, proofs, pager, inspector)
//! and the media picker, ported from `design/media-mockup.html`. The picker reuses
//! the `.media-modal` chrome in the main sheet and adds its tabs and footer here.
//!
//! The one new device is the crop marks: the selected proof (`aria-pressed="true"`)
//! gets minium L-shaped ticks just outside its corners, the way a proof is marked up
//! for the press.

pub(super) const MEDIA_CSS: &str = r#"
/* ── the Media screen ─────────────────────────────────────────────── */
.library__tools { display: flex; gap: .75rem; align-items: center; padding: 1rem 0; }
.library__tools--flush { padding-top: 0; }
.library__search { max-width: 20rem; }
.library__upload { width: auto; margin-left: auto; }
.library { display: grid; grid-template-columns: minmax(0, 1fr) 21rem; gap: 1.5rem; align-items: start; }
.library--closed { grid-template-columns: minmax(0, 1fr); }

.proofs { display: grid; grid-template-columns: repeat(auto-fill, minmax(9.5rem, 1fr)); gap: 1.1rem;
  margin: 0; padding: 0; list-style: none; }
.proof { position: relative; display: flex; flex-direction: column; gap: .45rem; padding: .55rem; width: 100%;
  background: var(--paper-raise); border: 1px solid var(--rule); border-radius: 2px; text-align: left;
  color: inherit; font: inherit; cursor: pointer; }
.proof:hover { border-color: var(--steel-2); }
.proof__img { width: 100%; aspect-ratio: 1; object-fit: cover; display: block; background: var(--paper-sink); }
.proof__name { font-family: var(--ff-mono); font-size: .72rem; color: var(--steel);
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.proof__noalt { font-size: .72rem; color: var(--ochre); }
/* Crop marks: four L-shaped corner ticks drawn just outside the selected proof. */
.proof[aria-pressed="true"] { border-color: var(--ink); }
.proof[aria-pressed="true"]::before, .proof[aria-pressed="true"]::after {
  content: ""; position: absolute; inset: -9px; pointer-events: none; background-repeat: no-repeat; }
.proof[aria-pressed="true"]::before {
  background:
    linear-gradient(var(--minium), var(--minium)) top left / 12px 2px no-repeat,
    linear-gradient(var(--minium), var(--minium)) top left / 2px 12px no-repeat,
    linear-gradient(var(--minium), var(--minium)) top right / 12px 2px no-repeat,
    linear-gradient(var(--minium), var(--minium)) top right / 2px 12px no-repeat; }
.proof[aria-pressed="true"]::after {
  background:
    linear-gradient(var(--minium), var(--minium)) bottom left / 12px 2px no-repeat,
    linear-gradient(var(--minium), var(--minium)) bottom left / 2px 12px no-repeat,
    linear-gradient(var(--minium), var(--minium)) bottom right / 12px 2px no-repeat,
    linear-gradient(var(--minium), var(--minium)) bottom right / 2px 12px no-repeat; }

.pager { display: flex; align-items: center; justify-content: center; gap: 1rem; padding: 1.5rem 0 0;
  font-family: var(--ff-mono); font-size: .8rem; color: var(--steel); }
.pager .btn { font-family: var(--ff-ui); }
.btn--ghost[disabled], .btn--danger[disabled] { color: var(--steel-2); border-color: var(--rule);
  background: none; cursor: not-allowed; }

.media-empty { padding: 3rem 1rem; margin-bottom: 1rem; text-align: center;
  border: 1px dashed var(--steel-2); border-radius: var(--radius); color: var(--steel); }
.media-empty p { margin: 0; }
.media-empty__title { font-family: var(--ff-display); font-size: 1.25rem; color: var(--ink); margin: 0 0 .35rem !important; }

/* ── the inspector ────────────────────────────────────────────────── */
.inspector { position: sticky; top: 1rem; background: var(--paper-raise); border: 1px solid var(--rule);
  border-radius: var(--radius); box-shadow: 0 1px 0 var(--rule), 0 12px 32px -20px rgba(23,25,28,.4); }
.inspector__state { padding: 2rem 1rem; text-align: center; color: var(--steel); }
.inspector__head { display: flex; align-items: center; justify-content: space-between;
  padding: .7rem .6rem .7rem 1rem; border-bottom: 1px solid var(--rule); }
.inspector__title { font-family: var(--ff-display); font-weight: 600; font-size: 1.05rem; color: var(--ink);
  margin: 0; overflow-wrap: anywhere; }
.inspector__preview { display: block; width: 100%; max-height: 14rem; object-fit: contain;
  background: var(--paper-sink); border-bottom: 1px solid var(--rule); }
.inspector__body { padding: 1rem; display: grid; gap: 1.1rem; }
.facts { display: grid; grid-template-columns: auto 1fr; gap: .3rem .9rem; margin: 0; font-size: .85rem; }
.facts__row { display: contents; }
.facts dt { color: var(--steel); }
.facts dd { margin: 0; color: var(--ink); font-family: var(--ff-mono); font-size: .8rem; overflow-wrap: anywhere; }
.media-label { display: block; font-size: .78rem; font-weight: 600; color: var(--ink-2); margin-bottom: .3rem; }
.media-help { font-size: .78rem; color: var(--steel); margin: .3rem 0 0; }
.inspector textarea.input { resize: vertical; font-family: var(--ff-ui); }
.alt__row { display: flex; align-items: center; gap: .75rem; margin-top: .5rem; }
.alt__status { font-size: .8rem; color: var(--green); }
.uses { margin: 0; padding: 0; list-style: none; font-size: .86rem; }
.uses li { padding: .35rem 0; border-top: 1px solid var(--rule); display: flex; gap: .5rem; align-items: baseline; color: var(--ink); }
.uses li:first-child { border-top: 0; }
.uses__how { color: var(--steel); min-width: 6.5rem; font-size: .8rem; }
.uses__none { color: var(--steel); font-size: .86rem; margin: 0; }
.inspector__foot { padding: .8rem 1rem; border-top: 1px solid var(--rule); }
.inspector__why { font-size: .78rem; color: var(--steel); margin: .45rem 0 0; }

/* ── the picker (on the .media-modal chrome) ──────────────────────── */
.media-modal__plate--picker { max-width: 52rem; max-height: 86vh; }
.picker__head { align-items: flex-end; justify-content: flex-start; gap: 1.5rem; padding-bottom: 0; }
.picker__head .media-modal__title { margin-bottom: .6rem; }
.picker__tabs { display: flex; gap: .25rem; }
.picker__tab { padding: .55rem .9rem; border: 0; border-bottom: 2px solid transparent; background: none;
  color: var(--steel); font: 600 .9rem var(--ff-ui); margin-bottom: -2px; cursor: pointer; }
.picker__tab[aria-selected="true"] { color: var(--ink); border-bottom-color: var(--minium); }
.picker__picked { flex: 1; font-size: .86rem; color: var(--steel); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.drop { display: grid; place-items: center; gap: .6rem; padding: 2.6rem 1rem; text-align: center;
  border: 1.5px dashed var(--steel-2); border-radius: var(--radius); color: var(--steel); }
.drop__file { font-family: var(--ff-mono); font-size: .85rem; color: var(--ink); }
.upload__alt { margin-top: 1rem; }

@media (max-width: 56rem) {
  .library { grid-template-columns: minmax(0, 1fr); }
  .inspector { position: static; }
}
@media (max-width: 36rem) {
  .library__tools { flex-wrap: wrap; }
  .library__search { max-width: none; }
  .library__upload { margin-left: 0; }
  .proofs { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .picker__head { flex-direction: column; align-items: flex-start; gap: 0; }
}
"#;
