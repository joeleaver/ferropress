//! `dist-repro-check`: the release archive must be byte-identical for one commit
//! wherever it is built.
//!
//! It runs `dist` in this checkout, then again in a copy of the checkout at another
//! path (of another length), and fails unless the two archives are byte-identical.
//! That covers everything the archive holds: the server binary, the islands and
//! admin bundles, and the reference plugins. When they differ, it unpacks both and
//! names each file that differs. The second build also differs in everything else
//! that has leaked a path into the output:
//!
//! * its `CARGO_HOME` is another path: a symlink to the real one, so nothing is
//!   downloaded again, but the registry and git sources rustc compiles sit under a
//!   path that differs. Their paths reach every panic location; [`path_remap`]
//!   keeps them out. So must any path a dependency bakes in itself, with
//!   `env!("CARGO_MANIFEST_DIR")` say, which no flag remaps.
//! * its target and build dirs are its own, fresh ones, so build-script output
//!   (`OUT_DIR`) sits elsewhere too, and nothing compiled by the first build is
//!   reused. Sharing them would not save the compile (the remapping flags name the
//!   two checkouts' and `CARGO_HOME`s' paths, so every crate's rustflags differ),
//!   but it WOULD share the host-side units, which get no rustflags under
//!   `--target`: build scripts and their output would come from the first build,
//!   and any path one of them wrote would match by construction.
//! * it runs no `RUSTC_WRAPPER`: a compiler cache that normalizes paths could hand
//!   it the first build's output, and the check would compare a file with itself.
//!   C compiler cache shims are off `PATH` for both builds, as for every `dist`
//!   ([`crate::compiler_cache`]).
//!
//! Both builds take the archive's file times from this checkout's `HEAD` (or
//! `SOURCE_DATE_EPOCH`), as the copy is not a git repository.
//!
//! The other path the check guards against: cargo hashes a local path package into
//! the `-C metadata` of everything that links it, by its path RELATIVE to the
//! workspace root when the package sits inside that root, and by its ABSOLUTE path
//! when it does not. The hash reaches symbol names, and through them the wasm's
//! function order. So a path dependency outside its workspace's root (the admin
//! workspace's is `crates/Cargo.toml`) makes the output depend on the checkout's
//! location.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::path_remap::{self, CargoEnv};
use crate::{release, repo_root, source_tree};

/// Run `dist` here and in a copy elsewhere; fail if the archives differ.
pub fn dist_repro_check() -> Result<()> {
    let root = repo_root()?;
    let epoch = release::archive_epoch(&root)?;
    let tmp = tempfile::Builder::new()
        .prefix("ferropress-dist-repro-")
        .tempdir()
        .context("creating a temp dir for the second checkout")?;
    let here = release::build_dist(
        &root,
        &CargoEnv::default(),
        &epoch,
        &tmp.path().join("dist-here"),
    )?;

    let mut copy = tmp.path().join("second-checkout");
    // Another length as well as another path, so a path that ends up inside the
    // output also shifts what follows it.
    while copy.as_os_str().len() == root.as_os_str().len() {
        copy.as_mut_os_string().push("-x");
    }
    source_tree::copy_checkout(&root, &copy)?;
    let elsewhere = elsewhere(tmp.path())?;
    let there = release::build_dist(&copy, &elsewhere, &epoch, &tmp.path().join("dist-there"))?;

    let (a, b) = (read(&here)?, read(&there)?);
    if a != b {
        let differences = compare(
            &unpacked_files(&here, &tmp.path().join("unpacked-here"))?,
            &unpacked_files(&there, &tmp.path().join("unpacked-there"))?,
        );
        bail!(
            "the release archive depends on where it is built: built at {} and at {} \
             (with another CARGO_HOME and target dir), it differs in:\n  {}\n\
             Look for a build input that carries an absolute path: a local path \
             dependency outside its workspace's root (see crates/Cargo.toml), a path \
             that xtask/src/path_remap.rs does not remap, or a dependency that bakes \
             one in itself (`env!(\"CARGO_MANIFEST_DIR\")`).",
            root.display(),
            copy.display(),
            if differences.is_empty() {
                "the archive only (its files are identical)".to_owned()
            } else {
                differences.join("\n  ")
            }
        );
    }
    println!(
        "dist-repro-check: OK, the release archive is byte-identical built at {} and at {}",
        root.display(),
        copy.display()
    );
    print!(
        "{}",
        std::fs::read_to_string(here.with_file_name("SHA256SUMS"))?
    );
    Ok(())
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("reading {}", path.display()))
}

/// Unpack `archive` into `dir` and read every file in it.
fn unpacked_files(archive: &Path, dir: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(dir)
        .status()
        .context("failed to run `tar`")?;
    if !status.success() {
        bail!("unpacking {} failed", archive.display());
    }
    let mut files = BTreeMap::new();
    read_tree(dir, dir, &mut files)?;
    Ok(files)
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

/// Every regular file under `dir`, by its path relative to `base`.
fn read_tree(base: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let path: PathBuf = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            read_tree(base, &path, files)?;
        } else if kind.is_file() {
            let name = path.strip_prefix(base)?.to_string_lossy().into_owned();
            files.insert(name, read(&path)?);
        } else {
            bail!("{} is not a regular file or dir", path.display());
        }
    }
    Ok(())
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
            (Some(x), Some(y)) if x.len() == y.len() => differences.push(format!(
                "{name}: {} of its {} bytes differ",
                x.iter().zip(y).filter(|(a, b)| a != b).count(),
                x.len()
            )),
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
        // Same length, other bytes: still a difference, with how many differ.
        let flipped = files(&[("a.js", b"sjx")]);
        assert_eq!(
            compare(&files(&[("a.js", b"jsx")]), &flipped),
            vec!["a.js: 2 of its 3 bytes differ".to_string()]
        );
    }
}
