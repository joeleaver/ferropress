use super::*;

fn local(path: &str) -> Destination {
    Destination::Local {
        path: path.to_owned(),
        suffix: String::new(),
    }
}

#[test]
fn normalize_is_slash_canonical() {
    assert_eq!(normalize_path("/about/team/"), "/about/team");
    assert_eq!(normalize_path("about/team"), "/about/team");
    assert_eq!(normalize_path("/about/team"), "/about/team");
    assert_eq!(normalize_path("/"), "/");
    assert_eq!(normalize_path(""), "/");
}

#[test]
fn lookup_key_decodes_a_request_path_once_into_the_escaped_form() {
    let key = |p: &str| lookup_key(p).expect(p);
    assert_eq!(key("/caf%C3%A9/"), "/café");
    assert_eq!(key("/wp/sms-opt-in/"), "/wp/sms-opt-in");
    assert_eq!(key("/my%20old%20page"), "/my%20old%20page");
    assert_eq!(key("/x%3Fy"), "/x%3Fy");
    assert_eq!(key("/a%23b"), "/a%23b");
    // A request for the literal path `/a%41` (sent as `/a%2541`) is not `/aA`.
    assert_eq!(key("/a%2541"), "/a%2541");
    assert_eq!(key("/a%41"), "/aA");
    // Escapes that aren't UTF-8 match nothing, never a panic: not the literal `/bad%25FF`.
    assert_eq!(lookup_key("/bad%FF"), None);
    // Hex digits in either case, and raw UTF-8, key the same row.
    assert_eq!(key("/caf%c3%a9"), "/café");
    assert_eq!(key("/café"), "/café");
    // Double-encoded: the literal text `%C3%A9`, kept in the escaped form.
    assert_eq!(key("/caf%25C3%25A9"), "/caf%25C3%25A9");
    // An encoded `/` is never a separator: it matches nothing, not the row at `/a/b`.
    assert_eq!(lookup_key("/a%2Fb"), None);
    assert_eq!(lookup_key("/a%2fb"), None);
}

#[test]
fn the_escaped_form_escapes_only_what_the_field_rules_would_misread() {
    assert_eq!(path_from_decoded("/a%41"), "/a%2541");
    assert_eq!(path_from_decoded("/caf\u{e9}/"), "/caf\u{e9}");
    assert_eq!(path_from_decoded("/my old?#"), "/my%20old%3F%23");
    assert_eq!(path_from_decoded("/nb\u{a0}sp"), "/nb%C2%A0sp");
    assert_eq!(path_from_decoded("/tab\there"), "/tab%09here");
    assert_eq!(path_from_decoded("about/"), "/about");
}

#[test]
fn a_source_is_stored_in_the_escaped_form_without_its_trailing_slash() {
    assert_eq!(
        validate_source("/wp/sms-opt-in/").unwrap(),
        "/wp/sms-opt-in"
    );
    assert_eq!(validate_source("  /old  ").unwrap(), "/old");
    assert_eq!(validate_source("/caf%C3%A9").unwrap(), "/café");
    assert_eq!(validate_source("/café").unwrap(), "/café");
    assert_eq!(validate_source("/caf\u{e9}/").unwrap(), "/café");
    assert_eq!(
        validate_source("/my%20old%20page/").unwrap(),
        "/my%20old%20page"
    );
    assert_eq!(validate_source("/a%2541").unwrap(), "/a%2541");
    assert_eq!(validate_source("/a%41").unwrap(), "/aA");
    assert_eq!(validate_source("/x%3Fy").unwrap(), "/x%3Fy");
    assert_eq!(validate_source("/x%23y").unwrap(), "/x%23y");
    assert_eq!(validate_source("/100%25").unwrap(), "/100%25");
    // A double-encoded slash is the literal text `%2F`, which a path may hold.
    assert_eq!(validate_source("/a%252Fb").unwrap(), "/a%252Fb");
}

#[test]
fn a_source_must_be_a_plain_local_path() {
    for bad in [
        "",
        "   ",
        "old",
        "//evil.example/x",
        "https://example.com/old",
        "HTTP://example.com/old",
        "/",
        "//",
        "/a?b=1",
        "/a#top",
        "/a b",
        "/a\tb",
        "/a//b",
        "/a/../b",
        "/./a",
        "/bad%FF",
        "/ctl%07",
        "/a%2Fb",
        "/a%2fb",
    ] {
        let err = validate_source(bad).expect_err(bad);
        assert_eq!(err.field, FROM_FIELD, "{bad}");
    }
    let long = format!("/{}", "a".repeat(MAX_REDIRECT_CHARS));
    assert!(validate_source(&long).is_err());
}

#[test]
fn the_root_is_refused_as_a_source_only() {
    assert!(validate_source("/").is_err());
    assert_eq!(parse_destination("/").unwrap(), local("/"));
}

