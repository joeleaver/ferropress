# Forms: generic form blocks, safe intake, pluggable actions

Status: **design, decided** (2026-12-14; Joe accepted D1–D7 as recommended on 2026-12-15).
Being built slice by slice (section 7). Issue:
joeleaver/ferropress#208.

Owner direction (2026-12-14): forms are **generic**. Core knows nothing about newsletters,
contact forms or any provider. A newsletter sign-up and a contact form are just two things a
site builds from the same parts: field blocks, safe intake, stored submissions, and actions.

This doc decides how those parts fit Ferropress as it is: the typed block tree
(`crates/ferropress-core/src/block/mod.rs`), the layout blocks being built for #205 (branch
`claude/layout-blocks-b16672`: `Layout`, `Cell`, `Spacer`), static-first prerendering, the
rhypedb schema (`crates/ferropress-schema-sdl`), the WASM plugin host and its capabilities
(`crates/ferropress-plugin-host`, `crates/ferropress-core/src/plugin_caps.rs`), MCP parity
(`docs/mcp.md`), the theme contract (`docs/themes.md`) and the importer (`docs/import.md`).

## Summary of decisions

| Question | Decision |
| --- | --- |
| Where a form lives | A **`Form` entity** whose body is an ordinary block tree (prose, layouts, field blocks, a submit button), embedded in posts, pages and widget areas by a **`form_embed`** block or a `form` widget. One form, one identity, one inbox, wherever it shows. *(Decision D1.)* |
| Field blocks | One `form_field` block kind with a typed `control` (text, email, textarea, number, url, tel, date, checkbox, choice, hidden), plus `form_submit`. Field blocks are valid only inside a form's body; anywhere in it, layouts included. |
| Identity | The form's `uuid` (never reused). Each field has a stable machine `name`, unique in the form, independent of its label. |
| Field changes | Every change to the field list makes a new immutable **`FormDefinition`** version. Each submission points at the version it was validated against, so old submissions keep their own labels and types. Nothing stored is rewritten. |
| Intake | `POST /_fp/forms/{uuid}`: a plain HTML form post that works with no JavaScript (303 to a result page, or 422 with the form re-rendered), and the same endpoint answers JSON to a small core enhancer script. |
| Trust | The server validates against the stored definition only. Unknown keys are ignored; hidden values come from the definition, never the client. |
| Abuse | Origin check (CSRF), a fixed 1 MiB body cap that every form is checked to fit at save (so valid input never meets it), per-client rate limits, a per-form honeypot, a time-to-submit ticket when JavaScript ran, and a **challenge** extension point for plugins. Failed checks reject; weak signals mark a submission *suspect*. |
| Results | Rendered through the theme: an optional `form.html` template, a core fallback, and documented `fp-form*` markup classes and `data-fp-*` hooks. The contract checker learns `form.html`. |
| Storage | New types `Form`, `FormDefinition`, `FormSubmission`, `FormDelivery`, `FormUsage`. Submission values are plain JSON keyed by field name, never vectorized, never sent through the change-feed hook bridge. |
| Admin and MCP | A Forms section (forms, inbox, export, delete, find-by-value for erasure requests) and the matching MCP tools, over the same services. |
| Retention | Per form: keep for N days (default 180, *D4*), forever, or until every action has delivered. An hourly sweep deletes the rest, never while a delivery is still retrying. Spam is kept 7 days. IP addresses are not stored. |
| Actions | Storing always happens first (it is the outbox). Then each of the form's actions runs from a durable delivery queue with retries and a log (held for suspect and spam submissions until the owner decides). Actions are set only by Administrators. Core ships a **signed webhook**. Anything provider-specific is a WASM plugin using a new deny-by-default capability, **`form_actions`**. |
| Secrets | A new write-only `secret` control kind for plugin settings, stored encrypted under a key derived from the server secret, readable only by the owning plugin. *(D5.)* |
| Importer | Reports every form it finds (`form_found`). Stretch: maps Jetpack and Contact Form 7 forms, whose definitions are in the export. |
| Newsletter widget | Converted, once, into a `Form` (closed until the owner opens it) shown by a new `form` widget; the `newsletter` kind goes away. *(D3.)* |

---

## 1. Forms in the block model

### 1.1 A `Form` entity, embedded where it shows (D1)

There are two ways to put a form in the block model:

- **Inline:** the form and its fields are blocks in a post or page's own tree.
- **Entity:** a form is its own object (`Form`), whose body is a block tree built from the same
  blocks plus field blocks, and posts, pages and widget areas show it through an embed.

**Recommendation: the entity.** Its body is still content in the normal block and layout system,
as #208 asks; only *where it is stored* differs. The reasons:

1. **Reuse is the common case.** A sign-up form typically appears at the end of every post, in the
   sidebar and in the footer. Those must be one form, with one inbox and one set of actions, not
   N copies that drift. Inline forms would need a "synced block" feature first.
2. **Widget areas can show it.** Widgets are live chrome configured by a `FormSchema`, which has no
   block editor (`ControlKind::BlockEditor` is forward-declared only). A `form` widget that picks a
   form is one `EntityRef`; an inline form has no home there. The Newsletter widget migration
   (section 6) depends on this.
3. **Identity is trivial.** A form is its `uuid`. Inline forms need a separate id on the block, a
   site-wide uniqueness rule (copy and paste would otherwise fork one form into two that share an
   inbox), and a rule for which revision of which page defines the form.
4. **Intake looks up one object.** Validating a post against an inline form means finding the
   published page that holds it and walking its tree, on every submission, and deciding what a
   draft edit means. With an entity the definition is one indexed read.
5. **Form-level settings have a home**: messages, redirect, anti-abuse, retention and actions. On an
   inline block they would be attributes of content any Author can edit, yet actions send personal
   data off the site (section 4.6 limits them to Administrators).

What it costs: a second editor screen, for the form's own body. The post editor softens that: its
**Insert → Form** offers "new form", which creates the `Form` and inserts its embed, and opens the
form's editor.

### 1.2 Block kinds

Three new `BlockKind` variants, in `ferropress-core::block`:

```rust
/// One input of a form. Only inside a Form's body (see 1.4).
FormField {
    /// The machine name: the key the value is posted and stored under.
    /// `[a-z][a-z0-9_]{0,62}`, unique within the form, never starting `fp_`.
    name: String,
    /// The visible label. Required and non-empty (accessibility).
    label: String,
    /// Render the label visually hidden (still read by screen readers).
    #[serde(default, skip_serializing_if = "Not::not")]
    label_hidden: bool,
    /// Help text under the control, plain.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    help: String,
    #[serde(default, skip_serializing_if = "Not::not")]
    required: bool,
    /// The kind of input and its own rules.
    control: FieldControl,
},
/// The form's submit button. Exactly one per form body.
FormSubmit { label: String },
/// Shows a Form in a post, page or (later) any block body.
FormEmbed {
    /// The Form's uuid.
    form: String,
},
```

