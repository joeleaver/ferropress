// Mockup behaviour only: the settings panel, the rail, the colour scheme, and the save state
// turning to "unsaved" as you type. None of this is ported as-is.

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
const state = document.getElementById("savestate");
document.querySelector(".col").addEventListener("input", () => {
  state.classList.add("savestate--dirty");
  state.textContent = "Unsaved changes";
});