#[test]
fn a_local_destination_keeps_its_query_and_fragment() {
    let d = parse_destination("/new-page/?utm=x#top").unwrap();
    assert_eq!(
        d,
        Destination::Local {
            path: "/new-page".to_owned(),
            suffix: "?utm=x#top".to_owned(),
        }
    );
    assert_eq!(d.stored(), "/new-page?utm=x#top");
    assert_eq!(d.location(), "/new-page?utm=x#top");
    assert_eq!(d.local_path(), Some("/new-page"));
}

#[test]
fn a_local_location_is_percent_encoded() {
    let d = parse_destination("/café?q=é").unwrap();
    assert_eq!(d.stored(), "/café?q=é");
    assert_eq!(d.location(), "/caf%C3%A9?q=%C3%A9");
}

#[test]
fn an_external_destination_is_an_absolute_http_url() {
    let d = parse_destination("https://Example.com/a?b=c").unwrap();
    assert_eq!(
        d,
        Destination::External("https://example.com/a?b=c".to_owned())
    );
    assert_eq!(d.local_path(), None);
    assert_eq!(d.location(), "https://example.com/a?b=c");
    assert!(parse_destination("http://example.com").is_ok());
}

#[test]
fn other_destinations_are_refused() {
    for bad in [
        "",
        "new-page",
        "//evil.example/x",
        "javascript:alert(1)",
        "data:text/html,x",
        "ftp://example.com/",
        "mailto:a@example.com",
        "https://",
        "/a b",
        "/a//b",
        "/../etc",
        "https://exa mple.com",
    ] {
        let err = parse_destination(bad).expect_err(bad);
        assert_eq!(err.field, TO_FIELD, "{bad}");
    }
}

#[test]
fn a_stored_destination_that_does_not_parse_stays_on_the_site() {
    assert_eq!(Destination::from_stored("company"), local("/company"));
    assert_eq!(
        Destination::from_stored("javascript:alert(1)").local_path(),
        Some("/javascript:alert(1)")
    );
    assert_eq!(
        Destination::from_stored("https://example.com/x"),
        Destination::External("https://example.com/x".to_owned())
    );
}

#[test]
fn statuses_are_the_four_redirects_defaulting_to_301() {
    assert_eq!(validate_status(None).unwrap(), 301);
    for code in REDIRECT_STATUSES {
        assert_eq!(validate_status(Some(code)).unwrap(), code);
        assert!(status_label(code).is_some());
    }
    for bad in [200, 300, 303, 304, 404, 0] {
        assert_eq!(validate_status(Some(bad)).unwrap_err().field, STATUS_FIELD);
        assert!(status_label(bad).is_none());
    }
}

#[test]
fn a_self_redirect_is_a_loop() {
    let err = check_no_loop("/a", &local("/a"), &HashMap::new()).unwrap_err();
    assert_eq!(err.field, TO_FIELD);
    // Its query doesn't change the path it lands on.
    let to = parse_destination("/a?x=1").unwrap();
    assert!(check_no_loop("/a", &to, &HashMap::new()).is_err());
}

#[test]
fn a_chain_back_to_the_source_is_a_loop_and_is_named() {
    let table = HashMap::from([
        ("/b".to_owned(), local("/c")),
        ("/c".to_owned(), local("/a")),
    ]);
    let err = check_no_loop("/a", &local("/b"), &table).unwrap_err();
    assert!(err.message.contains("/a → /b → /c → /a"), "{}", err.message);
}

#[test]
fn chains_that_end_or_leave_the_site_are_not_loops() {
    let table = HashMap::from([
        ("/b".to_owned(), local("/c")),
        (
            "/c".to_owned(),
            Destination::External("https://x.test/".to_owned()),
        ),
        // A circle among other rows that `/a` only runs into.
        ("/p".to_owned(), local("/q")),
        ("/q".to_owned(), local("/p")),
    ]);
    assert!(check_no_loop("/a", &local("/b"), &table).is_ok());
    assert!(check_no_loop("/a", &local("/p"), &table).is_ok());
    let external = Destination::External("https://x.test/a".to_owned());
    assert!(check_no_loop("/a", &external, &table).is_ok());
}

#[test]
fn a_stored_destination_is_never_decoded_again() {
    // Typed `/a%2541?q=%41`: the literal path `/a%41`, stored `/a%2541?q=%41`.
    let typed = parse_destination("/a%2541?q=%41").unwrap();
    assert_eq!(typed.stored(), "/a%2541?q=%41");
    let stored = Destination::from_stored(&typed.stored());
    assert_eq!(stored, typed);
    assert_eq!(stored.location(), "/a%2541?q=%41");
    assert_eq!(
        Destination::from_stored("/caf\u{e9}/#top"),
        Destination::Local {
            path: "/caf\u{e9}".to_owned(),
            suffix: "#top".to_owned(),
        }
    );
}