One `FormField` kind with a typed `control`, rather than a kind per input type, because label,
help, required and name are common to every input: the plaintext walker, the definition
derivation, the editor's side panel and the renderer each handle them once. `FieldControl` is
tagged by `type`:

| `type` | Renders | Own attributes and server rule |
| --- | --- | --- |
| `text` | `<input type="text">` | `placeholder`, `min_len`, `max_len` (default 200, cap 1,000), `autocomplete` (a closed list: `name`, `given-name`, `family-name`, `organization`, …). |
| `email` | `<input type="email">` | `placeholder`. The same address check comments use (`comment_fields::author_email`, moved to a shared module). Max 254. |
| `textarea` | `<textarea>` | `placeholder`, `rows`, `min_len`, `max_len` (default 5,000, cap 20,000). Keeps newlines. |
| `number` | `<input type="number">` | `min`, `max`, `step` (integer or decimal places). Max 40 characters. Parsed as a decimal, stored as a JSON number. |
| `url` | `<input type="url">` | `http`/`https` only (`is_safe_href`). Max 2,000. |
| `tel` | `<input type="tel">` | Free text of digits, spaces and `+()-.`, max 40. No country rules. |
| `date` | `<input type="date">` | `min`, `max` (ISO dates). Stored `YYYY-MM-DD`. |
| `checkbox` | one `<input type="checkbox">` | A yes/no. `required` means it must be ticked (consent). Stored `true`/`false`. |
| `choice` | `<select>`, radios, or checkboxes | `options: [{value, label}]` (values stable, `[A-Za-z0-9_-]{1,64}`, unique; at most 100), `display: select\|radios\|checkboxes`, `multiple` (for `select` and `checkboxes`), `min_choices`, `max_choices`. The value must be one of `options`. Stored as a string, or an array when multiple. |
| `hidden` | nothing | `value`: fixed by the author. Not rendered; the server stamps the stored value on every submission whatever is posted. For values an action needs that the visitor shouldn't choose ("list": "main"). Where on the site a submission came from is recorded anyway (`source_path`, 2.1). |

Deliberately not in v1:

- **File uploads** (D2). They need their own design: where untrusted files go (not the media
  library), size and type limits, malware handling, retention of blobs, and how actions get them.
  `multipart/form-data` is refused with 415 until then.
- **Free regular expressions** (`pattern`). The browser's `pattern` is JavaScript regex syntax and
  the server's would be Rust `regex` syntax: the same string can mean different things in each,
  which is a validation bug waiting to happen. The closed `control` types cover the WordPress forms
  in the migrations seen so far; a `pattern` can be added later with a dialect check.
- **Conditional fields** (show B when A is ticked). Needs client logic and a server rule that
  mirrors it. Later.
- **Multi-step forms, payments, calculations.** Not core.

### 1.3 Forms inside layouts (#205)

A form's body is an ordinary block tree, so the #205 layout blocks work unchanged: first and last
name side by side are a `Layout` with two `Cell`s, each holding a `form_field`. Headings,
paragraphs, images and spacers sit between fields as prose. The renderer wraps the whole body in
one `<form>` and renders layouts inside it exactly as elsewhere.

And a form embed is an ordinary block, so it can sit in a layout cell of a post or page (the
classic "text on the left, sign-up on the right").

### 1.4 Validation rules (core, on save)

The layout branch's validator walks with a `Within` context (it counts `layouts` for
`LAYOUT_DEPTH_MAX`), starting from `Within::default()` in `BlockTree::validate`. Forms add one
flag to it, `in_form`, and a second entry point, `validate_form_body`, which starts the walk with
`in_form` set and then makes one pass over the whole tree for the per-form rules (one submit
button, unique names, the field and option counts, and the size budget), which a per-block flag
can't check:

- `form_field` and `form_submit` are refused unless `in_form` (so a post body can never hold a
  bare field that posts nowhere).
- `form_embed` is refused inside a form body (no nested forms; HTML forbids them too).
- A form body has exactly one `form_submit`, at least one field that is not `hidden`, at most 100
  fields, at most 1,000 `choice` options in all, and unique field `name`s.
- **Size budget.** The form's worst-case body, every field filled to its limit, fits in
  `FORM_BODY_MAX` (1 MiB, 2.2). The worst case is computed by one function,
  `form_body_worst_case`, that intake's tests share: for each field, its `name` plus `=` and `&`,
  plus its value at most: 12 bytes per character of its maximum length for every typed control
  (`text`, `textarea`, `email`, `url`, `tel`, `number`, `date`; a 4-byte UTF-8 character
  percent-encodes to 12 bytes, and a newline, posted as `%0D%0A`, to 6), 64 bytes for a single
  `choice`, one `name=value&` per option for a multiple `choice`, 2 for a `checkbox`, nothing for
  `hidden` (not rendered). Plus `FORM_RESERVED_MAX` (32 KiB) for the `fp_*` and challenge keys
  (2.1). That leaves 1,015,808 bytes for fields: about 84,600 characters of text, so four
  20,000-character textareas fit (240,009 bytes each with the name `message`) and five don't.
  Without this rule the largest form the per-field caps allow (100 textareas at 20,000) would be
  24 MB. The error names the total, the limit and the biggest fields, for example: *"Filled to
  their maximum lengths, this form's body comes to 1,232,813 bytes (fields 1,200,045, reserved
  keys 32,768); the limit is 1,048,576. Largest: message (textarea, 20,000 characters, 240,009
  bytes), details (…). Lower a maximum length or remove a field."* The option count's error names
  the count and the limit the same way.
- Every `form_field` has a non-empty label, attributes within the caps above, and options valid for
  its control.
- `form_embed.form` must name an existing, non-deleted form (checked by the save service, like a
  media reference; see the usage index in 3.1).

**Every write of a form body goes through `validate_form_body`**, in the form service, so no path
skips it: the admin form editor's Save, MCP `create_form`, `update_form` and `duplicate_form`
(a duplicate is validated again, not copied on trust), the importer's mapped forms (5) and the
Newsletter conversion (6). `restore_form` brings back a body that passed these rules when saved;
since the limits are constants that never go down (2.2), it still passes. Plugins can't write
forms: neither `form_actions` nor `form_challenge` grants it.

### 1.5 The form's own settings

Stored on `Form.settings` (JSON, validated by core), edited in the form editor's side panel:

| Setting | Meaning | Default |
| --- | --- | --- |
| `success_message` | Plain text shown after a good submission. | "Thanks, we got it." |
| `redirect_to` | Instead of the message, go to a page or post (an entity reference, so it follows slug changes). | none |
| `closed_message` | Plain text shown when the form is closed, with its fields rendered disabled. | "This form is closed." |
| `retention` | `{days: N}`, `forever`, or `until_delivered` (section 3.4). | `{days: 180}` (D4) |
| `antispam` | `min_seconds` (time-to-submit), `challenge` (a plugin challenge, section 2.5), per-form rate overrides. | 3 s, none |

