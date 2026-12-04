use super::{Elsewhere, cleared_on_failure, compare};
use crate::cargo_env::CargoEnv;
use crate::{cargo_meta, path_remap, toolchain};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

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

/// A crate with two binaries. `clean` prints the path of a file its build script
/// generated into `OUT_DIR`: an absolute path under the target or build dir, which
/// only the remapping keeps out of the binary. `leaky` prints its manifest dir,
/// which no flag remaps: the kind of leak the check exists to catch.
const FIXTURE: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname = \"repro-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
         [workspace]\n",
    ),
    (
        "build.rs",
        "fn main() {\n    let out = std::env::var(\"OUT_DIR\").unwrap();\n    \
         std::fs::write(\n        format!(\"{out}/generated.rs\"),\n        \
         \"pub fn generated_at() -> &'static str { file!() }\\n\",\n    )\n    \
         .unwrap();\n}\n",
    ),
    (
        "src/bin/clean.rs",
        "include!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));\n\n\
         fn main() {\n    println!(\"{}\", generated_at());\n}\n",
    ),
    (
        "src/bin/leaky.rs",
        "fn main() {\n    println!(\"{}\", env!(\"CARGO_MANIFEST_DIR\"));\n}\n",
    ),
];

/// Build the fixture in `checkout` as `dist` builds the archive's crates: with
/// `env`, in the checkout, with the path remapping and the real C compilers.
fn build_fixture(checkout: &Path, env: &CargoEnv) -> BTreeMap<String, Vec<u8>> {
    let meta = cargo_meta::read_with(&checkout.join("Cargo.toml"), env, checkout).unwrap();
    let mut command = env.cargo(checkout);
    path_remap::apply(&mut command, env, checkout, &meta).unwrap();
    // No dependencies: nothing to download into the second build's empty CARGO_HOME.
    let status = command
        .args(["build", "--release", "--offline", "--quiet"])
        .status()
        .unwrap();
    assert!(
        status.success(),
        "building the fixture in {}",
        checkout.display()
    );
    ["clean", "leaky"]
        .iter()
        .map(|bin| {
            let path = meta.target_directory.join("release").join(bin);
            (bin.to_string(), std::fs::read(&path).unwrap())
        })
        .collect()
}

/// End to end on a tiny crate: the second build's environment really moves the
/// checkout, the target dir and the toolchain; the remapping keeps the moved
/// target dir out of `clean`; and a path the remapping cannot reach (`leaky`'s)
/// fails the comparison, which names the file.
#[test]
fn a_leaked_path_fails_the_check_and_a_remapped_one_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fixture");
    for (path, text) in FIXTURE {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    // The checkout copy takes the files git lists, so the fixture is a repo.
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .status()
        .unwrap();
    assert!(status.success());
    let scratch = tmp.path().join("scratch");
    std::fs::create_dir(&scratch).unwrap();

    let second = Elsewhere::prepare(&root, &scratch).unwrap();
    assert!(second.checkout.join("src/bin/leaky.rs").is_file());
    let sysroot = toolchain::rustc(&second.env, &second.checkout)
        .unwrap()
        .sysroot;
    assert!(
        sysroot.starts_with(&scratch),
        "the second build runs the toolchain's copy, not {}",
        sysroot.display()
    );

    let here = build_fixture(&root, &CargoEnv::default());
    let there = build_fixture(&second.checkout, &second.env);

    // Only `leaky` differs: `clean`'s generated-file path was remapped.
    let differences = compare(&here, &there);
    assert_eq!(differences.len(), 1, "{differences:?}");
    assert!(differences[0].starts_with("leaky: "), "{differences:?}");
    let remapped = b"/cargo-target/";
    assert!(
        here["clean"].windows(remapped.len()).any(|w| w == remapped),
        "the generated file's path is remapped"
    );
}

#[test]
fn any_failure_clears_the_unproven_archive_and_a_pass_keeps_it() {
    let out = tempfile::tempdir().unwrap();
    let archive = out
        .path()
        .join("ferropress-0.0.0-x86_64-unknown-linux-gnu.tar.gz");
    let write_archive = || {
        std::fs::write(&archive, b"first build").unwrap();
        std::fs::write(out.path().join("SHA256SUMS"), b"sums").unwrap();
    };

    // The second build failing outright, after the first wrote its archive.
    let failed = cleared_on_failure(Some(out.path()), || {
        write_archive();
        anyhow::bail!("the second build failed")
    });
    assert!(format!("{:#}", failed.unwrap_err()).contains("the second build failed"));
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);

    cleared_on_failure(Some(out.path()), || {
        write_archive();
        Ok(())
    })
    .unwrap();
    assert!(archive.is_file());
}

#[test]
fn a_failure_to_clear_is_reported_with_the_failure() {
    let out = tempfile::tempdir().unwrap();
    std::fs::write(out.path().join("someone's notes"), b"not dist's").unwrap();
    let error = cleared_on_failure(Some(out.path()), || anyhow::bail!("mismatch")).unwrap_err();
    let message = format!("{error:#}");
    assert!(
        message.contains("mismatch") && message.contains("clearing"),
        "{message}"
    );
    assert!(out.path().join("someone's notes").is_file());
}
