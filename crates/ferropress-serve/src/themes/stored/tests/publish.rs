//! Publishing the draft: the revision and its lineage fields, the gate, and every refusal.

use ferropress_core::query::Edge;
use ferropress_core::value::{FieldMap, Value};
use serde_json::json;

use super::super::{At, RevertMode, Source, StoredThemeError, blob_key};
use super::*;
use crate::themes::gate::{Step, StepStatus};
use ferropress_core::ports::BlobStore;

pub(super) async fn publish_records_the_revision_and_its_lineage(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            0,
            &[write(CSS, "a {}"), write("assets/css/extra.css", "p {}")],
        )
        .await
        .unwrap();
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            draft.version,
            &[super::super::FileChange::Delete {
                path: "assets/css/copy.css".into(),
            }],
        )
        .await
        .unwrap();
    let published = h
        .themes
        .publish(&h.admin, THEME, draft.version, "Tighter type", &h.site)
        .await
        .unwrap();
    let r2 = published.revision;
    assert_eq!((r2.number, r2.parent, r2.source), (2, 1, Source::Admin));
    assert_eq!(
        (
            r2.message.as_str(),
            r2.author_name.as_str(),
            r2.via_token.as_str()
        ),
        ("Tighter type", "Ada Admin", "")
    );
    assert_eq!(r2.changes.added, ["assets/css/extra.css"]);
    assert_eq!(r2.changes.modified, [CSS]);
    assert_eq!(r2.changes.deleted, ["assets/css/copy.css"]);
    assert_eq!(
        (r2.base_hash.as_str(), r2.reverted_to, r2.revert_mode),
        ("base-1", 0, None)
    );
    assert_eq!(r2.tree, draft.tree);
    assert_eq!(r2.tree_hash, draft.tree.hash());
    assert!(published.report.passed());
    assert_eq!(published.report.warnings().count(), 0);
    assert_eq!(
        h.themes.revision(THEME, 2).await.unwrap(),
        r2,
        "the returned revision is stored"
    );

    let state = h.state(THEME).await;
    assert_eq!((state.head, state.live, state.rev), (2, 2, 2));
    assert_eq!(
        h.themes.draft(THEME).await.unwrap(),
        None,
        "publish clears the draft"
    );
    let at = |n| h.themes.read_file(THEME, At::Revision(n), CSS);
    assert_eq!(at(1).await.unwrap().bytes, b"body { color: black; }\n");
    assert_eq!(at(2).await.unwrap().bytes, b"a {}");
    assert_eq!(
        h.themes
            .read_file(THEME, At::Live, CSS)
            .await
            .unwrap()
            .bytes,
        b"a {}"
    );
    // r1 and r2 each name the new and old bodies once; the draft's references moved to r2.
    assert_eq!(h.refs(b"a {}").await, Some(1));
    assert_eq!(h.refs(b"body { color: black; }\n").await, Some(1));
    assert_eq!(h.refs(PNG).await, Some(2));
}

pub(super) async fn an_mcp_publish_names_its_token(h: &Harness) {
    h.start(THEME).await;
    let user = h.agent.actor().user;
    let r2 = h.publish_css("a {}", &h.agent).await;
    assert_eq!(r2.source, Source::Mcp);
    assert_eq!(r2.via_token, format!("{TOKEN_ID}:{TOKEN_HINT}"));
    let token = r2.token().expect("the token is named");
    assert_eq!((token.id.0, token.hint.as_str()), (TOKEN_ID, TOKEN_HINT));
    // The author is linked in the publish's own transaction.
    let links = h
        .store
        .get_links(&Edge {
            type_name: "ThemeRevision".into(),
            id: r2.id,
            field: "author".into(),
        })
        .await
        .unwrap();
    assert_eq!(links.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [user]);
}

pub(super) async fn publishing_an_identical_tree_is_refused_and_keeps_the_draft(h: &Harness) {
    h.start(THEME).await;
    let css = "body { color: black; }\n";
    let same = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, css)])
        .await
        .unwrap();
    let refused = h
        .themes
        .publish(&h.admin, THEME, same.version, "noop", &h.site)
        .await;
    assert!(
        matches!(&refused, Err(StoredThemeError::InvalidInput { message, .. }) if message.contains("nothing to publish")),
        "{refused:?}"
    );
    // An edit and its undo come back to live's tree: still nothing to publish.
    let edited = h
        .themes
        .write_files(&h.admin, THEME, 1, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let undone = h
        .themes
        .write_files(&h.admin, THEME, edited.version, &[write(CSS, css)])
        .await
        .unwrap();
    assert!(
        h.themes
            .publish(&h.admin, THEME, undone.version, "noop", &h.site)
            .await
            .is_err()
    );
    assert_eq!(
        h.themes.draft(THEME).await.unwrap(),
        Some(undone),
        "the draft is kept"
    );
    let state = h.state(THEME).await;
    assert_eq!(
        (state.head, state.live, state.rev),
        (1, 1, 1),
        "no revision was made"
    );
}

