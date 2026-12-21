//! The theme author docs' context reference (`docs/themes.md`) can't drift from the real
//! render contexts: every variable the templates receive is documented, every documented
//! variable exists, and each is listed for exactly the templates that receive it.
//!
//! The contexts are the real structs ([`SingleCtx`], [`HomeCtx`], the not-found, form result and
//! search results contexts),
//! fully populated and serialized, so a field added, renamed or removed in Rust fails this
//! test until the docs follow.

use std::collections::BTreeSet;

use super::*;
use crate::widgets::WidgetCtx;

/// The docs file, relative to this crate.
const DOC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/themes.md");
/// The markers around the reference table in [`DOC`].
const START: &str = "<!-- context-reference:start -->";
const END: &str = "<!-- context-reference:end -->";
/// The documented name of the key of a nav location / a widget area.
const LOCATION: &str = "<location>";
const AREA: &str = "<area>";
/// The documented name of a page template that opts in to `recent_posts`: it gets everything
/// `single` does, and the rows marked with this name.
const RECENT: &str = "recent";

fn site() -> SiteCtx<'static> {
    SiteCtx {
        title: "Site",
        tagline: "Tagline",
        url: "https://example.com",
        logo: Some("/media/x"),
        noindex: false,
        current_year: 2026,
    }
}

fn nav() -> BTreeMap<String, Vec<MenuItemCtx>> {
    BTreeMap::from([(
        LOCATION.to_owned(),
        vec![MenuItemCtx {
            label: "Home".to_owned(),
            href: Some("/".to_owned()),
            new_tab: false,
            aria_current: true,
            current_parent: false,
            children: Vec::new(),
        }],
    )])
}

fn widgets() -> BTreeMap<String, Vec<WidgetCtx>> {
    BTreeMap::from([(
        AREA.to_owned(),
        vec![WidgetCtx {
            id: 1,
            kind: "text".to_owned(),
            title: "T".to_owned(),
            html: "<p>w</p>".to_owned(),
        }],
    )])
}

fn chips() -> Vec<TermChipCtx> {
    vec![TermChipCtx {
        name: "Fiction".to_owned(),
        href: "/category/fiction".to_owned(),
        taxonomy: "category".to_owned(),
        hierarchical: true,
    }]
}

fn meta() -> MetaCtx {
    MetaCtx {
        title: "T".to_owned(),
        description: Some("d".to_owned()),
        kind: "article",
        site_name: "Site".to_owned(),
        url: Some("https://example.com/x".to_owned()),
        image: Some("https://example.com/media/x".to_owned()),
        twitter_card: "summary_large_image",
    }
}

/// A listing row, every optional field set: a listing's `posts[]` and a page template's
/// `recent_posts[]` are both these.
fn summary() -> PostSummary {
    PostSummary {
        title: "T".to_owned(),
        url: "/t".to_owned(),
        excerpt: "e".to_owned(),
        body: "<p>b</p><span id=\"more\" class=\"fp-more\"></span>".to_owned(),
        lead: "<p>b</p>".to_owned(),
        has_more: true,
        more_text: Some("Keep reading".to_owned()),
        dateline: Some("January 1, 2026".to_owned()),
        author: Some("A. Writer".to_owned()),
        author_url: Some("/author/a-writer".to_owned()),
        terms: chips(),
        featured_image: Some("/media/x".to_owned()),
        featured_image_srcset: Some("/media/x.320w 320w, /media/x 400w".to_owned()),
        featured_image_width: Some(400),
        featured_image_height: Some(300),
        comments_open: true,
        comment_count: 2,
    }
}

/// A post or page as `single.html` and the page templates get it; `recent_posts` is set only
/// for a page template that opts in to them.
fn single(
    widgets: &BTreeMap<String, Vec<WidgetCtx>>,
    recent_posts: Option<Vec<PostSummary>>,
) -> serde_json::Value {
    serde_json::to_value(SingleCtx {
        page_title: "T — Site".to_owned(),
        page_description: Some("d"),
        canonical: Some("/x".to_owned()),
        meta: meta(),
        site: site(),
        is_home: false,
        preview_status: Some("Draft"),
        nav: nav(),
        features: Features {
            search: true,
            semantic_search: true,
        },
        widgets,
        title: "T",
        dateline: Some("January 1, 2026".to_owned()),
        kicker: Some("Notes"),
        author: Some("A. Writer"),
        author_url: Some("/author/a-writer".to_owned()),
        author_initials: "AW".to_owned(),
        featured_image: Some("/media/x"),
        featured_image_srcset: Some("/media/x.320w 320w, /media/x 400w"),
        featured_image_width: Some(400),
        featured_image_height: Some(300),
        terms: chips(),
        body: "<p>b</p>",
        comments_open: false,
        comment_count: 3,
        comments_feed: Some(FeedLinksCtx::under("/x")),
        older: Some(NeighbourCtx {
            title: "Before".to_owned(),
            url: "/before".to_owned(),
        }),
        newer: Some(NeighbourCtx {
            title: "After".to_owned(),
            url: "/after".to_owned(),
        }),
        recent_posts,
    })
    .expect("serializes")
}

/// A term archive's heading.
fn term_archive() -> ArchiveCtx {
    ArchiveCtx {
        kind: ArchiveKind::Term,
        name: "Fiction".to_owned(),
        description: Some("d".to_owned()),
        total: 30,
        taxonomy: Some("category".to_owned()),
        hierarchical: true,
        period: None,
        feed: Some(FeedLinksCtx::under("/category/fiction")),
    }
}

/// A day archive's heading (every period field set).
fn date_archive() -> ArchiveCtx {
    ArchiveCtx {
        kind: ArchiveKind::Date,
        name: "March 15, 2024".to_owned(),
        description: None,
        total: 3,
        taxonomy: None,
        hierarchical: false,
        period: Some(PeriodCtx {
            year: 2024,
            month: Some(3),
            day: Some(15),
        }),
        feed: None,
    }
}