Two things are deliberately **not** settings. Whether the form is `open` or `closed` is the
form's `status` field, and being in the trash is separate (`trashed_at`), so a form restored from
the trash comes back open or closed as it was. Its **actions** are a field of their own,
`Form.actions`, written only through the actions service, which needs `ManageFormActions`
(section 4.1): the form editor, `update_form` and `duplicate_form` never touch them.

A closed form renders its fields disabled (no `action`, every control `disabled`) with the closed
message as its status line, and the endpoint answers closed. A trashed form that is still embedded
renders nothing on the public site, and the endpoint answers 404; the post editor marks the embed
as pointing at a trashed form.

The submit button's label lives on `form_submit`; everything the visitor reads in the form itself
is content.

### 1.6 Editing, versions and drafts

A form has no draft state in v1: **Save** puts it live, like a widget. The editor keeps unsaved
edits locally, and **Preview** renders it through the theme first. A change that removes or
retypes fields on a form that has submissions shows a confirmation naming the affected fields and
how many stored submissions use them ("they keep their values; the inbox shows them under
*Earlier fields*").

On every save, the save service derives the form's **definition**: the normalized list of fields
(name, label, control, required, rules) in document order. If it differs from the latest
`FormDefinition`, it writes a new one with `version + 1` in the same transaction as the form. A
change to prose, layout or settings alone makes no new version.

The editor proposes a field's `name` from its label when the field is created ("Your email" →
`your_email`) and never changes it when the label changes. Renaming a name by hand is allowed,
with a warning when the form has submissions: to the store it is a new field.

Editing a form re-prerenders every page that embeds it (the usage index, 3.1), the same way a
plugin's settings change re-prerenders the pages that bake its blocks
(`BlockTree::referenced_plugin_ids`).

---

## 2. Submission intake

### 2.1 The endpoint

`POST /_fp/forms/{uuid}`, under `/_fp/` (core-reserved, already used by the islands). It accepts
`application/x-www-form-urlencoded` only (415 otherwise, see D2), so it works as the `action` of a
plain HTML form on a prerendered page, with no JavaScript, behind any static cache: POSTs are never
cached and every result page is `Cache-Control: no-store`.

The rendered form posts, besides its fields, a few reserved `fp_*` keys (field names can't start
with `fp_`):

