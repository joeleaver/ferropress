//! The theme client's request building, answer reading and error mapping.

use super::*;

#[test]
fn a_theme_id_and_file_path_stay_inside_their_segments() {
    assert_eq!(
        file_path("big and bold", "partials/post card.html", At::Draft),
        "/admin/api/themes/big%20and%20bold/files/partials/post%20card.html?from=draft"
    );
    // A `?` or `#` in a path is data, not the start of a query or fragment.
    assert_eq!(
        file_path("t", "a?b#c.html", At::Live),
        "/admin/api/themes/t/files/a%3Fb%23c.html?from=live"
    );
    assert_eq!(
        files_path("a/b", At::Base),
        "/admin/api/themes/a%2Fb/files?from=base"
    );
}

#[test]
fn the_preview_page_names_the_draft_or_a_revision() {
    assert_eq!(
        preview_page_path("big bold", None),
        "/admin/theme-preview/big%20bold"
    );
    assert_eq!(
        preview_page_path("minimal", Some(4)),
        "/admin/theme-preview/minimal?rev=4"
    );
}

#[test]
fn states_spell_as_the_routes_take_them() {
    assert_eq!(At::Base.query(), "base");
    assert_eq!(At::Live.query(), "live");
    assert_eq!(At::Draft.query(), "draft");
    assert_eq!(At::Revision(32).query(), "32");
    assert_eq!(
        diff_path("minimal", At::Revision(3), At::Live),
        "/admin/api/themes/minimal/diff?from=3&to=live"
    );
    assert_eq!(
        validate_path("minimal", At::Draft),
        "/admin/api/themes/minimal/validate?from=draft"
    );
}

#[test]
fn a_diff_side_may_name_another_themes_revision() {
    assert_eq!(
        diff_sides_path(
            "dark",
            &Side::of("big-and-bold", At::Revision(30)),
            &At::Live.into()
        ),
        "/admin/api/themes/dark/diff?from=big-and-bold@30&to=live"
    );
    assert_eq!(
        diff_sides_path("bold", &At::Live.into(), &Side::of("dark", At::Live)),
        "/admin/api/themes/bold/diff?from=live&to=dark@live"
    );
    assert_eq!(fork_path("a b"), "/admin/api/themes/a%20b/fork");
    assert_eq!(lineage_path("bold"), "/admin/api/themes/bold/lineage");
}

#[test]
fn a_fork_and_a_lineage_read_as_the_server_writes_them() {
    let body = serde_json::to_value(ForkTheme {
        revision: None,
        new_id: "copy".into(),
        name: "Copy".into(),
    })
    .unwrap();
    assert_eq!(body, serde_json::json!({"new_id": "copy", "name": "Copy"}));
    let lineage: Lineage = serde_json::from_str(
        r#"{"ancestors":[{"theme":"letterpress","name":"Letterpress","revision":null,
            "deleted":false,"built_in":true,"ferropress_version":"0.3.0"}],
            "descendants":[{"theme":"night","name":"Night","forked_from_revision":2,
            "deleted":true,"forked_from_theme":"dark","depth":1}]}"#,
    )
    .unwrap();
    assert!(lineage.ancestors[0].built_in);
    assert_eq!(lineage.ancestors[0].revision, None);
    assert_eq!(
        (lineage.descendants[0].depth, lineage.descendants[0].deleted),
        (1, true)
    );
    let rev: Rev = serde_json::from_str(
        r#"{"number":1,"source":"fork","forked_from":{"theme_id":"bold","name":"Big and Bold",
            "number":30,"tree_hash":"ab","ferropress_version":"0.3.0"}}"#,
    )
    .unwrap();
    let from = rev.forked_from.unwrap();
    assert_eq!((from.label(), from.number), ("Big and Bold", 30));
}

#[test]
fn the_timeline_query_carries_only_what_is_set() {
    assert_eq!(
        revisions_path("m", 50, None, None),
        "/admin/api/themes/m/revisions?limit=50"
    );
    assert_eq!(
        revisions_path("m", 50, Some(30), Some("mcp")),
        "/admin/api/themes/m/revisions?limit=50&before=30&source=mcp"
    );
}

#[test]
fn discard_and_export_paths() {
    assert_eq!(
        discard_path("m", 7),
        "/admin/api/themes/m/draft?draft_version=7"
    );
    assert_eq!(
        export_path("m", At::Live),
        "/admin/api/themes/m/export?format=patch&from=live"
    );
    assert_eq!(
        export_path("m", At::Revision(4)),
        "/admin/api/themes/m/export?format=patch&from=4"
    );
}

