//! xtask — Ferropress dev/CI tooling.
//!
//! Subcommands:
//!   * `dep-graph` (alias `dep-graph-lint`) — audit the workspace dependency
//!     graph to enforce the portability invariants (see CLAUDE.md and the
//!     `ferropress-portability` notes):
//!       * `ferropress-core` depends on NO upstream (rhypedb / rinch / jkbase).
//!       * rhypedb edges are allowed per crate ([`RHYPEDB_ALLOWED`]):
//!         `ferropress-store-embedded` (engine/schema/subscribe),
//!         `ferropress-store-remote` (client/wire) and `ferropress-schema-sdl`
//!         (schema). Any other crate, or any other rhypedb crate on one of
//!         these, is a violation.
//!       * rinch crates are chosen on merit, like any upstream, by any crate but
//!         `ferropress-core`; they must all be one git rev, which every tracked
//!         `Cargo.lock` is checked for ([`rinch_rev_lint`]), since the workspace and
//!         the excluded wasm crates lock separately.
//!       * jkbase must never appear in the graph at all.
//!   * `wasm-bindgen-version-lint` — fail unless every tracked `Cargo.lock` locks the same
//!     `wasm-bindgen` and every CI `wasm-bindgen@<version>` CLI pin is that version.
//!   * `build-islands` — compile the excluded `ferropress-islands` wasm `cdylib`
//!     and run `wasm-bindgen` into `crates/ferropress-islands/dist/` (the bundle
//!     the server serves at `/_fp/islands`). See [`wasm_build`].
//!   * `build-admin` — the same, for the excluded `ferropress-admin` admin-SPA
//!     `cdylib` → `crates/ferropress-admin/dist/` (served at `/_fp/admin`).
//!   * `build-plugins` — build the reference plugins into `plugins/dist/<name>/`.
//!   * `dist [--out DIR]` — build all of the above plus the release server binary
//!     and pack the release archive + checksums (default `target/dist/`). See
//!     [`release`] and `docs/releases.md`.
//!   * `dist-repro-check [--out DIR]` — run `dist` here and in a copy of the checkout
//!     at another path, with another `CARGO_HOME`, toolchain path, `HOME` and target
//!     dir, and fail unless the two archives are byte-identical; `--out` keeps the
//!     first build's archive (only if they are). See [`dist_repro`].
//!   * `release-version-check <tag>` — the release workflow's guard: the tag must be
//!     `v<semver>` and name the `ferropress-server` version.
//!   * `theme-contract-check [DIR]` — run ferropress-serve's GENERIC external-theme contract
//!     checker (`cargo test -p ferropress-serve --lib external_theme`) against a real theme
//!     project's dir, given as an argument or via `FERROPRESS_EXTERNAL_THEME_DIR`. Core
//!     carries no dependency on, or knowledge of, any particular consumer theme — this is for
//!     a theme author to run against their OWN project (locally, or in their own CI).
//!   * `rhypedb-server` — install `rhypedb-server` at the workspace's pinned
//!     rhypedb rev into `target/rhypedb-server/` for the remote-store
//!     conformance suite (see [`rhypedb_server`]).
//!   * `no-consumer-names-lint` — self-enforcing guard: fails if any tracked file in this
//!     repo mentions a banned consumer-project name (see [`BANNED_CONSUMER_NAMES`]). Core is
//!     a published, general-purpose CMS; a private consumer project's name must never leak
//!     into it.
//!
//! Run from anywhere:
//!
//! ```text
//! cargo run --manifest-path xtask/Cargo.toml -- dep-graph
//! cargo run --manifest-path xtask/Cargo.toml -- build-islands
//! cargo run --manifest-path xtask/Cargo.toml -- build-admin
//! cargo run --manifest-path xtask/Cargo.toml -- build-plugins
//! cargo run --manifest-path xtask/Cargo.toml -- dist
//! cargo run --manifest-path xtask/Cargo.toml -- dist-repro-check
//! cargo run --manifest-path xtask/Cargo.toml -- theme-contract-check
//! cargo run --manifest-path xtask/Cargo.toml -- no-consumer-names-lint
//! cargo run --manifest-path xtask/Cargo.toml -- rhypedb-server
//! ```
//!
//! The lint uses `cargo metadata --no-deps` so it is fast and offline — it reads
//! the *declared* dependencies of each workspace member without resolving or
//! fetching the (git) upstreams it is auditing.

