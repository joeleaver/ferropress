// Ferropress forms enhancer, served at /_fp/forms.js (docs/design/forms.md, 2.6).
//
// Every form a page embeds works without this script: it is a plain HTML form that posts to
// its endpoint and gets a result page back. This script only decorates that server markup:
//   - it fetches each form's time-to-submit ticket when the page loads (2.3);
//   - it submits with fetch, as URLSearchParams (urlencoded: the endpoint refuses multipart),
//     asking for JSON;
//   - it shows the answer in place: errors in each field's error slot (focus moves to the
//     first invalid field), other messages in the form's status line, and on success the
//     message in place of the fields, or the redirect followed.
// It never re-renders the form, so a theme's CSS for the fp-form/fp-field classes applies
// with or without it. A module script runs once per page however many forms include it.
//
// A form's fields shadow the form element's own properties: a field named `children` makes
// `form.children` that field. Field names are lowercase (`[a-z0-9_]`), so only a camelCase
// member of a form is safe to use here (`form.getAttribute`, never `form.dataset`); a test
// in `forms/tests.rs` holds the script to it.

const SELECTOR = "form.fp-form[data-fp-form][action]";
const NETWORK_ERROR = "We couldn't reach the site. Check your connection and try again.";
const SERVER_ERROR = "Something went wrong. Please try again.";
// How long a submission waits for a ticket that hasn't come yet.
const TICKET_WAIT_MS = 3000;

// The ticket per form uuid, fetched once per page load (a promise of the ticket, or null).
const tickets = new Map();
// The forms this script has taken over.
const enhanced = new Set();

function ticketFor(form) {
  const uuid = form.getAttribute("data-fp-form");
  if (!tickets.has(uuid)) {
    const url = `${form.getAttribute("action")}/ticket`;
    const ticket = fetch(url, { credentials: "same-origin", cache: "no-store" })
      .then((r) => (r.ok ? r.json() : null))
      .then((body) => (body && typeof body.ticket === "string" ? body.ticket : null))
      // A missing ticket is only a signal to the server, never a reason not to submit.
      .catch(() => null);
    tickets.set(uuid, ticket);
  }
  return tickets.get(uuid);
}

function status(form) {
  return form.querySelector("[data-fp-form-status]");
}

function setStatus(form, message) {
  const line = status(form);
  if (line) line.textContent = message || "";
}

function clearErrors(form) {
  for (const slot of form.querySelectorAll("[data-fp-field-error]")) {
    slot.textContent = "";
    slot.hidden = true;
  }
  for (const control of form.querySelectorAll("[aria-invalid]")) {
    control.removeAttribute("aria-invalid");
  }
}

// Fill the error slot of each field `errors` names; returns the first invalid control in
// document order, and the messages for names no field on the page shows.
function showErrors(form, errors) {
  const unplaced = [];
  let first = null;
  for (const [name, message] of Object.entries(errors || {})) {
    const field = [...form.querySelectorAll("[data-fp-field]")].find(
      (el) => el.dataset.fpField === name,
    );
    if (!field) {
      unplaced.push(message);
      continue;
    }
    const slot = field.querySelector("[data-fp-field-error]");
    if (slot) {
      slot.textContent = message;
      slot.hidden = false;
    }
    for (const control of field.querySelectorAll("input, select, textarea")) {
      control.setAttribute("aria-invalid", "true");
      if (
        !first ||
        first.compareDocumentPosition(control) & Node.DOCUMENT_POSITION_PRECEDING
      ) {
        first = control;
      }
    }
  }
  return { first, unplaced };
}

// Success without a redirect: the message takes the fields' place, and the focus, since the
// button that had it is gone. Hidden with an inline style, because the `hidden` attribute
// loses to any `display` a theme gives a field or a layout.
function showSent(form, message) {
  for (const child of form.querySelectorAll(":scope > :not([data-fp-form-status])")) {
    child.style.setProperty("display", "none", "important");
  }
  form.classList.add("fp-form--sent");
  setStatus(form, message);
  const line = status(form);
  if (line) {
    line.setAttribute("tabindex", "-1");
    line.focus();
  }
}

// Follow a redirect only within this site: the server only names its own pages.
function sameOrigin(target) {
  try {
    return new URL(target, location.href).origin === location.origin;
  } catch {
    return false;
  }
}

// While a form is busy it can't be sent again.
function setBusy(form, busy) {
  if (busy) form.setAttribute("aria-busy", "true");
  else form.removeAttribute("aria-busy");
  for (const button of form.querySelectorAll("button[type=submit]")) button.disabled = busy;
}

async function submit(form) {
  let leaving = false;
  setBusy(form, true);
  try {
    const data = new URLSearchParams(new FormData(form));
    const ticket = await Promise.race([
      ticketFor(form),
      new Promise((resolve) => setTimeout(resolve, TICKET_WAIT_MS, null)),
    ]);
    if (ticket) data.set("fp_ticket", ticket);
    let response;
    try {
      response = await fetch(form.getAttribute("action"), {
        method: "POST",
        body: data,
        credentials: "same-origin",
        headers: { Accept: "application/json" },
      });
    } catch {
      setStatus(form, NETWORK_ERROR);
      return;
    }
    const type = response.headers.get("content-type") || "";
    const body = type.includes("application/json") ? await response.json().catch(() => null) : null;
    if (!body || typeof body.status !== "string") {
      setStatus(form, SERVER_ERROR);
      return;
    }
    clearErrors(form);
    if (body.status === "sent") {
      if (body.redirect && sameOrigin(body.redirect)) {
        // Still busy until the next page replaces this one: the form has been sent.
        leaving = true;
        location.assign(body.redirect);
        return;
      }
      showSent(form, body.message);
      return;
    }
    if (body.status === "invalid") {
      const { first, unplaced } = showErrors(form, body.errors);
      setStatus(form, [body.message, ...unplaced].filter(Boolean).join(" "));
      if (first) first.focus();
      return;
    }
    setStatus(form, body.message || SERVER_ERROR);
  } finally {
    if (!leaving) setBusy(form, false);
  }
}

function enhance(form) {
  if (enhanced.has(form)) return;
  enhanced.add(form);
  ticketFor(form);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (form.getAttribute("aria-busy") === "true") return;
    submit(form);
  });
}

for (const form of document.querySelectorAll(SELECTOR)) enhance(form);

// Back from where a form redirected to, the browser may show this page as it was left.
window.addEventListener("pageshow", (event) => {
  if (event.persisted) for (const form of enhanced) setBusy(form, false);
});
