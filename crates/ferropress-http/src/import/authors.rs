//! Authors (`docs/import.md`, *Authors*): each export author is matched to an existing
//! user by email, then by login, and adopted; otherwise a user is created with no
//! password. An account is its person's to edit, so a re-run never changes one.

use std::collections::HashSet;

use ferropress_core::USER_TYPE;
use ferropress_core::import_records::AUTHOR_ID_KIND;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_import::report::{Level, Subject};
use ferropress_import::wxr::Author;

use super::Run;
use super::ledger::{Did, Hasher, Plan};
use crate::admin::AdminError;
use crate::admin::users::UserRow;
use crate::admin::users::service::{self as users, NewAccount};

const KIND: &str = "author";

/// The domain an author with no usable email is given: `.invalid` never delivers.
const NO_EMAIL_DOMAIN: &str = "import.invalid";

pub(super) async fn run(run: &mut Run<'_>) -> Result<(), AdminError> {
    // Read only when an account is to be matched or made (listing accounts is the
    // Users screen's, `ManageUsers`).
    let mut accounts: Option<Vec<UserRow>> = None;
    // Usernames this run created: a second login of the same slug form gets a suffix.
    let mut made: HashSet<String> = HashSet::new();
    for author in &run.export.authors {
        if run.stopped() {
            break;
        }
        let login = author.login.trim();
        if login.is_empty() {
            continue;
        }
        let subject = Subject::new(KIND, author.id, login);
        let fingerprint = fingerprint(author);
        let id_key = login.to_owned();
        let current = match run.ledger.record(KIND, &id_key) {
            Some(r) => exists(run, r.target_id).await?.then(String::new),
            None => None,
        };
        // A user's stamp is empty: the import never rewrites an account, so edits to
        // one are the person's own and never a conflict.
        let plan = run.ledger.plan(
            &mut run.report,
            &subject,
            KIND,
            &id_key,
            &fingerprint,
            current.as_deref(),
        );
        let user = match plan {
            Plan::Keep { target, .. } | Plan::Update { target } => {
                run.ledger.count(KIND, Did::Unchanged);
                ObjectId(target)
            }
            Plan::Conflict => {
                // Deleted here since the import (a user's stamp never differs).
                run.deleted_authors.insert(login.to_owned());
                continue;
            }
            Plan::Create => {
                if accounts.is_none() {
                    accounts = Some(users::list(run.state, run.who).await?.users);
                }
                let existing = accounts.as_deref().unwrap_or_default();
                let matched = existing.iter().find(|u| {
                    !author.email.trim().is_empty()
                        && u.email.eq_ignore_ascii_case(author.email.trim())
                });
                let mut username = username_for(login);
                let by_email = matched.is_some();
                let matched = matched.or_else(|| {
                    existing
                        .iter()
                        .find(|u| u.username.eq_ignore_ascii_case(&username))
                });
                if let Some(user) = matched {
                    let email = author.email.trim();
                    if !by_email && !email.is_empty() && !user.email.eq_ignore_ascii_case(email) {
                        run.push(
                            Level::Warning,
                            "author_matched_by_login",
                            &subject,
                            format!(
                                "matched to the account {:?} by its login; that account's email is not the export's {email:?}",
                                user.username
                            ),
                        );
                    }
                    run.ledger.count(KIND, Did::Adopted);
                    let id = ObjectId(user.id);
                    run.ledger
                        .save(
                            run.state,
                            KIND,
                            &id_key,
                            USER_TYPE,
                            user.id,
                            &fingerprint,
                            "",
                            true,
                        )
                        .await?;
                    id
                } else {
                    username = free_username(&username, existing, &made);
                    match create(run, author, &subject, &username).await? {
                        Some(id) => {
                            made.insert(username.to_lowercase());
                            run.ledger.count(KIND, Did::Created);
                            run.ledger
                                .save(
                                    run.state,
                                    KIND,
                                    &id_key,
                                    USER_TYPE,
                                    id.0,
                                    &fingerprint,
                                    "",
                                    false,
                                )
                                .await?;
                            id
                        }
                        None => {
                            run.ledger.count(KIND, Did::Failed);
                            continue;
                        }
                    }
                }
            }
        };
        run.authors.insert(login.to_owned(), user);
        record_author_id(run, author, user).await?;
    }
    Ok(())
}

/// Record which user an author's WordPress ID became, whatever this run did about the account:
/// the account's own record is keyed by its login, and `/?author=<id>` links need the ID.
async fn record_author_id(
    run: &mut Run<'_>,
    author: &Author,
    user: ObjectId,
) -> Result<(), AdminError> {
    let Some(wp_id) = author.id else {
        return Ok(());
    };
    run.ledger
        .save(
            run.state,
            AUTHOR_ID_KIND,
            &wp_id.to_string(),
            USER_TYPE,
            user.0,
            "",
            "",
            false,
        )
        .await
}

