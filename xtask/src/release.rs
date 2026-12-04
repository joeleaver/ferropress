//! Release packaging: `dist` builds everything a self-host install needs and
//! packs it into one versioned archive with its checksums, and
//! `release-version-check` is the release workflow's tag guard.
//!
//! The archive (`ferropress-<version>-x86_64-linux.tar.gz`) unpacks to one
//! top-level dir:
//!
//! ```text
//! ferropress-<version>-x86_64-linux/
//!   ferropress-server        the server binary
//!   islands/                 public-site islands bundle   (--islands-dir)
//!   admin/                   admin SPA bundle             (--admin-dir)
//!   plugins/<name>/          reference plugins            (--plugins-dir)
//!   LICENSE-MIT  LICENSE-APACHE  README.md
//!   toolchain.txt            the toolchain that built it
//! ```
//!
//! Next to it go `<archive>.sha256` and `SHA256SUMS` (both `sha256sum` format).
//! The layout is documented for users in `docs/releases.md`; keep them in step.
//!
//! The archive is byte-identical for one commit wherever it is built: every compile
//! remaps machine-specific paths ([`path_remap`]), and the packing fixes file
//! times, modes and order.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::cargo_env::CargoEnv;
use crate::{cargo_meta, path_remap, repo_root, toolchain, wasm_build};

/// The only target a release archive is built for today.
const TARGET: &str = "x86_64-linux";

/// The package whose version is the release version.
const SERVER_PACKAGE: &str = "ferropress-server";

/// The archive's own README; `{version}` is replaced with the release version.
const ARCHIVE_README: &str = include_str!("../assets/archive-README.md");

/// The archive's record of the toolchain that built it.
const TOOLCHAIN_FILE: &str = "toolchain.txt";

/// Files copied verbatim from the repo root into the archive.
const LICENSE_FILES: &[&str] = &["LICENSE-MIT", "LICENSE-APACHE"];

/// The host workspace's metadata.
fn workspace_metadata() -> Result<cargo_meta::Metadata> {
    cargo_meta::read(&repo_root()?.join("Cargo.toml"))
}

/// The workspace's `ferropress-server` version.
fn server_version(meta: &cargo_meta::Metadata) -> Result<String> {
    Ok(meta
        .packages
        .iter()
        .find(|p| p.name == SERVER_PACKAGE)
        .with_context(|| format!("no `{SERVER_PACKAGE}` package in the workspace"))?
        .version
        .clone())
}

/// Whether `v` is a SemVer 2.0 version: `MAJOR.MINOR.PATCH`, numeric parts
/// without leading zeros, then an optional `-prerelease` and `+build`.
fn is_semver(v: &str) -> bool {
    let (rest, build) = match v.split_once('+') {
        Some((r, b)) => (r, Some(b)),
        None => (v, None),
    };
    let (core, pre) = match rest.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (rest, None),
    };
    let numeric = |s: &str| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
    };
    let ident =
        |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let parts: Vec<&str> = core.split('.').collect();
    let core_ok = parts.len() == 3 && parts.iter().all(|p| numeric(p));
    let pre_ok = pre.is_none_or(|p| {
        p.split('.')
            .all(|id| ident(id) && (!id.bytes().all(|b| b.is_ascii_digit()) || numeric(id)))
    });
    let build_ok = build.is_none_or(|b| b.split('.').all(ident));
    core_ok && pre_ok && build_ok
}

/// The release version a tag names, or why the tag is not a release tag for a
/// workspace at `crate_version`.
fn version_from_tag(tag: &str, crate_version: &str) -> Result<String> {
    let tag = tag.strip_prefix("refs/tags/").unwrap_or(tag);
    let Some(version) = tag.strip_prefix('v') else {
        bail!("release tag {tag:?} must be `v<semver>`, e.g. `v0.1.0`");
    };
    if !is_semver(version) {
        bail!("release tag {tag:?} must be `v<semver>`, e.g. `v0.1.0`");
    }
    if version != crate_version {
        bail!(
            "release tag {tag:?} names version {version}, but `{SERVER_PACKAGE}` is version \
             {crate_version}: bump the workspace version (root Cargo.toml) in a PR first, or \
             tag the commit that has it"
        );
    }
    Ok(version.to_owned())
}