/// A template that does not compile, on its third line.
const BROKEN_SINGLE: &str =
    "{% extends \"base.html\" %}\n{% block main %}\n{% if %}\n{% endblock %}\n";

pub(super) async fn the_real_gate_refuses_a_broken_template_with_its_line(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write("single.html", BROKEN_SINGLE)])
        .await
        .unwrap();
    let refused = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await;
    let report = match refused {
        Err(err @ StoredThemeError::Rejected { .. }) => {
            assert_eq!(err.code(), "invalid_input");
            let StoredThemeError::Rejected { report, .. } = err else {
                unreachable!()
            };
            report
        }
        other => panic!("expected the gate to refuse it, got {other:?}"),
    };
    assert!(!report.passed());
    let (step, issue) = report.errors().next().expect("an error");
    assert_eq!(step, Step::Compile, "{issue}");
    assert_eq!(
        (issue.path.as_deref(), issue.line),
        (Some("single.html"), Some(3)),
        "{issue}"
    );
    assert_eq!(h.state(THEME).await.live, 1, "nothing was published");
    assert_eq!(h.themes.draft(THEME).await.unwrap(), Some(draft));
}

pub(super) async fn the_gate_compares_the_draft_with_live(h: &Harness) {
    h.start(THEME).await;
    // Live's home page has the rows hook; a draft that drops it newly breaks the contract,
    // an error only if the gate saw live (a gap live has too would only warn, Q9).
    let home = String::from_utf8(theme_files(THEME).get("home.html").unwrap().to_vec()).unwrap();
    assert!(
        home.contains(" data-fp-rows>"),
        "the example theme's rows hook moved"
    );
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            0,
            &[write("home.html", &home.replace(" data-fp-rows>", ">"))],
        )
        .await
        .unwrap();
    match h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await
    {
        Err(StoredThemeError::Rejected { report, .. }) => {
            assert!(
                report.errors().any(|(step, _)| step == Step::Contract),
                "{report:#?}"
            );
        }
        other => panic!("expected the gate to refuse it, got {other:?}"),
    }
}

pub(super) async fn a_clean_edit_publishes_through_the_real_gate_with_its_warnings(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write("single.html", BROKEN_SINGLE)])
        .await
        .unwrap();
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            draft.version,
            &[
                write("single.html", &edited(THEME, "single.html", 1)),
                write(
                    CSS,
                    "body { color: black; }\nh1 {\n  background: url(../img/gone.png);\n}\n",
                ),
            ],
        )
        .await
        .unwrap();
    let published = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await
        .expect("the fixed draft publishes");
    assert_eq!(published.revision.number, 2);
    assert!(published.report.passed());
    assert_eq!(
        published.report.theme, THEME,
        "the report is the gate's, for this theme"
    );
    for step in Step::ALL {
        assert!(
            matches!(
                published.report.step(step).status,
                StepStatus::Pass | StepStatus::Warn
            ),
            "{step:?} ran and passed"
        );
    }
    let warnings: Vec<_> = published.report.warnings().collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let (step, warning) = warnings[0];
    assert_eq!((step, warning.check.as_str()), (Step::Warnings, "css-url"));
    assert_eq!(
        (warning.path.as_deref(), warning.line),
        (Some(CSS), Some(3))
    );
}

pub(super) async fn publish_is_refused_when_live_or_the_base_moved(h: &Harness) {
    h.start(THEME).await;
    let stale = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    // Another revision goes live under the draft (a revert, say).
    let state = h.state(THEME).await;
    let r1 = h.themes.revision(THEME, 1).await.unwrap();
    let mut tree = r1.tree.clone();
    tree.remove("assets/css/copy.css");
    let meta = super::super::RevisionMeta::by(&h.admin, Source::Revert, "base-1", "");
    h.themes
        .commit_revision(
            &state,
            tree,
            meta,
            Default::default(),
            None,
            &Default::default(),
        )
        .await
        .unwrap();
    let refused = h
        .themes
        .publish(&h.admin, THEME, stale.version, "m", &h.site)
        .await;
    assert!(
        matches!(&refused, Err(StoredThemeError::Conflict(m)) if m.contains("r2")),
        "{refused:?}"
    );
    assert_eq!(h.themes.draft(THEME).await.unwrap(), Some(stale.clone()));
    h.themes
        .discard_draft(&h.admin, THEME, stale.version)
        .await
        .unwrap();

    // A deploy's newer files arrive while a draft from the older ones is open.
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "b {}")])
        .await
        .unwrap();
    h.patch_state(
        THEME,
        FieldMap::from([("newest_base".to_owned(), Value::String("base-2".into()))]),
    )
    .await;
    let refused = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await;
    assert!(
        matches!(&refused, Err(StoredThemeError::Conflict(m)) if m.contains("newer files")),
        "{refused:?}"
    );
    assert_eq!(h.state(THEME).await.head, 2);
}

