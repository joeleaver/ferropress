//! Unit tests of the gate's own scans. The end-to-end gate tests, with a real store, are in
//! `crate::tests::theme_gate`.

use super::css::url_references;
use super::limits::{MAX_TEXT_FILE_BYTES, check_file};
use super::{id_line, line_at_bytes};
use crate::themes::assets::MAX_ASSET_BYTES;
use crate::themes::load::first_line_of_name;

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
