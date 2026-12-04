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
fn lookup_key_decodes_and_normalizes_a_request_path() {
    assert_eq!(lookup_key("/caf%C3%A9/"), "/café");
    assert_eq!(lookup_key("/wp/sms-opt-in/"), "/wp/sms-opt-in");
    // Escapes that aren't UTF-8 are keyed as sent, never a panic.
    assert_eq!(lookup_key("/bad%FF"), "/bad%FF");
}

#[test]
fn a_source_is_stored_decoded_without_its_trailing_slash() {
    assert_eq!(
        validate_source("/wp/sms-opt-in/").unwrap(),
        "/wp/sms-opt-in"
    );
    assert_eq!(validate_source("  /old  ").unwrap(), "/old");
    assert_eq!(validate_source("/caf%C3%A9").unwrap(), "/café");
    assert_eq!(validate_source("/café").unwrap(), "/café");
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
    // Typed `/a%2541?q=%41` → stored `/a%41?q=%41`; serving keeps `/a%41`.
    let typed = parse_destination("/a%2541?q=%41").unwrap();
    assert_eq!(typed.stored(), "/a%41?q=%41");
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
fn a_stored_value_put_back_in_the_form_saves_unchanged() {
    for stored in [
        "/a%41",
        "/caf\u{e9}",
        "/100%",
        "/plain",
        "/my old page",
        "/a?b",
        "/a#b",
        "/nb\u{a0}sp",
    ] {
        assert_eq!(
            validate_source(&source_as_typed(stored)).unwrap(),
            stored,
            "{stored}"
        );
    }
    assert_eq!(source_as_typed("/a%41"), "/a%2541");
    assert_eq!(source_as_typed("/caf\u{e9}"), "/caf\u{e9}");
    assert_eq!(source_as_typed("/my old?#"), "/my%20old%3F%23");
    assert_eq!(source_as_typed("/nb\u{a0}sp"), "/nb%C2%A0sp");
    for stored in [
        "/a%41?x=%41",
        "/",
        "https://example.com/a%20b?c=1",
        "/new page",
        "/new page?x=1",
    ] {
        let dest = Destination::from_stored(stored);
        let again = parse_destination(&dest.as_typed()).unwrap();
        assert_eq!(again.stored(), stored, "{stored}");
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