/// `release-version-check <tag>`: fail unless the tag is `v<semver>` and names the
/// `ferropress-server` version. Under GitHub Actions it also writes `version=` and
/// `prerelease=` (a SemVer pre-release such as `0.2.0-rc.1`) to `GITHUB_OUTPUT`.
pub fn version_check(tag: Option<String>) -> Result<()> {
    let tag = tag.context("usage: release-version-check <tag>, e.g. v0.1.0")?;
    let crate_version = server_version(&workspace_metadata()?)?;
    let version = version_from_tag(&tag, &crate_version)?;
    let prerelease = version.split('+').next().unwrap_or("").contains('-');
    if let Some(out) = std::env::var_os("GITHUB_OUTPUT") {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&out)
            .context("opening GITHUB_OUTPUT")?;
        writeln!(f, "version={version}\nprerelease={prerelease}")
            .context("writing GITHUB_OUTPUT")?;
    }
    println!("release-version-check: OK (tag {tag} = {SERVER_PACKAGE} {version})");
    Ok(())
}

/// `dist [--out DIR]`: build the server (release, `--locked`), the islands and
/// admin bundles and the reference plugins, then package them. The output dir
/// (default `<target>/dist`) loses any earlier `dist` output first (and must hold
/// nothing else), then holds exactly the archive, its `.sha256` and `SHA256SUMS`.
pub fn dist(args: &[String]) -> Result<()> {
    let out = match args {
        [] => None,
        [flag, dir] if flag == "--out" => Some(PathBuf::from(dir)),
        _ => bail!("usage: dist [--out DIR]"),
    };
    let root = repo_root()?;
    let out = match out {
        Some(out) => out,
        None => workspace_metadata()?.target_directory.join("dist"),
    };
    let archive = build_dist(&root, &CargoEnv::default(), &archive_epoch(&root)?, &out)?;
    println!("dist: OK -> {}", archive.display());
    print!("{}", std::fs::read_to_string(out.join("SHA256SUMS"))?);
    Ok(())
}

/// Build everything the archive holds from the checkout at `root`, with `env`'s
/// overrides on every cargo invocation, and package it into `out` with file times
/// `epoch`. Returns the archive's path. `dist` builds the repo with no overrides;
/// [`crate::dist_repro`] also builds a copy of it elsewhere.
pub fn build_dist(root: &Path, env: &CargoEnv, epoch: &str, out: &Path) -> Result<PathBuf> {
    let meta = cargo_meta::read_with(&root.join("Cargo.toml"), env, root)?;
    let version = server_version(&meta)?;
    let toolchain = toolchain::record(env, root)?;
    println!(
        "dist: building {} with this toolchain:\n{toolchain}",
        root.display()
    );

    let islands = wasm_build::build_bundle(root, &wasm_build::ISLANDS, env)?;
    let admin = wasm_build::build_bundle(root, &wasm_build::ADMIN, env)?;
    let plugins = wasm_build::build_plugins_in(root, env)?;

    let mut command = env.cargo(root);
    path_remap::apply(&mut command, env, root, &meta)?;
    let status = command
        .args(["build", "--release", "--locked", "-p", SERVER_PACKAGE])
        .status()
        .context("failed to run `cargo build` for the server")?;
    if !status.success() {
        bail!("{SERVER_PACKAGE} release build failed");
    }

    let built = Built {
        server: meta.target_directory.join("release").join(SERVER_PACKAGE),
        bundles: [
            ("islands", islands, &wasm_build::ISLANDS),
            ("admin", admin, &wasm_build::ADMIN),
        ],
        plugins,
        toolchain,
    };
    package(root, &version, &built, epoch, out)
}

