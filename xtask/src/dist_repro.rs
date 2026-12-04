//! `dist-repro-check`: the release archive must be byte-identical for one commit
//! wherever it is built.
//!
//! It runs `dist` in this checkout, then again in a copy of the checkout at another
//! path (of another length), and fails unless the two archives are byte-identical.
//! That covers everything the archive holds: the server binary, the islands and
//! admin bundles, the reference plugins and the toolchain record. When they differ,
//! it unpacks both and names each file that differs. With `--out DIR`, the first
//! build's archive and checksums are written to `DIR`, and left there only if the
//! check passes: the release workflow publishes exactly the bytes it proved.
//!
//! The second build ([`Elsewhere`]) also differs in everything else that could
//! leak a path into the output:
//!
//! * **its `CARGO_HOME`** is a new, empty dir (with only the cargo config files of
//!   the real one copied in, so both builds run with the same settings), into which
//!   cargo downloads every dependency again. The registry and git sources rustc
//!   compiles therefore really sit under another path, not under a symlink to the
//!   first build's, so a build script that resolves its paths (`canonicalize`)
//!   still sees a different one. Their paths reach every panic location;
//!   [`crate::path_remap`] keeps them out. So must any path a dependency bakes in
//!   itself, with `env!("CARGO_MANIFEST_DIR")` say, which no flag remaps.
//! * **its toolchain** is a copy of the first build's at another path (hard links
//!   where possible), run directly (`CARGO`, `RUSTC` and `PATH` name it), with
//!   `RUSTUP_HOME` an empty dir so nothing can reach the first one through
//!   rustup. rustc finds its sysroot from where its binary is, so a path from the
//!   sysroot (the standard library's sources, with `rust-src`) differs too.
//! * **`HOME` and `TMPDIR`** are new, empty dirs.
//! * **its target and build dirs** are its own, fresh ones, so build-script output
//!   (`OUT_DIR`) sits elsewhere too, and nothing compiled by the first build is
//!   reused. Sharing them would not save the compile (the remapping flags name the
//!   two checkouts' and `CARGO_HOME`s' paths, so every crate's rustflags differ),
//!   but it WOULD share the host-side units, which get no rustflags under
//!   `--target`: build scripts and their output would come from the first build,
//!   and any path one of them wrote would match by construction.
//! * **it runs no `RUSTC_WRAPPER`**: a compiler cache that normalizes paths could
//!   hand it the first build's output, and the check would compare a file with
//!   itself. Both builds compile C with the real compilers, never a compiler
//!   cache's shims, as every `dist` does ([`crate::compiler_cache`]).
//!
//! What it cannot vary: the system C compiler, linker and C library, and the
//! `wasm-bindgen` CLI, which both builds run from where they are installed. Their
//! own install paths are fixed by the machine (the release container), so a build
//! that leaked one of those would not be caught here; none of them writes its own
//! path into what it builds.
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

use crate::cargo_env::{CargoEnv, cargo_home};
use crate::{release, repo_root, source_tree, toolchain};

/// `dist-repro-check [--out DIR]`: run `dist` here and in a copy elsewhere; fail if
/// the archives differ.
pub fn dist_repro_check(args: &[String]) -> Result<()> {
    let out = match args {
        [] => None,
        [flag, dir] if flag == "--out" => Some(PathBuf::from(dir)),
        _ => bail!("usage: dist-repro-check [--out DIR]"),
    };
    cleared_on_failure(out.as_deref(), || prove(out.as_deref()))
}

/// Run `check`; if it fails in any way (a build error as much as a mismatch), clear
/// `out` of what `dist` wrote there, so an archive the check did not prove is never
/// left to publish.
fn cleared_on_failure(out: Option<&Path>, check: impl FnOnce() -> Result<()>) -> Result<()> {
    let result = check();
    if let (Err(error), Some(out)) = (&result, out)
        && let Err(clearing) = release::clear_output_dir(out)
    {
        bail!(
            "{error:#}\nand clearing {} of its unproven output failed too: {clearing:#}",
            out.display()
        );
    }
    result
}

