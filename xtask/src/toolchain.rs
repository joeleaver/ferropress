//! The toolchain a release build runs: what rustc says about itself, the record of
//! every tool's version that goes into the archive (`toolchain.txt`), and the copy
//! of the toolchain at another path that `dist-repro-check` builds its second
//! archive with.
//!
//! The archive is reproducible for one commit on one toolchain, and the toolchain
//! is more than rustc: aws-lc is C, compiled by the system C compiler, the admin's
//! code-editor grammars are C compiled for wasm32 by clang, and the server binary
//! is linked by the system linker against the system C library's startup objects.
//! So `toolchain.txt` records all of them.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::cargo_env::CargoEnv;
use crate::compiler_cache;

/// What `rustc -vV` and `rustc --print sysroot` say, for the rustc a build runs.
pub struct Rustc {
    /// The whole `rustc -vV` output.
    pub verbose_version: String,
    /// The `host:` triple.
    pub host: String,
    /// The `commit-hash:`, unless the toolchain has none (a local build of rustc).
    pub commit_hash: Option<String>,
    /// The toolchain's root dir.
    pub sysroot: PathBuf,
}

/// Ask the rustc that cargo runs in `cwd` with `env` about itself.
pub fn rustc(env: &CargoEnv, cwd: &Path) -> Result<Rustc> {
    let sysroot = PathBuf::from(output(env.rustc(cwd).args(["--print", "sysroot"]))?.trim());
    let verbose_version = output(env.rustc(cwd).arg("-vV"))?;
    let field = |name: &str| {
        verbose_version
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .map(|v| v.trim().to_owned())
    };
    let host = field("host: ").context("`rustc -vV` names no host")?;
    let commit_hash = field("commit-hash: ").filter(|h| h != "unknown");
    Ok(Rustc {
        verbose_version,
        host,
        commit_hash,
        sysroot,
    })
}

/// Run `command`; its stdout, or an error with its stderr.
fn output(command: &mut Command) -> Result<String> {
    let what = format!("{command:?}");
    let out = command
        .output()
        .with_context(|| format!("failed to run {what}"))?;
    if !out.status.success() {
        bail!("{what} failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    String::from_utf8(out.stdout).with_context(|| format!("{what} printed non-UTF-8"))
}

/// The first line `program args` prints (on stdout, else stderr).
fn first_line(
    program: impl AsRef<std::ffi::OsStr>,
    args: &[&str],
    env: &CargoEnv,
) -> Result<String> {
    let mut command = Command::new(program);
    env.apply(&mut command);
    let what = format!("{command:?} {}", args.join(" "));
    let out = command
        .args(args)
        .output()
        .with_context(|| format!("failed to run {what}"))?;
    if !out.status.success() {
        bail!("{what} failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    let text = if out.stdout.is_empty() {
        out.stderr
    } else {
        out.stdout
    };
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned())
}

/// The `toolchain.txt` the archive carries: every tool whose version can change
/// the archive's bytes, as the build in `checkout` with `env` runs it. It names
/// versions, not paths, so the two builds of `dist-repro-check` write the same.
pub fn record(env: &CargoEnv, checkout: &Path) -> Result<String> {
    let rustc = rustc(env, checkout)?;
    let cargo = output(env.cargo(checkout).arg("-V"))?;
    let compilers = compiler_cache::compilers(env, &rustc.host)?;
    let cc = first_line(&compilers.cc, &["--version"], env)?;
    let cxx = first_line(&compilers.cxx, &["--version"], env)?;
    // The linker the C compiler runs (`ld`, unless it names another).
    let ld = first_line(&compilers.cc, &["-print-prog-name=ld"], env)?;
    let ld = first_line(ld, &["--version"], env)?;
    let libc = first_line("getconf", &["GNU_LIBC_VERSION"], env)?;
    let wasm_bindgen = first_line("wasm-bindgen", &["--version"], env)?;
    // The admin cannot build without one, so a record needs it too.
    let wasm_cc = compiler_cache::wasm32_compilers(env).0.context(
        "no `clang` on PATH that is not a compiler cache's shim: the admin's code editor \
         compiles C for wasm32, so install clang (and llvm, for llvm-ar), or set \
         CC_wasm32_unknown_unknown",
    )?;
    let wasm_cc = first_line(&wasm_cc, &["--version"], env)?;
    let mut text = String::from(
        "The toolchain this archive was built with. Built from the same commit with\n\
         the same toolchain, the archive is byte-identical (see docs/releases.md).\n\n",
    );
    text.push_str("rustc -vV:\n");
    for line in rustc.verbose_version.lines() {
        text.push_str(&format!("  {line}\n"));
    }
    for (what, version) in [
        ("cargo", cargo.trim()),
        ("wasm-bindgen", wasm_bindgen.as_str()),
        ("C compiler", cc.as_str()),
        ("C++ compiler", cxx.as_str()),
        ("wasm32 C compiler", wasm_cc.as_str()),
        ("linker", ld.as_str()),
        ("C library", libc.as_str()),
    ] {
        text.push_str(&format!("{what}: {version}\n"));
    }
    Ok(text)
}

/// Copy the toolchain at `sysroot` to `dest` (which must not exist), so a build
/// can run it from another path: rustc finds its sysroot, and its own libraries,
/// relative to where its binary is. Hard links where the file system allows
/// (cheap, and still another path), else a full copy.
///
/// Only a rustup toolchain (a dir in a `toolchains/` dir, holding its own `cargo`)
/// can be copied: a system rustc's sysroot is `/usr`.
pub fn copy_sysroot(sysroot: &Path, dest: &Path) -> Result<()> {
    let is_rustup = sysroot
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "toolchains");
    if !is_rustup || !sysroot.join("bin/cargo").is_file() || !sysroot.join("bin/rustc").is_file() {
        bail!(
            "the toolchain at {} is not a rustup toolchain: dist-repro-check builds its \
             second archive with a copy of the toolchain at another path, and can only \
             copy a rustup one",
            sysroot.display()
        );
    }
    let linked = Command::new("cp")
        .arg("-al")
        .arg(sysroot)
        .arg(dest)
        .output()
        .context("failed to run `cp`")?;
    if linked.status.success() {
        return Ok(());
    }
    // Another file system: hard links cannot cross it.
    if dest.exists() {
        std::fs::remove_dir_all(dest).with_context(|| format!("removing {}", dest.display()))?;
    }
    let status = Command::new("cp")
        .arg("-a")
        .arg(sysroot)
        .arg(dest)
        .status()
        .context("failed to run `cp`")?;
    if !status.success() {
        bail!("copying {} to {} failed", sysroot.display(), dest.display());
    }
    Ok(())
}
