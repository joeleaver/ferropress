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

const SELECTOR = "form.fp-form[data-fp-form][action]";
const NETWORK_ERROR = "We couldn't reach the site. Check your connection and try again.";
const SERVER_ERROR = "Something went wrong. Please try again.";

// The ticket per form uuid, fetched once per page load (a promise of the ticket, or null).
const tickets = new Map();

function ticketFor(form) {
  const uuid = form.dataset.fpForm;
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

// Success without a redirect: the message takes the fields' place.
function showSent(form, message) {
  for (const child of [...form.children]) {
    if (!child.matches("[data-fp-form-status]")) child.hidden = true;
  }
  form.classList.add("fp-form--sent");
  setStatus(form, message);
}

// Follow a redirect only within this site: the server only names its own pages.
function sameOrigin(target) {
  try {
    return new URL(target, location.href).origin === location.origin;
  } catch {
    return false;
  }
}

async function submit(form) {
  const button = form.querySelector("button[type=submit], .fp-form__submit");
  form.setAttribute("aria-busy", "true");
  if (button) button.disabled = true;
  try {
    const data = new URLSearchParams(new FormData(form));
    const ticket = await ticketFor(form);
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
    form.removeAttribute("aria-busy");
    if (button) button.disabled = false;
  }
}

function enhance(form) {
  if (form.dataset.fpEnhanced === "1") return;
  form.dataset.fpEnhanced = "1";
  ticketFor(form);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (form.getAttribute("aria-busy") === "true") return;
    submit(form);
  });
}

for (const form of document.querySelectorAll(SELECTOR)) enhance(form);
