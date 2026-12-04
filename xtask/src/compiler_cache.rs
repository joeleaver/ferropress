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
//! So every shipped build names its host C and C++ compilers, and its linker, by
//! the absolute path of the first `cc` and `c++` on `PATH` that is not a cache
//! ([`compilers`]): `CC_<host>`, `CXX_<host>` (the `cc` crate's form with
//! underscores, `CC_x86_64_unknown_linux_gnu`) and `CARGO_TARGET_<HOST>_LINKER`.
//! They name the host only: a plain `CC` would apply to every target the `cc` crate
//! compiles for, so C code in a wasm32 dependency would be handed the host's gcc.
//! `PATH` itself is left alone. A binary counts as a cache when it is one of [`CACHES`] by name once
//! symlinks are resolved, or is the same file (a hard link) as, or a byte-for-byte
//! copy of, a binary of that name on `PATH`. A copy of a cache whose own binary is
//! nowhere on `PATH` cannot be told from a compiler, and is not caught; nor is a
//! cache this list does not name. A compiler the caller set for the host, in any
//! variable the `cc` crate reads for it ([`compiler_vars`]), and a linker set in
//! `CARGO_TARGET_<HOST>_LINKER`, are used as they are: that is a compiler chosen on
//! purpose. A `target.<host>.linker` in a cargo config file is not: the variable
//! takes precedence over config files, as the rustflags [`crate::path_remap`] sets
//! replace `build.rustflags`. A shipped build is the release container's, which
//! has no cargo config, and its toolchain record names the C compiler's linker
//! ([`crate::toolchain::record`]); to link a `dist` build with another linker, set
//! the variable.
//!
//! The admin's code editor brings C for wasm32 too: its tree-sitter grammars,
//! which the `cc` crate compiles with `clang` (the only compiler that targets
//! wasm32) and archives with the `llvm-ar` beside it. So a build also names the
//! first `clang` and `clang++` on `PATH` that are not caches for
//! `wasm32-unknown-unknown` alone ([`wasm32_compilers`]), unless the caller set a
//! compiler for that target in a variable the `cc` crate reads for it. With no
//! real `clang` on `PATH` none is named: a build with no wasm32 C (the islands, the
//! plugins) needs none, and the admin's then fails in the `cc` crate, saying it
//! found no compiler.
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
    /// The host C compiler as the caller set it, else the real `cc` on `PATH`.
    pub cc: OsString,
    /// The host C++ compiler as the caller set it, else the real `c++` on `PATH`.
    pub cxx: OsString,
}

/// The variables the `cc` crate reads `var` (`CC` or `CXX`) from when compiling for
/// `host` on `host`, in its order: the first set and not empty wins.
fn compiler_vars(var: &str, host: &str) -> [String; 4] {
    [
        format!("{var}_{host}"),
        host_var(var, host),
        format!("HOST_{var}"),
        var.to_owned(),
    ]
}

/// The variables the `cc` crate reads `var` (`CC` or `CXX`) from when compiling for
/// `target`, a target other than the host, in its order.
fn target_compiler_vars(var: &str, target: &str) -> [String; 4] {
    [
        format!("{var}_{target}"),
        host_var(var, target),
        format!("TARGET_{var}"),
        var.to_owned(),
    ]
}

/// The target the admin's C (the code editor's grammars) is compiled for.
pub const WASM32: &str = "wasm32-unknown-unknown";

/// `var` for `host` only, in the `cc` crate's form with underscores.
fn host_var(var: &str, host: &str) -> String {
    format!("{var}_{}", host.replace('-', "_"))
}

/// The compilers a build with `env` runs for `host`: the ones the caller set for
/// it ([`compiler_vars`]), else the first `cc` and `c++` on `env`'s `PATH` that is
/// not a compiler cache.
pub fn compilers(env: &CargoEnv, host: &str) -> Result<Compilers> {
    let path = env.var_os("PATH").unwrap_or_default();
    let caches = cache_binaries(&path);
    let pick = |var: &str, name: &str| -> Result<OsString> {
        if let Some(set) = compiler_vars(var, host).iter().find(|v| !is_unset(env, v)) {
            return Ok(env.var_os(set).unwrap_or_default());
        }
        real_compiler(&path, name, &caches)
            .map(PathBuf::into_os_string)
            .with_context(|| {
                format!(
                    "no `{name}` on PATH that is not a compiler cache's shim: install a C \
                     toolchain, or set {}",
                    host_var(var, host)
                )
            })
    };
    Ok(Compilers {
        cc: pick("CC", "cc")?,
        cxx: pick("CXX", "c++")?,
    })
}

