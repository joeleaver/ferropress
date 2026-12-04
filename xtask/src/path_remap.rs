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
//! | the cargo build dir         | `/cargo-target`    |
//! | the toolchain's `rust-src`  | `/rustc/<commit hash>` |
//!
//! The target and build dirs share a placeholder because the build dir is where
//! `OUT_DIR`s are, laid out the same whether it is the target dir (the default,
//! as in CI) or configured elsewhere (`build.build-dir`): either way a generated
//! file is `/cargo-target/<profile>/build/<package>/<hash>/out/...`.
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
//!
//! Because these flags name machine paths, cargo keeps a `dist` build's artifacts
//! apart from a plain `cargo build --release`'s: the two never share compiled
//! crates (docs/releases.md says more). `-Ztrim-paths` would let them, once stable.
//!
//! C and C++ code that build scripts compile (aws-lc, through the `cc` crate) does
//! the same with `__FILE__`, so the same roots go to the C compiler as
//! `-ffile-prefix-map`, appended to `CFLAGS` and `CXXFLAGS`, which the `cc` crate
//! adds to every compile (after any `TARGET_CFLAGS` or `CFLAGS_<target>`). GCC and
//! Clang both apply the most specific matching map given the order below.
//!
//! A C compiler cache's shims on `PATH` would rewrite those paths again, so these
//! builds name the real C compilers instead ([`compiler_cache`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::cargo_env::{CargoEnv, cargo_home, command_dir};
use crate::cargo_meta::Metadata;
use crate::{compiler_cache, toolchain};

/// What `CARGO_HOME` maps to.
const CARGO_HOME: &str = "/cargo-home";
/// What the checkout's root maps to.
const CHECKOUT: &str = "/checkout";
/// What the cargo target dir and the cargo build dir (`build.build-dir`) map to.
const TARGET_DIR: &str = "/cargo-target";

/// Set up `command` (a `cargo build` of the workspace `meta` describes, in the
/// checkout at `checkout`, run in the dir `command` names) with `env`'s overrides,
/// the path remapping, and the real C compilers rather than a cache's shims.
pub fn apply(
    command: &mut Command,
    env: &CargoEnv,
    checkout: &Path,
    meta: &Metadata,
) -> Result<()> {
    env.apply(command);
    let cwd = command_dir(command)?;
    let rustc = toolchain::rustc(env, &cwd)?;
    let mut roots = vec![
        (cargo_home(env, &cwd)?, CARGO_HOME.to_owned()),
        (checkout.to_path_buf(), CHECKOUT.to_owned()),
        (meta.target_directory.clone(), TARGET_DIR.to_owned()),
    ];
    if let Some(build_dir) = &meta.build_directory {
        roots.push((build_dir.clone(), TARGET_DIR.to_owned()));
    }
    if let Some(hash) = &rustc.commit_hash {
        roots.push((
            rustc.sysroot.join("lib/rustlib/src/rust"),
            format!("/rustc/{hash}"),
        ));
    }
    let pairs = remap_pairs(&roots)?;
    let mut flags = caller_rustflags(env)?;
    flags.extend(
        pairs
            .iter()
            .map(|(from, to)| format!("--remap-path-prefix={from}={to}")),
    );
    command
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .env_remove("RUSTFLAGS");
    let c_flags = c_prefix_maps(&pairs)?;
    for var in ["CFLAGS", "CXXFLAGS"] {
        let mut value = env.var_os(var).unwrap_or_default();
        if !value.is_empty() {
            value.push(" ");
        }
        value.push(&c_flags);
        command.env(var, value);
    }
    compiler_cache::apply(command, env, &rustc.host)
}

/// The `-ffile-prefix-map` flags for `pairs`, space-separated as `CFLAGS` is.
/// The `cc` crate splits `CFLAGS` on whitespace, so a root with whitespace in its
/// path cannot be passed, and is refused rather than left unmapped.
fn c_prefix_maps(pairs: &[(String, String)]) -> Result<String> {
    let mut flags = Vec::new();
    for (from, to) in pairs {
        if from.chars().any(char::is_whitespace) {
            bail!(
                "cannot remap {from} for the C compiler: CFLAGS cannot carry a path with \
                 whitespace; build from a path without any"
            );
        }
        flags.push(format!("-ffile-prefix-map={from}={to}"));
    }
    Ok(flags.join(" "))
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

/// One `(from, to)` remapping per root, plus one for its canonical form where that
/// differs (a symlinked `CARGO_HOME`, say), since cargo may hand the compiler
/// either. rustc and GCC apply the LAST matching map (Clang the longest), so they
/// are ordered from the shallowest path to the deepest: a root inside another (a
/// target dir in the checkout, a `CARGO_HOME` under it) then maps by its own
/// placeholder, whichever order the roots came in.
fn remap_pairs(roots: &[(PathBuf, String)]) -> Result<Vec<(String, String)>> {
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
            // A path listed twice (a build dir that is the target dir) maps once.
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
            Ok((from.to_owned(), to.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{CargoEnv, c_prefix_maps, caller_rustflags, remap_pairs};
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
        let pair = |f: &str, t: &str| (f.to_owned(), t.to_owned());
        assert_eq!(
            remap_pairs(&roots).unwrap(),
            vec![
                pair("/w/checkout", "/c"),
                pair("/w/checkout/.cargo", "/h"),
                pair("/w/checkout/crates/target", "/t"),
            ]
        );
    }

    #[test]
    fn c_flags_map_each_root_and_refuse_whitespace() {
        let pairs = [
            ("/a".to_owned(), "/x".to_owned()),
            ("/a/b".to_owned(), "/y".to_owned()),
        ];
        assert_eq!(
            c_prefix_maps(&pairs).unwrap(),
            "-ffile-prefix-map=/a=/x -ffile-prefix-map=/a/b=/y"
        );
        assert!(c_prefix_maps(&[("/a b".to_owned(), "/x".to_owned())]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_root_is_remapped_by_both_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let pairs = remap_pairs(&[(link.clone(), "/h".to_owned())]).unwrap();
        let canonical = real.canonicalize().unwrap();
        for from in [link, canonical] {
            let from = from.to_str().unwrap().to_owned();
            assert!(pairs.contains(&(from, "/h".to_owned())));
        }
    }

    #[test]
    fn relative_roots_are_refused() {
        assert!(remap_pairs(&[(PathBuf::from("rel"), "/x".to_owned())]).is_err());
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
