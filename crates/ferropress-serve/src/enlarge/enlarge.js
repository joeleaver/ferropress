// Ferropress enlarge on click, served at /_fp/enlarge.js (docs/themes.md, "Enlarge on click").
//
// A picture whose image or gallery block enlarges on click is baked as a plain link to its own
// full-size file:
//   <a class="fp-enlarge" href="/media/<uuid>" data-fp-enlarge><img …></a>
// Without this script that link simply opens the picture. With it, a click opens the picture
// in an overlay instead: a modal <dialog class="fp-lightbox"> showing it full size with its
// caption, and, for the pictures of one gallery, previous and next. It closes on Escape, a
// click outside the picture, or its close button, and gives focus back to the link that
// opened it. Focus stays inside it while it is open (a modal dialog makes the page behind it
// inert, and Tab wraps between its controls), and screen readers hear it as a dialog named by
// the picture, then which picture of how many when a gallery steps on.
//
// It brings a small stylesheet of its own, every rule inside :where() so it weighs nothing:
// any rule of a theme's for the same classes wins. Movement (the fade in) is only for visitors
// who haven't asked for reduced motion. A page loads this script only when it shows such a
// picture; a module script runs once per page however many tags name it.

const LINK = "a.fp-enlarge[data-fp-enlarge][href]";

const STYLE = `
:where(.fp-enlarge) { cursor: zoom-in; }
:where(html.fp-lightbox-open) { overflow: hidden; }
:where(.fp-lightbox) {
  position: fixed; inset: 0; box-sizing: border-box; width: 100%; height: 100%;
  max-width: none; max-height: none; margin: 0; padding: 3.5rem 4.5rem; border: 0;
  background: rgb(12 12 14 / .92); color: #f4f4f4;
}
:where(.fp-lightbox[open]) { display: flex; align-items: center; justify-content: center; }
:where(.fp-lightbox)::backdrop { background: transparent; }
:where(.fp-lightbox__figure) {
  display: flex; flex-direction: column; align-items: center; gap: .8rem;
  max-width: 100%; max-height: 100%; margin: 0;
}
:where(.fp-lightbox__img) {
  display: block; max-width: 100%; max-height: calc(100vh - 10rem); width: auto; height: auto;
  object-fit: contain; cursor: default;
}
:where(.fp-lightbox__caption) {
  max-width: 48rem; text-align: center; font-size: .95rem; line-height: 1.5;
}
:where(.fp-lightbox__caption a) { color: inherit; }
:where(.fp-lightbox__count) {
  position: absolute; top: 1.1rem; left: 1.25rem; margin: 0; font-size: .85rem;
  font-variant-numeric: tabular-nums; opacity: .8;
}
:where(.fp-lightbox__close, .fp-lightbox__prev, .fp-lightbox__next) {
  position: absolute; display: grid; place-items: center; width: 2.75rem; height: 2.75rem;
  padding: 0; border: 0; border-radius: 50%; background: rgb(255 255 255 / .12);
  color: inherit; font: 400 1.6rem/1 system-ui, sans-serif; cursor: pointer;
}
:where(.fp-lightbox__close:hover, .fp-lightbox__prev:hover, .fp-lightbox__next:hover) {
  background: rgb(255 255 255 / .24);
}
:where(.fp-lightbox__close:focus-visible, .fp-lightbox__prev:focus-visible,
  .fp-lightbox__next:focus-visible) { outline: 2px solid currentColor; outline-offset: 3px; }
:where(.fp-lightbox__close) { top: .75rem; right: .75rem; }
:where(.fp-lightbox__prev) { left: .75rem; top: calc(50% - 1.375rem); }
:where(.fp-lightbox__next) { right: .75rem; top: calc(50% - 1.375rem); }
:where(.fp-lightbox [hidden]) { display: none; }
:where(.fp-lightbox__alt) {
  position: absolute; width: 1px; height: 1px; overflow: hidden;
  clip-path: inset(50%); white-space: nowrap;
}
@media (max-width: 40rem) {
  :where(.fp-lightbox) { padding: 3.5rem .75rem 4.5rem; }
  :where(.fp-lightbox__prev, .fp-lightbox__next) { top: auto; bottom: .75rem; }
}
@media (prefers-reduced-motion: no-preference) {
  :where(.fp-lightbox[open]) { animation: fp-lightbox-in .18s ease-out; }
  @keyframes fp-lightbox-in { from { opacity: 0; } to { opacity: 1; } }
}
`;

// The overlay, built on first use: { dialog, img, caption, count, prev, next, close }.
let ui = null;
// The links the overlay steps through (one gallery's, or the one picture), and which is shown.
let group = [];
let at = 0;
// The link that opened the overlay, which gets focus back when it closes.
let opener = null;

function el(tag, className, attrs = {}) {
  const node = document.createElement(tag);
  node.className = className;
  for (const [name, value] of Object.entries(attrs)) node.setAttribute(name, value);
  return node;
}