/// The C and C++ compilers a build with `env` runs for [`WASM32`]: for each, the
/// one the caller set for that target, else the first `clang` (`clang++`) on
/// `env`'s `PATH` that is not a compiler cache, else `None`.
pub fn wasm32_compilers(env: &CargoEnv) -> (Option<OsString>, Option<OsString>) {
    let path = env.var_os("PATH").unwrap_or_default();
    let caches = cache_binaries(&path);
    let pick = |var: &str, name: &str| match target_compiler_vars(var, WASM32)
        .iter()
        .find(|v| !is_unset(env, v))
    {
        Some(set) => env.var_os(set),
        None => real_compiler(&path, name, &caches).map(PathBuf::into_os_string),
    };
    (pick("CC", "clang"), pick("CXX", "clang++"))
}

/// Set `command` (a cargo build with `env`, for a `host` toolchain) to compile C
/// and C++ and link with the real compilers, not a cache's shims: the host's, and
/// [`WASM32`]'s where there are real ones.
pub fn apply(command: &mut std::process::Command, env: &CargoEnv, host: &str) -> Result<()> {
    let compilers = compilers(env, host)?;
    command
        .env(host_var("CC", host), &compilers.cc)
        .env(host_var("CXX", host), &compilers.cxx);
    let (wasm_cc, wasm_cxx) = wasm32_compilers(env);
    for (var, compiler) in [("CC", wasm_cc), ("CXX", wasm_cxx)] {
        if let Some(compiler) = compiler {
            command.env(host_var(var, WASM32), compiler);
        }
    }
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
    use super::{WASM32, apply, compilers, wasm32_compilers};
    use crate::cargo_env::CargoEnv;
    use std::ffi::OsStr;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::Path;
    use std::process::Command;

    fn executable(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    const HOST: &str = "x86_64-unknown-linux-gnu";

    /// `PATH` of `dirs`, and no compiler or linker set in any variable.
    fn env_with_path(dirs: &[&Path]) -> CargoEnv {
        let mut env = CargoEnv::default();
        env.set("PATH", std::env::join_paths(dirs).unwrap());
        for var in ["CC", "CXX"] {
            for set in super::compiler_vars(var, HOST) {
                env.remove(&set);
            }
        }
        for var in ["CC", "CXX"] {
            for set in super::target_compiler_vars(var, WASM32) {
                env.remove(&set);
            }
        }
        env.remove("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER");
        env
    }

    /// The value `command` sets `var` to: `None` if it leaves it alone.
    fn set_value(command: &Command, var: &str) -> Option<String> {
        command
            .get_envs()
            .find(|(k, _)| *k == var)
            .and_then(|(_, v)| v)
            .map(|v| v.to_string_lossy().into_owned())
    }

    #[test]
    fn wasm32_gets_the_real_clang_not_a_shim() {
        let tmp = tempfile::tempdir().unwrap();
        let (shims, real) = (tmp.path().join("shims"), tmp.path().join("real"));
        std::fs::create_dir(&shims).unwrap();
        std::fs::create_dir(&real).unwrap();
        executable(&shims.join("kache"), b"the cache");
        for name in ["cc", "c++", "clang", "clang++"] {
            symlink(shims.join("kache"), shims.join(name)).unwrap();
            executable(&real.join(name), name.as_bytes());
        }
        let env = env_with_path(&[&shims, &real]);
        let mut command = Command::new("cargo");
        apply(&mut command, &env, HOST).unwrap();
        let want = |name: &str| Some(real.join(name).to_string_lossy().into_owned());
        assert_eq!(
            set_value(&command, "CC_wasm32_unknown_unknown"),
            want("clang")
        );
        assert_eq!(
            set_value(&command, "CXX_wasm32_unknown_unknown"),
            want("clang++")
        );
        // The host keeps its own compiler: clang is for wasm32 alone.
        assert_eq!(
            set_value(&command, "CC_x86_64_unknown_linux_gnu"),
            want("cc")
        );
    }

    #[test]
    fn without_a_real_clang_no_wasm32_compiler_is_named() {
        let tmp = tempfile::tempdir().unwrap();
        executable(&tmp.path().join("kache"), b"the cache");
        symlink(tmp.path().join("kache"), tmp.path().join("clang")).unwrap();
        executable(&tmp.path().join("cc"), b"cc");
        executable(&tmp.path().join("c++"), b"c++");
        let env = env_with_path(&[tmp.path()]);
        assert_eq!(wasm32_compilers(&env), (None, None));
        let mut command = Command::new("cargo");
        apply(&mut command, &env, HOST).unwrap();
        assert_eq!(set_value(&command, "CC_wasm32_unknown_unknown"), None);
    }

    #[test]
    fn a_wasm32_compiler_the_caller_set_wins_in_the_cc_crates_order() {
        let tmp = tempfile::tempdir().unwrap();
        executable(&tmp.path().join("clang"), b"clang");
        let mut env = env_with_path(&[tmp.path()]);
        for (var, value) in [
            ("CC", "plain"),
            ("TARGET_CC", "target"),
            ("CC_wasm32_unknown_unknown", "underscores"),
            ("CC_wasm32-unknown-unknown", "hyphens"),
        ] {
            env.set(var, value);
            assert_eq!(wasm32_compilers(&env).0, Some(value.into()), "{var}");
        }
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
        let found = compilers(&env, HOST).unwrap();
        assert_eq!(found.cc, real.join("cc"));
        assert_eq!(found.cxx, real.join("c++"));
    }

    #[test]
    fn the_callers_compilers_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut env = env_with_path(&[tmp.path()]);
        env.set("CC", "my-cc");
        env.set("CXX", "my-c++");
        let found = compilers(&env, HOST).unwrap();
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
        assert!(compilers(&env_with_path(&[tmp.path()]), HOST).is_err());
    }

    #[test]
    fn a_compiler_the_caller_set_for_the_host_wins_in_the_cc_crates_order() {
        let tmp = tempfile::tempdir().unwrap();
        let mut env = env_with_path(&[tmp.path()]);
        // Each variable outranks the ones set before it.
        for (var, value) in [
            ("CC", "plain"),
            ("HOST_CC", "host"),
            ("CC_x86_64_unknown_linux_gnu", "underscores"),
            ("CC_x86_64-unknown-linux-gnu", "hyphens"),
        ] {
            env.set(var, value);
            env.set("CXX", "c++");
            assert_eq!(compilers(&env, HOST).unwrap().cc, value);
        }
    }

    #[test]
    fn the_compilers_and_linker_are_pinned_for_the_host_only() {
        let tmp = tempfile::tempdir().unwrap();
        let mut env = env_with_path(&[tmp.path()]);
        env.set("CC", "my-cc");
        env.set("CXX", "my-c++");
        let mut command = Command::new("cargo");
        apply(&mut command, &env, HOST).unwrap();
        let set: Vec<(&OsStr, Option<&OsStr>)> = command.get_envs().collect();
        let value = |var: &str| {
            set.iter()
                .find(|(k, _)| *k == var)
                .map(|(_, v)| v.and_then(OsStr::to_str))
        };
        assert_eq!(value("CC_x86_64_unknown_linux_gnu"), Some(Some("my-cc")));
        assert_eq!(value("CXX_x86_64_unknown_linux_gnu"), Some(Some("my-c++")));
        assert_eq!(
            value("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER"),
            Some(Some("my-cc"))
        );
        // Nothing a wasm32 (or any other target's) compile would pick up.
        for var in [
            "CC",
            "CXX",
            "HOST_CC",
            "HOST_CXX",
            "TARGET_CC",
            "TARGET_CXX",
        ] {
            assert_eq!(value(var), None, "{var} is set");
        }
    }

    #[test]
    fn a_linker_the_caller_set_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut env = env_with_path(&[tmp.path()]);
        env.set("CC", "my-cc");
        env.set("CXX", "my-c++");
        env.set("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER", "my-ld");
        let mut command = Command::new("cargo");
        apply(&mut command, &env, HOST).unwrap();
        assert!(
            !command
                .get_envs()
                .any(|(k, _)| k == "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER")
        );
    }
}
