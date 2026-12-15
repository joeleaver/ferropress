//! The admin sidebar's model: which screens it links to, who sees each one,
//! how they group, and which entry is active for the view showing. Pure data
//! and pure functions, so the entry list, the grouping and the active state are
//! unit-tested here; the rendering and the click dispatch live in `nav_bar`.
//!
//! The sidebar links only to screens that exist. A new screen joins it by
//! adding one row to [`NAV`] (plus its [`NavTarget`] variant, its
//! [`active_target`] arm and its `nav_bar::go` arm).

mod sections;
#[cfg(test)]
mod tests;

pub(super) use sections::nav_sections;

use super::terms_list::display_label;
use super::{
    EntityKind, SettingsTarget, View, VocabLoad, api, can_upload_media, is_admin, is_editor_plus,
};
use crate::api::UserDto;

/// A screen the sidebar can open.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum NavTarget {
    /// The landing screen after sign-in: drafts, what's scheduled, comments waiting.
    Home,
    Posts,
    Pages,
    /// Comment moderation (Editor+, `CommentModerate`).
    Comments,
    /// The site's forms (Editor+, `ManageForms`).
    Forms,
    /// What visitors sent through the forms (under Forms).
    Submissions,
    /// One taxonomy's term list, by taxonomy key (`"category"`, `"tag"`, or a
    /// custom one).
    Taxonomy(String),
    /// The taxonomy screen while the vocabulary hasn't loaded (still loading,
    /// or failed): it opens the same screen, which shows its own loading or
    /// error-and-retry state. Replaced by one [`NavTarget::Taxonomy`] entry per
    /// taxonomy as soon as the vocabulary is ready.
    Taxonomies,
    /// The media library.
    Media,
    /// The active theme's own options (Appearance → Customize, in WordPress terms).
    Appearance,
    /// The theme editor's theme list (Appearance → Theme editor).
    ThemeEditor,
    Menus,
    /// The theme's widget areas (Appearance → Widgets).
    Widgets,
    Users,
    Plugins,
    /// Redirects from old addresses (Tools → Redirection, in WordPress terms).
    Redirects,
    /// Bring a WordPress site in from its export (Tools → Import, in WordPress terms).
    Import,
    Settings,
}

impl NavTarget {
    /// A stable key for the rendered entry list.
    pub(super) fn key(&self) -> String {
        match self {
            NavTarget::Home => "home".to_owned(),
            NavTarget::Posts => "posts".to_owned(),
            NavTarget::Pages => "pages".to_owned(),
            NavTarget::Comments => "comments".to_owned(),
            NavTarget::Forms => "forms".to_owned(),
            NavTarget::Submissions => "submissions".to_owned(),
            NavTarget::Taxonomy(key) => format!("taxonomy:{key}"),
            NavTarget::Taxonomies => "taxonomies".to_owned(),
            NavTarget::Media => "media".to_owned(),
            NavTarget::Appearance => "appearance".to_owned(),
            NavTarget::ThemeEditor => "theme-editor".to_owned(),
            NavTarget::Menus => "menus".to_owned(),
            NavTarget::Widgets => "widgets".to_owned(),
            NavTarget::Users => "users".to_owned(),
            NavTarget::Plugins => "plugins".to_owned(),
            NavTarget::Redirects => "redirects".to_owned(),
            NavTarget::Import => "import".to_owned(),
            NavTarget::Settings => "settings".to_owned(),
        }
    }
}

/// The sidebar's headed groups, in display order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NavGroup {
    /// Home, alone above the headed groups.
    Home,
    /// What gets written and published: posts, pages, media, comments.
    Content,
    /// How the public site looks and behaves.
    Site,
    /// Who may sign in, and the site-wide settings.
    Admin,
}

impl NavGroup {
    /// The group's heading (empty for Home, which has none).
    pub(super) fn heading(self) -> &'static str {
        match self {
            NavGroup::Home => "",
            NavGroup::Content => "Content",
            NavGroup::Site => "Site",
            NavGroup::Admin => "Admin",
        }
    }
}

/// Who may see an entry. A display hint only: the server enforces every
/// capability whatever the nav shows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Access {
    /// Every signed-in role.
    Anyone,
    /// Author, Editor and Administrator (`UploadMedia`).
    AuthorPlus,
    /// Editor and Administrator (`ManageMenus` / `ManageTerms` / `ManageWidgets` /
    /// `CommentModerate` / `ManageForms`).
    EditorPlus,
    /// Administrator only (`ManageUsers` / `ManagePlugins` / `ManageSettings` /
    /// `ManageThemes` / `ManageRedirects` / `ImportContent`).
    Admin,
}