| Key | Set by | Used for |
| --- | --- | --- |
| `fp_from` | render | The path of the page the form was on, for the result page's back link and the submission's `source_path`. Rendered percent-encoded, at most 2,048 bytes (a longer path is not written). Must be a relative path starting with a single `/` (not `//` or `/\`, which browsers read as another host) with no scheme; anything else is dropped. Context, not security. |
| `fp_v` | render | The definition version the page was rendered with. Lets the error page say "this form has changed" when a stale page misses a new required field. |
| `fp_hp_<x>` | render | The honeypot (2.3). |
| `fp_ticket` | enhancer | The time-to-submit ticket (2.3), only when JavaScript ran. |
| `fp_challenge` | challenge plugin | The challenge response (2.5). |

`FORM_RESERVED_MAX` (32 KiB, 1.4 and 2.2) covers these: `fp_from` 2,048 bytes, `fp_v` 20, the
honeypot 1,000 characters (its `maxlength`) at 12 bytes each, `fp_ticket` 256, and the challenge's
posted keys 8 KiB in all, up to 8 keys. With the key names that is under 24,000 bytes.

### 2.2 Order of checks

Each step is cheap before the next, and nothing is written until all pass:

1. **Route and status.** Unknown or trashed form: 404. Closed: the closed result. Server secret
   not configured: 503 (2.3's tickets and the client hash need a key; see 4.6).
2. **Origin** (2.4): 403 on failure.
3. **Rate limit** (2.3): 429.
4. **Size**: every form's body is read with the same cap, **`FORM_BODY_MAX` = 1 MiB**
   (1,048,576 bytes), and at most **`FORM_KEYS_MAX` = 1,112** keys (100 fields, plus 1,000
   options, plus 12 reserved and challenge keys). Past either: 413. Valid UTF-8 only. Both are
   code constants, not settings, and every form is checked at save to fit them (the size budget,
   1.4), so input the form allows is never refused for size: whatever the visitor types within the
   fields' limits, in any script, fits. "Allows" means within each field's maximum length, which
   the renderer writes as the control's `maxlength` on text-like inputs (browsers ignore it on
   `number` and `date`, whose own caps are tiny). Input past a field's maximum is not "allowed":
   if it is far enough past to exceed the cap, it gets a 413 rather than a 422. The cap is
   the same for every form rather than derived from the current definition, so a visitor on a
   stale page, posting to a field the author has since shortened, gets the 422 with their text
   kept, not a 413. With no setting there is nothing to change under saved forms, and instances
   with different configs on one store still agree. The constants never go down (a lower one
   would refuse forms already saved, and a test pins them). Raising them is a release-notes change
   like a block-schema bump: every instance sharing a store upgrades before forms are edited, so
   an older instance never meets a form saved to the larger budget.
5. **Honeypot and ticket** (2.3).
6. **Validation** against the latest `FormDefinition`, never against what the client sent: each
   defined field's value is read (several values only for multiple choices), trimmed, checked
   against its control's rules and caps, and normalized (control characters dropped except
   newlines and tabs in a textarea; a CRLF counts and is stored as one newline, as the size budget
   counts it). Keys that aren't fields are ignored. `hidden` fields get their
   stored value. Any failure: the invalid result with an error per field.
7. **Challenge** (2.5), when the form has one.
8. **Store** the `FormSubmission` and one `FormDelivery` per action in one transaction
   (`pending`, or `held` when the action doesn't run for this verdict; 4.1).
9. **Respond**: the success result. Actions run afterwards, off the request (section 4).

### 2.3 Abuse controls

- **Rate limits.** In memory, per instance: a token bucket per (client, form), default 10 a minute
  and 60 an hour (generous, because a school or a carrier-grade NAT puts many people behind one
  address). A request answered *invalid* gives its token back, so a visitor correcting a mistake is
  never limited (a failed challenge keeps it, so guessing at one is limited). There is no per-form global limit by default: it would let one client with a
  large IPv6 block lock everyone out of a form. An operator may set one per form. The client key is a keyed hash of the IP
  (an IPv6 address by its /64), held only in memory. The IP is the socket's peer, or the forwarded
  address when the request came from a configured **trusted proxy**: Ferropress has no
  trusted-proxy setting yet, so this adds one (`--trusted-proxy <cidr>`, repeatable). With several
  instances each limits on its own; the docs say so. A shared limiter is not worth a store write
  per POST.
- **Honeypot.** One extra text input per form, rendered off-screen (`position:absolute; left:-10000px`,
  `tabindex="-1"`, `autocomplete="off"`, `aria-hidden="true"`, `maxlength="1000"`, which the size
  budget assumes; a checkbox posts the value `on`), named `fp_hp_` plus a few
  characters derived from the form's uuid, so a bot can't special-case one global name, and a
  label that no autofill heuristic matches (browsers' autofill keys on names and labels like
  "email" or "name"). Filled in: **spam**. Because autofill heuristics change, a false positive is
  possible; spam is kept 7 days and visible in the inbox, where "not spam" restores it and runs its
  actions.
- **Time-to-submit.** A prerendered page can't carry a per-visit timestamp (one minted at
  prerender time is as old as the page), and putting one in at serve time would break static
  caching. So the ticket comes from the enhancer: when it loads on a page with a form it fetches
  `GET /_fp/forms/{uuid}/ticket` (one cheap HMAC, nothing stored, `no-store`), answered
  `{ticket}` where the ticket is `issued_at` plus an HMAC over (form uuid, issued_at) under the
  server's signing key for this purpose. No cookie. Measuring from page load, not first focus,
  means a person who lets autofill fill the field and clicks at once has still spent the
  page-reading time. At intake: a ticket younger than `min_seconds` or older than 24 hours, or with
  a bad MAC, is **suspect** (never spam: a fast human must not silently lose a sign-up); **no
  ticket** (JavaScript off, or a bot) is recorded as a signal, `no_ticket`, and on its own does not
  make a submission suspect (D6), so the no-JS path keeps working. The ticket is a signal, not a
  wall: a bot that leaves it out is met by the honeypot, rate limits and a challenge.
- **Verdicts.** Each submission gets `verdict`: `ok`, `suspect` or `spam`, and the list of signals
  behind it. Spam gets the success response (so a bot learns nothing), is stored with 7-day
  retention for the owner to check false positives, and its deliveries are `held`. Suspect is
  stored and shown in the inbox; its deliveries are `held` unless the action runs on suspect
  submissions (4.1).

### 2.4 CSRF and origin on static pages

A public form has no session to ride, so the classic CSRF token (a per-session secret in the page)
neither fits a static page nor is needed. What matters is that another site can't make visitors'
browsers submit to this one (spam relayed through real browsers, or forged sign-ups that look
like the visitor's). The check:

- `Origin` present and not `null`: it must equal the site's origin (`site_url`) or one of the
  hosts the server answers for.
- `Origin: null` or absent: browsers send `null` on a same-origin POST from a page under
  `Referrer-Policy: no-referrer` (which an operator or theme may set; Ferropress sets it on theme
  previews), and older browsers send none. Then `Sec-Fetch-Site` must be `same-origin`; with no
  `Sec-Fetch-Site`, `Referer` must be same-origin; with none of them, the request is refused.
  `same-site` is not enough: it would let a sibling subdomain post.

This stops browser-driven cross-site posts. It does nothing against a bot that sends its own
headers; those are what the honeypot, the ticket, rate limits and the challenge are for. The
endpoint sends no CORS headers, so a cross-origin script can't read a JSON answer either. Forms
set no cookies, so they need no cookie consent.

### 2.5 The challenge extension point

Core ships no challenge (every captcha is a provider). A plugin offers one through a second new
capability, **`form_challenge`**:

```toml
[capabilities]
form_challenge = true
http_fetch = true
allowed_hosts = ["challenges.example.net"]

[[form_challenges]]
name = "example"
label = "Example challenge"
render = "challenge_render"   # export: {form} -> {html, script_origins}
verify = "challenge_verify"   # export: {form, response, client_hint} -> {pass: bool}
```

- **Render** runs at prerender (and at widget compose): its HTML (the provider's widget markup and
  script tag) is placed just before the submit button. It is trusted exactly as a custom block's
  output is today (raw HTML from an operator-installed plugin; output sanitization and trust tiers
  are a separate, planned plugin-host increment), and core records `script_origins` so a future
  Content-Security-Policy can allow them.
- **Verify** runs at step 7 with a 3-second limit, given `fp_challenge` (the posted response; the
  widget's posted keys must fit 8 KiB and 8 keys in all, 2.1, which the plugin docs state) and a
  coarse client hint (never the raw IP unless the plugin's manifest also declares
  `form_challenge_ip = true`, which the Plugins screen shows). Fail or timeout: the invalid result
  with a form-level error. A plugin error is a failure, never a pass.

A self-hosted, provider-free challenge (proof-of-work computed by the enhancer) would fit the same
point and could ship as a first-party plugin later.

### 2.6 Responses and rendering

The same endpoint answers both clients; `Accept: application/json` chooses JSON.

| Outcome | No JavaScript | Enhancer (JSON) |
| --- | --- | --- |
| Sent | **303** to `redirect_to`, or to `GET /_fp/forms/{uuid}/sent?from=<fp_from>`, which renders the success message. Post/redirect/get, so a refresh doesn't resubmit. | 200 `{"status":"sent","message":…,"redirect":…}` |
| Invalid | **422** with the result page: the form re-rendered from the *current* definition with the visitor's values and an error per field. | 422 `{"status":"invalid","message":…,"errors":{"email":"…"}}` |
| Closed | 409 with the closed message. | 409 `{"status":"closed","message":…}` |
| Limited | 429 with a "try again shortly" message, `Retry-After`. | 429 likewise |
| Refused (origin, size, type) | 403 / 413 / 415 with a short message. | same, JSON |

Re-rendering from the current definition (not the posted keys) means a stale page that lacks a new
required field gets a page with that field in it, filled with what the visitor typed so far.

**Through the theme.** Result pages render a new **optional** template, `form.html`, which extends
`base.html` like the others. Its context adds `form_result`:

| Field | Value |
| --- | --- |
| `form_result.status` | `sent`, `invalid`, `closed`, `limited`, `refused` |
| `form_result.message` | The message to show (plain text). |
| `form_result.form_html` | The re-rendered form (HTML, write with `\| safe`), on `invalid`; empty otherwise. |
| `form_result.back_url` | The validated `fp_from` path, or `/`. |
| `form_result.form.title` | The form's title. |

Without a `form.html`, core renders the same content in a plain fallback page, as it does for a
missing `404.html`. The bundled example theme ships one.

**The markup in a body.** The shared render crate (`ferropress-render`, the only block→HTML path)
renders a form embed as:

```html
<form class="fp-form" method="post" action="/_fp/forms/0193…" data-fp-form="0193…" data-fp-form-v="3">
  <input type="hidden" name="fp_from" value="/about">
  <input type="hidden" name="fp_v" value="3">
  … the form body's blocks; each field as: …
  <div class="fp-field fp-field--email" data-fp-field="email">
    <label class="fp-field__label" for="f-<embed>-email">Your email</label>
    <input class="fp-field__input" id="f-<embed>-email" name="email" type="email" required
           autocomplete="email" aria-describedby="f-<embed>-email-help f-<embed>-email-err">
    <p class="fp-field__help" id="f-<embed>-email-help">We never share it.</p>
    <p class="fp-field__error" id="f-<embed>-email-err" data-fp-field-error hidden></p>
  </div>
  … honeypot …
  <button class="fp-form__submit" type="submit">Subscribe</button>
  <div class="fp-form__status" data-fp-form-status role="status" aria-live="polite"></div>
</form>
<script type="module" src="/_fp/forms.js"></script>
```

Ids are prefixed with the embed's own key (the embed block's uid, a `form` widget's id, or `r`
on a result page, which holds one form), so one form embedded twice on a page stays valid HTML. Errors set `aria-invalid="true"` on the input and fill its error slot. Browsers' own
`required`/`type` checks still run first; the server stays authoritative.

**The enhancer** (`/_fp/forms.js`, a few KB of plain JavaScript served by core, the same kind of
theme-agnostic script as the built-in endless scroll) fetches the ticket, submits with `fetch` (the form's data as `URLSearchParams`, never a raw `FormData`, which
would post multipart and get a 415),
fills error slots and the status line, moves focus to the first invalid field, and on success
replaces the fields with the message or follows `redirect`. It is not a rinch island on purpose:
an island would load the WebAssembly bundle and re-render the form's markup, so theme CSS written
for `fp-field` would no longer match; the enhancer only decorates server markup. A module script
runs once per page however many embeds include it.

**Theme hooks and the contract checker.** `docs/themes.md` gains the form markup in "The body's
markup" (the classes above, stable like `fp-image`), and `form.html` in the template table. A
theme needs no change to get working forms: they render inside `body`, which every theme already
writes. The checker adds one check, `form-result`, run only when a theme has `form.html`: it
renders every `form_result.status` with probe values and fails unless `form_result.message`
reaches the page, and on `invalid` `form_result.form_html` reaches it unescaped. Core asserts
nothing about the theme's form CSS. The example theme's `site.css` styles the form classes using
the islands' custom properties (`--fp-accent`, `--fp-border`, `--fp-danger`, `--fp-radius`), so a
theme that already set them for the islands gets matching forms.

---

## 3. Submission storage

### 3.1 Schema additions

New types in `SCHEMA_SDL` (release to be named when it ships; `docs/remote-store.md` gets the
entry a remote server needs):

```graphql
type Form {
    uuid: String @unique
    title: String
    status: String @indexed          # open | closed
    block_tree: Json                 # the form's body
    settings: Json                   # section 1.5
    actions: Json                    # section 4.1; written only with ManageFormActions
    definition_version: u32          # the latest FormDefinition's version
    created_at: DateTime @indexed
    updated_at: DateTime
    trashed_at: DateTime
    meta: Json

    definitions: [FormDefinition] @inverse(FormDefinition.form)
    submissions: [FormSubmission] @inverse(FormSubmission.form)
    usages: [FormUsage] @inverse(FormUsage.forms)
}

type FormDefinition {
    key: String @unique              # "<form uuid>:<version>"
    version: u32
    fields: Json                     # [{name, label, control, required, …}] in order
    created_at: DateTime

    form: Form @on_delete(cascade)
}

type FormSubmission {
    uuid: String @unique
    created_at: DateTime @indexed
    verdict: String @indexed         # ok | suspect | spam
    signals: Json                    # ["no_ticket", …]
    read: Bool @indexed
    values: Json                     # {field name: value}
    source_path: String
    meta: Json

    form: Form @on_delete(cascade)
    definition: FormDefinition @on_delete(cascade)
    deliveries: [FormDelivery] @inverse(FormDelivery.submission)
}

type FormDelivery {
    key: String @unique              # "<submission uuid>:<action id>"
    action: String                   # the action's id in Form.actions (never reused)
    kind: String                     # "webhook" | "plugin:<plugin id>/<action name>"
    state: String @indexed           # pending | held | running | done | dead
    attempts: u32
    next_attempt_at: DateTime @indexed
    lease_until: DateTime
    log: Json                        # last 10 attempts: {at, outcome, status, message}
    updated_at: DateTime

    submission: FormSubmission @on_delete(cascade)
}

type FormUsage {
    holder: String @unique
    post: Post @on_delete(cascade)
    page: Page @on_delete(cascade)
    widget: Widget @on_delete(cascade)
    forms: [Form] @on_delete(deny)
}
```

- `values` is native `Json` (not indexable, which is fine: nothing queries inside it except the
  erasure search, 3.5, which scans). `created_at`, `verdict`, `read` and `state` carry the indexes
  the inbox, the sweep and the delivery worker need.
- **`FormUsage`** mirrors `MediaUsage` (0.8.0): one row per post, page or widget that embeds forms,
  kept by the same save paths. It answers "which pages embed this form" (re-prerender on edit) and
  makes the store refuse to delete a form still embedded.
- No `@vectorize` anywhere: submissions never reach semantic search.
- No IP and no user agent are stored (D4); rate limiting needs neither.

### 3.2 When fields change

- A submission records the `FormDefinition` it was validated against. Its values are keyed by
  field `name`. Nothing stored is ever migrated or rewritten.
- The inbox shows each submission against its own definition: labels and choice labels as they were
  when the visitor saw them. That is also the record of consent: a ticked `checkbox` is stored with
  the exact label text it carried.
- Lists and exports of a form use the **current** fields as columns, in order, then every field
  that appears only in older versions, under *Earlier fields*, labelled with its last label.
- A field whose type changed keeps its name, so old and new values share a column; exports write
  each value as recorded.
- A form's actions get the submission's own definition with its values, so a webhook receiver or
  plugin can always map names to labels.

### 3.3 Admin inbox and MCP parity

Admin, a new **Forms** section in the sidebar:

- **Forms**: title, status, where it's embedded (from `FormUsage`), submission counts (unread,
  suspect). New, duplicate (a new uuid, no submissions, and **no actions**: they send personal data
  somewhere, so an Administrator adds them to the copy deliberately), trash, restore, delete permanently (only
  from the trash, refused while embedded, and the confirmation says how many submissions go with
  it).
- **Form editor**: the block editor offering prose, layout and form blocks only, and the settings
  panel (1.5), with an **Actions** tab (section 4). The editor bridge (`BlockTree ⇄ DocNode`) maps
  `form_field` and `form_submit` to atom nodes edited through a side panel, as the layout branch
  does for cells.
- **Inbox**: all forms or one; filter by verdict, read, date range; open a submission (values
  under its own labels, signals, deliveries and their log); mark read, spam or not spam (not spam
  runs the actions that had been skipped); delete (permanent, with confirmation: this is personal
  data, so there is no trash); bulk delete by filter; **export** as CSV or JSON. CSV cells starting
  with `=`, `+`, `-`, `@`, tab or carriage return are prefixed with `'` (spreadsheet formula
  injection).
