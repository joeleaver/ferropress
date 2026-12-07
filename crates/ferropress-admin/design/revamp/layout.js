// Mockup behaviour only: switch between the sample screens, the colour scheme, the narrow-width
// drawer, and row selection showing the bulk bar. None of this is ported as-is.

const POSTS = [
  ["What WordPress got right", "what-wordpress-got-right", ["Design", "#notes"], "published", "7 Dec 2026", "18:02", 0.02],
  ["Media library design notes", "media-library-design-notes", ["Design"], "draft", "Edited 3 days ago", "", 0.12],
  ["Weekly notes, week 49", "weekly-notes-week-49", ["#notes"], "published", "6 Dec 2026", "08:00", null],
  ["Search as an island", "search-as-an-island", ["Engineering", "#rust"], "published", "4 Dec 2026", "14:30", 0.55],
  ["Scheduling posts across time zones", "scheduling-posts-across-time-zones", ["Engineering"], "scheduled", "10 Dec 2026", "09:00", null],
  ["Draft: comments that do not suck", "draft-comments-that-do-not-suck", ["#design"], "draft", "Edited yesterday", "", null],
  ["A short history of the composing room", "a-short-history-of-the-composing-room", ["Design", "#cms"], "published", "1 Dec 2026", "11:15", 0.33],
  ["Themes you can edit in the browser", "themes-you-can-edit-in-the-browser", ["Releases"], "draft", "Edited 12 min ago", "", 0.75],
  ["The block tree, explained", "the-block-tree-explained", ["Engineering", "#rust"], "published", "27 Nov 2026", "16:40", null],
  ["Shipping v0.4.0", "shipping-v0-4-0", ["Releases"], "published", "25 Nov 2026", "10:00", 0.9],
];

const label = { published: "Published", draft: "Draft", scheduled: "Scheduled", pending: "Pending review" };

function thumb(hue) {
  if (hue === null) return '<span class="t-thumb" aria-hidden="true"></span>';
  const h = Math.round(hue * 360);
  return `<span class="t-thumb" style="background:linear-gradient(135deg,hsl(${h} 55% 62%),hsl(${h + 30} 45% 38%))" aria-hidden="true"></span>`;
}

document.getElementById("rows").innerHTML = POSTS.map(([title, slug, terms, status, date, time, hue]) => `
  <tr>
    <td class="check"><input type="checkbox" aria-label="Select ${title}"></td>
    <td class="col-thumb">${thumb(hue)}</td>
    <td><a class="t-title" href="#">${title}</a><span class="t-slug">/${slug}</span></td>
    <td class="col-author t-meta">joe</td>
    <td class="col-terms"><div class="t-terms">${terms.map((t) => `<span class="term">${t}</span>`).join("")}</div></td>
    <td><span class="pill pill--${status}">${label[status]}</span></td>
    <td class="t-date col-date">${date}${time ? `<small>${time}</small>` : ""}</td>
    <td class="col-actions"><div class="t-row-actions"><button class="btn btn--quiet" type="button">View</button><button class="btn btn--quiet" type="button">Duplicate</button></div></td>
  </tr>`).join("");

// Screens: the switcher and the sidebar both pick the view; the sidebar shows the tab.
function show(view) {
  document.querySelectorAll("[data-view]").forEach((s) => { s.hidden = s.dataset.view !== view; });
  document.querySelectorAll(".nav a[data-go]").forEach((a) => {
    if (a.dataset.go === view) a.setAttribute("aria-current", "page");
    else a.removeAttribute("aria-current");
  });
  document.querySelectorAll("[data-sub]").forEach((u) => { u.hidden = u.dataset.sub !== view; });
  document.querySelectorAll("[data-show]").forEach((b) => b.setAttribute("aria-pressed", String(b.dataset.show === view)));
  document.getElementById("shell").classList.remove("is-open");
}
document.querySelectorAll("[data-show]").forEach((b) => b.addEventListener("click", () => show(b.dataset.show)));
document.querySelectorAll(".nav a[data-go]").forEach((a) => a.addEventListener("click", (e) => { e.preventDefault(); show(a.dataset.go); }));
show(new URLSearchParams(location.search).get("view") || "home");

// Scheme: light, dark, or follow the system (no attribute).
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
scheme(new URLSearchParams(location.search).get("scheme"));

// Narrow widths: the menu button opens the sidebar drawer.
document.querySelectorAll(".menu-toggle").forEach((b) => b.addEventListener("click", () => document.getElementById("shell").classList.toggle("is-open")));

// Row selection shows the bulk bar.
const rows = document.getElementById("rows");
const bulk = document.getElementById("bulk");
rows.addEventListener("change", () => {
  const picked = [...rows.querySelectorAll("input:checked")];
  rows.querySelectorAll("tr").forEach((tr) => tr.classList.toggle("is-selected", tr.querySelector("input").checked));
  bulk.hidden = picked.length === 0;
  document.getElementById("bulkCount").textContent = `${picked.length} selected`;
});
