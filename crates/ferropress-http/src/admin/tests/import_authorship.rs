//! Updating posts that belong to other authors: only Administrators import, and an
//! Administrator may edit anyone's content, so a re-run by a different Administrator
//! updates the imported authors' posts and pages, in the dry run and the import alike,
//! with no refusal on the way.

use super::import_apply::{SAMPLE, apply, site, tally};
use super::*;
use crate::admin::AuthedUser;
use crate::import::Options;
use ferropress_core::actor::Credential;
use ferropress_core::role::Role;
use ferropress_import::report::Level;
use ferropress_import::wxr;

#[tokio::test]
async fn another_administrator_updates_other_authors_posts() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, first) = site(dir.path()).await;
    apply(
        &state,
        &first,
        &wxr::parse(SAMPLE).unwrap(),
        &Options::default(),
    )
    .await;

    // The export changed since: a post of Ada's and the page.
    let changed = SAMPLE
        .replace("Boxed words", "Boxed words, revised")
        .replace("Who we are.", "Who we are now.");
    let changed = wxr::parse(&changed).unwrap();
    let second = AuthedUser {
        id: seed_user(&store, "second", "hunter2hunter2", "administrator").await,
        role: Role::Administrator,
        username: "second".to_owned(),
        display_name: "Second".to_owned(),
        credential: Credential::Cli,
    };
    let dry = apply(
        &state,
        &second,
        &changed,
        &Options {
            dry_run: true,
            ..Options::default()
        },
    )
    .await;
    let real = apply(&state, &second, &changed, &Options::default()).await;

    for (o, run) in [(&dry, "dry run"), (&real, "import")] {
        let errors: Vec<_> = o
            .report
            .findings
            .iter()
            .filter(|f| f.level == Level::Error)
            .collect();
        assert!(errors.is_empty(), "{run}: {errors:#?}");
        assert_eq!(tally(o, "post").updated, 1, "{run}: {}", o.render_tally());
        assert_eq!(tally(o, "page").updated, 1, "{run}: {}", o.render_tally());
        assert_eq!(
            tally(o, "post").failed + tally(o, "page").failed,
            0,
            "{run}"
        );
    }
}
