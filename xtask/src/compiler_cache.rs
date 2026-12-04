//! Keeping C compiler caches out of the builds whose output ships.
//!
//! A compiler cache such as kache or ccache is often installed as shims: `cc`,
//! `gcc`, `clang` and so on, in a dir early on `PATH`, each of them the cache's own
//! binary (a symlink to it, usually, but a hard link or a copy works the same). The
//! shim runs the real compiler found further down `PATH`. Build scripts that compile
//! C (aws-lc, through the `cc` crate) run whatever `cc` is first on `PATH`, and rustc
//! links through it too, so both then run the cache.
//!
//! Such a cache does not just store and replay: to share one cached object between
//! checkouts, kache rewrites the source paths the compiler sees, so `__FILE__` in
//! aws-lc becomes `/kache/cc-root/aws-lc/crypto/mem.c` instead of the
//! `/cargo-home/registry/src/...` path [`crate::path_remap`] maps it to. The server
//! binary a machine with the shims builds then differs from the release
//! container's, which has none.
//!
//! So every shipped build names its C and C++ compilers, and its linker, by the
//! absolute path of the first `cc` and `c++` on `PATH` that is not a cache
//! ([`compilers`]): `CC`, `CXX` and `CARGO_TARGET_<host>_LINKER`. `PATH` itself is
//! left alone. A binary counts as a cache when it is one of [`CACHES`] by name once
//! symlinks are resolved, or is the same file (a hard link) as, or a byte-for-byte
//! copy of, a binary of that name on `PATH`. A copy of a cache whose own binary is
//! nowhere on `PATH` cannot be told from a compiler, and is not caught; nor is a
//! cache this list does not name. A `CC`, `CXX` or linker the caller set is used as
//! it is: that is a compiler chosen on purpose.
//!
//! `RUSTC_WRAPPER` is a different matter: rustc's output does not depend on a cache
//! in front of it (the reproducibility check builds its second copy without one,
//! and compares), so the caller's wrapper is kept.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::cargo_env::{CargoEnv, is_unset};

/// File names of compiler-cache binaries.
const CACHES: &[&str] = &["kache", "ccache", "sccache", "buildcache", "cachepot"];

/// The C and C++ compilers a shipped build runs.
pub struct Compilers {
    /// `CC` as the caller set it, else the real `cc` on `PATH`.
    pub cc: OsString,
    /// `CXX` as the caller set it, else the real `c++` on `PATH`.
    pub cxx: OsString,
}

/// The compilers a build with `env` runs: `CC` and `CXX` if set, else the first
/// `cc` and `c++` on `env`'s `PATH` that is not a compiler cache.
pub fn compilers(env: &CargoEnv) -> Result<Compilers> {
    let path = env.var_os("PATH").unwrap_or_default();
    let caches = cache_binaries(&path);
    let pick = |var: &str, name: &str| -> Result<OsString> {
        if !is_unset(env, var) {
            return Ok(env.var_os(var).unwrap_or_default());
        }
        real_compiler(&path, name, &caches)
            .map(PathBuf::into_os_string)
            .with_context(|| {
                format!(
                    "no `{name}` on PATH that is not a compiler cache's shim: install a C \
                     toolchain, or set {var}"
                )
            })
    };
    Ok(Compilers {
        cc: pick("CC", "cc")?,
        cxx: pick("CXX", "c++")?,
    })
}

/// Set `command` (a cargo build with `env`, for a `host` toolchain) to compile C
/// and C++ and link with the real compilers, not a cache's shims.
pub fn apply(command: &mut std::process::Command, env: &CargoEnv, host: &str) -> Result<()> {
    let compilers = compilers(env)?;
    command.env("CC", &compilers.cc).env("CXX", &compilers.cxx);
    let linker = format!(
        "CARGO_TARGET_{}_LINKER",
        host.to_uppercase().replace(['-', '.'], "_")
    );
    if is_unset(env, &linker) {
        command.env(linker, &compilers.cc);
    }
    Ok(())
}

/// One compiler-cache binary found on `PATH`: its resolved path, and its bytes'
/// length for a cheap first comparison.
struct CacheBinary {
    path: PathBuf,
    len: u64,
}

