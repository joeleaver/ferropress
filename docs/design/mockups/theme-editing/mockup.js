/*
  Mockup scaffolding only (not ported): the striped bar at the top of every page.
  - Pages: links between the screens.
  - Scheme: Auto (follows the OS), Light or Dark. Sets <html data-theme>.
  - State: a page lists its states in <body data-states="key:Label,…">; the first is the default.
    An element with data-state="a b" is shown only in states a and b.
  Both can be set from the URL, for screenshots: history.html?theme=dark&state=revert
*/
(function () {
  "use strict";
  var PAGES = [
    ["index.html", "Index"], ["themes.html", "1 Themes"], ["editor.html", "2 Editor"],
    ["history.html", "3 History"], ["modified.html", "4 Modified"],
    ["conflicts.html", "5 Conflicts"], ["conflicts-merge.html", "5b Proposed merge"], ["export.html", "6 Export"], ["assets.html", "7 Images and fonts"], ["find-replace.html", "Find/replace"], ["fork.html", "8 Fork and lineage"]
  ];
  var params = new URLSearchParams(location.search);
  var here = location.pathname.split("/").pop() || "index.html";
  var states = (document.body.dataset.states || "").split(",").filter(Boolean).map(function (s) {
    var i = s.indexOf(":");
    return { key: s.slice(0, i), label: s.slice(i + 1) };
  });

  function remember(value) {
    try { localStorage.setItem("fp-mock-scheme", value); } catch (e) { /* private window */ }
  }
  function remembered() {
    try { return localStorage.getItem("fp-mock-scheme"); } catch (e) { return null; }
  }

  var bar = document.createElement("div");
  bar.className = "mock";
  var html = '<div class="mock__bar"><span class="mock__label">Mockup · theme editing P1</span>' +
    '<nav class="mock__group" aria-label="Mockup pages">';
  PAGES.forEach(function (p) {
    html += '<a href="' + p[0] + '"' + (p[0] === here ? ' aria-current="page"' : "") + ">" + p[1] + "</a>";
  });
  html += '</nav><span class="mock__spacer"></span>';
  if (states.length) {
    html += '<div class="mock__group" role="group" aria-label="State"><span>State</span>';
    states.forEach(function (s) {
      html += '<button type="button" data-mock-state="' + s.key + '">' + s.label + "</button>";
    });
    html += "</div>";
  }
  html += '<div class="mock__group" role="group" aria-label="Scheme"><span>Scheme</span>' +
    '<button type="button" data-mock-scheme="auto">Auto</button>' +
    '<button type="button" data-mock-scheme="light">Light</button>' +
    '<button type="button" data-mock-scheme="dark">Dark</button></div></div>';
  bar.innerHTML = html;
  document.body.insertBefore(bar, document.body.firstChild);

  function press(attr, value) {
    bar.querySelectorAll("[" + attr + "]").forEach(function (b) {
      b.setAttribute("aria-pressed", String(b.getAttribute(attr) === value));
    });
  }
  function setScheme(value) {
    if (value === "light" || value === "dark") document.documentElement.dataset.theme = value;
    else delete document.documentElement.dataset.theme;
    remember(value);
    press("data-mock-scheme", value);
  }
  function setState(value) {
    document.querySelectorAll("[data-state]").forEach(function (el) {
      el.hidden = el.dataset.state.split(" ").indexOf(value) < 0;
    });
    press("data-mock-state", value);
    var q = new URLSearchParams(location.search);
    q.set("state", value);
    history.replaceState(null, "", "?" + q.toString());
  }

  bar.addEventListener("click", function (e) {
    var b = e.target.closest("button");
    if (!b) return;
    if (b.dataset.mockScheme) setScheme(b.dataset.mockScheme);
    if (b.dataset.mockState) setState(b.dataset.mockState);
  });
  // In-page demo links: <a data-go="state"> moves the mockup to that state.
  document.addEventListener("click", function (e) {
    var a = e.target.closest("[data-go]");
    if (!a) return;
    e.preventDefault();
    setState(a.dataset.go);
    window.scrollTo(0, 0);
  });

  setScheme(params.get("theme") || remembered() || "auto");
  if (states.length) {
    var wanted = params.get("state");
    setState(states.some(function (s) { return s.key === wanted; }) ? wanted : states[0].key);
  }
})();