#[test]
fn the_export_name_matches_the_routes_attachment_name() {
    assert_eq!(
        export_filename("minimal", At::Live, Some(3)),
        "minimal-live-r3.patch"
    );
    assert_eq!(
        export_filename("minimal", At::Draft, Some(3)),
        "minimal-draft.patch"
    );
    assert_eq!(
        export_filename("minimal", At::Revision(2), Some(3)),
        "minimal-r2.patch"
    );
    assert_eq!(export_filename("a b/c", At::Live, None), "a_b_c-live.patch");
}

#[test]
fn zip_export_and_import_paths() {
    assert_eq!(
        export_zip_path("m", At::Revision(4), ZipScope::Changes),
        "/admin/api/themes/m/export?format=zip&scope=changes&from=4"
    );
    assert_eq!(
        export_zip_path("m", At::Live, ZipScope::Theme),
        "/admin/api/themes/m/export?format=zip&scope=theme&from=live"
    );
    assert_eq!(import_path(""), "/admin/api/themes/import");
    assert_eq!(
        import_path("from a&b"),
        "/admin/api/themes/import?message=from%20a%26b"
    );
}

#[test]
fn the_zip_names_match_the_routes_attachment_names() {
    assert_eq!(
        export_zip_filename("minimal", At::Revision(2), Some(2), ZipScope::Changes),
        "minimal-r2-changes.zip"
    );
    assert_eq!(
        export_zip_filename("minimal", At::Live, Some(3), ZipScope::Theme),
        "minimal-live-r3.zip"
    );
    assert_eq!(
        export_zip_filename("a b", At::Draft, None, ZipScope::Theme),
        "a_b-draft.zip"
    );
}

#[test]
fn an_import_answer_reads_its_revision_and_what_it_left_out() {
    let imported: ImportedTheme = serde_json::from_str(
        r#"{"id":"harbor","name":"Harbor","revision":{"number":1,"source":"import"},
            "warnings":[{"severity":"warning","check":"css url","path":"assets/css/site.css",
            "line":88,"message":"no such file"}],"folder":"harbor-main",
            "ignored":["README.md"],"extra":true}"#,
    )
    .unwrap();
    assert_eq!(imported.id, "harbor");
    assert_eq!(imported.revision.number, 1);
    assert_eq!(imported.revision.source, "import");
    assert_eq!(imported.warnings.len(), 1);
    assert_eq!(imported.folder.as_deref(), Some("harbor-main"));
    assert_eq!(imported.ignored, ["README.md"]);
}

#[test]
fn draft_writes_send_text_bytes_or_delete_never_two() {
    let body = WriteFiles {
        draft_version: 0,
        files: vec![
            FileWrite::text("base.html", "<p>"),
            FileWrite::delete("old.html"),
            FileWrite::base64("assets/img/a.png", "iVBORw=="),
        ],
    };
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        serde_json::json!({
            "draft_version": 0,
            "files": [
                {"path": "base.html", "content": "<p>"},
                {"path": "old.html", "delete": true},
                {"path": "assets/img/a.png", "content_base64": "iVBORw=="}
            ]
        })
    );
}

#[test]
fn a_file_read_writes_back_as_it_was_read() {
    let read = |encoding: &str, content: &str| FileContent {
        path: "x".into(),
        sha256: String::new(),
        size: 0,
        encoding: encoding.into(),
        content: content.into(),
    };
    assert_eq!(
        read("utf8", "<p>").write_back("base.html"),
        FileWrite::text("base.html", "<p>")
    );
    assert_eq!(
        read("base64", "iVBORw==").write_back("assets/img/a.png"),
        FileWrite::base64("assets/img/a.png", "iVBORw==")
    );
}

#[test]
fn a_revert_sends_a_mode_only_when_one_is_chosen() {
    let plain = RevertTo {
        to: 3,
        mode: None,
        message: Some("Reverted to r3".into()),
        into_draft: false,
    };
    assert_eq!(
        serde_json::to_value(&plain).unwrap(),
        serde_json::json!({"to": 3, "message": "Reverted to r3"})
    );
    let exact = RevertTo {
        to: 3,
        mode: Some("exact".into()),
        message: None,
        into_draft: true,
    };
    assert_eq!(
        serde_json::to_value(&exact).unwrap(),
        serde_json::json!({"to": 3, "mode": "exact", "into_draft": true})
    );
}