/// Create the account for `author`, reporting what had to change. `None` when the
/// service refused it (reported).
async fn create(
    run: &mut Run<'_>,
    author: &Author,
    subject: &Subject,
    username: &str,
) -> Result<Option<ObjectId>, AdminError> {
    let login = author.login.trim();
    if username != login {
        run.push(
            Level::Warning,
            "author_renamed",
            subject,
            format!("the login is not a valid Ferropress username; the account is {username:?}"),
        );
    }
    let email = match ferropress_core::users::validate_email(&author.email) {
        Ok(email) => email,
        Err(_) => {
            let email = format!("{username}@{NO_EMAIL_DOMAIN}");
            run.push(
                Level::Warning,
                "author_email_missing",
                subject,
                format!("no usable email; the account has {email} until an administrator sets the real one"),
            );
            email
        }
    };
    let display = author.display_name.trim();
    let display = ferropress_core::users::validate_display_name(display)
        .ok()
        .unwrap_or_else(|| username.to_owned());
    if run.ledger.dry_run() {
        return Ok(Some(ObjectId(run.placeholder())));
    }
    let made = users::create(
        run.state,
        run.who,
        NewAccount {
            username,
            display_name: Some(&display),
            email: &email,
            role: &run.opts.author_role,
            password: None,
        },
    )
    .await;
    match made {
        Ok(row) => Ok(Some(ObjectId(row.id))),
        Err(e) if super::is_fatal(&e) => Err(e),
        Err(e) => {
            run.push(
                Level::Error,
                "author_failed",
                subject,
                format!("the account could not be created: {}", super::describe(&e)),
            );
            Ok(None)
        }
    }
}

/// `username`, or, when an account this run made has it already (two logins of one
/// slug form, `Jane Doe` and `jane-doe`), it with the first free `-2`, `-3`… suffix.
fn free_username(username: &str, existing: &[UserRow], made: &HashSet<String>) -> String {
    let taken = |name: &str| {
        made.contains(&name.to_lowercase())
            || existing
                .iter()
                .any(|u| u.username.eq_ignore_ascii_case(name))
    };
    if !made.contains(&username.to_lowercase()) {
        return username.to_owned();
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let keep = ferropress_core::users::MAX_USERNAME_CHARS - suffix.len();
            format!(
                "{}{suffix}",
                username.chars().take(keep).collect::<String>()
            )
        })
        .find(|name| !taken(name))
        .expect("some suffix is free")
}

/// The username for a WordPress login: the login itself when Ferropress accepts it,
/// else its slug form (`Jane Doe` → `jane-doe`, `José` → `jose`). A username is
/// ASCII, so letters of other scripts, which a slug keeps, separate like punctuation
/// (as WordPress's `sanitize_user` strips them): `José 山田` → `jose`, and a login
/// with nothing ASCII left is `author`.
fn username_for(login: &str) -> String {
    match ferropress_core::users::validate_username(login) {
        Ok(name) => name,
        Err(_) => ferropress_core::slugify(login)
            .and_then(|slug| {
                let ascii: String = slug
                    .chars()
                    .map(|c| if c.is_ascii() { c } else { ' ' })
                    .collect();
                ferropress_core::slugify(&ascii)
            })
            .map(|s| {
                s.chars()
                    .take(ferropress_core::users::MAX_USERNAME_CHARS)
                    .collect()
            })
            .unwrap_or_else(|| "author".to_owned()),
    }
}

async fn exists(run: &Run<'_>, id: u64) -> Result<bool, AdminError> {
    match run
        .state
        .store
        .get(&TypeName::from(USER_TYPE), ObjectId(id))
        .await
    {
        Ok(_) => Ok(true),
        Err(ferropress_core::error::CoreError::NotFound { .. }) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn fingerprint(author: &Author) -> String {
    Hasher::new(KIND)
        .str(author.login.trim())
        .str(author.email.trim())
        .str(author.display_name.trim())
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_login_of_one_slug_form_gets_a_suffix() {
        let mut made = HashSet::new();
        assert_eq!(free_username("jane-doe", &[], &made), "jane-doe");
        made.insert("jane-doe".to_owned());
        assert_eq!(free_username("jane-doe", &[], &made), "jane-doe-2");
        made.insert("jane-doe-2".to_owned());
        assert_eq!(free_username("Jane-Doe", &[], &made), "Jane-Doe-3");
    }

    #[test]
    fn logins_ferropress_refuses_become_their_slug_form() {
        assert_eq!(username_for("jane.doe@x"), "jane.doe@x");
        assert_eq!(username_for("Jane Doe"), "jane-doe");
        assert_eq!(username_for("José García"), "jose-garcia");
        assert_eq!(username_for("José 山田"), "jose");
        assert_eq!(username_for("山田 太郎"), "author");
        for login in ["José García", "José 山田", "Ünïcödé ✓", "山田 太郎"] {
            let name = username_for(login);
            assert!(
                ferropress_core::users::validate_username(&name).is_ok(),
                "{login:?} → {name:?} is not a valid username"
            );
        }
    }
}
