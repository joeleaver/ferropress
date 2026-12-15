use super::*;

#[test]
fn a_root_html_file_is_kept_as_typed() {
    assert_eq!(validate_path("/tool.html").unwrap(), "/tool.html");
    assert_eq!(validate_path("  tool.html ").unwrap(), "/tool.html");
    assert_eq!(
        validate_path("/tools/calc-v2.JS").unwrap(),
        "/tools/calc-v2.JS"
    );
}

#[test]
fn well_known_is_the_only_hidden_folder() {
    assert_eq!(
        validate_path("/.well-known/security.txt").unwrap(),
        "/.well-known/security.txt"
    );
    for bad in [
        "/.env.txt",
        "/.git/config.txt",
        "/a/.well-known/x.txt",
        "/.well-known.txt",
        "/a/.hidden.html",
    ] {
        assert!(validate_path(bad).is_err(), "{bad} must be refused");
    }
}

#[test]
fn a_path_must_name_an_allowed_file_type() {
    for bad in [
        "/tool",
        "/tool.php",
        "/tool.exe",
        "/index.html/",
        "/.html",
        "/a/b",
        "/",
    ] {
        assert!(validate_path(bad).is_err(), "{bad} must be refused");
    }
    assert_eq!(
        kind_of("/a/Tool.HTML").unwrap().content_type,
        "text/html; charset=utf-8"
    );
    assert_eq!(kind_of("/f.woff2").unwrap().content_type, "font/woff2");
    assert!(!kind_of("/f.png").unwrap().text);
    assert!(kind_of("/f.svg").unwrap().text);
}

#[test]
fn a_path_holds_nothing_a_url_would_escape() {
    for bad in [
        "/a b.html",
        "/a%20b.html",
        "/caf\u{e9}.html",
        "/a?x=1.html",
        "/a#b.html",
        "/a\\b.html",
        "/a//b.html",
        "/a/../b.html",
        "/a/./b.html",
        "https://example.test/a.html",
    ] {
        assert!(validate_path(bad).is_err(), "{bad} must be refused");
    }
    let ok = validate_path("/A-z_0.9~x.txt").unwrap();
    assert_eq!(
        crate::decode_request_path(&ok).as_deref(),
        Some(ok.as_str())
    );
}

#[test]
fn length_and_depth_are_capped() {
    let long = format!("/{}.txt", "a".repeat(MAX_PATH_BYTES));
    assert!(validate_path(&long).is_err());
    let deep = format!("{}/f.txt", "/d".repeat(MAX_SEGMENTS));
    assert!(validate_path(&deep).is_err());
    let at_limit = format!("{}/f.txt", "/d".repeat(MAX_SEGMENTS - 1));
    assert!(validate_path(&at_limit).is_ok());
}

#[test]
fn text_must_be_utf8_and_size_is_capped() {
    assert!(validate_bytes("/a.html", b"<p>hi</p>").is_ok());
    assert_eq!(
        validate_bytes("/a.html", &[0xff, 0xfe]).unwrap_err().field,
        FILE_FIELD
    );
    // A binary type is never checked for text.
    assert!(validate_bytes("/a.png", &[0xff, 0xfe]).is_ok());
    let big = vec![b'a'; MAX_FILE_BYTES + 1];
    assert_eq!(
        validate_bytes("/a.txt", &big).unwrap_err().field,
        FILE_FIELD
    );
    assert!(validate_bytes("/a.txt", &big[..MAX_FILE_BYTES]).is_ok());
}