mod cargo_env;
mod cargo_meta;
mod compiler_cache;
mod dist_repro;
#[cfg(test)]
mod nested_workspace_guard;
mod path_remap;
mod release;
mod rhypedb_server;
mod rinch_rev_lint;
mod source_tree;
mod toolchain;
mod wasm_bindgen_lint;
mod wasm_build;

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// The only (crate, rhypedb crates it may depend on) pairs permitted. The
/// embedded adapter owns the in-process engine; the remote adapter is the only
/// crate that speaks rhypedb's network protocol; schema-sdl only parses SDL.
const RHYPEDB_ALLOWED: &[(&str, &[&str])] = &[
    (
        "ferropress-store-embedded",
        &["rhypedb-engine", "rhypedb-schema", "rhypedb-subscribe"],
    ),
    (
        "ferropress-store-remote",
        &["rhypedb-client", "rhypedb-wire"],
    ),
    ("ferropress-schema-sdl", &["rhypedb-schema"]),
];

/// Whether `krate` may depend on the rhypedb crate `dep`.
fn rhypedb_edge_allowed(krate: &str, dep: &str) -> bool {
    RHYPEDB_ALLOWED
        .iter()
        .any(|(k, deps)| *k == krate && deps.contains(&dep))
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    /// `None` for a normal dependency, else `"dev"` or `"build"`.
    kind: Option<String>,
}

/// Whether a dependency name is an upstream that `ferropress-core` must not carry.
fn is_upstream(dep: &str) -> bool {
    dep.starts_with("rhypedb")
        || dep == "rinch"
        || dep.starts_with("rinch-")
        || dep.starts_with("jkbase")
}

/// Upstreams `ferropress-core` reaches through the workspace crates it builds with
/// (normal and build dependencies, transitively), each with the crate that brings it.
/// Its own direct dependencies are checked in [`dep_graph_lint`]; third-party crates
/// can't name these git upstreams, and the zero-upstream CI leg builds core alone.
fn core_reaches_upstream(packages: &[Package]) -> Vec<(String, String)> {
    let by_name: std::collections::BTreeMap<&str, &Package> =
        packages.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut seen = std::collections::BTreeSet::from(["ferropress-core"]);
    let mut stack = vec!["ferropress-core"];
    let mut found = Vec::new();
    while let Some(name) = stack.pop() {
        let Some(pkg) = by_name.get(name) else {
            continue;
        };
        for dep in pkg
            .dependencies
            .iter()
            .filter(|d| d.kind.as_deref() != Some("dev"))
        {
            let d = dep.name.as_str();
            if name != "ferropress-core" && is_upstream(d) {
                found.push((name.to_owned(), d.to_owned()));
            }
            if by_name.contains_key(d) && seen.insert(d) {
                stack.push(d);
            }
        }
    }
    found
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        // `dep-graph-lint` is the name CI invokes; `dep-graph` is the short form.
        Some("dep-graph") | Some("dep-graph-lint") | None => dep_graph_lint(),
        Some("build-islands") => wasm_build::build_islands(),
        Some("build-admin") => wasm_build::build_admin(),
        Some("build-plugins") => wasm_build::build_plugins(),
        Some("dist") => release::dist(&args.collect::<Vec<_>>()),
        Some("dist-repro-check") => dist_repro::dist_repro_check(&args.collect::<Vec<_>>()),
        Some("release-version-check") => release::version_check(args.next()),
        Some("theme-contract-check") => run_theme_contract_check(args.next()),
        Some("no-consumer-names-lint") => no_consumer_names_lint(),
        Some("wasm-bindgen-version-lint") => wasm_bindgen_lint::run(&repo_root()?),
        Some("rhypedb-server") => rhypedb_server::install(),
        Some(other) => bail!(
            "unknown xtask subcommand {other:?} (expected `dep-graph`, `build-islands`, \
             `build-admin`, `build-plugins`, `dist`, `dist-repro-check`, `release-version-check`, \
             `theme-contract-check`, `no-consumer-names-lint`, `wasm-bindgen-version-lint` or \
             `rhypedb-server`)"
        ),
    }
}