impl Access {
    fn allows(self, user: &Option<UserDto>) -> bool {
        match self {
            Access::Anyone => user.is_some(),
            Access::AuthorPlus => can_upload_media(user),
            Access::EditorPlus => is_editor_plus(user),
            Access::Admin => is_admin(user),
        }
    }
}

/// What one row of the nav table puts in the sidebar: a fixed screen, or the
/// slot that expands to one entry per taxonomy.
enum Slot {
    Screen(NavTarget, &'static str),
    PerTaxonomy,
}

/// One row of the nav table.
struct Row {
    slot: Slot,
    access: Access,
    group: NavGroup,
    /// The entry this one is listed under, if any. A sub-entry whose parent the
    /// user can't see stands at the top of its group instead (an Editor has
    /// Menus and Widgets but not Appearance).
    under: Option<NavTarget>,
}

const fn row(slot: Slot, access: Access, group: NavGroup) -> Row {
    Row {
        slot,
        access,
        group,
        under: None,
    }
}

const fn sub(slot: Slot, access: Access, group: NavGroup, under: NavTarget) -> Row {
    Row {
        slot,
        access,
        group,
        under: Some(under),
    }
}

/// The sidebar, in display order. Home comes first, under no heading. Taxonomies sit under Posts because they
/// classify posts (WordPress puts Categories and Tags under Posts; pages carry
/// none). Menus, Widgets and the theme editor sit under Appearance, as in
/// WordPress.
const NAV: &[Row] = &[
    row(
        Slot::Screen(NavTarget::Home, "Home"),
        Access::Anyone,
        NavGroup::Home,
    ),
    row(
        Slot::Screen(NavTarget::Posts, "Posts"),
        Access::Anyone,
        NavGroup::Content,
    ),
    sub(
        Slot::PerTaxonomy,
        Access::EditorPlus,
        NavGroup::Content,
        NavTarget::Posts,
    ),
    row(
        Slot::Screen(NavTarget::Pages, "Pages"),
        Access::Anyone,
        NavGroup::Content,
    ),
    row(
        Slot::Screen(NavTarget::Media, "Media"),
        Access::AuthorPlus,
        NavGroup::Content,
    ),
    row(
        Slot::Screen(NavTarget::Comments, "Comments"),
        Access::EditorPlus,
        NavGroup::Content,
    ),
    row(
        Slot::Screen(NavTarget::Forms, "Forms"),
        Access::EditorPlus,
        NavGroup::Content,
    ),
    sub(
        Slot::Screen(NavTarget::Submissions, "Submissions"),
        Access::EditorPlus,
        NavGroup::Content,
        NavTarget::Forms,
    ),
    row(
        Slot::Screen(NavTarget::Appearance, "Appearance"),
        Access::Admin,
        NavGroup::Site,
    ),
    sub(
        Slot::Screen(NavTarget::Menus, "Menus"),
        Access::EditorPlus,
        NavGroup::Site,
        NavTarget::Appearance,
    ),
    sub(
        Slot::Screen(NavTarget::Widgets, "Widgets"),
        Access::EditorPlus,
        NavGroup::Site,
        NavTarget::Appearance,
    ),
    sub(
        Slot::Screen(NavTarget::ThemeEditor, "Theme editor"),
        Access::Admin,
        NavGroup::Site,
        NavTarget::Appearance,
    ),
    row(
        Slot::Screen(NavTarget::Plugins, "Plugins"),
        Access::Admin,
        NavGroup::Site,
    ),
    row(
        Slot::Screen(NavTarget::Redirects, "Redirects"),
        Access::Admin,
        NavGroup::Site,
    ),
    row(
        Slot::Screen(NavTarget::Import, "Import"),
        Access::Admin,
        NavGroup::Site,
    ),
    row(
        Slot::Screen(NavTarget::Users, "Users"),
        Access::Admin,
        NavGroup::Admin,
    ),
    row(
        Slot::Screen(NavTarget::Settings, "Settings"),
        Access::Admin,
        NavGroup::Admin,
    ),
];

/// One sidebar entry the user sees.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct NavEntry {
    pub(super) target: NavTarget,
    pub(super) label: String,
    pub(super) group: NavGroup,
    /// The visible entry it is listed under (`None`: top of its group).
    pub(super) parent: Option<NavTarget>,
}

