//! Menu composition + handle tests.

use super::*;
use crate::content_index::ContentIndexHandle;
use crate::taxonomies::{TaxonomyInfo, TermEntry};
use ferropress_core::query::{Change, ChangeKind};
use ferropress_core::value::ObjectId;
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use serde_json::json;

/// A published-content index seeded with a post at `/hello` and a page at `/about`.
fn sample_index() -> Arc<ContentIndex> {
    let handle = ContentIndexHandle::default();
    for (ty, id, slug_field, key, title) in [
        (POST_TYPE, 1u64, "slug", "hello", "Hello Post"),
        (PAGE_TYPE, 1u64, "path", "about", "About Us"),
    ] {
        handle.apply_content_change(&Change {
            version: 1,
            kind: ChangeKind::Create,
            type_name: TypeName::from(ty),
            object_id: ObjectId(id),
            fields: Some(json!({ "status": "published", slug_field: key, "title": title })),
            origin: None,
        });
    }
    handle.current()
}

/// A taxonomy set with a root "Fiction" (id 5, `category`) and its child "Space Opera"
/// (id 6) — enough to exercise a term's live name, its own root href, AND a child's href
/// as the FULL ancestor chain (not just its own slug).
fn sample_taxonomies() -> TaxonomySet {
    TaxonomySet::build(
        [TaxonomyInfo {
            id: 1,
            key: "category".to_owned(),
            label: "Category".to_owned(),
            hierarchical: true,
        }],
        [
            (
                5,
                TermEntry {
                    taxonomy_key: "category".to_owned(),
                    slug: "fiction".to_owned(),
                    name: "Fiction".to_owned(),
                    description: String::new(),
                    parent: None,
                },
            ),
            (
                6,
                TermEntry {
                    taxonomy_key: "category".to_owned(),
                    slug: "space-opera".to_owned(),
                    name: "Space Opera".to_owned(),
                    description: String::new(),
                    parent: Some(5),
                },
            ),
        ],
    )
}

fn leaf(label: &str, target: LinkTarget) -> MenuNode {
    MenuNode {
        label: label.to_owned(),
        target,
        new_tab: false,
        children: vec![],
    }
}

#[test]
fn resolves_content_and_custom_targets() {
    let index = sample_index();
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![
            leaf("Blog", LinkTarget::Post { id: 1 }),
            leaf("About", LinkTarget::Page { id: 1 }),
            leaf(
                "Home",
                LinkTarget::Custom {
                    url: "/".to_owned(),
                },
            ),
        ],
    )]);
    let nav = set.compose(&index, &TaxonomySet::default(), None, Some("/hello"), None);
    let primary = &nav["primary"];
    assert_eq!(primary[0].href.as_deref(), Some("/hello"));
    assert_eq!(primary[1].href.as_deref(), Some("/about"));
    assert_eq!(primary[2].href.as_deref(), Some("/"));
    // aria_current is EXACT: the blog post is current, not the home link.
    assert!(primary[0].aria_current);
    assert!(
        !primary[2].aria_current,
        "home is not current on a post page"
    );
}

/// The static front page is linked at `/` and current there. Only the page: a post with the
/// same id keeps its address, and so does a hand-typed link, which is current at `/` too (the
/// redirect takes it there).
#[test]
fn the_static_front_page_is_linked_at_the_root() {
    let index = sample_index();
    let typed = LinkTarget::Custom {
        url: "/about".to_owned(),
    };
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![
            leaf("Blog", LinkTarget::Post { id: 1 }),
            leaf("About", LinkTarget::Page { id: 1 }),
            leaf("Typed", typed),
        ],
    )]);
    let nav = set.compose(&index, &TaxonomySet::default(), Some(1), Some("/"), None);
    let shown: Vec<_> = nav["primary"]
        .iter()
        .map(|item| (item.href.as_deref(), item.aria_current))
        .collect();
    assert_eq!(
        shown,
        [
            (Some("/hello"), false),
            (Some("/"), true),
            (Some("/about"), true)
        ]
    );

    // With the latest posts at `/`, the page's items are current at its own address only.
    let nav = set.compose(&index, &TaxonomySet::default(), None, Some("/"), None);
    assert!(nav["primary"].iter().all(|item| !item.aria_current));
}