#[test]
fn resolutions_name_the_side_in_lowercase() {
    let body = ResolveConflicts {
        draft_version: 4,
        resolutions: vec![
            Resolution {
                path: "a.css".into(),
                keep: Keep::Ours,
            },
            Resolution {
                path: "b.html".into(),
                keep: Keep::Theirs,
            },
        ],
    };
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        serde_json::json!({"draft_version": 4, "resolutions": [
            {"path": "a.css", "keep": "ours"}, {"path": "b.html", "keep": "theirs"}
        ]})
    );
    assert_eq!(
        serde_json::to_value(RebaseDraft::default()).unwrap(),
        serde_json::json!({})
    );
    let live = RebaseDraft {
        onto_live: true,
        ..RebaseDraft::default()
    };
    assert_eq!(
        serde_json::to_value(live).unwrap(),
        serde_json::json!({"onto_live": true})
    );
}

#[test]
fn a_diff_reads_text_and_binary_entries() {
    let diff: Diff = serde_json::from_str(
        r#"{"files":[
            {"path":"a.css","status":"modified","patch":"--- a/a.css\n+++ b/a.css\n"},
            {"path":"i.png","status":"added","binary":{"old_size":null,"new_size":12,"old_sha256":null,"new_sha256":"ab"}}
        ]}"#,
    )
    .unwrap();
    assert!(diff.files[0].patch.is_some() && diff.files[0].binary.is_none());
    assert_eq!(diff.files[1].binary.as_ref().unwrap().new_size, Some(12));
}

#[test]
fn a_revert_answer_is_a_revision_or_a_draft() {
    let published: RevertOutcome = serde_json::from_str(
        r#"{"number":5,"parent":4,"source":"revert","message":"Reverted to r2","author":"admin",
            "via_token":null,"created_at":1,"base_hash":"b","tree_hash":"t",
            "changes":{"added":[],"modified":["a.css"],"deleted":[]},"reverted_to":2,
            "revert_mode":"exact","deploy":null,"forked_from":null,"warnings":[]}"#,
    )
    .unwrap();
    match published {
        RevertOutcome::Published(rev) => {
            assert_eq!(rev.rev.number, 5);
            assert_eq!(rev.rev.reverted_to, Some(2));
        }
        other => panic!("{other:?}"),
    }
    let draft: RevertOutcome = serde_json::from_str(
        r#"{"draft_version":2,"conflicts":[{"path":"a.css","base_sha256":"x","ours_sha256":null,"theirs_sha256":"y"}]}"#,
    )
    .unwrap();
    assert_eq!(
        draft,
        RevertOutcome::IntoDraft {
            draft_version: 2,
            conflicts: vec![ConflictSides {
                path: "a.css".into(),
                base_sha256: Some("x".into()),
                ours_sha256: None,
                theirs_sha256: Some("y".into()),
            }],
        }
    );
}

#[test]
fn changes_list_every_path_in_order() {
    let c = Changes {
        added: vec!["z.js".into()],
        modified: vec!["a.css".into()],
        deleted: vec!["m.html".into()],
    };
    assert_eq!(
        c.entries(),
        vec![
            ("a.css".to_owned(), "modified"),
            ("m.html".to_owned(), "deleted"),
            ("z.js".to_owned(), "added")
        ]
    );
}

#[test]
fn the_status_gives_the_kind_and_the_body_the_rest() {
    let refused = ThemeError::from_response(
        400,
        r#"{"error":"the gate found errors","problems":[
            {"severity":"error","check":"compile","path":"index.html","line":18,"message":"unexpected endfor"},
            {"severity":"warning","check":"css-url","message":"no such file"}]}"#,
    );
    assert_eq!(refused.kind, ThemeErrorKind::InvalidInput);
    assert_eq!(refused.message, "the gate found errors");
    assert_eq!(refused.problems.len(), 2);
    assert_eq!(refused.problems.iter().filter(|p| p.is_error()).count(), 1);
    assert_eq!(refused.problems[0].line, Some(18));

    let stale = ThemeError::from_response(
        409,
        r#"{"error":"the draft moved","field":"draft_version"}"#,
    );
    assert!(stale.is_conflict());
    assert_eq!(stale.field.as_deref(), Some("draft_version"));
    assert_eq!(
        stale.explained(),
        "The server answered 409: the draft moved"
    );

    assert!(ThemeError::from_response(401, "").is_unauthorized());
    assert_eq!(
        ThemeError::from_response(403, "{}").kind,
        ThemeErrorKind::Forbidden
    );
    assert_eq!(
        ThemeError::from_response(404, "nope").kind,
        ThemeErrorKind::NotFound
    );
    let server = ThemeError::from_response(500, "<html>");
    assert_eq!(server.kind, ThemeErrorKind::Server);
    assert_eq!(server.message, "request failed (500)");
    assert_eq!(ThemeError::network().status, None);
}

