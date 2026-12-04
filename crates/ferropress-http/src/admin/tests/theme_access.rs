//! Who may edit themes, and what the audit trail records about them
//! (`docs/design/theme-editing.md`, sections 5.2 to 5.4): `ManageThemes` is the gate,
//! an API token acts with its user's current role and no scope of its own, and every
//! audit row names its author and the token they used (or none, for a session).

use axum::http::HeaderMap;
use axum::http::header::COOKIE;

use super::*;
use crate::admin::api_tokens::service as tokens;
use crate::admin::{AdminError, AuthedUser, session};
use ferropress_core::actor::{Credential, TokenRef};
use ferropress_core::role::{Capability, Role};
use ferropress_core::theme_audit::{self, ChangeTarget, ThemeAction, ThemeChange};
use ferropress_core::txn::Transaction;

/// The caller a signed-in `slug`'s session cookie authenticates as.
async fn session_caller(state: &AppState, slug: &str) -> AuthedUser {
    let cookie = login_cookie(state, slug).await;
    let mut headers = HeaderMap::new();
    headers.insert(COOKIE, cookie.parse().unwrap());
    session::authenticate(&headers, state)
        .await
        .expect("a session authenticates")
}

/// A token minted by `who`, and the caller it authenticates as.
async fn token_caller(state: &AppState, who: &AuthedUser) -> (u64, AuthedUser) {
    let minted = tokens::create(state, who, "agent").await.expect("mint");
    let caller = tokens::authenticate(state, &minted.secret)
        .await
        .expect("a token authenticates");
    (minted.token.id, caller)
}

fn change(theme: &str, action: ThemeAction, target: ChangeTarget) -> ThemeChange {
    ThemeChange {
        theme_id: theme.to_owned(),
        action,
        paths: vec!["templates/base.html".to_owned()],
        target,
    }
}

#[tokio::test]
async fn an_editor_and_their_token_are_refused_and_an_administrator_and_theirs_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "eddie", "hunter2hunter2", "editor").await;
    seed_user(&store, "ann", "hunter2hunter2", "administrator").await;

    let editor = session_caller(&state, "eddie").await;
    let (_, editor_token) = token_caller(&state, &editor).await;
    for caller in [&editor, &editor_token] {
        assert!(
            matches!(caller.theme_editor(), Err(AdminError::Forbidden)),
            "{:?}",
            caller.credential
        );
    }

    let admin = session_caller(&state, "ann").await;
    let (token_id, admin_token) = token_caller(&state, &admin).await;
    let by_session = admin.theme_editor().expect("an Administrator's session");
    assert_eq!(by_session.actor().credential, Credential::Session);
    let by_token = admin_token
        .theme_editor()
        .expect("an Administrator's token: no extra scope (Q2)");
    assert!(matches!(
        &by_token.actor().credential,
        Credential::Token(TokenRef { id, hint }) if id.0 == token_id && hint.starts_with("fpat_")
    ));
}

#[tokio::test]
async fn demoting_an_administrator_takes_theme_editing_from_their_token_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "administrator").await;
    let admin = session_caller(&state, "ann").await;
    let minted = tokens::create(&state, &admin, "agent").await.unwrap();
    assert!(
        tokens::authenticate(&state, &minted.secret)
            .await
            .unwrap()
            .theme_editor()
            .is_ok()
    );

    store
        .update(
            &TypeName::from(USER_TYPE),
            ann,
            HashMap::from([("role".to_owned(), Value::String("editor".into()))]),
        )
        .await
        .unwrap();
    let demoted = tokens::authenticate(&state, &minted.secret).await.unwrap();
    assert!(matches!(demoted.theme_editor(), Err(AdminError::Forbidden)));
}

/// A token caller is authorized exactly as the same user's session is, for every
/// capability and role: the credential changes nothing that checks roles.
#[tokio::test]
async fn a_token_authorizes_exactly_as_its_users_session() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    for role in [
        Role::Subscriber,
        Role::Contributor,
        Role::Author,
        Role::Editor,
        Role::Administrator,
    ] {
        let slug = format!("u-{}", role.as_str());
        seed_user(&store, &slug, "hunter2hunter2", role.as_str()).await;
        let by_session = session_caller(&state, &slug).await;
        let (_, by_token) = token_caller(&state, &by_session).await;
        assert_eq!(
            (by_token.id, by_token.role, &by_token.username),
            (by_session.id, by_session.role, &by_session.username)
        );
        for cap in Role::Administrator.capabilities() {
            assert_eq!(
                by_token.require(cap).is_ok(),
                by_session.require(cap).is_ok(),
                "{role:?} {cap:?}"
            );
        }
        for author in [None, Some(by_session.id), Some(ObjectId(u64::MAX))] {
            assert_eq!(
                by_token.require_edit(author).is_ok(),
                by_session.require_edit(author).is_ok()
            );
            assert_eq!(
                by_token.require_publish(author).is_ok(),
                by_session.require_publish(author).is_ok()
            );
        }
        assert_eq!(
            by_token.theme_editor().is_ok(),
            role.has(Capability::ManageThemes)
        );
    }
}

