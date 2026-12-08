// Mockup behaviour only: the settings panel, the rail, the colour scheme, the save state, the
// permalink's inline edit, the excerpt's count, the block handle's menus and drag, and the
// trash. None of this is ported as-is.

const shell = document.getElementById("shell");
const panel = document.getElementById("panel");
const panelBtn = document.getElementById("panelBtn");
const params = new URLSearchParams(location.search);

function setPanel(open) {
  panel.hidden = !open;
  panelBtn.setAttribute("aria-pressed", String(open));
}
panelBtn.addEventListener("click", () => setPanel(panel.hidden));
document.getElementById("panelClose").addEventListener("click", () => setPanel(false));
setPanel(params.get("panel") !== "closed" && innerWidth > 1100);

const railBtn = document.querySelector("[data-rail]");
function setRail(on) {
  shell.classList.toggle("shell--rail", on);
  railBtn.setAttribute("aria-pressed", String(on));
}
railBtn.addEventListener("click", () => setRail(!shell.classList.contains("shell--rail")));
setRail(params.get("rail") !== "off");

function scheme(s) {
  if (s) document.documentElement.dataset.theme = s; else delete document.documentElement.dataset.theme;
  document.querySelectorAll("[data-scheme]").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.scheme === s)));
}
document.querySelectorAll("[data-scheme]").forEach((b) => b.addEventListener("click", () => scheme(b.dataset.scheme)));
document.getElementById("themeBtn").addEventListener("click", () => {
  const dark = document.documentElement.dataset.theme === "dark"
    || (!document.documentElement.dataset.theme && matchMedia("(prefers-color-scheme: dark)").matches);
  scheme(dark ? "light" : "dark");
});
scheme(params.get("scheme"));

// The title grows with its text, and any edit marks the post unsaved.
const title = document.querySelector(".title");
const fit = () => { title.style.height = "auto"; title.style.height = `${title.scrollHeight}px`; };
title.addEventListener("input", fit);
fit();
document.querySelector(".prose").contentEditable = "true";
// The save state: unsaved as soon as anything changes, saving while the save is out, then
// saved with the time it landed. A new post that was never saved says so.
const state = document.getElementById("savestate");
function setState(kind, text) {
  state.className = `savestate${kind ? ` savestate--${kind}` : ""}`;
  state.textContent = text;
}
const dirty = () => setState("dirty", "Unsaved changes");
document.querySelector(".col").addEventListener("input", dirty);
document.getElementById("panel").addEventListener("input", dirty);
document.getElementById("saveBtn").addEventListener("click", () => {
  setState("saving", "Saving…");
  setTimeout(() => setState("", "Saved just now"), 700);
});
if (params.get("state") === "new") setState("new", "Not saved yet");

// The permalink: the public address, and an inline edit of its last part.
const plink = document.getElementById("permalink");
const slugCode = document.getElementById("permalinkSlug");
const slugInput = document.getElementById("permalinkInput");
const editing = (on) => {
  plink.querySelector(".permalink__link").hidden = on;
  document.getElementById("permalinkEdit").hidden = on;
  plink.querySelector(".permalink__edit").hidden = !on;
  if (on) { slugInput.value = slugCode.textContent; slugInput.focus(); slugInput.select(); }
};
document.getElementById("permalinkEdit").addEventListener("click", () => editing(true));
document.getElementById("permalinkDone").addEventListener("click", () => {
  slugCode.textContent = slugInput.value.trim() || slugCode.textContent;
  editing(false);
  dirty();
});
slugInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter") document.getElementById("permalinkDone").click();
  if (e.key === "Escape") editing(false);
});
if (params.get("permalink") === "edit") editing(true);

// The excerpt's count.
const excerpt = document.getElementById("excerpt");
const count = () => { document.getElementById("excerptCount").textContent = `${excerpt.value.length} / 1000`; };
excerpt.addEventListener("input", count);
count();

// Block handles: + opens what to add below; the grip opens move/delete, or drags.
document.querySelectorAll(".blk__handle").forEach((h) => {
  const [addMenu, blockMenu] = h.querySelectorAll(".blkmenu");
  const toggle = (menu) => {
    const open = menu.hidden;
    document.querySelectorAll(".blkmenu").forEach((m) => { m.hidden = true; });
    menu.hidden = !open;
    if (open) menu.querySelector("button").focus();
  };
  h.querySelector(".blk__add").addEventListener("click", () => toggle(addMenu));
  h.querySelector(".blk__grip").addEventListener("click", () => toggle(blockMenu));
  h.querySelectorAll(".blkmenu button").forEach((b) => b.addEventListener("click", () => { b.closest(".blkmenu").hidden = true; }));
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") document.querySelectorAll(".blkmenu").forEach((m) => { m.hidden = true; });
});
if (params.get("menu") === "block") document.querySelector(".blk.is-active .blk__grip").click();
if (params.get("menu") === "add") document.querySelector(".blk.is-active .blk__add").click();
if (params.get("drag")) {
  document.querySelector(".blk.is-active").classList.add("is-dragging");
  document.getElementById("dropline").hidden = false;
}

// Move to trash: back to the list, which says where it went and offers to undo.
document.getElementById("trashBtn").addEventListener("click", () => {
  location.href = "layout.html?view=posts&trashed=1";
});