impl NavEntry {
    /// The rendered list's key. Carries the label, so a renamed taxonomy
    /// (same key, new label) is re-rendered rather than kept with its old one.
    pub(super) fn key(&self) -> String {
        format!("{}|{}", self.target.key(), self.label)
    }
}

/// The entries `user` sees, in display order. `vocab_load`/`taxonomies` are
/// the shared taxonomy vocabulary: once it is ready, each taxonomy gets its own
/// entry, named as the term screen names it (its label, else its key); before
/// that, one "Taxonomies" entry stands in for them.
pub(super) fn nav_entries(
    user: &Option<UserDto>,
    vocab_load: VocabLoad,
    taxonomies: &[api::TaxonomyDto],
) -> Vec<NavEntry> {
    let mut entries: Vec<NavEntry> = Vec::new();
    for row in NAV {
        if !row.access.allows(user) {
            continue;
        }
        // Rows come parent first, so a visible parent is already listed.
        let parent = row
            .under
            .clone()
            .filter(|p| entries.iter().any(|e| &e.target == p));
        let entry = |target: NavTarget, label: String| NavEntry {
            target,
            label,
            group: row.group,
            parent: parent.clone(),
        };
        match &row.slot {
            Slot::Screen(target, label) => entries.push(entry(target.clone(), (*label).to_owned())),
            Slot::PerTaxonomy if vocab_load == VocabLoad::Ready => {
                entries.extend(
                    taxonomies
                        .iter()
                        .map(|tax| entry(NavTarget::Taxonomy(tax.key.clone()), display_label(tax))),
                );
            }
            Slot::PerTaxonomy => {
                entries.push(entry(NavTarget::Taxonomies, "Taxonomies".to_owned()))
            }
        }
    }
    entries
}

/// What the app is showing, as far as the nav cares.
pub(super) struct Route<'a> {
    pub(super) view: View,
    pub(super) kind: EntityKind,
    pub(super) settings_target: &'a SettingsTarget,
    /// The term list's taxonomy (`View::Terms`).
    pub(super) active_taxonomy: &'a str,
}

/// The screen the sidebar marks active. A nested view marks the screen it belongs
/// to: the post/page editor its list, the menu editor Menus, a plugin's settings
/// form Plugins. `None` before sign-in.
pub(super) fn active_target(route: &Route<'_>) -> Option<NavTarget> {
    match route.view {
        View::Boot | View::Login => None,
        View::Home => Some(NavTarget::Home),
        View::List | View::Editor => Some(match route.kind {
            EntityKind::Post => NavTarget::Posts,
            EntityKind::Page => NavTarget::Pages,
        }),
        View::Terms => Some(NavTarget::Taxonomy(route.active_taxonomy.to_owned())),
        View::Media => Some(NavTarget::Media),
        View::Users => Some(NavTarget::Users),
        View::Redirects => Some(NavTarget::Redirects),
        View::Import => Some(NavTarget::Import),
        // Opened from your name at the foot of the sidebar, not a nav entry.
        View::Profile => None,
        View::Themes => Some(NavTarget::ThemeEditor),
        View::Menus | View::MenuEditor => Some(NavTarget::Menus),
        View::Widgets => Some(NavTarget::Widgets),
        View::Comments => Some(NavTarget::Comments),
        View::Forms | View::FormEditor => Some(NavTarget::Forms),
        View::Submissions => Some(NavTarget::Submissions),
        View::Plugins => Some(NavTarget::Plugins),
        View::Settings => Some(match route.settings_target {
            SettingsTarget::Site => NavTarget::Settings,
            SettingsTarget::Plugin { .. } => NavTarget::Plugins,
            SettingsTarget::Theme { .. } => NavTarget::Appearance,
        }),
    }
}

/// Whether `entry` is the active one. The stand-in "Taxonomies" entry is
/// active on any taxonomy screen.
pub(super) fn is_active(entry: &NavTarget, active: &Option<NavTarget>) -> bool {
    match (entry, active) {
        (_, None) => false,
        (NavTarget::Taxonomies, Some(NavTarget::Taxonomy(_))) => true,
        (entry, Some(active)) => entry == active,
    }
}