- **Find by value**: search submissions across forms for a string (an email address) to answer a
  data subject's access or erasure request, then export or delete what it found.

Roles: a new capability **`ManageForms`** (Editor and Administrator) for forms and submissions.
Configuring off-site actions (a webhook or a plugin action) needs **`ManageFormActions`**
(Administrator), because it sends visitors' personal data elsewhere. Any author can embed an
existing form in their own posts; embedding sends nothing anywhere.

MCP, over the same services (`docs/mcp.md`'s tool table and `mcp/parity.rs`):

| Area | Tools |
| --- | --- |
| Forms (`ManageForms`) | `list_forms`, `create_form`, `update_form` (needs `rev`; body as block-tree JSON; never changes actions), `get_form` (its actions included, secrets only as "set"), `duplicate_form`, `delete_form` (to the trash), `list_trashed_forms`, `restore_form`, `delete_form_permanently` |
| Submissions (`ManageForms`) | `list_form_submissions` (filters, cursor), `get_form_submission`, `mark_form_submissions` (read, unread, spam, not spam), `delete_form_submissions` (ids or a filter), `export_form_submissions` (CSV or JSON, paged), `search_form_submissions` (find by value) |
| Actions (`ManageFormActions`) | `list_form_action_kinds` (webhook, and each plugin action with its config schema), `update_form_actions` (the only writer of `Form.actions`), `list_form_deliveries`, `retry_form_delivery`, `rotate_webhook_secret` |

As with comments, every visitor-written value comes back under an `untrusted` key: an agent reads
it as data, never as instructions. Form bodies have no Markdown form (fields aren't Markdown), so
`create_form`/`update_form` take block-tree JSON only.

### 3.4 Retention

Per form, `retention`:

- `{days: N}` (1 to 3,650; default 180, D4): a submission is deleted N days after `created_at`.
- `forever`.
- `until_delivered`: deleted once it has at least one delivery and every one of its deliveries is
  `done`; one with a `dead` delivery is kept 30 days so the owner can see and retry it, and one
  with a `held` delivery is kept by the `{days: 180}` rule until the owner decides. The setting is
  refused on a form with no actions (there would be nothing to wait for). For a form that only
  relays (a sign-up whose real list lives at a provider), the site keeps nothing it doesn't need.

Spam is deleted after 7 days whatever the setting. Whatever the rule, the sweep **never deletes a
submission with a `pending` or `running` delivery**: a 1-day retention can't cut short a delivery
that is still retrying. It waits until the delivery ends `done` or `dead`. A sweep on the existing scheduler
(`ferropress-sched-tokiocron`) runs hourly, using the `created_at` index per form, in batches.
Shortening a form's retention applies to existing submissions at the next sweep, and the setting
says so.

### 3.5 Personal data

- Values never go to logs, traces, error messages or the change-feed hook bridge (4.3).
- Not in semantic search, not in revisions, not in feeds or sitemaps.
- Deletion is real deletion; deliveries go with their submission.
- Find by value (3.3) makes access and erasure requests answerable in one place.
- `docs/forms.md` (the user doc) tells site owners what is stored, for how long, and where actions
  send it, so they can write their privacy notice.

---

## 4. Actions after a submission

### 4.1 The model

A form's `actions` (its own field, written only through the actions service with
`ManageFormActions`) is an ordered list:

```json
[
  {"id": "a1", "kind": "webhook", "on_suspect": false, "config": {"url": "https://hooks.example.org/in"}},
  {"id": "a2", "kind": "plugin:list-sync/subscribe", "on_suspect": false, "config": {"list": "main", "email_field": "email"}}
]
```

Storing is not an action: every accepted submission is stored first, in the same transaction as
one `FormDelivery` per action: `pending`, or `held` when the action doesn't run for the
submission's verdict. The store is the outbox, so a crash, a restart or
a provider outage loses nothing, and retries need no other queue. Retention (3.4) decides how long
the stored copy outlives delivery.

`on_suspect` says whether the action runs for suspect submissions (default no). Spam never runs
actions. A delivery that doesn't run for its submission's verdict is written `held`, which the
worker skips; marking the
submission "not spam" turns its held deliveries `pending`, and deleting it deletes them.

Action ids are random and never reused within a form. Removing a form's last action is refused
while its retention is `until_delivered` (change the retention first), so that setting always has
something to wait for. When an Administrator removes an action, its
`pending` and `held` deliveries end `dead` with the message "action removed"; when they change an
action's config, deliveries not yet run use the new config (the delivery names the action, not a
copy of it).

