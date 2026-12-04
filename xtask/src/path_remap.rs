//! Keeping machine-specific paths out of what the release archive ships.
//!
//! rustc writes source paths into its output: every panic location (`unwrap`,
//! `expect`, indexing, `panic!`) carries the path of the file it is in. For a
//! workspace member that path is relative, but for a registry or git dependency it
//! is absolute, under `CARGO_HOME` (`/home/<user>/.cargo/registry/src/...` on a dev
//! machine, `/usr/local/cargo/...` in the release container). Code that a build
//! script generates into `OUT_DIR` carries the target or build dir the same way. So
//! without remapping, one commit built in two places gives two different binaries.
//!
//! Every build whose output ships (the wasm bundles, the plugins and the server
//! binary) therefore passes `--remap-path-prefix` for each such root, mapping it to
//! a fixed placeholder:
//!
//! | path                        | placeholder        |
//! |-----------------------------|--------------------|
//! | `CARGO_HOME`                | `/cargo-home`      |
//! | the checkout                | `/checkout`        |
//! | the cargo target dir        | `/cargo-target`    |
//! | the cargo build dir         | `/cargo-build-dir` |
//!
//! | the toolchain's `rust-src`  | `/rustc/<commit hash>` |
//!
//! The last one matters because the standard library ships precompiled with its
//! paths as `/rustc/<commit hash>/library/...`, but when the toolchain has the
//! `rust-src` component installed, rustc maps them back to the real files under
//! the sysroot (`~/.rustup/toolchains/<name>/lib/rustlib/src/rust/...`), and std's
//! generic code compiled into a crate then carries that path. Mapping it back gives
//! what a toolchain without `rust-src` (the release container's) writes.
//!
//! The flags go to cargo as `CARGO_ENCODED_RUSTFLAGS`, appended to any rustflags
//! the caller set in `CARGO_ENCODED_RUSTFLAGS` or `RUSTFLAGS`. Setting that variable
//! makes cargo ignore `build.rustflags` and `target.<triple>.rustflags` from config
//! files; that is deliberate, as a shipped build's flags should not come from one
//! machine's cargo config (the repo sets none).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::cargo_meta::Metadata;

/// What `CARGO_HOME` maps to.
const CARGO_HOME: &str = "/cargo-home";
/// What the checkout's root maps to.
const CHECKOUT: &str = "/checkout";
/// What the cargo target dir maps to.
const TARGET_DIR: &str = "/cargo-target";
/// What the cargo build dir (`build.build-dir`) maps to, when it is not the target dir.
const BUILD_DIR: &str = "/cargo-build-dir";

/// Environment overrides for one cargo invocation, on top of this process's
/// environment. `admin-repro-check` uses them to build somewhere else; every other
/// build passes none.
#[derive(Default, Clone)]
pub struct CargoEnv {
    vars: Vec<(OsString, OsString)>,
}

impl CargoEnv {
    /// Set `key` to `value` for the invocation.
    pub fn set(&mut self, key: &str, value: impl Into<OsString>) {
        self.vars.push((key.into(), value.into()));
    }

    /// `key` as the invocation will see it.
    fn var_os(&self, key: &str) -> Option<OsString> {
        self.vars
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var_os(key))
    }

    /// Put the overrides on `command`.
    pub fn apply(&self, command: &mut Command) {
        for (key, value) in &self.vars {
            command.env(key, value);
        }
    }
}

/// Set up `command` (a `cargo build` of the workspace `meta` describes, in the
/// checkout at `checkout`) with `env`'s overrides and the path remapping.
pub fn apply(
    command: &mut Command,
    env: &CargoEnv,
    checkout: &Path,
    meta: &Metadata,
) -> Result<()> {
    env.apply(command);
    let cargo_home = cargo_home(env)?;
    let mut roots = vec![
        (cargo_home, CARGO_HOME.to_owned()),
        (checkout.to_path_buf(), CHECKOUT.to_owned()),
        (meta.target_directory.clone(), TARGET_DIR.to_owned()),
    ];
    if let Some(build_dir) = &meta.build_directory {
        roots.push((build_dir.clone(), BUILD_DIR.to_owned()));
    }
    if let Some(rust_src) = rust_src(env, checkout)? {
        roots.push(rust_src);
    }
    let mut flags = caller_rustflags(env)?;
    flags.extend(remap_flags(&roots)?);
    command
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .env_remove("RUSTFLAGS");
    Ok(())
}

