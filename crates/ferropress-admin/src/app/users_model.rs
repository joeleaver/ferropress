//! The Users screen's pure rules: which fields an edit changes, the body a new
//! account is sent as, who may receive a deleted user's content, and what the
//! screen offers for the account being edited. Plain functions, unit-tested here;
//! the screen itself (`users`) only wires them to signals and the API.

use rinch::prelude::SelectOption;

use crate::api::{self, NewUser, Rejection, UserChanges, UserRow};

/// The role a new account starts with (WordPress's default).
pub(super) const DEFAULT_ROLE: &str = "subscriber";

/// The form's current values.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct UserForm {
    pub(super) username: String,
    pub(super) display_name: String,
    pub(super) email: String,
    pub(super) role: String,
    /// Shown, never sent: the author address can't be edited.
    pub(super) author_slug: String,
}

impl UserForm {
    /// The form for editing `row`.
    pub(super) fn from_row(row: &UserRow) -> Self {
        UserForm {
            username: row.username.clone(),
            display_name: row.display_name.clone(),
            email: row.email.clone(),
            role: row.role.clone(),
            author_slug: row.author_slug.clone(),
        }
    }

    /// A blank form for a new account.
    pub(super) fn blank() -> Self {
        UserForm {
            role: DEFAULT_ROLE.to_owned(),
            ..UserForm::default()
        }
    }
}

/// What saving `form` over `original` changes: only the fields that differ
/// (compared trimmed, as the server stores them). The username can't change.
pub(super) fn changes(original: &UserRow, form: &UserForm) -> UserChanges {
    let differs = |now: &str, was: &str| (now.trim() != was).then(|| now.trim().to_owned());
    UserChanges {
        role: (form.role != original.role).then(|| form.role.clone()),
        display_name: differs(&form.display_name, &original.display_name),
        email: differs(&form.email, &original.email),
    }
}

/// The `POST` body for a new account. A blank display name is left out, so the
/// server uses the username.
pub(super) fn new_user(form: &UserForm, password: &str) -> NewUser {
    let display_name = form.display_name.trim();
    NewUser {
        username: form.username.trim().to_owned(),
        display_name: (!display_name.is_empty()).then(|| display_name.to_owned()),
        email: form.email.trim().to_owned(),
        role: form.role.clone(),
        password: password.to_owned(),
    }
}

/// Whether the new-account form has anything typed in it.
pub(super) fn new_form_touched(form: &UserForm, password: &str) -> bool {
    *form != UserForm::blank() || !password.is_empty()
}

/// The users `deleting`'s content may go to: everyone else, by name.
pub(super) fn heir_options(users: &[UserRow], deleting: u64) -> Vec<SelectOption> {
    users
        .iter()
        .filter(|u| u.id != deleting)
        .map(|u| SelectOption::new(u.id.to_string(), person_label(u)))
        .collect()
}

/// The name an account goes by: its display name, or its username without one.
pub(super) fn person_name(user: &UserRow) -> String {
    if user.display_name.trim().is_empty() {
        user.username.clone()
    } else {
        user.display_name.clone()
    }
}

/// "Display Name (username)", or just the username when they match.
pub(super) fn person_label(user: &UserRow) -> String {
    if user.display_name.is_empty() || user.display_name == user.username {
        user.username.clone()
    } else {
        format!("{} ({})", user.display_name, user.username)
    }
}

/// The list's Content cell: what they author, or "None".
pub(super) fn content_cell(user: &UserRow) -> String {
    if user.posts == 0 && user.pages == 0 {
        "None".to_owned()
    } else {
        content_summary(user)
    }
}

/// The line under an account's name in its editor: username and role.
pub(super) fn account_lede(user: &UserRow) -> String {
    format!("{} \u{00B7} {}", user.username, api::role_label(&user.role))
}

/// "2 posts and 1 page" — what deleting `user` would hand on.
pub(super) fn content_summary(user: &UserRow) -> String {
    let plural = |n: usize, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    match (user.posts, user.pages) {
        (0, 0) => "no posts or pages".to_owned(),
        (0, n) => plural(n, "page"),
        (n, 0) => plural(n, "post"),
        (p, n) => format!("{} and {}", plural(p, "post"), plural(n, "page")),
    }
}

/// The role picker's options.
pub(super) fn role_options() -> Vec<SelectOption> {
    api::ROLES
        .iter()
        .map(|(value, label)| SelectOption::new(*value, *label))
        .collect()
}

/// The message to show under the input for `field`, when the last refusal named
/// it.
pub(super) fn field_error(error: &Option<Rejection>, field: &str) -> String {
    match error {
        Some(r) if r.field.as_deref() == Some(field) => r.message.clone(),
        _ => String::new(),
    }
}