/// Where the builds put what the archive holds.
struct Built {
    /// The release server binary.
    server: PathBuf,
    /// Each wasm-bindgen bundle: its dir in the archive, its `dist/`, and the bundle.
    bundles: [(&'static str, PathBuf, &'static wasm_build::Bundle); 2],
    /// `plugins/dist/`, one dir per reference plugin.
    plugins: PathBuf,
    /// The archive's `toolchain.txt` ([`toolchain::record`]).
    toolchain: String,
}

/// Stage the archive dir, pack it reproducibly, and write its checksums. Returns
/// the archive's path.
fn package(root: &Path, version: &str, built: &Built, epoch: &str, out: &Path) -> Result<PathBuf> {
    let name = format!("ferropress-{version}-{TARGET}");
    clear_output_dir(out)?;
    let stage = out.join(".stage");
    let top = stage.join(&name);
    std::fs::create_dir_all(&top).with_context(|| format!("creating {}", top.display()))?;

    copy_file(&built.server, &top.join(SERVER_PACKAGE))?;
    for (dir, src, bundle) in &built.bundles {
        for file in bundle.files() {
            if !src.join(&file).is_file() {
                bail!(
                    "{} has no {file}: the {dir} bundle was not built",
                    src.display()
                );
            }
        }
        copy_tree(src, &top.join(dir))?;
    }
    copy_tree(&built.plugins, &top.join("plugins"))?;
    if std::fs::read_dir(top.join("plugins"))?.next().is_none() {
        bail!(
            "{} is empty: no reference plugin was built",
            built.plugins.display()
        );
    }
    for license in LICENSE_FILES {
        copy_file(&root.join(license), &top.join(license))?;
    }
    std::fs::write(
        top.join("README.md"),
        ARCHIVE_README.replace("{version}", version),
    )
    .context("writing the archive README")?;
    std::fs::write(top.join(TOOLCHAIN_FILE), &built.toolchain)
        .context("writing the archive's toolchain record")?;

    let archive = format!("{name}.tar.gz");
    pack(&stage, &name, &out.join(format!("{name}.tar")), epoch)?;
    std::fs::remove_dir_all(&stage).context("removing the staging dir")?;

    let sum = sha256sum(out, &[&archive])?;
    std::fs::write(out.join(format!("{archive}.sha256")), &sum)?;
    // Every asset of the release; today that is the one archive.
    std::fs::write(out.join("SHA256SUMS"), &sum)?;
    Ok(out.join(archive))
}

/// Whether `name` is a file `dist` writes into its output dir (an archive, its
/// checksum, `SHA256SUMS`, or the staging dir / intermediate tar of a failed run).
fn is_dist_output(name: &str) -> bool {
    name == "SHA256SUMS"
        || name == ".stage"
        || (name.starts_with("ferropress-")
            && [".tar", ".tar.gz", ".tar.gz.sha256"]
                .iter()
                .any(|ext| name.ends_with(ext)))
}

/// Make `out` hold no earlier `dist` output, creating it if missing. Only files
/// `dist` itself writes are removed; anything else there is an error, so a
/// mistaken `--out` (the repo root, a home dir) can never delete someone's files.
pub fn clear_output_dir(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    for entry in std::fs::read_dir(out).with_context(|| format!("reading {}", out.display()))? {
        let path = entry?.path();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !is_dist_output(&name) {
            bail!(
                "{} holds {name:?}, which `dist` did not write: pass an empty or new --out dir",
                out.display()
            );
        }
        if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        }
        .with_context(|| format!("removing {}", path.display()))?;
    }
    Ok(())
}