/// The repo root (the directory holding the root `Cargo.toml`), derived from this
/// crate's manifest dir so xtask works regardless of the current directory.
fn repo_root() -> Result<PathBuf> {
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("xtask manifest has no parent directory")?
        .to_path_buf())
}

/// Enforce the dependency-graph invariants. Returns `Ok(())` when clean, or an
/// error listing every violation (so CI fails with a useful message).
fn dep_graph_lint() -> Result<()> {
    // Audit the *root* workspace regardless of the current directory.
    let root_manifest = repo_root()?.join("Cargo.toml");

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(&root_manifest)
        .output()
        .context("failed to run `cargo metadata`")?;

    if !output.status.success() {
        bail!(
            "`cargo metadata` failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let meta: Metadata =
        serde_json::from_slice(&output.stdout).context("failed to parse `cargo metadata` JSON")?;

    let mut violations: Vec<String> = Vec::new();
    let mut audited = 0usize;

    for pkg in &meta.packages {
        if !pkg.name.starts_with("ferropress-") {
            continue;
        }
        audited += 1;

        for dep in &pkg.dependencies {
            let d = dep.name.as_str();
            let is_rhypedb = d.starts_with("rhypedb");
            let is_rinch = d == "rinch" || d.starts_with("rinch-");
            let is_jkbase = d.starts_with("jkbase");

            if is_jkbase {
                violations.push(format!(
                    "`{}` depends on jkbase (`{d}`): jkbase must never appear in the graph",
                    pkg.name
                ));
            }
            if pkg.name == "ferropress-core" && is_rinch {
                violations.push(format!(
                    "`ferropress-core` depends on rinch (`{d}`): the core must carry no upstream"
                ));
            }
            if pkg.name == "ferropress-core" && is_rhypedb {
                violations.push(format!(
                    "`ferropress-core` depends on rhypedb (`{d}`): the core must carry no upstream"
                ));
            }
            if is_rhypedb && !rhypedb_edge_allowed(&pkg.name, d) {
                violations.push(format!(
                    "`{}` depends on rhypedb (`{d}`): the allowed edges are {RHYPEDB_ALLOWED:?}",
                    pkg.name
                ));
            }
        }
    }

    for (through, d) in core_reaches_upstream(&meta.packages) {
        violations.push(format!(
            "`ferropress-core` reaches `{d}` through `{through}`: the core must carry no upstream"
        ));
    }

    if violations.is_empty() {
        println!("dep-graph lint: OK ({audited} ferropress crates audited)");
        rinch_rev_lint::run(&repo_root()?)
    } else {
        for v in &violations {
            eprintln!("  ✗ {v}");
        }
        bail!(
            "dep-graph lint failed with {} violation(s)",
            violations.len()
        );
    }
}

/// Run ferropress-serve's GENERIC external-theme contract checker against a real theme
/// project: the `external_theme_*` tests (`crates/ferropress-serve/src/tests/external_theme*.rs`),
/// which run the `ferropress_serve::themes::contract` checks on every theme in the dir.
///
/// Ferropress core carries NO knowledge of, or dependency on, any particular consumer theme
/// project — the checker is entirely env-driven and structural (hook attributes + injected
/// probe identities), asserting nothing about a consumer's own copy, wording, or class names
/// (see the `ferropress-no-fellstone-in-core` policy: a consumer must depend on core, never
/// the reverse, and no consumer project's name or specifics belong in this repo). A private
/// consumer theme project therefore is NOT checked out by ferropress's own CI — there is
/// nothing here for CI to reach — so this target exists for a THEME AUTHOR to run locally
/// (or wire into THEIR OWN CI) against their own theme dir before relying on the shared
/// render contract. The tests themselves skip cleanly (never fail) when
/// `FERROPRESS_EXTERNAL_THEME_DIR` is unset; this target requires ONE of the two explicitly
/// (a positional arg, or the env var) and errors clearly if neither resolves to a real
/// directory — a human explicitly running `theme-contract-check` wants a real answer, not a
/// quiet no-op.
fn run_theme_contract_check(dir_arg: Option<String>) -> Result<()> {
    let root = repo_root()?;
    let dir = dir_arg
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("FERROPRESS_EXTERNAL_THEME_DIR").map(PathBuf::from))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no theme dir given. Pass it as an argument, or set \
                 FERROPRESS_EXTERNAL_THEME_DIR, pointing at your theme project's themes/ dir \
                 (one subfolder per theme, each a theme.toml + the four canonical templates), \
                 e.g.:\n  \
                 cargo run --manifest-path xtask/Cargo.toml -- theme-contract-check \
                 /path/to/your-theme-project/theme\nor:\n  \
                 FERROPRESS_EXTERNAL_THEME_DIR=/path/to/your-theme-project/theme \\\n  \
                 cargo run --manifest-path xtask/Cargo.toml -- theme-contract-check"
            )
        })?;
    if !dir.is_dir() {
        bail!(
            "FERROPRESS_EXTERNAL_THEME_DIR ({}) is not a directory",
            dir.display()
        );
    }

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = Command::new(&cargo)
        .args(["test", "-p", "ferropress-serve", "--lib", "external_theme"])
        .env("FERROPRESS_EXTERNAL_THEME_DIR", &dir)
        .current_dir(&root)
        .status()
        .context("failed to run `cargo test` for the external-theme contract checker")?;
    if !status.success() {
        bail!(
            "external-theme contract check FAILED against {} — the theme doesn't (or no \
             longer does) honor the shared render contract; see output above",
            dir.display()
        );
    }

    println!("theme-contract-check: OK -> ran against {}", dir.display());
    Ok(())
}