#[test]
fn an_unresolvable_leaf_is_dropped_but_a_parent_survives_as_a_span() {
    let index = sample_index();
    // Term id 9 is absent from this (otherwise populated) taxonomy set — a deleted term
    // whose menu item wasn't cleaned up, exactly like a deleted Post/Page.
    let taxonomies = sample_taxonomies();
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![
            // Unresolvable leaf (an unknown term id, or a deleted page) → dropped.
            leaf("Ghost", LinkTarget::Term { id: 9 }),
            // Unresolvable parent WITH a resolvable child → kept as a label-only span.
            MenuNode {
                label: "Reads".to_owned(),
                target: LinkTarget::Term { id: 9 },
                new_tab: false,
                children: vec![leaf("About", LinkTarget::Page { id: 1 })],
            },
        ],
    )]);
    let nav = set.compose(&index, &taxonomies, None, None, None);
    let primary = &nav["primary"];
    assert_eq!(primary.len(), 1, "the unresolvable leaf was dropped");
    assert_eq!(primary[0].label, "Reads");
    assert_eq!(primary[0].href, None, "the unresolvable parent is a span");
    assert_eq!(primary[0].children[0].href.as_deref(), Some("/about"));
}

#[test]
fn a_blank_label_falls_back_to_the_live_title_then_the_url() {
    let index = sample_index();
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![
            leaf("", LinkTarget::Post { id: 1 }), // blank → the post's live title
            leaf(
                "",
                LinkTarget::Custom {
                    url: "/free-reads".to_owned(),
                },
            ), // blank custom → its URL
        ],
    )]);
    let nav = set.compose(&index, &TaxonomySet::default(), None, None, None);
    assert_eq!(nav["primary"][0].label, "Hello Post");
    assert_eq!(nav["primary"][1].label, "/free-reads");
}

#[test]
fn a_javascript_custom_url_never_resolves() {
    let index = sample_index();
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![leaf(
            "Evil",
            LinkTarget::Custom {
                url: "javascript:alert(1)".to_owned(),
            },
        )],
    )]);
    // A lone unsafe leaf resolves to nothing → dropped → location omitted entirely.
    assert!(
        set.compose(&index, &TaxonomySet::default(), None, None, None)
            .is_empty()
    );
}

#[test]
fn compose_caps_render_depth_to_prevent_a_recursion_500() {
    let index = sample_index();
    // A single resolvable chain FAR deeper than the admin permits (corrupt/legacy data). The
    // theme frames nav through a recursion-limited macro, so compose must hard-cap the
    // rendered nesting at MAX_NAV_DEPTH rather than emit a tree that 500s every page.
    let over = MAX_NAV_DEPTH + 4;
    let mut node = leaf(
        "deepest",
        LinkTarget::Custom {
            url: "/".to_owned(),
        },
    );
    for i in (0..over - 1).rev() {
        node = MenuNode {
            label: format!("n{i}"),
            target: LinkTarget::Custom {
                url: "/".to_owned(),
            },
            new_tab: false,
            children: vec![node],
        };
    }
    let set = MenuSet::from_locations([("primary".to_owned(), vec![node])]);
    let nav = set.compose(&index, &TaxonomySet::default(), None, None, None);

    fn rendered_depth(items: &[MenuItemCtx]) -> usize {
        items
            .iter()
            .map(|i| 1 + rendered_depth(&i.children))
            .max()
            .unwrap_or(0)
    }
    assert_eq!(
        rendered_depth(&nav["primary"]),
        MAX_NAV_DEPTH,
        "compose must cap rendered nesting at MAX_NAV_DEPTH",
    );
}