#[test]
fn an_escaped_question_mark_or_hash_stays_in_the_path() {
    // Issue #83: `/x%3Fy` is the path `/x?y`, not `/x` with the query `y`.
    for (typed, path) in [("/x%3Fy", "/x%3Fy"), ("/x%23y", "/x%23y")] {
        let d = parse_destination(typed).unwrap();
        assert_eq!(
            d,
            Destination::Local {
                path: path.to_owned(),
                suffix: String::new(),
            }
        );
        assert_eq!(d.stored(), path);
        assert_eq!(Destination::from_stored(&d.stored()), d, "{typed}");
        assert_eq!(d.location(), path);
    }
    let with_query = parse_destination("/x%3Fy?z=1").unwrap();
    assert_eq!(with_query.local_path(), Some("/x%3Fy"));
    assert_eq!(Destination::from_stored(&with_query.stored()), with_query);
    assert_eq!(with_query.location(), "/x%3Fy?z=1");
}

#[test]
fn a_redirect_to_an_escaped_question_mark_is_not_a_loop() {
    // `/x` → `/x%3Fy` sends a browser to the path `/x?y`, which `/x` doesn't match.
    let to = parse_destination("/x%3Fy").unwrap();
    assert!(check_no_loop("/x", &to, &HashMap::new()).is_ok());
    // Written decoded or escaped, a path back to the source is the same path, and a loop.
    let from = validate_source("/my%20old%20page").unwrap();
    for typed in ["/my%20old%20page", "/my%20old%20page/"] {
        let back = parse_destination(typed).unwrap();
        assert!(
            check_no_loop(&from, &back, &HashMap::new()).is_err(),
            "{typed}"
        );
    }
    let from = validate_source("/caf%C3%A9").unwrap();
    for typed in ["/caf\u{e9}", "/caf%C3%A9", "/caf%c3%a9/"] {
        let back = parse_destination(typed).unwrap();
        assert!(
            check_no_loop(&from, &back, &HashMap::new()).is_err(),
            "{typed}"
        );
    }
    // Round a chain stored in the escaped form, in either spelling.
    let table = HashMap::from([("/x%3Fy".to_owned(), Destination::from_stored("/x"))]);
    let err = check_no_loop("/x", &parse_destination("/x%3fy").unwrap(), &table).unwrap_err();
    assert!(
        err.message.contains("/x \u{2192} /x%3Fy \u{2192} /x"),
        "{}",
        err.message
    );
    // `/a%2541` (the literal `/a%41`) and `/aA` are different paths.
    let from = validate_source("/aA").unwrap();
    assert!(
        check_no_loop(
            &from,
            &parse_destination("/a%2541").unwrap(),
            &HashMap::new()
        )
        .is_ok()
    );
    assert!(check_no_loop(&from, &parse_destination("/a%41").unwrap(), &HashMap::new()).is_err());
}

#[test]
fn the_escaped_form_reads_back_as_itself() {
    // Whatever is shown can be sent back unchanged: the field rules return it as it is.
    for typed in [
        "/a%2541",
        "/caf\u{e9}",
        "/100%25",
        "/plain",
        "/my%20old%20page",
        "/a%3Fb",
        "/a%23b",
        "/nb%C2%A0sp",
    ] {
        let source = validate_source(typed).unwrap();
        assert_eq!(source, typed);
        assert_eq!(validate_source(&source).unwrap(), source, "{typed}");
    }
    for typed in [
        "/a%2541?x=%41",
        "/",
        "https://example.com/a%20b?c=1",
        "/new%20page",
        "/new%20page?x=1",
        "/x%3Fy?z#f",
    ] {
        let dest = parse_destination(typed).unwrap();
        assert_eq!(dest.stored(), typed);
        assert_eq!(parse_destination(&dest.stored()).unwrap(), dest, "{typed}");
        assert_eq!(Destination::from_stored(&dest.stored()), dest, "{typed}");
    }
}

#[test]
fn repointing_moves_the_path_and_keeps_the_query_and_fragment() {
    let to = Destination::from_stored("/old?x=1#top");
    assert_eq!(
        to.repointed("/old", "/new").unwrap().stored(),
        "/new?x=1#top"
    );
    assert_eq!(
        Destination::from_stored("/old/")
            .repointed("/old", "/new")
            .unwrap()
            .stored(),
        "/new"
    );
    assert!(
        Destination::from_stored("/older")
            .repointed("/old", "/new")
            .is_none()
    );
    assert!(
        Destination::from_stored("https://x.test/old")
            .repointed("/old", "/new")
            .is_none()
    );
}
