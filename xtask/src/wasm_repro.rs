//! `admin-repro-check`: the admin SPA bundle must be byte-identical for one commit
//! wherever it is built, as the release archive that carries it must be.
//!
//! It builds the bundle in this checkout, as `build-admin` and `dist` do, then
//! again in a copy of the checkout at another path (of another length), and fails
//! unless the two `dist/` dirs hold the same files with the same bytes. The second
//! build also differs in everything else that has leaked a path into the output:
//!
//! * its `CARGO_HOME` is another path: a symlink to the real one, so nothing is
//!   downloaded again, but the registry and git sources rustc compiles sit under a
//!   path that differs. Their paths reach every panic location; [`path_remap`]
//!   keeps them out.
//! * its target and build dirs are its own, fresh ones, so build-script output
//!   (`OUT_DIR`) sits elsewhere too, and nothing compiled by the first build is
//!   reused. Sharing them would not save the compile (the remapping flags name the
//!   two checkouts' and `CARGO_HOME`s' paths, so every crate's rustflags differ),
//!   but it WOULD share the host-side units, which get no rustflags under
//!   `--target`: build scripts and their output would come from the first build,
//!   and any path one of them wrote would match by construction.
//! * it runs no `RUSTC_WRAPPER`: a compiler cache that normalizes paths could hand
//!   it the first build's output, and the check would compare a file with itself.
//!
//! The other path the check guards against: cargo hashes a local path package into
//! the `-C metadata` of everything that links it, by its path RELATIVE to the
//! workspace root when the package sits inside that root, and by its ABSOLUTE path
//! when it does not. The hash reaches symbol names, and through them the wasm's
//! function order. So a path dependency outside the admin workspace's root
//! (`crates/Cargo.toml`) makes the bundle depend on the checkout's location.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::path_remap::{self, CargoEnv};
use crate::{repo_root, source_tree, wasm_build};

/// Build the admin bundle here and in a copy elsewhere; fail if they differ.
pub fn admin_repro_check() -> Result<()> {
    let root = repo_root()?;
    let bundle = &wasm_build::ADMIN;
    let here = wasm_build::build_bundle(&root, bundle, &CargoEnv::default())?;

    let tmp = tempfile::Builder::new()
        .prefix("ferropress-admin-repro-")
        .tempdir()
        .context("creating a temp dir for the second checkout")?;
    let mut copy = tmp.path().join("second-checkout");
    // Another length as well as another path, so a path that ends up inside the
    // output also shifts what follows it.
    while copy.as_os_str().len() == root.as_os_str().len() {
        copy.as_mut_os_string().push("-x");
    }
    source_tree::copy_checkout(&root, &copy)?;
    let elsewhere = elsewhere(tmp.path())?;
    let there = wasm_build::build_bundle(&copy, bundle, &elsewhere)?;

    let differences = compare(&read_dir_files(&here)?, &read_dir_files(&there)?);
    if !differences.is_empty() {
        bail!(
            "the {} bundle depends on where it is built: built at {} and at {} (with \
             another CARGO_HOME and target dir), it differs in:\n  {}\n\
             Look for a build input that carries an absolute path: a local path \
             dependency outside its workspace's root (see crates/Cargo.toml), or a \
             path that xtask/src/path_remap.rs does not remap.",
            bundle.crate_dir,
            root.display(),
            copy.display(),
            differences.join("\n  ")
        );
    }
    println!(
        "admin-repro-check: OK, {} is byte-identical built at {} and at {}",
        bundle.crate_dir,
        root.display(),
        copy.display()
    );
    Ok(())
}

/// The environment of the second build: another `CARGO_HOME` path, its own target
/// and build dirs, and no rustc wrapper, all under `tmp`.
fn elsewhere(tmp: &Path) -> Result<CargoEnv> {
    let real_home = path_remap::cargo_home(&CargoEnv::default())?;
    let real_home = real_home
        .canonicalize()
        .with_context(|| format!("resolving CARGO_HOME {}", real_home.display()))?;
    let home = tmp.join("cargo-home-elsewhere");
    symlink_dir(&real_home, &home)?;
    let target = tmp.join("target");
    let mut env = CargoEnv::default();
    env.set("CARGO_HOME", &home);
    env.set("CARGO_TARGET_DIR", &target);
    env.set("CARGO_BUILD_BUILD_DIR", &target);
    // Empty means none, overriding `build.rustc-wrapper` in a cargo config too.
    // `RUSTC_WORKSPACE_WRAPPER` is left as the caller has it: cargo hashes it into
    // the workspace members' `-C metadata` (even when set but empty), so changing
    // it for one build would change their symbols, and it caches nothing.
    env.set("RUSTC_WRAPPER", "");
    Ok(env)
}

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)
        .with_context(|| format!("linking {} to {}", link.display(), target.display()))
}

#[cfg(windows)]
fn symlink_dir(target: &Path, link: &Path) -> Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
        .with_context(|| format!("linking {} to {}", link.display(), target.display()))
}

/// The regular files directly in `dir` (a wasm-bindgen `dist/` is flat), by name.
fn read_dir_files(dir: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_file() {
            bail!(
                "{} holds {name}, which is not a regular file",
                dir.display()
            );
        }
        let bytes = std::fs::read(entry.path())
            .with_context(|| format!("reading {}", entry.path().display()))?;
        files.insert(name, bytes);
    }
    Ok(files)
}

/// One line per file that is missing from either side or differs in its bytes.
fn compare(a: &BTreeMap<String, Vec<u8>>, b: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let mut names: Vec<&String> = a.keys().chain(b.keys()).collect();
    names.sort();
    names.dedup();
    let mut differences = Vec::new();
    for name in names {
        match (a.get(name), b.get(name)) {
            (Some(x), Some(y)) if x == y => {}
            (Some(x), Some(y)) => differences.push(format!(
                "{name}: {} bytes here, {} bytes in the copy",
                x.len(),
                y.len()
            )),
            (Some(_), None) => differences.push(format!("{name}: missing from the copy")),
            (None, Some(_)) => differences.push(format!("{name}: only in the copy")),
            (None, None) => unreachable!("{name} came from one of the maps"),
        }
    }
    differences
}

#[cfg(test)]
mod tests {
    use super::compare;
    use std::collections::BTreeMap;

    fn files(pairs: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
        pairs
            .iter()
            .map(|(n, b)| (n.to_string(), b.to_vec()))
            .collect()
    }

    #[test]
    fn identical_dirs_have_no_differences() {
        let a = files(&[("a.js", b"js"), ("a_bg.wasm", b"\0asm")]);
        assert!(compare(&a, &a.clone()).is_empty());
    }

    #[test]
    fn every_kind_of_difference_is_reported() {
        let here = files(&[("a.js", b"js"), ("a_bg.wasm", b"\0asm1"), ("gone", b"")]);
        let there = files(&[("a.js", b"js"), ("a_bg.wasm", b"\0asm22"), ("new", b"")]);
        assert_eq!(
            compare(&here, &there),
            vec![
                "a_bg.wasm: 5 bytes here, 6 bytes in the copy".to_string(),
                "gone: missing from the copy".to_string(),
                "new: only in the copy".to_string(),
            ]
        );
        // Same length, other bytes: still a difference.
        let flipped = files(&[("a.js", b"sj")]);
        assert_eq!(
            compare(&files(&[("a.js", b"js")]), &flipped),
            vec!["a.js: 2 bytes here, 2 bytes in the copy".to_string()]
        );
    }
}
