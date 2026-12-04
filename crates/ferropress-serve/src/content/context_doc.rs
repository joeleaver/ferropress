//! The theme author docs' context reference (`docs/themes.md`) can't drift from the real
//! render contexts: every variable the templates receive is documented, every documented
//! variable exists, and each is listed for exactly the templates that receive it.
//!
//! The contexts are the real structs ([`SingleCtx`], [`HomeCtx`], the not-found context),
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

fn site() -> SiteCtx<'static> {
    SiteCtx {
        title: "Site",
        tagline: "Tagline",
        url: "https://example.com",
        logo: Some("/media/x"),
        noindex: false,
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

fn single(widgets: &BTreeMap<String, Vec<WidgetCtx>>) -> serde_json::Value {
    serde_json::to_value(SingleCtx {
        page_title: "T — Site".to_owned(),
        page_description: Some("d"),
        canonical: Some("/x".to_owned()),
        meta: meta(),
        site: site(),
        is_home: false,
        preview_status: Some("Draft"),
        nav: nav(),
        features: Features { search: true },
        widgets,
        title: "T",
        dateline: Some("January 1, 2026".to_owned()),
        kicker: Some("Notes"),
        author: Some("A. Writer"),
        author_initials: "AW".to_owned(),
        featured_image: Some("/media/x"),
        terms: chips(),
        body: "<p>b</p>",
    })
    .expect("serializes")
}

fn home(widgets: &BTreeMap<String, Vec<WidgetCtx>>) -> serde_json::Value {
    serde_json::to_value(HomeCtx {
        page_title: "Site".to_owned(),
        page_description: Some("d".to_owned()),
        canonical: Some("/".to_owned()),
        meta: meta(),
        site: site(),
        is_home: false,
        preview_status: None,
        nav: nav(),
        features: Features { search: true },
        widgets,
        archive: Some(ArchiveCtx {
            name: "Fiction".to_owned(),
            description: Some("d".to_owned()),
            total: 30,
        }),
        pager: build_pager(2, 30, 10, "/", |n| format!("/page/{n}")),
        posts: vec![PostSummary {
            title: "T".to_owned(),
            url: "/t".to_owned(),
            excerpt: "e".to_owned(),
            dateline: Some("January 1, 2026".to_owned()),
            author: Some("A. Writer".to_owned()),
            terms: chips(),
            featured_image: Some("/media/x".to_owned()),
        }],
    })
    .expect("serializes")
}

/// Every key path in `value`: `a`, `a.b`, and `a[].b` for the fields of a list's items.
fn paths(value: &serde_json::Value) -> BTreeSet<String> {
    fn walk(value: &serde_json::Value, prefix: &str, out: &mut BTreeSet<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    out.insert(path.clone());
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
    let mut out = BTreeSet::new();
    walk(value, "", &mut out);
    out
}

/// The documented variables for `template` (`single`, `home` or `404`): every row of the
/// reference table whose "Templates" cell names it or says `all`.
fn documented(doc: &str, template: &str) -> BTreeSet<String> {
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
            let templates = cells.get(3)?;
            templates
                .split(',')
                .map(str::trim)
                .any(|t| t == "all" || t == template)
                .then(|| var.to_owned())
        })
        .collect()
}

#[test]
fn the_context_reference_matches_the_real_contexts() {
    let doc = std::fs::read_to_string(DOC).expect("docs/themes.md is readable");
    let widgets = widgets();
    for (template, ctx) in [
        ("single", single(&widgets)),
        ("home", home(&widgets)),
        ("404", not_found::doc_probe(site(), nav(), &widgets)),
    ] {
        let real = paths(&ctx);
        let docs = documented(&doc, template);
        let undocumented: Vec<_> = real.difference(&docs).collect();
        let stale: Vec<_> = docs.difference(&real).collect();
        assert!(
            undocumented.is_empty() && stale.is_empty(),
            "docs/themes.md's context reference is out of date for `{template}`:\n  \
             in the context but not documented: {undocumented:?}\n  \
             documented but not in the context: {stale:?}"
        );
    }
}
