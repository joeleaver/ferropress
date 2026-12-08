# Ferropress — project instructions

Ferropress is a brand-new, Rust-powered CMS: **WordPress-style authoring** over a **static-first hybrid
delivery model** — pre-render content to static HTML, regenerate only changed pages off rhypedb's
change-subscription stream, and serve dynamic bits (semantic search, live comments) as rinch islands.
Keep WordPress's authoring soul; modernize the delivery. (Serving-model rationale + guardrails live in
the `ferropress-serving-model` memory.) Stack: **rhypedb** (typed object DB),
**rinch** (the Rust reactive GUI framework — powers the admin SPA and public-site islands), and
**jkbase** (one recommended self-host target, *not* the substrate). Architecture decisions, the
content/block model, and upstream status live in the project memory — read it before designing.

These instructions OVERRIDE default behavior. Follow them exactly.

Machine-local rules — read-only access to the sibling upstream repos (rinch, jkbase, rhypedb) with
absolute local paths — live in an untracked, git-ignored `CLAUDE.local.md` alongside this file,
imported here so they still load:

@CLAUDE.local.md

## 1. Correctness over speed — always

We have **unlimited time and unlimited budget**. When the choice is between the easy way and the
complete, technically correct way, **the correct way ALWAYS wins.** No shortcuts. No "good enough for
now," no stubbing-around a problem, no deferring correctness for convenience. If the proper fix is
bigger, harder, or slower, do the proper fix anyway. If something can't be done correctly yet, say so
plainly rather than shipping a shortcut.

## 2. UX design: HTML first, then port to rinch

rinch is HTML/CSS under the hood. When designing new UI/UX, prefer to design it in plain HTML/CSS
first (use the **frontend-design** skill), get the structure and visual design right, *then* port it
to rinch. This keeps design iteration fast and decoupled from the framework port.

## 3. Use the rinch skill

Whenever writing or editing rinch code (`rsx!`, `Signal`, `#[component]`, rinch components), invoke
the **`rinch:rinch`** skill. Don't hand-write rinch from memory — let the skill guide correct use of
the macro, reactive signals, props, and state management.

## 4. Core ships no consumer-specific anything — themes included

Ferropress core is a published, general-purpose CMS; the dependency direction only ever runs
consumer project → core, never the reverse. Core must never carry a specific consumer theme
project's name, its assertions on that project's own copy/wording, or any other consumer-specific
content. (Enforced: `xtask -- no-consumer-names-lint`, wired into CI, fails the build if a tracked
file mentions a banned consumer-project name.)

What core DOES ship is a **generic, env-driven external-theme contract checker** — the runtime
module `ferropress_serve::themes::contract` (which the theme-editing validation gate also calls),
run on theme dirs by the `external_theme_*` tests in `crates/ferropress-serve/src/tests/` —
structural checks only (every theme folder loads, so its templates read only the
`theme_settings` options its `[settings]` declares; the `data-fp-*` hook attributes; that `terms`/`archive` context
fields, and a widget in every widget area the theme declares, reach the render somewhere via
injected probe values; no search island is mounted when `features.search` is false), asserting
nothing about any theme's
own copy, class names, or scripts. A theme author (in their OWN project, not this one) points it at
their themes dir (the folder that contains their theme folders) to verify they still honor the
shared render contract. Core's own test run always checks the bundled example theme
(`examples/themes/minimal`); `docs/themes.md` is the theme author's reference:

```sh
FERROPRESS_EXTERNAL_THEME_DIR=/path/to/your-theme-project/theme \
cargo run --manifest-path xtask/Cargo.toml -- theme-contract-check
```

A consumer theme project's OWN specific assertions (its eyebrow copy, empty-state text, chip
class names, script byte-parity against the built-in theme, or anything else specific to that
project's own markup) belong entirely in that project, run from there — never in this repo.
Ferropress's own CI never checks out a consumer theme project.

## 5. How work lands: PRs into `develop`, promotion to `main`

`develop` is the default branch. Every change goes through a reviewed PR into `develop`, which
merges once its per-PR checks (`ci-pass`) are green; each push to `develop` runs the full landing
tier, which posts the `landing` status. `main` moves only by promotion, a fast-forward to a
`develop` commit carrying `landing` (`git push origin <sha>:main`), and releases are tagged on
`main`. Which check runs in which tier, what to run locally before pushing, who watches `develop`
and promotes, and what to do when `develop` goes red: [`docs/ci.md`](docs/ci.md).