/// The archive's file mtime: `SOURCE_DATE_EPOCH` when set, else the commit time
/// of `HEAD`.
pub fn archive_epoch(root: &Path) -> Result<String> {
    if let Ok(epoch) = std::env::var("SOURCE_DATE_EPOCH") {
        return Ok(epoch);
    }
    let out = Command::new("git")
        .args(["log", "-1", "--format=%ct"])
        .current_dir(root)
        .output()
        .context("failed to run `git log` for the archive mtime")?;
    if !out.status.success() {
        bail!("`git log` failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

/// Mode of every dir in the archive, and of its one executable, the server binary.
const DIR_MODE: u32 = 0o755;
/// Mode of every other file in the archive.
const FILE_MODE: u32 = 0o644;

/// Give `top` and everything under it the archive's fixed modes: dirs and
/// `top/ferropress-server` [`DIR_MODE`], every other file [`FILE_MODE`]. Staged
/// files otherwise keep the modes the build machine's umask gave them (umask 002
/// makes them group-writable), so the archive's bytes would depend on it.
fn normalize_modes(top: &Path) -> Result<()> {
    fn walk(dir: &Path, server: &Path) -> Result<()> {
        set_mode(dir, DIR_MODE)?;
        for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                walk(&path, server)?;
            } else if kind.is_file() {
                set_mode(&path, if path == server { DIR_MODE } else { FILE_MODE })?;
            } else {
                bail!("{} is not a regular file or dir", path.display());
            }
        }
        Ok(())
    }
    walk(top, &top.join(SERVER_PACKAGE))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting the mode of {}", path.display()))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<()> {
    bail!("`dist` builds a Linux archive with Unix file modes: run it on Linux")
}

/// Pack `stage/<name>` into `tar_path`, then gzip it to `<tar_path>.gz`. Fixed
/// modes ([`normalize_modes`]), GNU tar with sorted names, root ownership and the
/// one mtime `epoch`, and `gzip -n`, so the same inputs give a byte-identical
/// archive whatever the build machine's umask.
fn pack(stage: &Path, name: &str, tar_path: &Path, epoch: &str) -> Result<()> {
    normalize_modes(&stage.join(name))?;
    let status = Command::new("tar")
        .args(["--sort=name", "--owner=0", "--group=0", "--numeric-owner"])
        .arg(format!("--mtime=@{epoch}"))
        .arg("--format=gnu")
        .arg("-C")
        .arg(stage)
        .arg("-cf")
        .arg(tar_path)
        .arg(name)
        .status()
        .context("failed to run `tar` (GNU tar is required)")?;
    if !status.success() {
        bail!("tar failed");
    }
    let status = Command::new("gzip")
        .args(["-n", "-9", "-f"])
        .arg(tar_path)
        .status()
        .context("failed to run `gzip`")?;
    if !status.success() {
        bail!("gzip failed");
    }
    Ok(())
}

/// `sha256sum <files>` run in `dir`, so each line names the bare file name (the
/// form `sha256sum -c` checks next to the downloaded files).
fn sha256sum(dir: &Path, files: &[&str]) -> Result<String> {
    let out = Command::new("sha256sum")
        .args(files)
        .current_dir(dir)
        .output()
        .context("failed to run `sha256sum`")?;
    if !out.status.success() {
        bail!("sha256sum failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8(out.stdout)?)
}

/// Copy one file, keeping its permissions (the server binary stays executable).
fn copy_file(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to)
        .with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Copy the regular files and dirs under `from` into `to` (created). Anything else
/// (a symlink, a socket) is an error: a release archive must not carry a link that
/// points outside it.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("creating {}", to.display()))?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if kind.is_dir() {
            copy_tree(&src, &dst)?;
        } else if kind.is_file() {
            copy_file(&src, &dst)?;
        } else {
            bail!("{} is not a regular file or dir", src.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_dist_output, is_semver, version_from_tag};

    /// Stage a small archive tree whose dirs and files were written under
    /// `umask` (as the build's outputs and `dist`'s own staging would be), pack
    /// it, and return the archive's bytes and its `tar -tv` listing.
    #[cfg(unix)]
    fn pack_under_umask(umask: u32) -> (Vec<u8>, String) {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let (stage, name) = (tmp.path().join(".stage"), "ferropress-0.1.0-x86_64-linux");
        let top = stage.join(name);
        // (path, contents, the mode it was created with before the umask)
        let files: [(&str, &[u8], u32); 4] = [
            ("ferropress-server", b"\x7fELF", 0o777),
            ("README.md", b"# Ferropress", 0o666),
            ("islands/ferropress_islands_bg.wasm", b"\0asm", 0o666),
            // wasm-ld writes its output executable; the archive must not keep that.
            ("plugins/hello/hello.wasm", b"\0asm", 0o777),
        ];
        for (path, bytes, mode) in files {
            let path = top.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode & !umask))
                .unwrap();
        }
        for dir in [&stage, &top, &top.join("islands"), &top.join("plugins")] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o777 & !umask)).unwrap();
        }
        let tar = tmp.path().join(format!("{name}.tar"));
        super::pack(&stage, name, &tar, "1700000000").unwrap();
        let gz = tar.with_extension("tar.gz");
        let listing = std::process::Command::new("tar")
            .args(["--numeric-owner", "-tvzf"])
            .arg(&gz)
            .output()
            .unwrap();
        assert!(listing.status.success());
        (
            std::fs::read(&gz).unwrap(),
            String::from_utf8(listing.stdout).unwrap(),
        )
    }

    #[test]
    #[cfg(unix)]
    fn the_archive_does_not_depend_on_the_umask() {
        let (group_writable, listing) = pack_under_umask(0o002);
        let (default, _) = pack_under_umask(0o022);
        assert!(
            group_writable == default,
            "umask 002 and 022 gave different archives:\n{listing}"
        );
        // Only dirs and the server are executable, and nothing is group- or
        // world-writable.
        for line in listing.lines() {
            let (mode, path) = (&line[..10], line.rsplit(' ').next().unwrap());
            let want = if path.ends_with('/') || path.ends_with("/ferropress-server") {
                if path.ends_with('/') {
                    "drwxr-xr-x"
                } else {
                    "-rwxr-xr-x"
                }
            } else {
                "-rw-r--r--"
            };
            assert_eq!(mode, want, "{line}");
        }
    }

    #[test]
    fn only_dist_output_is_cleared() {
        for ours in [
            "SHA256SUMS",
            ".stage",
            "ferropress-0.1.0-x86_64-linux.tar",
            "ferropress-0.1.0-x86_64-linux.tar.gz",
            "ferropress-0.1.0-x86_64-linux.tar.gz.sha256",
        ] {
            assert!(is_dist_output(ours), "{ours} is dist output");
        }
        for theirs in [
            "Cargo.toml",
            "src",
            ".git",
            "notes.tar.gz",
            "ferropress-server",
        ] {
            assert!(!is_dist_output(theirs), "{theirs} must never be removed");
        }
    }

    #[test]
    fn semver_is_checked_strictly() {
        for ok in [
            "0.1.0",
            "1.2.3",
            "10.0.0-rc.1",
            "1.0.0-alpha-1.2",
            "1.0.0+build.5",
        ] {
            assert!(is_semver(ok), "{ok} is semver");
        }
        for bad in [
            "0.1", "01.0.0", "1.2.3.4", "1.2.x", "1.0.0-", "1.0.0-01", "1.0.0+", "",
        ] {
            assert!(!is_semver(bad), "{bad} is not semver");
        }
    }

    #[test]
    fn the_tag_must_name_the_crate_version() {
        assert_eq!(version_from_tag("v0.1.0", "0.1.0").unwrap(), "0.1.0");
        assert_eq!(
            version_from_tag("refs/tags/v0.1.0", "0.1.0").unwrap(),
            "0.1.0"
        );
        let mismatch = version_from_tag("v0.2.0", "0.1.0").unwrap_err().to_string();
        assert!(
            mismatch.contains("0.2.0") && mismatch.contains("0.1.0"),
            "{mismatch}"
        );
        for bad in ["0.1.0", "v0.1", "version-0.1.0", "v0.1.0.1"] {
            assert!(
                version_from_tag(bad, "0.1.0").is_err(),
                "{bad} must be refused"
            );
        }
    }
}
