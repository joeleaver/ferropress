//! Users, roles, and capabilities — the WP 5-tier cumulative ladder, retyped.
//!
//! WP stores roles+caps as a serialized PHP array in usermeta. We model `Role`
//! as an enum and `Capability` as an explicit typed permission set, with a
//! `capabilities()` mapping that encodes the cumulative hierarchy (each tier
//! includes everything below it). Per-content-type caps can extend this later
//! via the type registry; the base ladder is fixed because it is exactly what WP
//! users expect.

use std::collections::BTreeSet;

/// The five cumulative roles. Order matters: each includes all caps of those
/// before it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Subscriber,
    Contributor,
    Author,
    Editor,
    Administrator,
}

/// A single typed capability. Replaces WP's stringly-typed cap names. Extend as
/// surfaces grow; keep it an explicit enum so permission checks are exhaustive.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Read,
    CommentModerate,
    UploadMedia,
    EditOwnContent,
    PublishOwnContent,
    EditOthersContent,
    PublishOthersContent,
    ManageTerms,
    ManageMenus,
    /// Author/edit/reorder/delete sidebar `Widget`s (Editor tier, joining
    /// `ManageMenus`/`ManageTerms` — T6 ruling). INVARIANT: sanitization of
    /// widget-authored HTML (`sanitize_widget_html`) is UNCONDITIONAL for
    /// every role that holds this capability, forever — ferropress has no
    /// `unfiltered_html` tier. The sanitizer, not this capability check, is
    /// the XSS boundary; no future per-user grant mechanism may reopen it by
    /// bypassing the sanitizer for a "trusted" role.
    ManageWidgets,
    ManageSettings,
    ManageUsers,
    ManagePlugins,
    /// Edit themes from the admin or over MCP: read and write drafts, publish,
    /// revert, fork (Administrator tier). Theme code is site-wide script that runs in
    /// a signed-in Administrator's browser, so only the role trusted with that holds
    /// it; theme services take a `theme_editor::ThemeEditor`, which proves it.
    ManageThemes,
    /// List, add, edit and delete the site's `Redirect`s (Administrator tier, as
    /// WordPress's Redirection plugin gates its screen on `manage_options`): a
    /// redirect can send any of the site's URLs to another site.
    ManageRedirects,
    /// Import a WordPress export from the admin, over MCP or from the command line
    /// (Administrator tier, as WordPress's importers need `import`, which only
    /// Administrators hold): uploading an export, running it and reading its jobs. An
    /// import makes accounts, menus and redirects and writes in every author's name, so
    /// only the role that may do all of that holds it; the import services take an
    /// `Importer`, which proves it.
    ImportContent,
    /// Forms and their submissions: create, edit, trash, restore and delete forms, read,
    /// mark, export and delete submissions (`docs/design/forms.md`, 3.3). Editor and up.
    ManageForms,
    /// A form's off-site actions (a webhook, a plugin action): they send visitors'
    /// personal data elsewhere, so Administrators only (`docs/design/forms.md`, 4.1).
    ManageFormActions,
    /// Upload, replace and delete site files: files served as uploaded at a path of
    /// their own, such as `/tool.html` (`ferropress_core::site_files`). An HTML or SVG
    /// file runs its scripts on the site's origin, in a signed-in Administrator's
    /// browser too, the same trust as editing the theme, so Administrators only.
    ManageSiteFiles,
}

