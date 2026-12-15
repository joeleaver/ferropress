//! The sidebar model's tests: who sees which entries, how they group, and
//! which one each view marks active.

use super::sections::{NavItem, NavSection};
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
            "Home",
            "Posts",
            "Categories",
            "Tags",
            "Genres",
            "Pages",
            "Media",
            "Comments",
            "Forms",
            "Submissions",
            "Appearance",
            "Menus",
            "Widgets",
            "Theme editor",
            "Plugins",
            "Redirects",
            "Import",
            "Users",
            "Settings"
        ],
    );
    assert_eq!(
        entries[3].target,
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
            "Home",
            "Posts",
            "Categories",
            "Tags",
            "Genres",
            "Pages",
            "Media",
            "Comments",
            "Forms",
            "Submissions",
            "Menus",
            "Widgets"
        ],
    );
}

#[test]
fn an_author_sees_posts_pages_and_media() {
    let entries = nav_entries(&user("author"), VocabLoad::Ready, &vocab());
    assert_eq!(labels(&entries), ["Home", "Posts", "Pages", "Media"]);
}

#[test]
fn only_an_administrator_sees_import() {
    for role in ["editor", "author", "contributor", "subscriber"] {
        let entries = nav_entries(&user(role), VocabLoad::Ready, &vocab());
        assert!(
            !entries.iter().any(|e| e.target == NavTarget::Import),
            "{role}"
        );
    }
    let entries = nav_entries(&user("administrator"), VocabLoad::Ready, &vocab());
    assert!(entries.iter().any(|e| e.target == NavTarget::Import));
}

#[test]
fn a_contributor_sees_only_posts_and_pages() {
    // A contributor can't upload (`UploadMedia` is Author+), so no Media.
    let entries = nav_entries(&user("contributor"), VocabLoad::Ready, &vocab());
    assert_eq!(labels(&entries), ["Home", "Posts", "Pages"]);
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
                "Home",
                "Posts",
                "Taxonomies",
                "Pages",
                "Media",
                "Comments",
                "Forms",
                "Submissions",
                "Menus",
                "Widgets"
            ],
            "{load:?}"
        );
        assert_eq!(entries[2].target, NavTarget::Taxonomies);
    }
}

#[test]
fn a_site_without_taxonomies_has_no_taxonomy_entries() {
    let entries = nav_entries(&user("editor"), VocabLoad::Ready, &[]);
    assert_eq!(
        labels(&entries),
        [
            "Home",
            "Posts",
            "Pages",
            "Media",
            "Comments",
            "Forms",
            "Submissions",
            "Menus",
            "Widgets"
        ]
    );
}

#[test]
fn a_blank_taxonomy_label_falls_back_to_its_key() {
    let entries = nav_entries(&user("editor"), VocabLoad::Ready, &[tax("topic", "  ")]);
    assert_eq!(entries[2].label, "topic");
}

#[test]
fn a_renamed_taxonomy_gets_a_new_entry_key() {
    let before = &nav_entries(&user("editor"), VocabLoad::Ready, &[tax("tag", "Tags")])[2];
    let after = &nav_entries(&user("editor"), VocabLoad::Ready, &[tax("tag", "Labels")])[2];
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
    }
}