#[tokio::test]
async fn the_audit_row_names_the_token_and_a_session_is_recorded_as_one() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "administrator").await;
    let admin = session_caller(&state, "ann").await;
    let (token_id, agent) = token_caller(&state, &admin).await;

    let by_session = admin.theme_editor().unwrap();
    let by_token = agent.theme_editor().unwrap();
    let draft = ChangeTarget::Draft(ObjectId(900));
    theme_audit::record(
        store.as_ref(),
        by_session.actor(),
        &change("minimal", ThemeAction::Write, draft),
        1_000,
    )
    .await
    .unwrap();
    theme_audit::record(
        store.as_ref(),
        by_token.actor(),
        &change("minimal", ThemeAction::Publish, ChangeTarget::Revision(2)),
        2_000,
    )
    .await
    .unwrap();

    let rows = theme_audit::list(store.as_ref(), "minimal").await.unwrap();
    assert_eq!(rows.len(), 2);
    let (person, agent_row) = (&rows[0], &rows[1]);
    assert_eq!(person.action, Some(ThemeAction::Write));
    assert_eq!(person.via_token, None, "a session names no token");
    assert_eq!(person.author, Some(ann));
    assert_eq!(person.author_name, "User ann");
    assert_eq!((person.revision, person.draft), (0, 900));
    assert_eq!(person.paths, vec!["templates/base.html".to_owned()]);

    assert_eq!(agent_row.action, Some(ThemeAction::Publish));
    let token = agent_row.via_token.as_ref().expect("the token is named");
    assert_eq!(token.id.0, token_id);
    assert!(token.hint.starts_with("fpat_"), "{}", token.hint);
    assert_eq!(agent_row.author, Some(ann));
    assert_eq!((agent_row.revision, agent_row.draft), (2, 0));

    assert!(
        theme_audit::list(store.as_ref(), "other")
            .await
            .unwrap()
            .is_empty()
    );
}

/// A publish ties its own draft's rows to the revision, once; a discarded draft's
/// rows stay untied; a row survives its author's deletion by name and token.
#[tokio::test]
async fn publish_ties_only_its_own_drafts_rows_once() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "administrator").await;
    let editor = session_caller(&state, "ann").await.theme_editor().unwrap();
    let actor = editor.actor();
    let (discarded, current) = (ObjectId(10), ObjectId(11));
    let target = ChangeTarget::Draft;

    for (draft, action, at) in [
        (discarded, ThemeAction::Write, 1),
        (discarded, ThemeAction::Discard, 2),
        (current, ThemeAction::Write, 3),
        (current, ThemeAction::Delete, 4),
    ] {
        theme_audit::record(
            store.as_ref(),
            actor,
            &change("t", action, target(draft)),
            at,
        )
        .await
        .unwrap();
    }

    let untied = theme_audit::untied_rows(store.as_ref(), current)
        .await
        .unwrap();
    assert_eq!(untied.len(), 2);
    let mut publish = Transaction::new();
    theme_audit::stage_tie(&mut publish, &untied, 14);
    theme_audit::stage(
        &mut publish,
        actor,
        &change("t", ThemeAction::Publish, ChangeTarget::Revision(14)),
        5,
    );
    store.transaction(publish).await.expect("publish");

    let rows = theme_audit::list(store.as_ref(), "t").await.unwrap();
    let revisions: Vec<(u64, u64)> = rows.iter().map(|r| (r.draft, r.revision)).collect();
    assert_eq!(
        revisions,
        vec![(10, 0), (10, 0), (11, 14), (11, 14), (0, 14)]
    );
    assert!(
        theme_audit::untied_rows(store.as_ref(), current)
            .await
            .unwrap()
            .is_empty()
    );

    // A second tie of the same rows (a racing publish) is a conflict, not a retie.
    let mut again = Transaction::new();
    theme_audit::stage_tie(&mut again, &untied, 15);
    assert!(matches!(
        store.transaction(again).await,
        Err(ferropress_core::error::CoreError::Conflict(_))
    ));

    // Deleting the author keeps every row, named by text.
    store.delete(&TypeName::from(USER_TYPE), ann).await.unwrap();
    let rows = theme_audit::list(store.as_ref(), "t").await.unwrap();
    assert_eq!(rows.len(), 5);
    assert!(
        rows.iter()
            .all(|r| r.author.is_none() && r.author_name == "User ann")
    );
}

/// A change by a user deleted meanwhile is not recorded without its author: the
/// author link fails the whole transaction.
#[tokio::test]
async fn a_change_by_a_deleted_user_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = seed_user(&store, "ann", "hunter2hunter2", "administrator").await;
    let editor = session_caller(&state, "ann").await.theme_editor().unwrap();
    store.delete(&TypeName::from(USER_TYPE), ann).await.unwrap();
    assert!(
        theme_audit::record(
            store.as_ref(),
            editor.actor(),
            &change("t", ThemeAction::Write, ChangeTarget::Draft(ObjectId(1))),
            1,
        )
        .await
        .is_err()
    );
    assert!(
        theme_audit::list(store.as_ref(), "t")
            .await
            .unwrap()
            .is_empty()
    );
}

/// Id 0 is what non-draft rows store as their draft, so it names no draft: a theme
/// deletion is never handed to a publish to tie.
#[tokio::test]
async fn draft_zero_has_no_untied_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "ann", "hunter2hunter2", "administrator").await;
    let editor = session_caller(&state, "ann").await.theme_editor().unwrap();
    theme_audit::record(
        store.as_ref(),
        editor.actor(),
        &change("t", ThemeAction::DeleteTheme, ChangeTarget::Theme),
        1,
    )
    .await
    .unwrap();
    assert!(
        theme_audit::untied_rows(store.as_ref(), ObjectId(0))
            .await
            .unwrap()
            .is_empty()
    );
}
