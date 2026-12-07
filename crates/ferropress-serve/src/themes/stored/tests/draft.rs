//! The one draft per theme: starting it, versioned writes, limits, and discarding it.

use super::super::Result;
use super::super::{FileChange, MAX_FILES_PER_WRITE, StoredThemeError};
use super::*;
use crate::themes::gate::MAX_TEXT_FILE_BYTES;

fn conflict<T: std::fmt::Debug>(r: Result<T>) -> bool {
    matches!(r, Err(StoredThemeError::Conflict(_)))
}

fn invalid<T: std::fmt::Debug>(r: Result<T>) -> Option<Option<String>> {
    match r {
        Err(StoredThemeError::InvalidInput { field, .. }) => Some(field),
        _ => None,
    }
}

pub(super) async fn the_first_write_starts_a_draft_from_live(h: &Harness) {
    let state = h.start(THEME).await;
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            0,
            &[write(CSS, "a {}"), write("home.html", "home")],
        )
        .await
        .unwrap();
    assert_eq!(draft.version, 1);
    assert_eq!(
        (draft.from_revision, draft.from_base.as_str()),
        (1, "base-1")
    );
    assert_eq!(draft.tree.get(CSS).unwrap().size, 4);
    assert!(draft.tree.get("home.html").is_some());
    assert_eq!(h.themes.draft(THEME).await.unwrap(), Some(draft.clone()));
    assert_eq!(
        h.state(THEME).await,
        state,
        "a draft write never touches ThemeState"
    );

    let next = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            1,
            &[
                FileChange::Delete {
                    path: "home.html".to_owned(),
                },
                write(CSS, "b {}"),
            ],
        )
        .await
        .unwrap();
    assert_eq!(next.version, 2);
    assert!(next.tree.get("home.html").is_none());
    assert_eq!(h.themes.draft(THEME).await.unwrap(), Some(next));
}

pub(super) async fn a_stale_draft_version_is_refused_everywhere(h: &Harness) {
    h.start(THEME).await;
    h.themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let current = h
        .themes
        .write_files(&h.admin, THEME, 1, &[write(CSS, "b {}")])
        .await
        .unwrap();
    assert_eq!(current.version, 2);

    assert!(conflict(
        h.themes
            .write_files(&h.admin, THEME, 1, &[write(CSS, "c {}")])
            .await
    ));
    assert!(conflict(
        h.themes
            .write_files(&h.admin, THEME, 3, &[write(CSS, "c {}")])
            .await
    ));
    assert!(conflict(
        h.themes.publish(&h.admin, THEME, 1, "stale", &h.site).await
    ));
    assert!(conflict(h.themes.discard_draft(&h.admin, THEME, 1).await));
    assert_eq!(
        h.themes.draft(THEME).await.unwrap(),
        Some(current),
        "nothing changed"
    );
    assert_eq!(h.state(THEME).await.live, 1, "nothing was published");
    assert_eq!(
        h.refs(b"c {}").await,
        None,
        "a refused write counts no reference"
    );
}

pub(super) async fn a_second_draft_cannot_be_started(h: &Harness) {
    h.start(THEME).await;
    let first = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    assert!(conflict(
        h.themes
            .write_files(&h.admin, THEME, 0, &[write(CSS, "b {}")])
            .await
    ));
    assert_eq!(h.themes.draft(THEME).await.unwrap(), Some(first));
    // A version for a draft that no longer exists is a conflict too.
    h.themes.discard_draft(&h.admin, THEME, 1).await.unwrap();
    assert!(conflict(
        h.themes
            .write_files(&h.admin, THEME, 1, &[write(CSS, "b {}")])
            .await
    ));
}

