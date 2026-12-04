use super::*;
use crate::value::ObjectId;

fn row(from: &str, to: &str, escaped: Option<bool>) -> Object {
    let mut fields = FieldMap::new();
    fields.insert("from_path".to_owned(), Value::String(from.to_owned()));
    fields.insert("to_path".to_owned(), Value::String(to.to_owned()));
    if let Some(e) = escaped {
        fields.insert(ESCAPED_PATHS_FIELD.to_owned(), Value::Bool(e));
    }
    Object {
        type_name: TypeName::from(crate::REDIRECT_TYPE),
        id: ObjectId(1),
        fields,
    }
}

fn local(path: &str, suffix: &str) -> Destination {
    Destination::Local {
        path: path.to_owned(),
        suffix: suffix.to_owned(),
    }
}

#[test]
fn an_escaped_row_is_read_as_stored() {
    let paths = StoredPaths::of_row(&row("/a%2541", "/x%3Fy?z=1", Some(true))).unwrap();
    assert_eq!(paths.from, "/a%2541");
    assert_eq!(paths.to, local("/x%3Fy", "?z=1"));
}

#[test]
fn a_row_from_before_the_escaped_form_is_read_as_the_decoded_paths_it_holds() {
    // Each stored text means the decoded path itself: a literal `%41`, a space, a `#`.
    for escaped in [None, Some(false)] {
        let paths = StoredPaths::of_row(&row("/a%41", "/my old page?q=%41", escaped)).unwrap();
        assert_eq!(paths.from, "/a%2541", "{escaped:?}");
        assert_eq!(paths.to, local("/my%20old%20page", "?q=%41"));
    }
    let paths = StoredPaths::of_row(&row("/x?y", "/caf\u{e9}/#top", None)).unwrap();
    assert_eq!(paths.from, "/x%3Fy");
    assert_eq!(paths.to, local("/caf\u{e9}", "#top"));
    // An off-site URL and a slug path read the same in either form.
    let paths = StoredPaths::of_row(&row("/old", "https://x.test/a%20b", None)).unwrap();
    assert_eq!(paths.from, "/old");
    assert_eq!(
        paths.to,
        Destination::External("https://x.test/a%20b".to_owned())
    );
    // A decoded `?` in an old destination's path was always served as a query; it still is.
    let paths = StoredPaths::of_row(&row("/x", "/x?y", None)).unwrap();
    assert_eq!(paths.to, local("/x", "?y"));
}

#[test]
fn the_same_text_reads_differently_by_the_rows_form() {
    let old = StoredPaths::of_row(&row("/a%25", "/b%25", None)).unwrap();
    let new = StoredPaths::of_row(&row("/a%25", "/b%25", Some(true))).unwrap();
    assert_eq!(old.from, "/a%2525");
    assert_eq!(new.from, "/a%25");
    assert_eq!(old.to.location(), "/b%2525");
    assert_eq!(new.to.location(), "/b%25");
}

#[test]
fn fields_store_both_paths_and_say_their_form() {
    let paths = StoredPaths::of_row(&row("/my old page", "/new?x=1", None)).unwrap();
    let fields = paths.fields();
    assert_eq!(
        fields.get("from_path"),
        Some(&Value::String("/my%20old%20page".to_owned()))
    );
    assert_eq!(
        fields.get("to_path"),
        Some(&Value::String("/new?x=1".to_owned()))
    );
    assert_eq!(fields.get(ESCAPED_PATHS_FIELD), Some(&Value::Bool(true)));
    let rewritten = Object {
        type_name: TypeName::from(crate::REDIRECT_TYPE),
        id: ObjectId(1),
        fields,
    };
    assert!(is_escaped(&rewritten));
    assert_eq!(StoredPaths::of_row(&rewritten), Some(paths));
}

#[test]
fn the_decoded_from_is_what_an_old_row_holds() {
    for decoded in ["/my old page", "/a%41", "/x?y", "/caf\u{e9}", "/plain"] {
        let escaped = path_from_decoded(decoded);
        assert_eq!(StoredPaths::decoded_from(&escaped), decoded);
    }
}

#[test]
fn a_row_without_both_paths_is_skipped() {
    let mut r = row("/a", "/b", Some(true));
    r.fields.remove("to_path");
    assert_eq!(StoredPaths::of_row(&r), None);
}