impl Role {
    /// The stored snake_case name (the same string serde writes).
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Subscriber => "subscriber",
            Role::Contributor => "contributor",
            Role::Author => "author",
            Role::Editor => "editor",
            Role::Administrator => "administrator",
        }
    }

    /// The full capability set granted by this role (cumulative).
    pub fn capabilities(self) -> BTreeSet<Capability> {
        use Capability::*;
        let mut caps = BTreeSet::new();
        // Each arm falls through conceptually by inserting its own tier then the
        // lower tiers; implemented explicitly to stay exhaustive + auditable.
        match self {
            Role::Administrator => {
                caps.extend([
                    ManageUsers,
                    ManagePlugins,
                    ManageThemes,
                    ManageSettings,
                    ManageRedirects,
                    ImportContent,
                    ManageFormActions,
                    ManageSiteFiles,
                ]);
                caps.extend(Role::Editor.capabilities());
            }
            Role::Editor => {
                caps.extend([
                    EditOthersContent,
                    PublishOthersContent,
                    ManageTerms,
                    ManageMenus,
                    ManageWidgets,
                    ManageForms,
                    CommentModerate,
                ]);
                caps.extend(Role::Author.capabilities());
            }
            Role::Author => {
                caps.extend([PublishOwnContent, UploadMedia]);
                caps.extend(Role::Contributor.capabilities());
            }
            Role::Contributor => {
                caps.extend([EditOwnContent]);
                caps.extend(Role::Subscriber.capabilities());
            }
            Role::Subscriber => {
                caps.insert(Read);
            }
        }
        caps
    }

    pub fn has(self, cap: Capability) -> bool {
        self.capabilities().contains(&cap)
    }
}

/// An unknown role name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownRole;

impl std::str::FromStr for Role {
    type Err = UnknownRole;

    /// Parse the exact stored name ([`Role::as_str`]).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        [
            Role::Subscriber,
            Role::Contributor,
            Role::Author,
            Role::Editor,
            Role::Administrator,
        ]
        .into_iter()
        .find(|role| role.as_str() == s)
        .ok_or(UnknownRole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ManageWidgets` joins `ManageMenus`/`ManageTerms` in the Editor tier
    /// (T6 ruling: Editor+, not Administrator-only) and is cumulative upward.
    /// `as_str` is the serde name, so a row written either way parses back.
    #[test]
    fn as_str_matches_serde() {
        for role in [
            Role::Subscriber,
            Role::Contributor,
            Role::Author,
            Role::Editor,
            Role::Administrator,
        ] {
            assert_eq!(serde_json::to_value(role).unwrap(), role.as_str());
            assert_eq!(role.as_str().parse::<Role>(), Ok(role));
        }
    }

    #[test]
    fn manage_forms_is_editor_plus_and_form_actions_administrator_only() {
        for (role, forms, actions) in [
            (Role::Subscriber, false, false),
            (Role::Contributor, false, false),
            (Role::Author, false, false),
            (Role::Editor, true, false),
            (Role::Administrator, true, true),
        ] {
            assert_eq!(role.has(Capability::ManageForms), forms, "{role:?}");
            assert_eq!(role.has(Capability::ManageFormActions), actions, "{role:?}");
        }
    }

    #[test]
    fn manage_site_files_is_administrator_only() {
        for role in [
            Role::Subscriber,
            Role::Contributor,
            Role::Author,
            Role::Editor,
        ] {
            assert!(!role.has(Capability::ManageSiteFiles), "{role:?}");
        }
        assert!(Role::Administrator.has(Capability::ManageSiteFiles));
    }

    #[test]
    fn manage_widgets_is_editor_plus() {
        assert!(!Role::Subscriber.has(Capability::ManageWidgets));
        assert!(!Role::Contributor.has(Capability::ManageWidgets));
        assert!(!Role::Author.has(Capability::ManageWidgets));
        assert!(Role::Editor.has(Capability::ManageWidgets));
        assert!(Role::Administrator.has(Capability::ManageWidgets));
    }

    #[test]
    fn manage_redirects_is_administrator_only() {
        for role in [
            Role::Subscriber,
            Role::Contributor,
            Role::Author,
            Role::Editor,
        ] {
            assert!(!role.has(Capability::ManageRedirects), "{role:?}");
        }
        assert!(Role::Administrator.has(Capability::ManageRedirects));
    }

    #[test]
    fn import_content_is_administrator_only() {
        for role in [
            Role::Subscriber,
            Role::Contributor,
            Role::Author,
            Role::Editor,
        ] {
            assert!(!role.has(Capability::ImportContent), "{role:?}");
        }
        assert!(Role::Administrator.has(Capability::ImportContent));
    }

    #[test]
    fn manage_themes_is_administrator_only() {
        for role in [
            Role::Subscriber,
            Role::Contributor,
            Role::Author,
            Role::Editor,
        ] {
            assert!(!role.has(Capability::ManageThemes), "{role:?}");
        }
        assert!(Role::Administrator.has(Capability::ManageThemes));
    }
}
