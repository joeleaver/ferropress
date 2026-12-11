//! Unit tests of the gate's own scans. The end-to-end gate tests, with a real store, are in
//! `crate::tests::theme_gate`.

use std::time::Duration;

use ferropress_theme::SandboxLimits;

use super::css::url_references;
use super::limits::{MAX_TEXT_FILE_BYTES, check_file};
use super::{Severity, id_line, line_at_bytes, load_issue};
use crate::themes::assets::MAX_ASSET_BYTES;
use crate::themes::files::ThemeFiles;
use crate::themes::host_retry::HOST_RETRY_DELAYS;
use crate::themes::load::{
    LoadStage, first_line_of_name, load_theme_detailed, load_theme_detailed_within,
};

#[test]
fn check_file_accepts_the_tree_files_and_allowed_assets() {
    for (path, bytes) in [
        ("theme.toml", &b"id = \"x\"\n"[..]),
        ("single.html", b"{% extends \"base.html\" %}"),
        ("assets/css/site.css", b"body{}"),
        ("assets/fonts/Body.WOFF2", b"\0\x01"),
        ("assets/img/mark.svg", b"<svg/>"),
    ] {
        assert!(check_file(path, bytes).is_empty(), "{path}");
    }
}

#[test]
fn check_file_refuses_bad_paths_types_sizes_and_encodings() {
    let checks = |path: &str, bytes: &[u8]| -> Vec<String> {
        check_file(path, bytes)
            .into_iter()
            .map(|i| i.check)
            .collect()
    };
    assert_eq!(checks("../theme.toml", b""), ["path"]);
    assert_eq!(checks("README.md", b""), ["path"]);
    assert_eq!(checks("assets/.hidden.css", b""), ["path"]);
    assert_eq!(checks("assets/page.html", b""), ["asset-type"]);
    assert_eq!(checks("assets/feed.XML", b""), ["asset-type"]);
    assert_eq!(checks("assets/run.exe", b""), ["asset-type"]);
    assert_eq!(checks("assets/LICENSE", b""), ["asset-type"]);
    assert_eq!(
        checks("assets/big.png", &vec![0; MAX_ASSET_BYTES as usize + 1]),
        ["asset-size"]
    );
    assert_eq!(
        checks("home.html", &vec![b'a'; MAX_TEXT_FILE_BYTES + 1]),
        ["text-size"]
    );
    assert!(checks("home.html", &vec![b'a'; MAX_TEXT_FILE_BYTES]).is_empty());
    let bad = check_file("base.html", b"ok\nok\n\xff");
    assert_eq!(bad[0].check, "text-encoding");
    assert_eq!(bad[0].line, Some(3));
}

#[test]
fn line_at_bytes_counts_newlines_before_the_offset() {
    assert_eq!(line_at_bytes(b"a\nb\nc", 0), 1);
    assert_eq!(line_at_bytes(b"a\nb\nc", 2), 2);
    assert_eq!(line_at_bytes(b"a\nb\nc", 99), 3);
}

#[test]
fn url_references_skip_comments_and_identifiers_and_unquote() {
    let css = "/* url(gone.png) */\na { background: URL( 'img/a.png' ) }\n\
               b { src: url(\"f.woff2\") format('woff2'), url(x.svg#i); }\n\
               c { mask: myurl(no.png); }\n/* unclosed url(z.png)";
    let refs: Vec<String> = url_references(css).into_iter().map(|(_, r)| r).collect();
    assert_eq!(refs, ["img/a.png", "f.woff2", "x.svg#i"]);
}

#[test]
fn id_line_finds_the_top_level_id_only() {
    assert_eq!(id_line("# a theme\n\nid = \"x\"\n"), Some(3));
    assert_eq!(id_line("name = \"n\"\n[menus]\nid = \"x\"\n"), None);
    assert_eq!(id_line("identity = 1\nid=\"x\""), Some(2));
}

#[test]
fn first_line_of_name_matches_whole_names_only() {
    let source = "{{ theme_settings.accent_color }}\n{{ theme_settings.accent }}\n";
    assert_eq!(first_line_of_name(source, "theme_settings.accent"), Some(2));
    assert_eq!(
        first_line_of_name(source, "theme_settings.accent_color"),
        Some(1)
    );
    assert_eq!(
        first_line_of_name("{{ my_theme_settings.accent }}", "theme_settings.accent"),
        None
    );
    assert_eq!(first_line_of_name(source, "theme_settings.missing"), None);
}

/// The bundled example theme, which ships a `404.html`.
fn example() -> ThemeFiles {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal");
    ThemeFiles::read_dir(&dir).expect("the example theme reads")
}

/// A smoke render the host stalls through every retry (every render stalls for real under a
/// zero wall-clock limit: it has passed before a pool thread takes the render) fails the load as a host failure: no
/// file blamed, not a budget refusal, and a `server-busy` gate issue rather than
/// `render-budget`.
#[test]
fn a_smoke_render_the_host_stalls_is_a_host_failure_not_the_themes() {
    let started = std::time::Instant::now();
    let error = load_theme_detailed_within(
        example(),
        SandboxLimits {
            render_wall_time: Duration::ZERO,
            ..SandboxLimits::default()
        },
    )
    .err()
    .expect("every render stalls, so the theme cannot be checked");
    assert_eq!(error.stage, LoadStage::SmokeRender, "{error:?}");
    assert!(error.host, "{error:?}");
    assert!(!error.budget, "{error:?}");
    assert_eq!((error.path.as_deref(), error.line), (None, None));
    assert!(
        error.message.contains("wall-clock limit") && error.message.contains("server"),
        "{}",
        error.message
    );
    // Retried before giving up: the attempts waited out the retry delays in between.
    let waited: Duration = HOST_RETRY_DELAYS.iter().sum();
    assert!(started.elapsed() >= waited, "{:?}", started.elapsed());

    let issue = load_issue(&error);
    assert_eq!(issue.check, "server-busy", "{issue:?}");
    assert_eq!(issue.severity, Severity::Error);
    assert_eq!(issue.path, None);

    // The same tree loads under the default limits: the failure was never the theme's.
    load_theme_detailed(example()).expect("the example theme loads");
}