#[test]
fn a_waiting_deploy_is_in_the_draft_once_the_draft_sits_on_its_files() {
    let mut theme = ThemeSummary::default();
    assert!(!theme.deploy_outside_draft(), "nothing waits");
    theme.pending_rebase = Some(PendingSummary {
        onto: "new".into(),
        ..PendingSummary::default()
    });
    assert!(theme.deploy_outside_draft(), "no draft yet");
    theme.draft = Some(DraftSummary {
        version: 2,
        base: "old".into(),
        ..DraftSummary::default()
    });
    assert!(
        theme.deploy_outside_draft(),
        "the draft is on the older files"
    );
    theme.draft.as_mut().unwrap().base = "new".into();
    assert!(!theme.deploy_outside_draft(), "rebased onto the deploy");
    let draft = theme.draft.as_mut().unwrap();
    draft.base = "old".into();
    draft.chosen_base = Some("older".into());
    assert!(!theme.deploy_outside_draft(), "a person chose the files");
}

#[test]
fn a_conflicts_answer_reads_every_side_and_a_missing_one() {
    assert_eq!(conflicts_path("a b"), "/admin/api/themes/a%20b/conflicts");
    let files: ConflictFiles = serde_json::from_str(
        r#"{"files":[{"path":"404.html","origin":"deploy",
            "base":{"path":"404.html","sha256":"b","size":3,"encoding":"utf8","content":"old"},
            "ours":null,
            "theirs":{"path":"404.html","sha256":"t","size":3,"encoding":"base64","content":"AAEC"}}]}"#,
    )
    .unwrap();
    let f = &files.files[0];
    assert_eq!(f.origin, "deploy");
    assert_eq!(f.base.as_ref().unwrap().content, "old");
    assert!(f.ours.is_none());
    assert!(!f.theirs.as_ref().unwrap().is_text());
}

#[test]
fn a_conflict_reads_how_it_was_resolved_and_its_proposed_merge() {
    let files: ConflictFiles = serde_json::from_str(
        r#"{"files":[{"path":"a.css","origin":"draft","base":null,"ours":null,"theirs":null,
            "resolved":"edited","merged":{"content":"a\n","conflicts":0}},
            {"path":"b.css","origin":"draft","resolved":null,"merged":null}]}"#,
    )
    .unwrap();
    let [a, b] = &files.files[..] else {
        panic!("two files")
    };
    assert_eq!(a.resolved.as_deref(), Some("edited"));
    assert_eq!(
        a.merged,
        Some(MergedProposal {
            content: "a\n".into(),
            conflicts: 0
        })
    );
    assert_eq!((b.resolved.as_ref(), b.merged.as_ref()), (None, None));
}

#[test]
fn delete_and_restore_reach_their_routes() {
    assert_eq!(
        theme_path("big and bold"),
        "/admin/api/themes/big%20and%20bold"
    );
    assert_eq!(restore_path("dark"), "/admin/api/themes/dark/restore");
    assert_eq!(DELETED_THEMES_PATH, "/admin/api/themes/deleted");
}

#[test]
fn the_deleted_themes_and_a_store_owned_fork_read_as_the_server_writes_them() {
    let list: DeletedThemeList = serde_json::from_value(serde_json::json!({
        "themes": [{
            "id": "dark",
            "name": "Big and Bold Dark",
            "deleted_at": 1_700_000_000_000_i64,
            "deleted_by": "jane",
            "via_token": {"id": 3, "hint": "fp_ab", "name": "laptop"},
            "live_revision": 4,
            "head": 5,
            "forked_from": "letterpress"
        }]
    }))
    .unwrap();
    let dark = &list.themes[0];
    assert_eq!(dark.deleted_by.as_deref(), Some("jane"));
    assert_eq!(
        dark.via_token.as_ref().and_then(|t| t.name.as_deref()),
        Some("laptop")
    );
    assert_eq!((dark.live_revision, dark.head), (4, 5));
    assert_eq!(dark.forked_from.as_deref(), Some("letterpress"));
    let lineage: Lineage = serde_json::from_value(serde_json::json!({
        "descendants": [{"theme": "night", "depth": 1, "store_owned": true}]
    }))
    .unwrap();
    assert!(lineage.descendants[0].store_owned);
}