#[test]
fn an_empty_location_is_omitted_so_the_theme_falls_back() {
    let index = sample_index();
    // A location bound to an all-unresolvable forest composes to nothing. Term id 9 is
    // absent from this taxonomy set.
    let set = MenuSet::from_locations([(
        "footer".to_owned(),
        vec![leaf("Ghost", LinkTarget::Term { id: 9 })],
    )]);
    assert!(
        !set.compose(&index, &sample_taxonomies(), None, None, None)
            .contains_key("footer")
    );
}

/// The Term arm's live resolution: a blank label falls back to the term's live NAME (the
/// same live_title fallback Post/Page already use), and a child term's href is the FULL
/// ancestor chain, not just its own slug — proving `resolve_target` calls
/// `TaxonomySet::archive_href`, not some shortcut that only handles roots.
#[test]
fn a_term_link_resolves_to_its_live_name_and_ancestor_chain_href() {
    let index = sample_index();
    let taxonomies = sample_taxonomies();
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![leaf("", LinkTarget::Term { id: 6 })],
    )]);
    let nav = set.compose(&index, &taxonomies, None, None, None);
    let primary = &nav["primary"];
    assert_eq!(
        primary.len(),
        1,
        "a resolvable term link must not be dropped"
    );
    assert_eq!(
        primary[0].label, "Space Opera",
        "a blank label falls back to the term's live name"
    );
    assert_eq!(
        primary[0].href.as_deref(),
        Some("/category/fiction/space-opera"),
        "a child term's href must be the full ancestor chain, not just its own slug"
    );
}

/// An explicit menu-item label overrides the term's live name, identically to how it
/// already overrides a Post/Page's live title.
#[test]
fn a_term_link_keeps_an_explicit_label_override() {
    let index = sample_index();
    let taxonomies = sample_taxonomies();
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![leaf("Space Operas", LinkTarget::Term { id: 6 })],
    )]);
    let nav = set.compose(&index, &taxonomies, None, None, None);
    assert_eq!(
        nav["primary"][0].label, "Space Operas",
        "an explicit item label must override the term's live name"
    );
}

/// `aria_current` on a term link is EXACT normalized-path equality, not a prefix match —
/// the site-wide discipline [`href_is_current`] enforces for every target kind.
#[test]
fn a_term_links_aria_current_is_an_exact_path_match() {
    let index = sample_index();
    let taxonomies = sample_taxonomies();
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![leaf("Fiction", LinkTarget::Term { id: 5 })],
    )]);

    let on_archive = set.compose(&index, &taxonomies, None, Some("/category/fiction"), None);
    assert!(
        on_archive["primary"][0].aria_current,
        "the term's own archive path must mark it current"
    );

    let on_child_archive = set.compose(
        &index,
        &taxonomies,
        None,
        Some("/category/fiction/space-opera"),
        None,
    );
    assert!(
        !on_child_archive["primary"][0].aria_current,
        "EXACT-match: a descendant archive path must NOT mark the parent term current"
    );
}

