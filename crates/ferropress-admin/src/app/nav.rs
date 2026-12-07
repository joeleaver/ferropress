//! The admin top nav's model: which screens it links to, who sees each one,
//! and which entry is active for the view showing. Pure data and pure
//! functions, so the entry list and the active state are unit-tested here;
//! the rendering and the click dispatch live in `nav_bar`.
//!
//! The nav links only to screens that exist. A new top-level screen joins the
//! nav by adding one row to [`NAV`] (plus its [`NavTarget`] variant, its
//! [`active_target`] arm and its `nav_bar::go` arm).

use super::terms_list::display_label;
use super::{
    EntityKind, SettingsTarget, View, VocabLoad, api, can_upload_media, is_admin, is_editor_plus,
};
use crate::api::UserDto;

/// A top-level admin screen the nav can open.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum NavTarget {
    Posts,
    Pages,
    /// Comment moderation (Editor+, `CommentModerate`).
    Comments,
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
    Menus,
    /// The theme's widget areas (Appearance → Widgets).
    Widgets,
    Users,
    Plugins,
    /// Redirects from old addresses (Tools → Redirection, in WordPress terms).
    Redirects,
    Settings,
}

impl NavTarget {
    /// A stable key for the rendered entry list.
    pub(super) fn key(&self) -> String {
        match self {
            NavTarget::Posts => "posts".to_owned(),
            NavTarget::Pages => "pages".to_owned(),
            NavTarget::Comments => "comments".to_owned(),
            NavTarget::Taxonomy(key) => format!("taxonomy:{key}"),
            NavTarget::Taxonomies => "taxonomies".to_owned(),
            NavTarget::Media => "media".to_owned(),
            NavTarget::Appearance => "appearance".to_owned(),
            NavTarget::Menus => "menus".to_owned(),
            NavTarget::Widgets => "widgets".to_owned(),
            NavTarget::Users => "users".to_owned(),
            NavTarget::Plugins => "plugins".to_owned(),
            NavTarget::Redirects => "redirects".to_owned(),
            NavTarget::Settings => "settings".to_owned(),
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
    /// `CommentModerate`).
    EditorPlus,
    /// Administrator only (`ManageUsers` / `ManagePlugins` / `ManageSettings`).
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

/// One row of the nav table: a fixed screen, or the slot that expands to one
/// entry per taxonomy.
enum Slot {
    Screen(NavTarget, &'static str),
    PerTaxonomy,
}

/// The nav, in display order. Taxonomies sit next to Posts because they
/// classify posts (WordPress puts Categories and Tags under Posts); Media
/// follows them, before Pages, as in WordPress, and Comments follows Pages.
const NAV: &[(Slot, Access)] = &[
    (Slot::Screen(NavTarget::Posts, "Posts"), Access::Anyone),
    (Slot::PerTaxonomy, Access::EditorPlus),
    (Slot::Screen(NavTarget::Media, "Media"), Access::AuthorPlus),
    (Slot::Screen(NavTarget::Pages, "Pages"), Access::Anyone),
    (
        Slot::Screen(NavTarget::Comments, "Comments"),
        Access::EditorPlus,
    ),
    (
        Slot::Screen(NavTarget::Appearance, "Appearance"),
        Access::Admin,
    ),
    (Slot::Screen(NavTarget::Menus, "Menus"), Access::EditorPlus),
    (
        Slot::Screen(NavTarget::Widgets, "Widgets"),
        Access::EditorPlus,
    ),
    (Slot::Screen(NavTarget::Users, "Users"), Access::Admin),
    (Slot::Screen(NavTarget::Plugins, "Plugins"), Access::Admin),
    (
        Slot::Screen(NavTarget::Redirects, "Redirects"),
        Access::Admin,
    ),
    (Slot::Screen(NavTarget::Settings, "Settings"), Access::Admin),
];

/// One rendered nav entry.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct NavEntry {
    pub(super) target: NavTarget,
    pub(super) label: String,
}

impl NavEntry {
    /// The rendered list's key. Carries the label, so a renamed taxonomy
    /// (same key, new label) is re-rendered rather than kept with its old one.
    pub(super) fn key(&self) -> String {
        format!("{}|{}", self.target.key(), self.label)
    }
}

/// The entries `user` sees. `vocab_load`/`taxonomies` are the shared taxonomy
/// vocabulary: once it is ready, each taxonomy gets its own entry, named as
/// the term screen names it (its label, else its key); before that, one "Taxonomies"
/// entry stands in for them.
pub(super) fn nav_entries(
    user: &Option<UserDto>,
    vocab_load: VocabLoad,
    taxonomies: &[api::TaxonomyDto],
) -> Vec<NavEntry> {
    let mut entries = Vec::new();
    for (slot, access) in NAV {
        if !access.allows(user) {
            continue;
        }
        match slot {
            Slot::Screen(target, label) => entries.push(NavEntry {
                target: target.clone(),
                label: (*label).to_owned(),
            }),
            Slot::PerTaxonomy if vocab_load == VocabLoad::Ready => {
                entries.extend(taxonomies.iter().map(|tax| NavEntry {
                    target: NavTarget::Taxonomy(tax.key.clone()),
                    label: display_label(tax),
                }));
            }
            Slot::PerTaxonomy => entries.push(NavEntry {
                target: NavTarget::Taxonomies,
                label: "Taxonomies".to_owned(),
            }),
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
    /// The term editor's taxonomy (`View::TermEditor`).
    pub(super) edit_taxonomy: &'a str,
}

/// The screen the nav marks active. A nested view marks the screen it belongs
/// to: the post/page editor its list, the menu editor Menus, the term editor
/// its own taxonomy, a plugin's settings form Plugins. `None` before sign-in.
pub(super) fn active_target(route: &Route<'_>) -> Option<NavTarget> {
    match route.view {
        View::Boot | View::Login => None,
        View::List | View::Editor => Some(match route.kind {
            EntityKind::Post => NavTarget::Posts,
            EntityKind::Page => NavTarget::Pages,
        }),
        View::Terms => Some(NavTarget::Taxonomy(route.active_taxonomy.to_owned())),
        View::TermEditor => Some(NavTarget::Taxonomy(route.edit_taxonomy.to_owned())),
        View::Media => Some(NavTarget::Media),
        View::Users => Some(NavTarget::Users),
        View::Redirects => Some(NavTarget::Redirects),
        // Opened from your name in the bar, not a nav entry.
        View::Profile => None,
        // The theme editor is part of Appearance (its "Theme editor" link).
        View::Themes => Some(NavTarget::Appearance),
        View::Menus | View::MenuEditor => Some(NavTarget::Menus),
        View::Widgets => Some(NavTarget::Widgets),
        View::Comments => Some(NavTarget::Comments),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn user(role: &str) -> Option<UserDto> {
        Some(UserDto {
            id: 1,
            username: "u".to_owned(),
            display_name: String::new(),
            role: role.to_owned(),
        })
    }

    fn tax(key: &str, label: &str) -> api::TaxonomyDto {
        api::TaxonomyDto {
            id: 0,
            key: key.to_owned(),
            label: label.to_owned(),
            hierarchical: key == "category",
            multiple: true,
        }
    }

    fn vocab() -> Vec<api::TaxonomyDto> {
        vec![
            tax("category", "Categories"),
            tax("tag", "Tags"),
            tax("genre", "Genres"),
        ]
    }

    fn labels(entries: &[NavEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.label.as_str()).collect()
    }

    #[test]
    fn an_administrator_sees_every_screen_and_every_taxonomy() {
        let entries = nav_entries(&user("administrator"), VocabLoad::Ready, &vocab());
        assert_eq!(
            labels(&entries),
            [
                "Posts",
                "Categories",
                "Tags",
                "Genres",
                "Media",
                "Pages",
                "Comments",
                "Appearance",
                "Menus",
                "Widgets",
                "Users",
                "Plugins",
                "Redirects",
                "Settings"
            ],
        );
        assert_eq!(
            entries[2].target,
            NavTarget::Taxonomy("tag".to_owned()),
            "Tags opens the tag taxonomy, not whichever one the term screen last showed",
        );
    }

    #[test]
    fn an_editor_sees_content_taxonomies_and_menus_but_no_admin_screens() {
        let entries = nav_entries(&user("editor"), VocabLoad::Ready, &vocab());
        assert_eq!(
            labels(&entries),
            [
                "Posts",
                "Categories",
                "Tags",
                "Genres",
                "Media",
                "Pages",
                "Comments",
                "Menus",
                "Widgets"
            ],
        );
    }

    #[test]
    fn an_author_sees_posts_media_and_pages() {
        let entries = nav_entries(&user("author"), VocabLoad::Ready, &vocab());
        assert_eq!(labels(&entries), ["Posts", "Media", "Pages"]);
    }

    #[test]
    fn a_contributor_sees_only_posts_and_pages() {
        // A contributor can't upload (`UploadMedia` is Author+), so no Media.
        let entries = nav_entries(&user("contributor"), VocabLoad::Ready, &vocab());
        assert_eq!(labels(&entries), ["Posts", "Pages"]);
    }

    #[test]
    fn nobody_signed_in_sees_nothing() {
        assert!(nav_entries(&None, VocabLoad::Ready, &vocab()).is_empty());
    }

    #[test]
    fn an_unloaded_vocabulary_shows_one_taxonomies_entry() {
        for load in [VocabLoad::Loading, VocabLoad::Error] {
            // Even a stale list must not be offered as if it were current.
            let entries = nav_entries(&user("editor"), load, &vocab());
            assert_eq!(
                labels(&entries),
                [
                    "Posts",
                    "Taxonomies",
                    "Media",
                    "Pages",
                    "Comments",
                    "Menus",
                    "Widgets"
                ],
                "{load:?}"
            );
            assert_eq!(entries[1].target, NavTarget::Taxonomies);
        }
    }

    #[test]
    fn a_site_without_taxonomies_has_no_taxonomy_entries() {
        let entries = nav_entries(&user("editor"), VocabLoad::Ready, &[]);
        assert_eq!(
            labels(&entries),
            ["Posts", "Media", "Pages", "Comments", "Menus", "Widgets"]
        );
    }

    #[test]
    fn a_blank_taxonomy_label_falls_back_to_its_key() {
        let entries = nav_entries(&user("editor"), VocabLoad::Ready, &[tax("topic", "  ")]);
        assert_eq!(entries[1].label, "topic");
    }

    #[test]
    fn a_renamed_taxonomy_gets_a_new_entry_key() {
        let before = &nav_entries(&user("editor"), VocabLoad::Ready, &[tax("tag", "Tags")])[1];
        let after = &nav_entries(&user("editor"), VocabLoad::Ready, &[tax("tag", "Labels")])[1];
        assert_eq!(before.target, after.target);
        assert_ne!(before.key(), after.key());
    }

    #[test]
    fn entry_keys_are_unique() {
        let entries = nav_entries(&user("administrator"), VocabLoad::Ready, &vocab());
        let mut keys: Vec<String> = entries.iter().map(|e| e.target.key()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), entries.len(), "targets are unique");
        let mut keys: Vec<String> = entries.iter().map(NavEntry::key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), entries.len());
    }

    fn route(view: View) -> Route<'static> {
        Route {
            view,
            kind: EntityKind::Post,
            settings_target: &SettingsTarget::Site,
            active_taxonomy: "tag",
            edit_taxonomy: "category",
        }
    }

    #[test]
    fn every_signed_in_view_marks_its_screen() {
        let taxonomy = |k: &str| Some(NavTarget::Taxonomy(k.to_owned()));
        let cases = [
            (View::List, Some(NavTarget::Posts)),
            (View::Editor, Some(NavTarget::Posts)),
            (View::Terms, taxonomy("tag")),
            (View::TermEditor, taxonomy("category")),
            (View::Media, Some(NavTarget::Media)),
            (View::Menus, Some(NavTarget::Menus)),
            (View::MenuEditor, Some(NavTarget::Menus)),
            (View::Plugins, Some(NavTarget::Plugins)),
            (View::Settings, Some(NavTarget::Settings)),
            (View::Widgets, Some(NavTarget::Widgets)),
            (View::Comments, Some(NavTarget::Comments)),
            (View::Users, Some(NavTarget::Users)),
            (View::Redirects, Some(NavTarget::Redirects)),
            (View::Profile, None),
            (View::Themes, Some(NavTarget::Appearance)),
            (View::Boot, None),
            (View::Login, None),
        ];
        for (view, want) in cases {
            assert_eq!(active_target(&route(view)), want, "{view:?}");
        }
    }

    #[test]
    fn the_page_list_and_page_editor_mark_pages() {
        for view in [View::List, View::Editor] {
            let r = Route {
                kind: EntityKind::Page,
                ..route(view)
            };
            assert_eq!(active_target(&r), Some(NavTarget::Pages), "{view:?}");
        }
    }

    #[test]
    fn a_plugins_settings_form_marks_plugins() {
        let target = SettingsTarget::Plugin {
            id: "demo".to_owned(),
            name: "Demo".to_owned(),
        };
        let r = Route {
            settings_target: &target,
            ..route(View::Settings)
        };
        assert_eq!(active_target(&r), Some(NavTarget::Plugins));
    }

    #[test]
    fn the_theme_options_form_marks_appearance() {
        let target = SettingsTarget::Theme {
            label: "Minimal".to_owned(),
        };
        let r = Route {
            settings_target: &target,
            ..route(View::Settings)
        };
        assert_eq!(active_target(&r), Some(NavTarget::Appearance));
    }

    #[test]
    fn exactly_one_entry_is_active_on_every_screen() {
        let entries = nav_entries(&user("administrator"), VocabLoad::Ready, &vocab());
        for view in [
            View::List,
            View::Editor,
            View::Terms,
            View::TermEditor,
            View::Media,
            View::Menus,
            View::MenuEditor,
            View::Widgets,
            View::Comments,
            View::Users,
            View::Redirects,
            View::Plugins,
            View::Settings,
        ] {
            let active = active_target(&route(view));
            let lit: Vec<&str> = entries
                .iter()
                .filter(|e| is_active(&e.target, &active))
                .map(|e| e.label.as_str())
                .collect();
            assert_eq!(lit.len(), 1, "{view:?} lit {lit:?}");
        }
        let on_tags = active_target(&route(View::Terms));
        let lit: Vec<&str> = entries
            .iter()
            .filter(|e| is_active(&e.target, &on_tags))
            .map(|e| e.label.as_str())
            .collect();
        assert_eq!(lit, ["Tags"], "only the showing taxonomy is active");
    }

    /// Sign-out (or an expired session) must drop the vocabulary for real: if
    /// `vocab_load` stayed `Ready`, `load_vocab` would skip the next session's
    /// fetch and its nav would have no taxonomy entries at all.
    #[test]
    fn a_session_end_makes_the_next_session_refetch_the_vocabulary() {
        use rinch::Scope;
        let scope = Scope::new();
        scope.run(|| {
            let auth = super::super::AuthCtx::default();
            auth.vocab_taxonomies.set(vocab());
            auth.vocab_load.set(VocabLoad::Ready);
            let gen_before = auth.vocab_gen.get();

            auth.clear_vocab();

            assert_ne!(auth.vocab_load.get(), VocabLoad::Ready);
            assert!(
                auth.vocab_gen.get() > gen_before,
                "a fetch still in flight from the ended session must be dropped",
            );
            let entries = nav_entries(
                &user("editor"),
                auth.vocab_load.get(),
                &auth.vocab_taxonomies.get(),
            );
            assert_eq!(
                labels(&entries),
                [
                    "Posts",
                    "Taxonomies",
                    "Media",
                    "Pages",
                    "Comments",
                    "Menus",
                    "Widgets"
                ]
            );
        });
        scope.dispose();
    }

    #[test]
    fn the_taxonomies_stand_in_is_active_on_any_taxonomy_screen() {
        let on_terms = Some(NavTarget::Taxonomy("tag".to_owned()));
        assert!(is_active(&NavTarget::Taxonomies, &on_terms));
        assert!(!is_active(&NavTarget::Taxonomies, &Some(NavTarget::Posts)));
        assert!(!is_active(&NavTarget::Posts, &None));
    }
}