### 4.2 Delivery, retries and logs

A delivery worker in `ferropress-serve` claims due deliveries (`state = pending` and
`next_attempt_at <= now`, by index) by setting `running` and a `lease_until` in a transaction, so
several instances on one remote store never run the same delivery twice at once; a lease that
expires (a crashed instance) makes it due again. A worker that finishes a delivery whose row is
gone (the owner deleted the submission meanwhile) drops the result. Outcomes:

- **done**: success.
- **retry**: back to `pending`, `next_attempt_at` after backoff: 30 s, 2 min, 10 min, 1 h, 6 h,
  24 h, 24 h, 24 h (a first attempt and 8 retries over about 3½ days), with jitter. After the last: `dead`.
- **failed** (an outcome, not a state): the receiver said the request itself is wrong, so it goes
  straight to `dead` without further attempts.

Each attempt appends `{at, outcome, status, message}` to `log` (last 10 kept; message capped at
500 characters; never a secret or a response body beyond that). The inbox and
`list_form_deliveries` show it; **Retry** (admin, `retry_form_delivery`) sets a dead
delivery back to pending with attempts reset. A count of dead deliveries shows on the Forms
screen and in `/readyz`'s detail (not its status).

Delivery is **at least once**. Every request carries the delivery key as an idempotency key, so
a receiver can drop repeats.

### 4.3 What actions never get: the change-feed bridge

Today the action bridge (`ferropress-serve/src/hook_bridge.rs`) dispatches every committed change
as `<type>.<created|updated|deleted>` with its changed fields, to any plugin that registers the
hook, **with no capability at all**. If `FormSubmission` rode it, every capability-zero plugin
could read every submission. So the bridge skips the form types (`Form`, `FormDefinition`,
`FormSubmission`, `FormDelivery`, `FormUsage`) entirely, and a test pins it. The only way a plugin
sees a submission is the `form_actions` capability below, for forms an Administrator attached it
to.

