//! Who may import: only Administrators. Every entry point (the admin's routes, MCP's
//! tools, the command line) asks [`Importer::authorize`], and the import and its jobs
//! take the `Importer` it gives, so these are the one check behind all of them. The
//! routes and tools are tested in `import_jobs` and `mcp::tests::import`.

use super::import_apply::{sample, site};
use super::*;
use crate::admin::{AdminError, AuthedUser};
use crate::import::{self, Importer, ONLY_ADMINISTRATORS, Options};
use ferropress_core::actor::Credential;
use ferropress_core::role::Role;

fn user(role: Role) -> AuthedUser {
    AuthedUser {
        id: ferropress_core::value::ObjectId(1),
        role,
        username: role.as_str().to_owned(),
        display_name: String::new(),
        credential: Credential::Session,
    }
}

fn refused_as_not_an_administrator(e: AdminError) {
    match e {
        AdminError::ForbiddenBecause(m) => assert_eq!(m, ONLY_ADMINISTRATORS),
        other => panic!("refused as {other:?}"),
    }
}

#[test]
fn only_an_administrator_is_an_importer() {
    assert!(Importer::authorize(&user(Role::Administrator)).is_ok());
    for role in [
        Role::Editor,
        Role::Author,
        Role::Contributor,
        Role::Subscriber,
    ] {
        refused_as_not_an_administrator(Importer::authorize(&user(role)).unwrap_err());
    }
}

/// The command line's `--as`: an Administrator imports, an Editor or an Author is
/// refused before anything is read or written.
#[tokio::test]
async fn the_command_line_imports_only_as_an_administrator() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, _) = site(dir.path()).await;
    fixtures::seed_user(&store, "ed", "pw", "editor").await;
    fixtures::seed_user(&store, "writer", "pw", "author").await;

    for name in ["ed", "writer"] {
        refused_as_not_an_administrator(import::acting_as(&state, name).await.unwrap_err());
    }
    assert!(matches!(
        import::acting_as(&state, "nobody").await,
        Err(AdminError::NotFoundBecause(_))
    ));

    let importer = import::acting_as(&state, "admin")
        .await
        .expect("an Administrator imports");
    assert_eq!(importer.user().role, Role::Administrator);
    assert_eq!(importer.user().credential, Credential::Cli);
    let outcome = import::apply(
        &state,
        &importer,
        &sample(),
        &Options::default(),
        &super::import_apply::Png,
    )
    .await
    .expect("the import runs");
    assert!(outcome.wrote(), "{}", outcome.render_tally());
    assert_eq!(
        store
            .scan(&TypeName::from(POST_TYPE))
            .await
            .expect("scan")
            .len(),
        5
    );
}
