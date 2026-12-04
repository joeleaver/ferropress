//! The wasm builds: the public-site islands bundle, the admin SPA bundle and the
//! reference plugins. Each one compiles a crate EXCLUDED from the host workspace
//! (built in its own workspace, with that workspace's `Cargo.lock` and `target/`:
//! the crate itself for the islands and each plugin, `crates/Cargo.toml` for the
//! admin) for `wasm32-unknown-unknown` in release mode and assembles its output
//! into a `dist/` dir that the server is pointed at.
//!
//! Each compile remaps machine-specific paths ([`path_remap`]), so the output does
//! not depend on where the checkout, `CARGO_HOME` or the target dir live.
//!
//! Every `dist/` is emptied before it is written, so it holds exactly this
//! build's output: a file left over from an earlier build (a renamed bundle, a
//! deleted plugin) never ends up served, or packaged into a release archive.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::cargo_env::CargoEnv;
use crate::path_remap;
use crate::{cargo_meta, repo_root};

/// One wasm-bindgen bundle: an excluded `cdylib` crate and the name its JS and
/// `_bg.wasm` are emitted under.
pub struct Bundle {
    /// The crate's dir, relative to the repo root (`crates/ferropress-islands`).
    pub crate_dir: &'static str,
    /// The cargo package / wasm-bindgen `--out-name` (`ferropress_islands`).
    out_name: &'static str,
}

pub const ISLANDS: Bundle = Bundle {
    crate_dir: "crates/ferropress-islands",
    out_name: "ferropress_islands",
};

pub const ADMIN: Bundle = Bundle {
    crate_dir: "crates/ferropress-admin",
    out_name: "ferropress_admin",
};

impl Bundle {
    /// The files wasm-bindgen emits into the bundle's `dist/`.
    pub fn files(&self) -> [String; 2] {
        [
            format!("{}.js", self.out_name),
            format!("{}_bg.wasm", self.out_name),
        ]
    }
}

/// Build the public-site wasm islands bundle into `crates/ferropress-islands/dist/`
/// (served at `/_fp/islands`).
pub fn build_islands() -> Result<()> {
    build_bundle(&repo_root()?, &ISLANDS, &CargoEnv::default()).map(drop)
}

/// Build the admin SPA wasm bundle into `crates/ferropress-admin/dist/`. The
/// server serves it at `/_fp/admin` and the shell boots `ferropress_admin.js` /
/// `ferropress_admin_bg.wasm`.
pub fn build_admin() -> Result<()> {
    build_bundle(&repo_root()?, &ADMIN, &CargoEnv::default()).map(drop)
}

/// Build the reference plugins into `plugins/dist/` (loaded via `--plugins-dir`).
pub fn build_plugins() -> Result<()> {
    build_plugins_in(&repo_root()?, &CargoEnv::default()).map(drop)
}

/// Compile `bundle`'s `cdylib` in the checkout at `root` for
/// `wasm32-unknown-unknown` (release, `--locked`), then run `wasm-bindgen --target
/// web` to emit the JS + `_bg.wasm` into its `dist/`, which is returned. `root` is
/// the repo root, except for the reproducibility check, which also builds a copy of
/// the checkout made elsewhere, with `env` moving `CARGO_HOME` and the target dir
/// (see [`crate::dist_repro`]).
///
/// The `wasm-bindgen` CLI must match the crate's locked `wasm-bindgen` exactly; a
/// mismatch produces a clear error from the tool. The repo-wide version is
/// enforced by `xtask wasm-bindgen-version-lint`; install the matching CLI with
/// `cargo install wasm-bindgen-cli --version <that version>`.
pub fn build_bundle(root: &Path, bundle: &Bundle, env: &CargoEnv) -> Result<PathBuf> {
    let crate_dir = root.join(bundle.crate_dir);
    let wasm = cargo_build_wasm(root, &crate_dir.join("Cargo.toml"), bundle.crate_dir, env)?;
    let dist = crate_dir.join("dist");
    reset_dir(&dist)?;
    let status = Command::new("wasm-bindgen")
        .args(["--target", "web", "--no-typescript", "--out-name"])
        .arg(bundle.out_name)
        .arg("--out-dir")
        .arg(&dist)
        .arg(&wasm)
        .status()
        .with_context(|| {
            format!(
                "failed to run `wasm-bindgen` for {} — install the matching CLI with \
                 `cargo install wasm-bindgen-cli --version <its locked wasm-bindgen version>`",
                bundle.crate_dir
            )
        })?;
    if !status.success() {
        bail!("wasm-bindgen failed for {}", bundle.crate_dir);
    }

    println!("build {}: OK -> {}", bundle.crate_dir, dist.display());
    Ok(dist)
}