pub(super) async fn writes_past_the_limits_are_refused_and_change_nothing(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let w = |changes: Vec<FileChange>| {
        let themes = h.themes.clone();
        async move { themes.write_files(&h.admin, THEME, 1, &changes).await }
    };
    let bytes = |path: &str, content: Vec<u8>| FileChange::Write {
        path: path.to_owned(),
        content,
    };

    let too_many: Vec<_> = (0..=MAX_FILES_PER_WRITE)
        .map(|i| write(&format!("assets/f{i}.css"), "x"))
        .collect();
    assert_eq!(invalid(w(too_many).await), Some(None));
    let big = vec![b'a'; MAX_TEXT_FILE_BYTES + 1];
    assert_eq!(
        invalid(w(vec![bytes("base.html", big)]).await),
        Some(Some("base.html".into()))
    );
    let big_asset = vec![b'a'; 16 * 1024 * 1024 + 1];
    let field = Some(Some("assets/big.css".to_owned()));
    assert_eq!(
        invalid(w(vec![bytes("assets/big.css", big_asset)]).await),
        field
    );
    for path in ["assets/page.html", "assets/feed.xml", "assets/README"] {
        assert_eq!(
            invalid(w(vec![write(path, "x")]).await),
            Some(Some(path.into())),
            "{path}"
        );
    }
    let binary = invalid(w(vec![bytes("assets/img/new.png", PNG.to_vec())]).await);
    assert_eq!(
        binary,
        Some(Some("assets/img/new.png".into())),
        "binary writes are P2"
    );
    let not_utf8 = invalid(w(vec![bytes("assets/x.svg", vec![0xff, 0xfe])]).await);
    assert_eq!(not_utf8, Some(Some("assets/x.svg".into())));
    for path in [
        "../theme.toml",
        "README.md",
        "assets/.hidden.css",
        "/base.html",
        "assets/a/../b.css",
    ] {
        assert!(invalid(w(vec![write(path, "x")]).await).is_some(), "{path}");
    }
    // A write with several bad files names them all, and no one field.
    let several = vec![
        bytes("assets/fonts/a.woff2", b"x".to_vec()),
        write(CSS, "fine {}"),
        bytes("404.html", vec![0xc3]),
    ];
    match w(several).await {
        Err(StoredThemeError::InvalidInput {
            field, problems, ..
        }) => {
            assert_eq!(field, None);
            let paths: Vec<_> = problems.iter().filter_map(|p| p.path.as_deref()).collect();
            assert_eq!(paths, ["assets/fonts/a.woff2", "404.html"]);
        }
        other => panic!("expected invalid_input, got {other:?}"),
    }
    let twice = vec![write(CSS, "a"), write(CSS, "b")];
    assert_eq!(invalid(w(twice).await), Some(Some(CSS.into())));
    let gone = vec![FileChange::Delete {
        path: "assets/css/absent.css".to_owned(),
    }];
    assert_eq!(
        invalid(w(gone).await),
        Some(Some("assets/css/absent.css".into()))
    );

    // The largest text asset still fits, and the template cap is inclusive.
    let fits = vec![b'a'; MAX_TEXT_FILE_BYTES];
    let ok = h
        .themes
        .write_files(&h.admin, THEME, 1, &[bytes("base.html", fits)])
        .await
        .unwrap();
    assert_eq!(ok.version, 2);
    assert_eq!(
        ok.tree.get(CSS),
        draft.tree.get(CSS),
        "refused writes changed nothing"
    );
}

pub(super) async fn a_draft_keeps_binary_files_it_does_not_touch(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let r1 = h.themes.revision(THEME, 1).await.unwrap();
    assert_eq!(draft.tree.get(LOGO), r1.tree.get(LOGO));
    // Deleting a binary file is a text-only operation, so P1 allows it.
    let deleted = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            1,
            &[FileChange::Delete {
                path: LOGO.to_owned(),
            }],
        )
        .await
        .unwrap();
    assert!(deleted.tree.get(LOGO).is_none());
}

pub(super) async fn discarding_a_draft_drops_its_references(h: &Harness) {
    h.start(THEME).await;
    let css = b"body { color: black; }\n";
    h.themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    assert_eq!(h.refs(b"a {}").await, Some(1));
    assert_eq!(h.refs(css).await, Some(2), "r1, and the draft's copy.css");
    h.themes.discard_draft(&h.admin, THEME, 1).await.unwrap();
    assert_eq!(h.themes.draft(THEME).await.unwrap(), None);
    assert_eq!(h.refs(b"a {}").await, Some(0), "left for the sweep");
    assert_eq!(h.refs(css).await, Some(1));
    assert_eq!(h.refs(PNG).await, Some(1));
    // A new draft can start again.
    assert_eq!(
        h.themes
            .write_files(&h.admin, THEME, 0, &[write(CSS, "b {}")])
            .await
            .unwrap()
            .version,
        1
    );
}