fn home(widgets: &BTreeMap<String, Vec<WidgetCtx>>, archive: ArchiveCtx) -> serde_json::Value {
    serde_json::to_value(HomeCtx {
        page_title: "Site".to_owned(),
        page_description: Some("d".to_owned()),
        canonical: Some("/".to_owned()),
        meta: meta(),
        site: site(),
        is_home: false,
        preview_status: None,
        nav: nav(),
        features: Features {
            search: true,
            semantic_search: true,
        },
        widgets,
        archive: Some(archive),
        // Never set beside `archive` in a real render (an archive is not the posts page's
        // listing); the sample sets every field so the reference table can be checked whole.
        posts_page: Some(PostsPageCtx {
            title: "Blog".to_owned(),
            url: "/blog".to_owned(),
        }),
        pager: build_pager(2, 30, 10, "/", |n| format!("/page/{n}")),
        posts: vec![summary()],
        total: 30,
    })
    .expect("serializes")
}

/// Every key path in `value` (`a`, `a.b`, and `a[].b` for the fields of a list's items), with
/// the JSON kind of the value found there (`null` included: a probe leaves some options unset).
fn paths(value: &serde_json::Value) -> BTreeMap<String, BTreeSet<&'static str>> {
    fn kind(value: &serde_json::Value) -> &'static str {
        match value {
            serde_json::Value::Null => "null",
            serde_json::Value::Bool(_) => "bool",
            serde_json::Value::Number(_) => "number",
            serde_json::Value::String(_) => "string",
            serde_json::Value::Array(_) => "list",
            serde_json::Value::Object(_) => "object",
        }
    }
    fn walk(
        value: &serde_json::Value,
        prefix: &str,
        out: &mut BTreeMap<String, BTreeSet<&'static str>>,
    ) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    out.entry(path.clone()).or_default().insert(kind(child));
                    walk(child, &path, out);
                }
            }
            serde_json::Value::Array(items) => {
                if let Some(first) = items.first() {
                    walk(first, &format!("{prefix}[]"), out);
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeMap::new();
    walk(value, "", &mut out);
    out
}

/// The JSON kinds a documented type admits: its base type (`HTML` is a string), plus `null`
/// when it says "or null".
fn admitted_kinds(doc_type: &str) -> BTreeSet<&'static str> {
    let (base, nullable) = match doc_type.strip_suffix(" or null") {
        Some(base) => (base, true),
        None => (doc_type, false),
    };
    let base = match base {
        "string" | "HTML" => "string",
        "bool" => "bool",
        "number" => "number",
        "list" => "list",
        "object" => "object",
        other => panic!("docs/themes.md: unknown type {other:?} in the context reference"),
    };
    let mut kinds = BTreeSet::from([base]);
    if nullable {
        kinds.insert("null");
    }
    kinds
}

/// The documented variables for `template` (`single`, `home` or `404`), with their documented
/// type: every row of the reference table whose "Templates" cell names it or says `all`.
fn documented(doc: &str, template: &str) -> BTreeMap<String, String> {
    let start = doc
        .find(START)
        .expect("docs/themes.md has the context-reference start marker");
    let end = doc
        .find(END)
        .expect("docs/themes.md has the context-reference end marker");
    doc[start..end]
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            // `| `path` | type | templates | meaning |` → ["", path, type, templates, meaning, ""]
            let var = cells.get(1)?.strip_prefix('`')?.strip_suffix('`')?;
            let doc_type = cells.get(2)?;
            let templates = cells.get(3)?;
            templates
                .split(',')
                .map(str::trim)
                .any(|t| t == "all" || t == template || (template == RECENT && t == "single"))
                .then(|| (var.to_owned(), (*doc_type).to_owned()))
        })
        .collect()
}

#[test]
fn the_context_reference_matches_the_real_contexts() {
    let doc = std::fs::read_to_string(DOC).expect("docs/themes.md is readable");
    let widgets = widgets();
    // Each template's real paths are the union over its context's shapes (a term archive and a
    // date archive fill different `archive` fields; a year archive's month is null).
    for (template, ctxs) in [
        ("single", vec![single(&widgets, None)]),
        (RECENT, vec![single(&widgets, Some(vec![summary()]))]),
        (
            "home",
            vec![
                home(&widgets, term_archive()),
                home(&widgets, date_archive()),
            ],
        ),
        ("404", vec![not_found::doc_probe(site(), nav(), &widgets)]),
        (
            "form",
            vec![form_result::doc_probe(site(), nav(), &widgets)],
        ),
        (
            "search",
            vec![search_page::doc_probe(site(), nav(), &widgets)],
        ),
    ] {
        let mut real: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
        for ctx in &ctxs {
            for (path, kinds) in paths(ctx) {
                real.entry(path).or_default().extend(kinds);
            }
        }
        let docs = documented(&doc, template);
        let undocumented: Vec<_> = real.keys().filter(|p| !docs.contains_key(*p)).collect();
        let stale: Vec<_> = docs.keys().filter(|p| !real.contains_key(*p)).collect();
        assert!(
            undocumented.is_empty() && stale.is_empty(),
            "docs/themes.md's context reference is out of date for `{template}`:\n  \
             in the context but not documented: {undocumented:?}\n  \
             documented but not in the context: {stale:?}"
        );
        for (path, kinds) in &real {
            let admitted = admitted_kinds(&docs[path]);
            assert!(
                kinds.is_subset(&admitted),
                "docs/themes.md documents `{path}` as {:?}, but `{template}` gives it {kinds:?}",
                docs[path]
            );
        }
    }
}