/// Every binary on `path` named like a compiler cache, resolved.
fn cache_binaries(path: &OsStr) -> Vec<CacheBinary> {
    let mut found: Vec<CacheBinary> = Vec::new();
    for dir in std::env::split_paths(path) {
        for name in CACHES {
            let Ok(resolved) = dir.join(name).canonicalize() else {
                continue;
            };
            let Ok(meta) = resolved.metadata() else {
                continue;
            };
            if meta.is_file() && !found.iter().any(|c| c.path == resolved) {
                found.push(CacheBinary {
                    path: resolved,
                    len: meta.len(),
                });
            }
        }
    }
    found
}

/// The first `name` on `path` that is a file and not a compiler cache.
fn real_compiler(path: &OsStr, name: &str, caches: &[CacheBinary]) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .filter(|candidate| candidate.is_file())
        .find(|candidate| !is_cache(candidate, caches).unwrap_or(true))
        .map(|candidate| std::path::absolute(&candidate).unwrap_or(candidate))
}

/// Whether `candidate` is a compiler cache: by its name once resolved, or as the
/// same file as, or a copy of, one of `caches`.
fn is_cache(candidate: &Path, caches: &[CacheBinary]) -> Result<bool> {
    let resolved = candidate
        .canonicalize()
        .with_context(|| format!("resolving {}", candidate.display()))?;
    let named_like_one = resolved
        .file_stem()
        .and_then(OsStr::to_str)
        .is_some_and(|stem| CACHES.contains(&stem));
    if named_like_one {
        return Ok(true);
    }
    let len = resolved.metadata()?.len();
    for cache in caches.iter().filter(|c| c.len == len) {
        if same_file(&resolved, &cache.path)? {
            return Ok(true);
        }
        let read = |p: &Path| std::fs::read(p).with_context(|| format!("reading {}", p.display()));
        if read(&resolved)? == read(&cache.path)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt as _;
    let (a, b) = (a.metadata()?, b.metadata()?);
    Ok(a.dev() == b.dev() && a.ino() == b.ino())
}

#[cfg(not(unix))]
fn same_file(_a: &Path, _b: &Path) -> Result<bool> {
    anyhow::bail!("`dist` builds a Linux archive: run it on Linux")
}

#[cfg(all(test, unix))]
mod tests {
    use super::compilers;
    use crate::cargo_env::CargoEnv;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::Path;

    fn executable(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// `PATH` of `dirs`, and no `CC` or `CXX`.
    fn env_with_path(dirs: &[&Path]) -> CargoEnv {
        let mut env = CargoEnv::default();
        env.set("PATH", std::env::join_paths(dirs).unwrap());
        env.remove("CC");
        env.remove("CXX");
        env
    }

    #[test]
    fn shims_are_skipped_however_they_are_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = |name: &str| {
            let d = tmp.path().join(name);
            std::fs::create_dir(&d).unwrap();
            d
        };
        let (bin, symlinks, hardlinks, copies, real) = (
            dir("bin"),
            dir("symlinks"),
            dir("hardlinks"),
            dir("copies"),
            dir("real"),
        );
        executable(&bin.join("ccache"), b"the cache");
        symlink(bin.join("ccache"), symlinks.join("cc")).unwrap();
        std::fs::hard_link(bin.join("ccache"), hardlinks.join("cc")).unwrap();
        executable(&copies.join("cc"), b"the cache");
        // The real compiler, through a symlink of its own (as /usr/bin/cc -> gcc).
        executable(&real.join("gcc-14"), b"a compiler");
        symlink(real.join("gcc-14"), real.join("cc")).unwrap();
        executable(&real.join("c++"), b"another compiler");

        let env = env_with_path(&[&symlinks, &hardlinks, &copies, &real, &bin]);
        let found = compilers(&env).unwrap();
        assert_eq!(found.cc, real.join("cc"));
        assert_eq!(found.cxx, real.join("c++"));
    }

    #[test]
    fn the_callers_compilers_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut env = env_with_path(&[tmp.path()]);
        env.set("CC", "my-cc");
        env.set("CXX", "my-c++");
        let found = compilers(&env).unwrap();
        assert_eq!(
            (found.cc.as_os_str(), found.cxx.as_os_str()),
            ("my-cc".as_ref(), "my-c++".as_ref())
        );
    }

    #[test]
    fn only_shims_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        executable(&tmp.path().join("kache"), b"the cache");
        symlink(tmp.path().join("kache"), tmp.path().join("cc")).unwrap();
        assert!(compilers(&env_with_path(&[tmp.path()])).is_err());
    }
}