/// A post, page or term whose path is non-ASCII (or holds a `?`) is sent percent-encoded,
/// and is still current on its own (decoded) path; a custom link is sent as written and is
/// current when the path it names decodes to the current one, whichever way it was typed.
#[test]
fn site_paths_are_sent_encoded_and_compared_decoded() {
    let handle = ContentIndexHandle::default();
    for (ty, slug_field, key) in [
        (POST_TYPE, "slug", "café?"),
        (PAGE_TYPE, "path", "会社/チーム"),
    ] {
        handle.apply_content_change(&Change {
            version: 1,
            kind: ChangeKind::Create,
            type_name: TypeName::from(ty),
            object_id: ObjectId(1),
            fields: Some(json!({ "status": "published", slug_field: key, "title": key })),
            origin: None,
        });
    }
    let index = handle.current();
    let taxonomies = TaxonomySet::build(
        [TaxonomyInfo {
            id: 1,
            key: "category".to_owned(),
            label: "Category".to_owned(),
            hierarchical: true,
        }],
        [(
            5,
            TermEntry {
                taxonomy_key: "category".to_owned(),
                slug: "ünï".to_owned(),
                name: "Ünï".to_owned(),
                description: String::new(),
                parent: None,
            },
        )],
    );
    let custom = |url: &str| {
        leaf(
            "Custom",
            LinkTarget::Custom {
                url: url.to_owned(),
            },
        )
    };
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![
            leaf("Post", LinkTarget::Post { id: 1 }),
            leaf("Page", LinkTarget::Page { id: 1 }),
            leaf("Term", LinkTarget::Term { id: 5 }),
            custom("/caf%C3%A9%3F"),
            custom("/café%3F"),
        ],
    )]);

    let nav = set.compose(&index, &taxonomies, None, Some("/café?"), None);
    let items = &nav["primary"];
    assert_eq!(items[0].href.as_deref(), Some("/caf%C3%A9%3F"));
    assert_eq!(
        items[1].href.as_deref(),
        Some("/%E4%BC%9A%E7%A4%BE/%E3%83%81%E3%83%BC%E3%83%A0")
    );
    assert_eq!(items[2].href.as_deref(), Some("/category/%C3%BCn%C3%AF"));
    assert_eq!(items[3].href.as_deref(), Some("/caf%C3%A9%3F"));
    assert_eq!(items[4].href.as_deref(), Some("/café%3F"));
    let current: Vec<bool> = items.iter().map(|i| i.aria_current).collect();
    assert_eq!(current, [true, false, false, true, true]);

    let nav = set.compose(&index, &taxonomies, None, Some("/会社/チーム"), None);
    assert!(nav["primary"][1].aria_current);
    let nav = set.compose(&index, &taxonomies, None, Some("/category/ünï"), None);
    assert!(nav["primary"][2].aria_current);
}

/// On a page under the posts page, every item linking there is its `current_parent`, nested
/// or typed by hand; an item that is itself current is not, and nothing else is marked.
#[test]
fn the_page_a_page_belongs_under_marks_its_items() {
    let index = sample_index();
    let typed = |url: &str| LinkTarget::Custom {
        url: url.to_owned(),
    };
    let mut more = leaf("More", typed("/more"));
    more.children = vec![leaf("Nested", LinkTarget::Page { id: 1 })];
    let set = MenuSet::from_locations([(
        "primary".to_owned(),
        vec![
            leaf("Home", typed("/")),
            leaf("Picked", LinkTarget::Page { id: 1 }),
            leaf("Typed", typed("/about/?from=menu")),
            leaf("Elsewhere", typed("https://example.com/about")),
            leaf("Longer", typed("/about/us")),
            leaf("Post", LinkTarget::Post { id: 1 }),
            more,
        ],
    )]);
    let flags = |current, parent| -> Vec<(String, bool, bool)> {
        let nav = set.compose(&index, &TaxonomySet::default(), None, current, parent);
        nav["primary"]
            .iter()
            .flat_map(|item| std::iter::once(item).chain(&item.children))
            .filter(|item| item.aria_current || item.current_parent)
            .map(|item| (item.label.clone(), item.aria_current, item.current_parent))
            .collect()
    };
    let current = |label: &str| (label.to_owned(), true, false);
    let parent = |label: &str| (label.to_owned(), false, true);

    assert_eq!(
        flags(Some("/hello"), Some("/about")),
        [
            parent("Picked"),
            parent("Typed"),
            current("Post"),
            parent("Nested")
        ]
    );
    assert_eq!(
        flags(Some("/about"), Some("/about")),
        [current("Picked"), current("Typed"), current("Nested")]
    );
    assert_eq!(flags(Some("/hello"), None), [current("Post")]);
}