/// The toolchain's `rust-src` dir and the `/rustc/<commit hash>` rustc names it by,
/// for the toolchain that builds `checkout` (its `rust-toolchain.toml` applies).
/// `None` for a toolchain with no commit hash (a local build of rustc), which has
/// no such name to map to.
fn rust_src(env: &CargoEnv, checkout: &Path) -> Result<Option<(PathBuf, String)>> {
    let rustc = env.var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let run = |args: &[&str]| -> Result<String> {
        let mut command = Command::new(&rustc);
        env.apply(&mut command);
        let out = command
            .args(args)
            .current_dir(checkout)
            .output()
            .with_context(|| format!("running rustc {}", args.join(" ")))?;
        if !out.status.success() {
            bail!(
                "rustc {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        String::from_utf8(out.stdout).context("rustc printed non-UTF-8")
    };
    let sysroot = PathBuf::from(run(&["--print", "sysroot"])?.trim());
    let version = run(&["-vV"])?;
    let Some(hash) = version
        .lines()
        .find_map(|l| l.strip_prefix("commit-hash: "))
        .map(str::trim)
        .filter(|h| *h != "unknown")
    else {
        return Ok(None);
    };
    Ok(Some((
        sysroot.join("lib/rustlib/src/rust"),
        format!("/rustc/{hash}"),
    )))
}

/// The `CARGO_HOME` cargo will use: the variable if set (relative to the current
/// dir if relative), else `~/.cargo`.
pub fn cargo_home(env: &CargoEnv) -> Result<PathBuf> {
    if let Some(home) = env.var_os("CARGO_HOME").filter(|h| !h.is_empty()) {
        return Ok(std::env::current_dir()
            .context("reading the current dir")?
            .join(home));
    }
    let home = std::env::home_dir().context("no CARGO_HOME and no home dir")?;
    Ok(home.join(".cargo"))
}

/// The rustflags the caller asked for, which the build keeps: cargo reads
/// `CARGO_ENCODED_RUSTFLAGS` (separated by 0x1f) in preference to `RUSTFLAGS`
/// (separated by whitespace).
fn caller_rustflags(env: &CargoEnv) -> Result<Vec<String>> {
    let utf8 = |name: &str, v: OsString| {
        v.into_string()
            .map_err(|_| anyhow::anyhow!("{name} is not UTF-8"))
    };
    if let Some(encoded) = env.var_os("CARGO_ENCODED_RUSTFLAGS") {
        let encoded = utf8("CARGO_ENCODED_RUSTFLAGS", encoded)?;
        return Ok(encoded
            .split('\x1f')
            .filter(|f| !f.is_empty())
            .map(str::to_owned)
            .collect());
    }
    match env.var_os("RUSTFLAGS") {
        Some(flags) => Ok(utf8("RUSTFLAGS", flags)?
            .split_whitespace()
            .map(str::to_owned)
            .collect()),
        None => Ok(Vec::new()),
    }
}

/// One `--remap-path-prefix=<from>=<to>` per root, plus one for its canonical form
/// where that differs (a symlinked `CARGO_HOME`, say), since cargo may hand rustc
/// either. rustc applies the LAST matching flag, so they are ordered from the
/// shallowest path to the deepest: a root inside another (a target dir in the
/// checkout, a `CARGO_HOME` under it) then maps by its own placeholder, whichever
/// order the roots came in.
fn remap_flags(roots: &[(PathBuf, String)]) -> Result<Vec<String>> {
    let mut pairs: Vec<(PathBuf, &str)> = Vec::new();
    for (path, to) in roots {
        let mut forms = vec![path.clone()];
        if let Ok(canonical) = path.canonicalize()
            && canonical != *path
        {
            forms.push(canonical);
        }
        for from in forms {
            if !from.is_absolute() {
                bail!("cannot remap {}: not an absolute path", from.display());
            }
            // The first root listed wins a tie (a build dir that is the target dir).
            if !pairs.iter().any(|(p, _)| *p == from) {
                pairs.push((from, to.as_str()));
            }
        }
    }
    pairs.sort_by_key(|(from, _)| from.components().count());
    pairs
        .into_iter()
        .map(|(from, to)| {
            let from = from
                .to_str()
                .with_context(|| format!("cannot remap {}: not UTF-8", from.display()))?;
            Ok(format!("--remap-path-prefix={from}={to}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{CargoEnv, caller_rustflags, remap_flags};
    use std::path::PathBuf;

    #[test]
    fn deeper_roots_come_later_so_they_win() {
        let roots = [
            (PathBuf::from("/w/checkout/crates/target"), "/t".to_owned()),
            (PathBuf::from("/w/checkout"), "/c".to_owned()),
            (PathBuf::from("/w/checkout/.cargo"), "/h".to_owned()),
            (
                PathBuf::from("/w/checkout/crates/target"),
                "/dup".to_owned(),
            ),
        ];
        assert_eq!(
            remap_flags(&roots).unwrap(),
            vec![
                "--remap-path-prefix=/w/checkout=/c",
                "--remap-path-prefix=/w/checkout/.cargo=/h",
                "--remap-path-prefix=/w/checkout/crates/target=/t",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_root_is_remapped_by_both_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let flags = remap_flags(&[(link.clone(), "/h".to_owned())]).unwrap();
        let canonical = real.canonicalize().unwrap();
        assert!(flags.contains(&format!("--remap-path-prefix={}=/h", link.display())));
        assert!(flags.contains(&format!("--remap-path-prefix={}=/h", canonical.display())));
    }

    #[test]
    fn relative_roots_are_refused() {
        assert!(remap_flags(&[(PathBuf::from("rel"), "/x".to_owned())]).is_err());
    }

    #[test]
    fn the_callers_rustflags_are_kept() {
        let mut env = CargoEnv::default();
        env.set("CARGO_ENCODED_RUSTFLAGS", "-Ca\x1f-Cb c");
        env.set("RUSTFLAGS", "-Cignored");
        assert_eq!(caller_rustflags(&env).unwrap(), vec!["-Ca", "-Cb c"]);

        let mut env = CargoEnv::default();
        env.set("CARGO_ENCODED_RUSTFLAGS", "");
        env.set("RUSTFLAGS", "-Cignored");
        assert!(caller_rustflags(&env).unwrap().is_empty());
    }
}