/// Build every reference plugin under `root`'s `plugins/` to
/// `wasm32-unknown-unknown` (release) with `env`'s overrides, and assemble its
/// loadable bundle — `plugin.toml` + the produced wasm — into
/// `plugins/dist/<name>/`, which the server loads via `--plugins-dir`. Returns that
/// `plugins/dist/`.
///
/// A plugin dir qualifies if it has BOTH a `Cargo.toml` and a `plugin.toml`
/// (the `dist` dir itself is skipped). Extism loads raw wasm, so there is no
/// wasm-bindgen step. Plugins are built in name order, so output is stable.
pub fn build_plugins_in(root: &Path, env: &CargoEnv) -> Result<PathBuf> {
    let plugins_dir = root.join("plugins");
    let dist = plugins_dir.join("dist");

    if !plugins_dir.is_dir() {
        println!("build-plugins: no plugins/ dir; nothing to build");
        return Ok(dist);
    }

    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(&plugins_dir).context("reading plugins/")? {
        let dir = entry.context("reading a plugins/ entry")?.path();
        let is_plugin = dir.is_dir()
            && dir.file_name().is_some_and(|n| n != "dist")
            && dir.join("Cargo.toml").exists()
            && dir.join("plugin.toml").exists();
        if is_plugin {
            dirs.push(dir);
        }
    }
    dirs.sort();

    reset_dir(&dist)?;
    for dir in &dirs {
        let name = dir
            .file_name()
            .context("plugin dir has no name")?
            .to_string_lossy()
            .into_owned();

        // 1. Compile to wasm32 (release).
        let wasm = cargo_build_wasm(
            root,
            &dir.join("Cargo.toml"),
            &format!("plugin {name}"),
            env,
        )?;

        // 2. Assemble plugins/dist/<name>/{plugin.toml, <wasm>}.
        let out = dist.join(&name);
        std::fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
        std::fs::copy(dir.join("plugin.toml"), out.join("plugin.toml"))
            .with_context(|| format!("copying plugin.toml for {name}"))?;
        let wasm_file = wasm.file_name().context("wasm path has no file name")?;
        std::fs::copy(&wasm, out.join(wasm_file))
            .with_context(|| format!("copying wasm for {name}"))?;

        println!("  built plugin {name} -> {}", out.display());
    }

    println!(
        "build-plugins: OK ({} plugin(s)) -> {}",
        dirs.len(),
        dist.display()
    );
    Ok(dist)
}

/// `cargo build --release --locked --target wasm32-unknown-unknown` for one
/// excluded crate of the checkout at `root`, with `env`'s overrides and the path
/// remapping, returning the path of the `cdylib` it produced. `--locked`:
/// each of these crates commits its `Cargo.lock`, and a build that would change
/// it is a drift to fix, not to paper over.
///
/// Cargo runs in `root`, as it does for the server, so the same cargo config files
/// apply to every build of the archive, wherever xtask was started from.
///
/// Each excluded crate builds into its workspace's OWN target dir, unless
/// `CARGO_TARGET_DIR` (or `build.target-dir`) points them all at one; cargo
/// metadata says which.
fn cargo_build_wasm(root: &Path, manifest: &Path, what: &str, env: &CargoEnv) -> Result<PathBuf> {
    let meta = cargo_meta::read_with(manifest, env, root)?;
    let mut command = env.cargo(root);
    path_remap::apply(&mut command, env, root, &meta)?;
    let status = command
        .args(["build", "--release", "--locked"])
        .args(["--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(manifest)
        .status()
        .with_context(|| format!("failed to run `cargo build` for {what}"))?;
    if !status.success() {
        bail!("{what}: wasm build failed");
    }
    let wasm = meta
        .target_directory
        .join("wasm32-unknown-unknown/release")
        .join(cdylib_file_name(manifest)?);
    if !wasm.is_file() {
        bail!("{what}: the build produced no {}", wasm.display());
    }
    Ok(wasm)
}

/// Empty `dir` (creating it if missing), so it holds only what is written next.
fn reset_dir(dir: &Path) -> Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
}

/// The file name cargo gives `manifest`'s `cdylib`: the `[lib] name` if set, else
/// the package name, with `-` as `_`, plus `.wasm`. Naming the exact file (rather
/// than taking whatever `.wasm` sits in the release dir) means a stale module left
/// in a cached `target/` by a renamed crate can never be picked up.
fn cdylib_file_name(manifest: &Path) -> Result<String> {
    let text = std::fs::read_to_string(manifest)
        .with_context(|| format!("reading {}", manifest.display()))?;
    let doc: toml::Table =
        toml::from_str(&text).with_context(|| format!("parsing {}", manifest.display()))?;
    cdylib_name_from(&doc).with_context(|| format!("no package name in {}", manifest.display()))
}

fn cdylib_name_from(doc: &toml::Table) -> Option<String> {
    let name_in = |section: &str| {
        doc.get(section)
            .and_then(|t| t.get("name"))
            .and_then(|n| n.as_str())
    };
    let name = name_in("lib").or_else(|| name_in("package"))?;
    Some(format!("{}.wasm", name.replace('-', "_")))
}

#[cfg(test)]
mod tests {
    use super::cdylib_name_from;

    fn parse(s: &str) -> toml::Table {
        toml::from_str(s).expect("valid toml")
    }

    #[test]
    fn the_cdylib_name_follows_cargo() {
        let pkg = parse("[package]\nname = \"ferropress-plugin-wiki\"\n");
        assert_eq!(
            cdylib_name_from(&pkg).as_deref(),
            Some("ferropress_plugin_wiki.wasm")
        );
        let lib = parse("[package]\nname = \"a-b\"\n[lib]\nname = \"c-d\"\n");
        assert_eq!(cdylib_name_from(&lib).as_deref(), Some("c_d.wasm"));
        let none = parse("[lib]\ncrate-type = [\"cdylib\"]\n");
        assert_eq!(cdylib_name_from(&none), None);
    }
}