/// Consumer-project names that must never appear in ferropress's own tracked CORE sources
/// (the `ferropress-no-fellstone-in-core` policy: ferropress is a published, general-purpose
/// CMS; a private consumer project's name — or assertions specific to it — must never leak
/// into it, since the dependency direction only ever runs consumer -> core, never the
/// reverse). Add every consumer project here as it appears, so its name can never slip in.
///
/// Each entry names the consumer PROJECT, not the people or accounts behind it: the
/// `joeleaver.com` blog is banned by its domain, because the bare owner name is also the
/// GitHub account that legitimately hosts ferropress and its upstreams
/// (`github.com/joeleaver/rinch` in manifests and lockfiles).
const BANNED_CONSUMER_NAMES: &[&str] = &["fellstone", "joeleaver.com"];

/// The [`BANNED_CONSUMER_NAMES`] entries that `text` mentions, matched case-insensitively.
fn banned_mentions(text: &str) -> Vec<&'static str> {
    let lower = text.to_lowercase();
    BANNED_CONSUMER_NAMES
        .iter()
        .copied()
        .filter(|name| lower.contains(&name.to_lowercase()))
        .collect()
}

/// Self-enforcing guard for the policy above: grep every tracked file in the repo (via `git
/// ls-files`, so it automatically respects `.gitignore` and only checks PUBLISHED content)
/// for a case-insensitive match on any [`BANNED_CONSUMER_NAMES`] entry.
///
/// `xtask/` itself is excluded from the scan — this file has to name the banned terms
/// literally, right here, to define what's banned; a lint that couldn't state its own rule
/// would be untestable. Everything else in the repo (`crates/`, `CLAUDE.md`, `plugins/`,
/// docs, …) — the actual product this repo publishes — is scanned.
fn no_consumer_names_lint() -> Result<()> {
    let root = repo_root()?;
    let output = Command::new("git")
        .args(["ls-files"])
        .current_dir(&root)
        .output()
        .context("failed to run `git ls-files`")?;
    if !output.status.success() {
        bail!(
            "`git ls-files` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let files = String::from_utf8_lossy(&output.stdout);

    let mut violations: Vec<String> = Vec::new();
    let mut scanned = 0usize;
    for rel_path in files.lines() {
        if rel_path.starts_with("xtask/") {
            continue;
        }
        let Ok(bytes) = std::fs::read(root.join(rel_path)) else {
            continue; // listed-but-unreadable (race, submodule, …) — not this lint's job
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue; // a binary asset — nothing to grep
        };
        scanned += 1;
        for name in banned_mentions(text) {
            violations.push(format!("{rel_path}: mentions {name:?}"));
        }
    }

    if violations.is_empty() {
        println!(
            "no-consumer-names lint: OK ({scanned} tracked file(s) scanned, 0 occurrences of \
             {BANNED_CONSUMER_NAMES:?})"
        );
        Ok(())
    } else {
        for v in &violations {
            eprintln!("  ✗ {v}");
        }
        bail!(
            "no-consumer-names lint failed: {} tracked file(s) mention a banned consumer \
             project name (see the ferropress-no-fellstone-in-core policy)",
            violations.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Dependency, Package, banned_mentions, core_reaches_upstream, rhypedb_edge_allowed,
    };

    fn package(name: &str, deps: &[(&str, Option<&str>)]) -> Package {
        Package {
            name: name.to_owned(),
            dependencies: deps
                .iter()
                .map(|(d, kind)| Dependency {
                    name: (*d).to_owned(),
                    kind: kind.map(str::to_owned),
                })
                .collect(),
        }
    }

    #[test]
    fn core_reaching_an_upstream_through_a_workspace_crate_is_caught() {
        let packages = [
            package(
                "ferropress-core",
                &[("serde", None), ("ferropress-a", None)],
            ),
            package("ferropress-a", &[("ferropress-b", Some("build"))]),
            package("ferropress-b", &[("rinch-core", None)]),
            package("ferropress-c", &[("rhypedb-engine", None)]),
        ];
        assert_eq!(
            core_reaches_upstream(&packages),
            [("ferropress-b".to_owned(), "rinch-core".to_owned())]
        );
        // A dev-dependency doesn't ship with core.
        let packages = [
            package("ferropress-core", &[("ferropress-a", Some("dev"))]),
            package("ferropress-a", &[("rinch-core", None)]),
        ];
        assert!(core_reaches_upstream(&packages).is_empty());
    }

    #[test]
    fn consumer_names_are_caught_case_insensitively() {
        assert_eq!(banned_mentions("theme for Fellstone Tales"), ["fellstone"]);
        assert_eq!(
            banned_mentions("deploy notes for https://JoeLeaver.com/blog"),
            ["joeleaver.com"]
        );
        assert_eq!(
            banned_mentions("fellstone and joeleaver.com"),
            ["fellstone", "joeleaver.com"]
        );
    }

    #[test]
    fn the_hosting_github_account_is_not_a_consumer_name() {
        // Manifests and lockfiles name the GitHub account that hosts ferropress and its
        // upstreams; that must never trip the consumer-name lint.
        assert!(
            banned_mentions(
                r#"rinch = { git = "https://github.com/joeleaver/rinch", rev = "8c5da40" }"#
            )
            .is_empty()
        );
        assert!(
            banned_mentions("repository = \"https://github.com/joeleaver/ferropress\"").is_empty()
        );
    }

    #[test]
    fn rhypedb_edges_are_allowed_per_crate() {
        assert!(rhypedb_edge_allowed(
            "ferropress-store-remote",
            "rhypedb-client"
        ));
        assert!(rhypedb_edge_allowed(
            "ferropress-store-remote",
            "rhypedb-wire"
        ));
        assert!(rhypedb_edge_allowed(
            "ferropress-store-embedded",
            "rhypedb-engine"
        ));
        assert!(rhypedb_edge_allowed(
            "ferropress-schema-sdl",
            "rhypedb-schema"
        ));
        // The remote adapter must never pull in the engine, nor the embedded
        // adapter the network client, nor any other crate any rhypedb crate.
        assert!(!rhypedb_edge_allowed(
            "ferropress-store-remote",
            "rhypedb-engine"
        ));
        assert!(!rhypedb_edge_allowed(
            "ferropress-store-embedded",
            "rhypedb-client"
        ));
        assert!(!rhypedb_edge_allowed(
            "ferropress-schema-sdl",
            "rhypedb-wire"
        ));
        assert!(!rhypedb_edge_allowed("ferropress-server", "rhypedb-client"));
    }
}