function build() {
  const style = document.createElement("style");
  style.setAttribute("data-fp-enlarge", "");
  style.textContent = STYLE;
  // First in <head>, so a theme stylesheet after it also wins on the cascade's order.
  document.head.prepend(style);

  const dialog = el("dialog", "fp-lightbox", { "aria-modal": "true" });
  const figure = el("figure", "fp-lightbox__figure");
  const img = el("img", "fp-lightbox__img", { alt: "" });
  const caption = el("figcaption", "fp-lightbox__caption", { id: "fp-lightbox-caption" });
  const count = el("p", "fp-lightbox__count", { "aria-live": "polite" });
  const prev = el("button", "fp-lightbox__prev", { type: "button", "aria-label": "Previous image" });
  const next = el("button", "fp-lightbox__next", { type: "button", "aria-label": "Next image" });
  const close = el("button", "fp-lightbox__close", { type: "button", "aria-label": "Close" });
  prev.textContent = "\u2039";
  next.textContent = "\u203a";
  close.textContent = "\u00d7";
  figure.append(img, caption);
  // The close button comes first, so it is where focus starts and Tab begins.
  dialog.append(close, count, figure, prev, next);
  document.body.append(dialog);

  close.addEventListener("click", () => dialog.close());
  prev.addEventListener("click", () => step(-1));
  next.addEventListener("click", () => step(1));
  // A click on the overlay itself, or around the picture, is outside it.
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog || event.target === figure) dialog.close();
  });
  dialog.addEventListener("keydown", onKey);
  dialog.addEventListener("close", onClose);
  ui = { dialog, img, caption, count, prev, next, close };
  return ui;
}

function onKey(event) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
  if (event.key === "ArrowLeft" && group.length > 1) {
    event.preventDefault();
    step(-1);
  } else if (event.key === "ArrowRight" && group.length > 1) {
    event.preventDefault();
    step(1);
  } else if (event.key === "Tab") {
    trapTab(event);
  }
  // Escape is the dialog's own: it fires `cancel`, then `close`.
}

// Tab and Shift+Tab wrap between the overlay's own controls (its buttons, and any link in the
// caption), never out to the browser's.
function trapTab(event) {
  const stops = [...ui.dialog.querySelectorAll("button, a[href]")].filter(
    (node) => !node.hidden && !node.disabled && node.getClientRects().length > 0,
  );
  if (stops.length === 0) return;
  const first = stops[0];
  const last = stops[stops.length - 1];
  const here = document.activeElement;
  if (event.shiftKey && (here === first || !ui.dialog.contains(here))) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && (here === last || !ui.dialog.contains(here))) {
    event.preventDefault();
    first.focus();
  }
}

function onClose() {
  document.documentElement.classList.remove("fp-lightbox-open");
  ui.img.removeAttribute("src");
  ui.img.removeAttribute("srcset");
  ui.caption.replaceChildren();
  const back = opener;
  opener = null;
  group = [];
  if (back && back.isConnected) back.focus();
}

// The links of the gallery `link` is in (in page order), or `link` alone.
function groupOf(link) {
  const gallery = link.closest(".fp-gallery");
  return gallery ? [...gallery.querySelectorAll(LINK)] : [link];
}

function show(index) {
  at = (index + group.length) % group.length;
  const link = group[at];
  const thumb = link.querySelector("img");
  const alt = thumb ? thumb.getAttribute("alt") || "" : "";
  ui.img.removeAttribute("srcset");
  ui.img.alt = alt;
  // The full-size file the link names; its variants too, when the page lists them, so the
  // browser fetches no more than the screen shows.
  if (thumb && thumb.srcset) {
    ui.img.sizes = "100vw";
    ui.img.srcset = thumb.srcset;
  }
  ui.img.src = link.href;

  const figcaption = link.closest("figure")?.querySelector(":scope > figcaption");
  ui.caption.replaceChildren(...(figcaption ? [...figcaption.childNodes].map(copy) : []));
  const captioned = ui.caption.textContent.trim() !== "";
  ui.caption.hidden = !captioned;

  // Named by the picture's alt text (or plainly, for a picture without one), described by
  // its caption.
  ui.dialog.setAttribute("aria-label", alt.trim() || "Enlarged image");
  if (captioned) ui.dialog.setAttribute("aria-describedby", ui.caption.id);
  else ui.dialog.removeAttribute("aria-describedby");

  // Previous and next are in the overlay only while there is a picture to step to, so no
  // theme rule can show (or Tab reach) them for a picture alone.
  const many = group.length > 1;
  if (many) ui.dialog.append(ui.prev, ui.next);
  else {
    ui.prev.remove();
    ui.next.remove();
  }
  ui.count.hidden = !many;
  // Read out on each step: where it is, and what it shows (the dialog's new name isn't
  // announced). The alt text is for screen readers only; the count shows the position.
  const said = alt.trim() ? el("span", "fp-lightbox__alt") : null;
  if (said) said.textContent = `: ${alt.trim()}`;
  ui.count.replaceChildren(...(many ? [`Image ${at + 1} of ${group.length}`, ...(said ? [said] : [])] : []));
}

// A copy of a caption node for the overlay, without ids, so none is on the page twice.
function copy(node) {
  const clone = node.cloneNode(true);
  if (clone.nodeType === Node.ELEMENT_NODE) {
    clone.removeAttribute("id");
    for (const inner of clone.querySelectorAll("[id]")) inner.removeAttribute("id");
  }
  return clone;
}

function step(by) {
  show(at + by);
}

function open(link) {
  if (!ui) build();
  opener = link;
  group = groupOf(link);
  show(Math.max(0, group.indexOf(link)));
  document.documentElement.classList.add("fp-lightbox-open");
  ui.dialog.showModal();
  ui.close.focus();
}

// A browser without modal dialogs keeps the plain link.
if (typeof HTMLDialogElement === "function" && "showModal" in HTMLDialogElement.prototype) {
  for (const link of document.querySelectorAll(LINK)) link.setAttribute("aria-haspopup", "dialog");
  document.addEventListener("click", (event) => {
    // A click that asks for a new tab or window, or a download, keeps the link's own meaning.
    if (event.defaultPrevented || event.button !== 0) return;
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = event.target instanceof Element ? event.target.closest(LINK) : null;
    if (!link || (ui && ui.dialog.contains(link))) return;
    event.preventDefault();
    open(link);
  });
}