#[test]
fn every_signed_in_view_marks_its_screen() {
    let taxonomy = |k: &str| Some(NavTarget::Taxonomy(k.to_owned()));
    let cases = [
        (View::Home, Some(NavTarget::Home)),
        (View::List, Some(NavTarget::Posts)),
        (View::Editor, Some(NavTarget::Posts)),
        (View::Terms, taxonomy("tag")),
        (View::Media, Some(NavTarget::Media)),
        (View::Menus, Some(NavTarget::Menus)),
        (View::MenuEditor, Some(NavTarget::Menus)),
        (View::Plugins, Some(NavTarget::Plugins)),
        (View::Settings, Some(NavTarget::Settings)),
        (View::Widgets, Some(NavTarget::Widgets)),
        (View::Comments, Some(NavTarget::Comments)),
        (View::Forms, Some(NavTarget::Forms)),
        (View::FormEditor, Some(NavTarget::Forms)),
        (View::Submissions, Some(NavTarget::Submissions)),
        (View::Users, Some(NavTarget::Users)),
        (View::Redirects, Some(NavTarget::Redirects)),
        (View::Import, Some(NavTarget::Import)),
        (View::Profile, None),
        (View::Themes, Some(NavTarget::ThemeEditor)),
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
        View::Home,
        View::List,
        View::Editor,
        View::Terms,
        View::Media,
        View::Menus,
        View::MenuEditor,
        View::Widgets,
        View::Comments,
        View::Forms,
        View::FormEditor,
        View::Submissions,
        View::Users,
        View::Redirects,
        View::Import,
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
                "Home",
                "Posts",
                "Taxonomies",
                "Pages",
                "Media",
                "Comments",
                "Forms",
                "Submissions",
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

/// One sidebar item as (label, child labels).
type ItemShape<'a> = (&'a str, Vec<&'a str>);

fn section_shape(sections: &[NavSection]) -> Vec<(NavGroup, Vec<ItemShape<'_>>)> {
    sections
        .iter()
        .map(|s| {
            let items = s
                .items
                .iter()
                .map(|i| {
                    let children = i.children.iter().map(|c| c.label.as_str()).collect();
                    (i.entry.label.as_str(), children)
                })
                .collect();
            (s.group, items)
        })
        .collect()
}

#[test]
fn an_administrators_sidebar_groups_content_site_and_admin() {
    let entries = nav_entries(&user("administrator"), VocabLoad::Ready, &vocab());
    assert_eq!(
        section_shape(&nav_sections(&entries)),
        [
            (NavGroup::Home, vec![("Home", vec![])]),
            (
                NavGroup::Content,
                vec![
                    ("Posts", vec!["Categories", "Tags", "Genres"]),
                    ("Pages", vec![]),
                    ("Media", vec![]),
                    ("Comments", vec![]),
                    ("Forms", vec!["Submissions"]),
                ]
            ),
            (
                NavGroup::Site,
                vec![
                    ("Appearance", vec!["Menus", "Widgets", "Theme editor"]),
                    ("Plugins", vec![]),
                    ("Redirects", vec![]),
                    ("Import", vec![]),
                ]
            ),
            (
                NavGroup::Admin,
                vec![("Users", vec![]), ("Settings", vec![])]
            ),
        ]
    );
}

#[test]
fn an_editor_without_appearance_gets_menus_and_widgets_at_the_top_of_site() {
    let entries = nav_entries(&user("editor"), VocabLoad::Ready, &vocab());
    assert_eq!(
        section_shape(&nav_sections(&entries)),
        [
            (NavGroup::Home, vec![("Home", vec![])]),
            (
                NavGroup::Content,
                vec![
                    ("Posts", vec!["Categories", "Tags", "Genres"]),
                    ("Pages", vec![]),
                    ("Media", vec![]),
                    ("Comments", vec![]),
                    ("Forms", vec!["Submissions"]),
                ]
            ),
            (NavGroup::Site, vec![("Menus", vec![]), ("Widgets", vec![])]),
        ]
    );
}

#[test]
fn a_contributors_sidebar_has_home_and_the_content_group() {
    let entries = nav_entries(&user("contributor"), VocabLoad::Ready, &vocab());
    assert_eq!(
        section_shape(&nav_sections(&entries)),
        [
            (NavGroup::Home, vec![("Home", vec![])]),
            (
                NavGroup::Content,
                vec![("Posts", vec![]), ("Pages", vec![])]
            ),
        ]
    );
}

#[test]
fn the_taxonomies_stand_in_is_listed_under_posts() {
    let entries = nav_entries(&user("editor"), VocabLoad::Loading, &vocab());
    let sections = nav_sections(&entries);
    assert_eq!(
        sections[1].items[0].children[0].target,
        NavTarget::Taxonomies
    );
}

#[test]
fn a_sub_list_opens_only_on_its_entry_or_one_of_its_children() {
    let entries = nav_entries(&user("administrator"), VocabLoad::Ready, &vocab());
    let sections = nav_sections(&entries);
    let posts = &sections[1].items[0];
    let pages = &sections[1].items[1];
    let appearance = &sections[2].items[0];
    let open_on = |item: &NavItem, view: View| item.is_open(&active_target(&route(view)));
    assert!(open_on(posts, View::List));
    assert!(
        open_on(posts, View::Terms),
        "a taxonomy screen keeps Posts open"
    );
    assert!(!open_on(posts, View::Media));
    assert!(
        !open_on(pages, View::List),
        "an entry with no children never opens"
    );
    assert!(open_on(appearance, View::Menus));
    assert!(open_on(appearance, View::Themes));
    assert!(!open_on(appearance, View::Plugins));
}

#[test]
fn item_keys_change_when_the_sub_list_does() {
    let ready = nav_entries(&user("editor"), VocabLoad::Ready, &vocab());
    let loading = nav_entries(&user("editor"), VocabLoad::Loading, &vocab());
    let posts_ready = &nav_sections(&ready)[1].items[0];
    let posts_loading = &nav_sections(&loading)[1].items[0];
    assert_ne!(posts_ready.key(), posts_loading.key());
}

#[test]
fn everyone_signed_in_starts_the_sidebar_with_home_under_no_heading() {
    for role in [
        "subscriber",
        "contributor",
        "author",
        "editor",
        "administrator",
    ] {
        let entries = nav_entries(&user(role), VocabLoad::Ready, &vocab());
        let sections = nav_sections(&entries);
        assert_eq!(sections[0].group, NavGroup::Home, "{role}");
        assert_eq!(sections[0].items[0].entry.target, NavTarget::Home, "{role}");
        assert_eq!(NavGroup::Home.heading(), "", "Home stands above the groups");
    }
}