(The same hole exists today for comments: `comment.created` carries `author_email` and
`author_ip` to capability-zero plugins. That is outside this design; it is listed under
[Follow-ups](#follow-ups-outside-this-design).)

### 4.4 Core's webhook action

`kind: "webhook"`, config `{url}`:

- `POST` the JSON below, `Content-Type: application/json`, 10-second timeout, redirects not
  followed.
- Headers: `Ferropress-Delivery: <delivery key>` (idempotency), `Ferropress-Signature:
  t=<unix seconds>,v1=<hex HMAC-SHA256(secret, "<t>.<body>")>`. Receivers check the MAC and
  refuse a `t` older than 5 minutes (documented with a verification snippet).
- `2xx`: done. `408`, `429` (honouring `Retry-After`), `5xx`, timeouts and connection errors:
  retry. Other `4xx`: failed.
- **SSRF guard:** `https` only (plain `http` only to hosts the operator allows by config); the
  host is resolved and every address checked against loopback, private, link-local, unique-local
  and metadata ranges, then the connection goes to the checked address (no second lookup, so DNS
  rebinding can't swap it). The operator can allow private targets
  (`--form-webhook-allow-private`) for an intranet receiver.
- The secret is generated by Ferropress (32 random bytes) when the action is created, shown once,
  stored encrypted (4.6) and rotatable (`rotate_webhook_secret`, which shows the new one once).

```json
{
  "type": "form.submission",
  "delivery": "0193…:a1",
  "attempt": 1,
  "form": {"uuid": "0193…", "title": "Newsletter sign-up"},
  "submission": {
    "uuid": "0193…",
    "created_at": "2026-12-14T18:02:11Z",
    "verdict": "ok",
    "source_path": "/blog/some-post",
    "fields": [{"name": "email", "label": "Your email", "type": "email"}],
    "values": {"email": "reader@example.org"}
  }
}
```

The webhook is the generic bridge to everything else: automation services, a small serverless
function, a site's own backend.

### 4.5 The `form_actions` plugin capability

A plugin declares actions in `plugin.toml`:

```toml
id = "list-sync"
wasm = "list_sync.wasm"

[capabilities]
form_actions = true
plugin_settings = true
http_fetch = true
allowed_hosts = ["api.list-provider.example"]

[settings]                         # plugin-wide config (FormSchema), e.g. an API key
# … a field with the new `secret` control (4.6)

[[form_actions]]
name = "subscribe"
label = "Add to mailing list"
export = "on_form_submit"
[form_actions.config]              # per-form config (FormSchema): which list, which field is the email
# …
```

- **Deny by default.** `form_actions` is a new flag on `Capabilities`, false unless granted. A
  manifest with `[[form_actions]]` and no grant fails to load. The host calls `on_form_submit` only
  for a plugin that is granted **and** that an Administrator attached to that form; there is no
  other path to submission data (4.3). This is a dispatch capability rather than an import (a
  plugin receives data instead of calling for it), so the guarantee lives in the dispatcher, the
  same way hooks do, and tests pin both the load refusal and that an unattached plugin is never
  called.
- **The call.** Input: `{delivery, attempt, form, submission, config}` (the webhook's payload plus
  the per-form config). Output: `{"outcome": "done" | "retry" | "failed", "message": "…",
  "retry_after_s": …}`. A trap, a timeout or unreadable output counts as `retry`.
- **Limits.** Form actions get their own `HostLimits` (default 15 s wall clock, since they make
  HTTP calls), and run in a **separate plugin instance** from the one that renders blocks: an
  extism `Plugin` is single-threaded behind a `Mutex`, so a slow provider call would otherwise stall
  the plugin's `render_block` calls on the prerender path.
- **Visible grants.** The admin's Plugins screen lists what each plugin is granted, in words
  ("receives submissions of forms it is attached to; may contact api.list-provider.example").

### 4.6 Where secrets live (D5)

Two kinds of secret appear: the webhook signing secret (Ferropress generates it) and provider
credentials (the owner pastes an API key into a plugin's settings).

Today plugin settings are plain `Setting` rows, returned by `get_plugin_settings` to any
Administrator token, and the `SecretStore` port reads only process environment variables. Neither
fits an API key an owner enters in the admin (MCP parity forbids "set an env var and restart"), so:

- `FormSchema` gains a **`secret`** control kind: write-only. The admin shows *set* / *not set* and
  **Replace**; `get_plugin_settings` and every other read answer `{"set": true}`, never the value.
- Values are stored **encrypted** (XChaCha20-Poly1305) under a key derived from the server secret
  Ferropress already loads, through the existing purpose-separated derivation
  (`SigningKey::for_purpose` in `ferropress-auth`), as tickets and the client hash (2.3) are. A
  database dump alone doesn't reveal them.
- The server secret is optional today (without it the admin is off). Without it, forms can't run
  safely, so intake answers 503 and embeds render closed; the server logs why at start.
- A plugin reads its own secret with a new host function `fp_get_secret`, wired only with
  `plugin_settings`, namespaced by plugin id exactly like `fp_get_setting`.
- An environment variable overrides a stored value (`FERROPRESS_PLUGIN_<ID>__<KEY>`, for a
  lower-case kebab id and snake key, so that no two plugins' names can meet), through the
  `SecretStore` port, for operators who keep secrets out of the database.
- If the server secret changes, stored secrets no longer decrypt: they show as "needs re-entry",
  and the plugin sees them as absent. Webhook secrets too: each webhook then needs
  `rotate_webhook_secret` and its receiver the new secret. The upgrade and operations docs say so.

Webhook secrets use the same encryption, inside `Form.actions`.

### 4.7 A provider without core changes

A Mailchimp-style list sign-up, or "email me each contact message" through an email API, is a
plugin outside this repo:

1. The site builds a form: an email field (`email`), maybe a name, a consent checkbox, a submit
   button. Core knows nothing about lists.
2. The plugin's manifest grants `form_actions`, `plugin_settings` and `http_fetch` to the
   provider's API host, declares a `secret` setting for the API key and an action `subscribe` whose
   per-form config names the list and which field holds the email.
3. The Administrator installs the plugin, enters the key (stored encrypted), and adds the action to
   the form, choosing the list and mapping `email`.
4. A visitor submits. Core validates and stores the submission and queues a delivery. The worker
   calls `on_form_submit`; the plugin reads its key with `fp_get_secret`, calls the provider, and
   answers `done`, `retry` (provider down, rate limited) or `failed` (address refused).
5. Retries, logs, retention and erasure all come from core.

Every piece used is generic: field blocks, intake, storage, the delivery queue, the capability, the
secret control. The repo's tests prove it with a reference plugin under `plugins/` that sends each
submission to a test HTTP server (no real provider).

**Email from core (D7).** A plugin can only make HTTP calls (extism `allowed_hosts`), so "email the
owner over SMTP" can't be a plugin. SMTP is a protocol, not a provider, so a generic core
`email` action (to fixed addresses, over the operator's SMTP server, credentials in the
`SecretStore`) would not break the "no provider in core" rule. The recommendation is to add it as
its own slice after the webhook (slice 9), since most contact forms are useless until someone is
told about a message; email *APIs* (transactional providers) stay plugins.

---

## 5. Importer

WordPress forms come from plugins whose output is not in the export, so today they vanish
silently or as a generic `shortcode_dropped` / `block_from_html`. The importer gets one new code:

| Code | Level | Case → what happens |
| --- | --- | --- |
| `form_found` | Warning | a form in a post or page (which plugin, its id or title when known, and where in the body) → not imported; rebuild it as a Ferropress form |

It replaces the codes these cases report under today (`shortcode_dropped`, `block_from_html`,
`block_unsupported` for dynamic form blocks, `element_dropped` for a literal `<form>`,
`shortcode_kept_as_text` for a bare `[contact-form]`, `post_type_skipped` for form post types), so
each form is reported once, as a form:

- Blocks: `jetpack/contact-form`, `contact-form-7/contact-form-selector`,
  `wpforms/form-selector`, `gravityforms/form`, `ninja-forms/form`, `formidable/simple-form`,
  `mailchimp-for-wp/form` and other `*/form*` blocks.
- Shortcodes: `[contact-form-7]`, `[contact-form]` (Jetpack), `[wpforms]`, `[gravityform]`,
  `[ninja_form]`, `[formidable]`, `[mc4wp_form]`.
- A literal `<form>` in classic HTML or a `core/html` block.
- The export's form post types (`wpcf7_contact_form`, `mc4wp-form`).

The admin's import result and the CLI report list forms in a group of their own ("Forms to
rebuild"), with links to the posts.

**Stretch: mapping.** Two common plugins keep the whole definition in the export:

- **Jetpack** contact forms: the fields are inner blocks (`jetpack/field-name`, `field-email`,
  `field-textarea`, `field-checkbox`, `field-select`, `field-radio`, …) or `[contact-field]`
  shortcodes with label, required and options.
- **Contact Form 7**: each form is a `wpcf7_contact_form` post whose `_form` meta holds CF7's tag
  language (`[email* your-email]`, `[select menu "a" "b"]`).

For those, the importer creates a `Form` (status **closed**, no actions, so nothing starts
accepting personal data before the owner looks) and puts a `form_embed` where the form was,
reporting `form_mapped` (Note) and, per field it couldn't map (a file upload, a quiz), what it
dropped. A mapped field's maximum length is clamped to its control's cap. The mapped form is saved
through the form service like any other (1.4); if it still breaks a rule (more than 100 fields,
the size budget), it isn't created and the form is reported as `form_found` with that rule's
error. Gravity Forms, WPForms, Ninja Forms and Formidable store definitions in their own
tables, not in the export, so they stay report-only.

---

## 6. Migration and the Newsletter widget

The `newsletter` widget kind renders a visibly disabled form ("Sign-ups are not open yet"),
waiting for a submission backend. This design is that backend, but a newsletter is not core's
business, so the kind goes away (D3):

1. A new widget kind, **`form`**: config `{form: EntityRef(Form)}`. It renders the form through the
   shared render crate, composed live like every widget (edits show at once).
2. **A one-time conversion** at the first start of the release: each `newsletter` widget becomes a
   `Form` titled "Newsletter sign-up" whose body is its `headline` (a paragraph, as it is today, so the sidebar's heading outline
   doesn't change), its `blurb`
   (paragraphs), a required `email` field, a `form_submit` with its `button_label`, and its
   `privacy_line` (a paragraph); the widget becomes a `form` widget showing it, keeping its area,
   order and title. The form is created **closed** with the closed message "Sign-ups are not open
   yet.". A closed form renders its fields disabled with that message as its status line, which
   is what the widget shows today, so the page reads and behaves as before (class names aside, 4.) and nothing begins collecting addresses until the
   owner opens it and decides where they go.
3. The `newsletter` kind leaves the registry in the same release. The conversion is idempotent: it converts
   each widget in one transaction that also rewrites its kind, so a second run (or a second new
   instance starting at the same time) finds no `newsletter` widget left to convert; an old instance meets a `form` widget it
   doesn't know and leaves it out, as it does today for any unknown kind.
4. Release notes tell theme authors that `fp-newsletter__*` classes are gone and the form classes
   (2.6) replace them. The built-in theme's CSS (`ferropress-serve/src/templates.rs`), the example
   theme's, and the widget kind list in `docs/themes.md` change in the same slice.

---

## 7. Implementation slices

Each is one PR into `develop`, in this order (later slices depend on earlier ones):

1. **Model.** Block kinds and validation (`in_form` on the layout branch's `Within`), `Form`,
   `FormDefinition`, `FormSubmission`, `FormDelivery`, `FormUsage` in the schema and both store
   adapters, the form service (create, save with definition versioning, trash, restore, delete),
   usage indexing, `ManageForms`, and the hook bridge's exclusion of form types (4.3). Remote-store
   schema notes. Needs #205's layout blocks merged first.
2. **Render.** Form markup in `ferropress-render` (embeds resolved through a resolver trait, as
   custom blocks resolve through `CustomBlockRenderer`), prerender invalidation via `FormUsage`,
   `/_fp/forms.js`, `form.html` and the fallback, the `form-result` contract check, `docs/themes.md`,
   the example theme's CSS.
3. **Intake.** The endpoint, origin check, size limits, trusted proxies, rate limiter, honeypot,
   tickets, validation, verdicts, storage, HTML and JSON results. Security tests (cross-origin,
   oversize, stale definition, hidden-field forgery, unknown keys).
4. **Admin and MCP.** The Forms section, form editor (editor-bridge mapping), inbox, export,
   find by value, delete; the MCP tools and parity entries; `docs/mcp.md`, a new `docs/forms.md`.
5. **Delivery and webhook.** The delivery worker with leases, retries and logs, retention sweep,
   the webhook action with signing and the SSRF guard, encrypted secrets, `ManageFormActions`, the
   Actions tab and tools.
6. **Plugin capabilities.** `form_actions` (separate instance pool, own limits), `form_challenge`,
   the `secret` control and `fp_get_secret`, the Plugins screen's grant list, the reference plugin
   and its end-to-end test.
7. **Widget and migration.** The `form` widget kind and the Newsletter conversion.
8. **Importer.** `form_found` reporting; then, as its own PR, the Jetpack and CF7 mapping (stretch).
9. **Email action** (D7): a generic SMTP `email` action, after the v1 slices above.

Each slice is proven by running the server and admin in a browser (a form submitted with and
without JavaScript, the inbox, an export), not only by tests.

---

## Decisions

Joe accepted all seven as recommended on 2026-12-15. The table keeps each question and the
reasoning behind the answer.

| # | Question | Decided |
| --- | --- | --- |
| D1 | Is a form its **own entity**, embedded by a block and a widget, or inline blocks inside a post's body? | **Entity + embed** (1.1): reuse across pages and widgets is the common case, it gives a stable identity and one inbox for free, and keeps action settings out of Author-editable content. The form's body is still blocks and layouts. |
| D2 | File uploads in v1? | **No.** A separate design (quarantined storage, limits, malware, blob retention). Multipart refused until then. |
| D3 | The Newsletter widget: convert automatically, or leave it for owners to replace? | **Convert automatically, as a closed form**, and drop the kind. Pages look the same; nothing starts collecting addresses unasked. |
| D4 | Default retention, and storing IPs? | **180 days** default (per form: days, forever, or until delivered); spam 7 days; **no IP or user agent stored**. |
| D5 | Where provider credentials live. | **Encrypted, write-only `secret` settings** in the store (admin and MCP can set them), with an environment-variable override. |
| D6 | A submission without the time-to-submit ticket (JavaScript off): accept, or mark suspect? | **Accept**, recording the signal. Marking it suspect would hold back every no-JS visitor's sign-up; the honeypot, rate limits and a challenge plugin cover bots. |
| D7 | Should core ship a generic SMTP `email` action? | **Yes, as slice 9.** SMTP is a protocol, not a provider; plugins can't speak it; most contact forms need a notification. Email APIs stay plugins. |

## Follow-ups outside this design

- **Comment PII reaches capability-zero plugins** through the change-feed bridge (`comment.created`
  carries `author_email` and `author_ip`). Same remedy as 4.3: strip or gate those fields. Worth
  its own issue.
- **Comments have no rate limit or origin check.** The intake guard built in slice 3 (rate
  limiter, trusted proxies, origin check) could protect `POST /api/comments` too.