/// A refusal that names no input on the form (shown above the form instead).
/// `fields` are the inputs the form shows.
pub(super) fn general_error(error: &Option<Rejection>, fields: &[&str]) -> String {
    match error {
        Some(r) if !r.field.as_deref().is_some_and(|f| fields.contains(&f)) => r.message.clone(),
        _ => String::new(),
    }
}

/// The "N users" count line.
pub(super) fn count_label(n: usize) -> String {
    if n == 1 {
        "1 user".to_owned()
    } else {
        format!("{n} users")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, username: &str, display: &str, role: &str) -> UserRow {
        UserRow {
            id,
            username: username.to_owned(),
            display_name: display.to_owned(),
            author_slug: String::new(),
            email: format!("{username}@x.test"),
            role: role.to_owned(),
            password_set: true,
            posts: 0,
            pages: 0,
        }
    }

    #[test]
    fn an_edit_sends_only_what_changed() {
        let ann = row(3, "ann", "Ann", "author");
        let mut form = UserForm::from_row(&ann);
        assert!(changes(&ann, &form).is_empty());
        form.role = "editor".to_owned();
        form.display_name = " Ann ".to_owned();
        assert_eq!(
            changes(&ann, &form),
            UserChanges {
                role: Some("editor".to_owned()),
                ..UserChanges::default()
            },
            "a display name that only gained spaces is unchanged",
        );
        form.email = " new@x.test ".to_owned();
        assert_eq!(changes(&ann, &form).email.as_deref(), Some("new@x.test"));
    }

    #[test]
    fn a_new_account_trims_and_omits_a_blank_display_name() {
        let form = UserForm {
            username: " bo ".to_owned(),
            display_name: "  ".to_owned(),
            email: " bo@x.test".to_owned(),
            role: "author".to_owned(),
            author_slug: String::new(),
        };
        let body = new_user(&form, " pass word ");
        assert_eq!(body.username, "bo");
        assert_eq!(body.display_name, None);
        assert_eq!(body.email, "bo@x.test");
        assert_eq!(body.password, " pass word ", "a password is sent as typed");
        assert!(!new_form_touched(&UserForm::blank(), ""));
        assert!(new_form_touched(&UserForm::blank(), "x"));
        assert!(new_form_touched(&form, ""));
    }

    #[test]
    fn content_goes_to_anyone_but_the_deleted_user() {
        let users = [
            row(1, "jane", "Jane", "administrator"),
            row(3, "ann", "ann", "author"),
        ];
        let opts = heir_options(&users, 3);
        assert_eq!(opts.len(), 1);
        assert_eq!(opts[0].value, "1");
        assert_eq!(opts[0].label, "Jane (jane)");
        assert_eq!(person_label(&users[1]), "ann");
    }

    #[test]
    fn an_account_without_a_display_name_goes_by_its_username() {
        assert_eq!(person_name(&row(1, "ann", "Ann Lee", "editor")), "Ann Lee");
        assert_eq!(person_name(&row(1, "ann", " ", "editor")), "ann");
    }

    #[test]
    fn the_content_cell_says_none_for_an_author_of_nothing() {
        let mut u = row(1, "ann", "Ann", "editor");
        assert_eq!(content_cell(&u), "None");
        u.pages = 1;
        assert_eq!(content_cell(&u), "1 page");
    }

    #[test]
    fn the_editor_lede_names_the_username_and_role() {
        let u = row(1, "ann", "Ann", "editor");
        assert_eq!(account_lede(&u), "ann \u{00B7} Editor");
    }

    #[test]
    fn the_content_summary_counts_posts_and_pages() {
        let mut u = row(1, "a", "A", "author");
        assert_eq!(content_summary(&u), "no posts or pages");
        u.posts = 1;
        assert_eq!(content_summary(&u), "1 post");
        u.pages = 2;
        assert_eq!(content_summary(&u), "1 post and 2 pages");
        u.posts = 0;
        assert_eq!(content_summary(&u), "2 pages");
    }

    #[test]
    fn refusals_land_on_their_field_or_above_the_form() {
        let err = Some(Rejection {
            message: "taken".to_owned(),
            field: Some("email".to_owned()),
        });
        assert_eq!(field_error(&err, "email"), "taken");
        assert_eq!(field_error(&err, "username"), "");
        assert_eq!(general_error(&err, &["email"]), "");
        assert_eq!(
            general_error(&err, &["role"]),
            "taken",
            "not a field on this form"
        );
        let loose = Some(Rejection {
            message: "boom".to_owned(),
            field: None,
        });
        assert_eq!(general_error(&loose, &["email"]), "boom");
        assert_eq!(general_error(&None, &["email"]), "");
    }
}