pub(super) async fn a_draft_with_conflicts_cannot_publish(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let conflicts =
        json!([{ "path": CSS, "base_sha256": "", "ours_sha256": "", "theirs_sha256": "" }]);
    h.patch_draft(
        THEME,
        FieldMap::from([("conflicts".to_owned(), Value::Json(conflicts))]),
    )
    .await;
    let refused = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await;
    assert!(
        matches!(&refused, Err(StoredThemeError::InvalidInput { message, .. }) if message.contains("conflicts"))
    );
    h.patch_draft(
        THEME,
        FieldMap::from([("conflicts".to_owned(), Value::Json(json!([])))]),
    )
    .await;
    assert_eq!(
        h.themes
            .publish(&h.admin, THEME, draft.version, "m", &h.site)
            .await
            .unwrap()
            .revision
            .number,
        2
    );
}

pub(super) async fn a_draft_holding_a_revert_publishes_a_revert(h: &Harness) {
    h.start(THEME).await;
    h.publish_css("a {}", &h.admin).await;
    h.publish_css("b {}", &h.admin).await;
    // A revert into the draft (section 11.4) puts r1's stylesheet back.
    let draft = h
        .themes
        .write_files(
            &h.admin,
            THEME,
            0,
            &[write(CSS, "body { color: black; }\n")],
        )
        .await
        .unwrap();
    let revert = json!({ "to": 1, "mode": "edits_only" });
    h.patch_draft(
        THEME,
        FieldMap::from([("revert".to_owned(), Value::Json(revert))]),
    )
    .await;
    let r4 = h
        .themes
        .publish(&h.agent, THEME, draft.version, "", &h.site)
        .await
        .unwrap()
        .revision;
    assert_eq!((r4.number, r4.parent, r4.source), (4, 3, Source::Revert));
    assert_eq!(
        (r4.reverted_to, r4.revert_mode),
        (1, Some(RevertMode::EditsOnly))
    );
    assert_eq!(r4.message, "Reverted to r1");
    assert_eq!(r4.via_token, format!("{TOKEN_ID}:{TOKEN_HINT}"));
}

pub(super) async fn a_chosen_older_base_becomes_the_newest(h: &Harness) {
    h.start(THEME).await;
    h.record_base(THEME, "base-1").await;
    h.patch_state(
        THEME,
        FieldMap::from([
            ("newest_base".to_owned(), Value::String("base-2".into())),
            (
                "pending_rebase".to_owned(),
                Value::Json(json!({ "from_base": "base-1", "onto": "base-2" })),
            ),
        ]),
    )
    .await;
    // A person chose this server's older files (section 3.4, step 5) while base-2 was newest.
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    let choose = |newest: &str| {
        FieldMap::from([
            ("chosen_base".to_owned(), Value::String("base-1".into())),
            ("newest_at_choice".to_owned(), Value::String(newest.into())),
        ])
    };
    h.patch_draft(THEME, choose("base-3")).await;
    let refused = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await;
    assert!(
        matches!(refused, Err(StoredThemeError::Conflict(_))),
        "chosen against another newest"
    );
    h.patch_draft(THEME, choose("base-2")).await;
    let r2 = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await
        .unwrap()
        .revision;
    assert_eq!(r2.base_hash, "base-1");
    let state = h.state(THEME).await;
    assert_eq!(state.newest_base, "base-1");
    assert_eq!(
        state.pending_rebase, None,
        "a publish on the newest base leaves no rebase pending"
    );
}

pub(super) async fn missing_bytes_refuse_publish_naming_the_file(h: &Harness) {
    h.start(THEME).await;
    let draft = h
        .themes
        .write_files(&h.admin, THEME, 0, &[write(CSS, "a {}")])
        .await
        .unwrap();
    // A writer that crashed between its commit and its byte write (section 11.8).
    let sha = draft.tree.get(CSS).unwrap().sha256.clone();
    h.blobs.delete(&blob_key(&sha)).await.unwrap();
    let refused = h
        .themes
        .publish(&h.admin, THEME, draft.version, "m", &h.site)
        .await;
    match refused {
        Err(StoredThemeError::InvalidInput { field, message, .. }) => {
            assert_eq!(field.as_deref(), Some(CSS));
            assert!(message.contains("missing"), "{message}");
        }
        other => panic!("expected invalid_input, got {other:?}"),
    }
    // Writing the same file again stores the missing bytes, and publish goes through.
    let again = h
        .themes
        .write_files(&h.admin, THEME, draft.version, &[write(CSS, "a {}")])
        .await
        .unwrap();
    assert_eq!(again.tree, draft.tree);
    assert_eq!(
        h.themes
            .publish(&h.admin, THEME, again.version, "m", &h.site)
            .await
            .unwrap()
            .revision
            .number,
        2
    );
}
