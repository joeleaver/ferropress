//! Keeping C compiler caches out of the builds whose output ships.
//!
//! A compiler cache such as kache or ccache is often installed as a directory of
//! shims on `PATH`: `cc`, `gcc`, `clang` and so on, each a symlink to the cache's
//! own binary, which runs the real compiler found further down `PATH`. Build
//! scripts that compile C (aws-lc, through the `cc` crate) then run the cache.
//!
//! Such a cache does not just store and replay: to share one cached object between
//! checkouts, kache rewrites the source paths the compiler sees, so `__FILE__` in
//! aws-lc becomes `/kache/cc-root/aws-lc/crypto/mem.c` instead of the
//! `/cargo-home/registry/src/...` path [`crate::path_remap`] maps it to. The server
//! binary a machine with the shims builds then differs from the release
//! container's, which has none.
//!
//! So every shipped build runs with those shim directories taken out of `PATH`, and
//! compiles C with the compiler that is left: the same one the release container
//! runs. A directory counts as a compiler cache's shims when one of the C compiler
//! names in it is a symlink to a binary named after a known cache. A `CC` or `CXX`
//! the caller set is left alone: that is a compiler chosen on purpose.
//!
//! `RUSTC_WRAPPER` is a different matter: rustc's output does not depend on a cache
//! in front of it (the reproducibility check builds its second copy without one,
//! and compares), so the caller's wrapper is kept.

use std::ffi::{OsStr, OsString};
use std::path::Path;

/// File names of compiler-cache binaries whose shims are taken off `PATH`.
const CACHES: &[&str] = &["kache", "ccache", "sccache", "buildcache", "cachepot"];

/// The C and C++ compiler names a cache installs shims under.
const COMPILERS: &[&str] = &["cc", "c++", "gcc", "g++", "clang", "clang++"];

/// `path` (a `PATH` value) without the directories that hold compiler-cache shims.
pub fn path_without_shims(path: &OsStr) -> OsString {
    let kept: Vec<_> = std::env::split_paths(path)
        .filter(|dir| !is_shim_dir(dir))
        .collect();
    // Joining only fails for an entry that contains the separator, which an entry
    // split from a `PATH` cannot.
    std::env::join_paths(kept).unwrap_or_else(|_| path.to_owned())
}

/// Whether `dir` holds a compiler cache's shims: a C compiler name in it is a
/// symlink that resolves to a binary named after a cache.
fn is_shim_dir(dir: &Path) -> bool {
    COMPILERS.iter().any(|name| {
        let shim = dir.join(name);
        let is_link = shim
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink());
        is_link
            && shim.canonicalize().ok().is_some_and(|target| {
                target
                    .file_stem()
                    .and_then(OsStr::to_str)
                    .is_some_and(|stem| CACHES.contains(&stem))
            })
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::path_without_shims;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_cache_shim_dirs_are_dropped() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        let shims = tmp.path().join("shims");
        let tools = tmp.path().join("tools");
        for dir in [&bin, &shims, &tools] {
            std::fs::create_dir(dir).unwrap();
        }
        // A real compiler, a cache binary with its shims, and a dir whose `cc` is a
        // symlink to a compiler (as /usr/bin/cc -> gcc is): only the shims go.
        std::fs::write(bin.join("gcc-14"), b"").unwrap();
        std::fs::write(bin.join("kache"), b"").unwrap();
        symlink(bin.join("kache"), shims.join("cc")).unwrap();
        symlink(bin.join("kache"), shims.join("c++")).unwrap();
        symlink(bin.join("gcc-14"), tools.join("cc")).unwrap();

        let path = std::env::join_paths([&shims, &bin, &tools]).unwrap();
        let kept = path_without_shims(&path);
        assert_eq!(
            std::env::split_paths(&kept).collect::<Vec<_>>(),
            vec![bin, tools]
        );
    }

    #[test]
    fn a_path_without_shims_is_unchanged() {
        let path = std::ffi::OsString::from("/nonexistent/a:/nonexistent/b");
        assert_eq!(path_without_shims(&path), path);
    }
}