/// Build the archive twice and compare, writing the first build's to `out` if given.
fn prove(out: Option<&Path>) -> Result<()> {
    let root = repo_root()?;
    let epoch = release::archive_epoch(&root)?;
    let tmp = tempfile::Builder::new()
        .prefix("ferropress-dist-repro-")
        .tempdir()
        .context("creating a temp dir for the second checkout")?;
    // Set up the second build first, so a problem with it shows before a long build.
    let second = Elsewhere::prepare(&root, tmp.path())?;
    let here_out = out
        .map(Path::to_path_buf)
        .unwrap_or_else(|| tmp.path().join("dist-here"));
    let here = release::build_dist(&root, &CargoEnv::default(), &epoch, &here_out)?;
    let there = release::build_dist(
        &second.checkout,
        &second.env,
        &epoch,
        &tmp.path().join("dist-there"),
    )?;

    if read(&here)? != read(&there)? {
        let differences = compare(
            &unpacked_files(&here, &tmp.path().join("unpacked-here"))?,
            &unpacked_files(&there, &tmp.path().join("unpacked-there"))?,
        );
        bail!(
            "the release archive depends on where it is built: built at {} and at {} \
             (with another CARGO_HOME, toolchain path, HOME and target dir), it differs \
             in:\n  {}\n\
             Look for a build input that carries an absolute path: a local path \
             dependency outside its workspace's root (see crates/Cargo.toml), a path \
             that xtask/src/path_remap.rs does not remap, or a dependency that bakes \
             one in itself (`env!(\"CARGO_MANIFEST_DIR\")`).",
            root.display(),
            second.checkout.display(),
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
        second.checkout.display()
    );
    if let Some(out) = out {
        println!(
            "dist-repro-check: the first build's archive is in {}",
            out.display()
        );
    }
    print!(
        "{}",
        std::fs::read_to_string(here.with_file_name("SHA256SUMS"))?
    );
    Ok(())
}

/// Where the second build runs: a copy of the checkout, and the environment that
/// moves everything else (see the module docs).
pub struct Elsewhere {
    /// The copy of the checkout.
    pub checkout: PathBuf,
    /// Its overrides: `CARGO_HOME`, the toolchain, `HOME`, `TMPDIR`, the target and
    /// build dirs, and no rustc wrapper.
    pub env: CargoEnv,
}

impl Elsewhere {
    /// Copy the checkout at `root`, and the toolchain that builds it, into `tmp`,
    /// and make the second build's dirs there.
    pub fn prepare(root: &Path, tmp: &Path) -> Result<Elsewhere> {
        let mut checkout = tmp.join("second-checkout");
        // Another length as well as another path, so a path that ends up inside the
        // output also shifts what follows it.
        while checkout.as_os_str().len() == root.as_os_str().len() {
            checkout.as_mut_os_string().push("-x");
        }
        source_tree::copy_checkout(root, &checkout)?;

        let first = CargoEnv::default();
        let mut env = CargoEnv::default();

        let new_home = tmp.join("cargo-home-elsewhere");
        mkdir(&new_home)?;
        let real_home = cargo_home(&first, root)?;
        for config in ["config.toml", "config"] {
            let from = real_home.join(config);
            if from.is_file() {
                std::fs::copy(&from, new_home.join(config))
                    .with_context(|| format!("copying {}", from.display()))?;
            }
        }
        env.set("CARGO_HOME", &new_home);

        let sysroot = toolchain::rustc(&first, root)?.sysroot;
        let toolchain = tmp.join("toolchain-elsewhere");
        toolchain::copy_sysroot(&sysroot, &toolchain)?;
        let bin = toolchain.join("bin");
        env.set("CARGO", bin.join("cargo"));
        env.set("RUSTC", bin.join("rustc"));
        let path = first.var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path)))
            .context("the toolchain copy's path cannot go on PATH")?;
        env.set("PATH", path);
        let rustup_home = tmp.join("rustup-home-elsewhere");
        mkdir(&rustup_home)?;
        env.set("RUSTUP_HOME", &rustup_home);
        env.remove("RUSTUP_TOOLCHAIN");
        // cargo puts the toolchain's own `lib` on the dynamic library path of what it
        // runs (xtask, under `cargo run`), and the loader prefers that path to the
        // copied rustc's own: rustc would then load the first toolchain's driver,
        // and take its sysroot from there.
        let dylib_path = first.var_os(DYLIB_PATH).unwrap_or_default();
        let kept: Vec<_> = std::env::split_paths(&dylib_path)
            .filter(|dir| !dir.starts_with(&sysroot))
            .collect();
        env.set(
            DYLIB_PATH,
            std::env::join_paths(kept).context("rebuilding the dynamic library path")?,
        );

        for (var, dir) in [("HOME", "home-elsewhere"), ("TMPDIR", "tmp-elsewhere")] {
            let dir = tmp.join(dir);
            mkdir(&dir)?;
            env.set(var, &dir);
        }

        let target = tmp.join("target");
        env.set("CARGO_TARGET_DIR", &target);
        env.set("CARGO_BUILD_BUILD_DIR", &target);
        // Empty means none, overriding `build.rustc-wrapper` in a cargo config too.
        // `RUSTC_WORKSPACE_WRAPPER` is left as the caller has it: cargo hashes it
        // into the workspace members' `-C metadata` (even when set but empty), so
        // changing it for one build would change their symbols, and it caches
        // nothing.
        env.set("RUSTC_WRAPPER", "");

        let runs = toolchain::rustc(&env, &checkout)?.sysroot;
        if !runs.starts_with(tmp) {
            bail!(
                "the second build would run the toolchain at {}, not its copy at {}",
                runs.display(),
                toolchain.display()
            );
        }
        Ok(Elsewhere { checkout, env })
    }
}

/// The variable the dynamic loader searches before a binary's own library path.
const DYLIB_PATH: &str = "LD_LIBRARY_PATH";

fn mkdir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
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
pub(crate) fn compare(a: &BTreeMap<String, Vec<u8>>, b: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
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
mod tests;
