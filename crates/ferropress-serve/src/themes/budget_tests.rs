//! The built-in theme renders every page type within the default render budget, including the
//! largest page a site can produce: a hundred posts on a galley page (the `posts_per_page`
//! ceiling) under a primary menu of 500 items (the menu-size ceiling).

use std::time::Duration;

use ferropress_theme::{DEFAULT_FUEL, SandboxLimits, ThemeEngine};
use serde_json::{Value, json};

use super::samples::sample_context;
use super::*;

/// The `reading.posts_per_page` ceiling the settings form clamps to.
const MAX_POSTS_PER_PAGE: usize = 100;
/// The menu-size ceiling the admin's menu editor enforces.
const MAX_MENU_ITEMS: usize = 500;

/// A primary menu of [`MAX_MENU_ITEMS`] entries: 50 parents with 9 children each.
fn largest_menu() -> Value {
    let items: Vec<Value> = (0..MAX_MENU_ITEMS / 10)
        .map(|p| {
            let children: Vec<Value> = (0..9)
                .map(|c| {
                    json!({"label": format!("Child {p}.{c}"), "href": format!("/s{p}/c{c}"),
                           "new_tab": false, "aria_current": false, "children": []})
                })
                .collect();
            json!({"label": format!("Section {p}"), "href": format!("/s{p}"),
                   "new_tab": p % 7 == 0, "aria_current": p == 0, "children": children})
        })
        .collect();
    json!({"primary": items, "footer": items})
}

/// `MAX_POSTS_PER_PAGE` galley rows.
fn largest_galley() -> Value {
    let posts: Vec<Value> = (0..MAX_POSTS_PER_PAGE)
        .map(|i| {
            json!({
                "title": format!("Post {i}"), "url": format!("/post-{i}"),
                "excerpt": "An excerpt of a reasonable length for a galley row.",
                "body": "<p>Body.</p>", "dateline": "January 1, 2026", "author": "A. Writer",
                "terms": [{"name": "Fiction", "url": "/category/fiction", "taxonomy": "category"},
                          {"name": "short", "url": "/tag/short", "taxonomy": "tag"}],
                "featured_image": "/media/00000000-0000-4000-8000-000000000000"
            })
        })
        .collect();
    Value::Array(posts)
}

/// Every page shape the built-in theme frames, at its largest: (template, context).
fn largest_pages() -> Vec<(&'static str, Value)> {
    let with = |mut ctx: Value, extra: Value| {
        let obj = ctx.as_object_mut().expect("context object");
        obj.insert("nav".to_owned(), largest_menu());
        for (k, v) in extra.as_object().expect("extra object") {
            obj.insert(k.clone(), v.clone());
        }
        ctx
    };
    let pager = json!({"older": "/page/3", "newer": "/page/1", "page": 2, "total_pages": 9});
    let archive = json!({"name": "Fiction", "description": "Stories.", "total": 900});
    let mut not_found = not_found_sample_context();
    not_found
        .as_object_mut()
        .expect("context object")
        .insert("nav".to_owned(), largest_menu());
    let mut form_result = form_result_sample_context("invalid");
    form_result
        .as_object_mut()
        .expect("context object")
        .insert("nav".to_owned(), largest_menu());
    let mut search = search_sample_context();
    search
        .as_object_mut()
        .expect("context object")
        .insert("nav".to_owned(), largest_menu());
    vec![
        (
            SINGLE_TEMPLATE,
            with(sample_context(false, json!([])), json!({})),
        ),
        (
            PAGE_WIDE_TEMPLATE,
            with(sample_context(false, json!([])), json!({})),
        ),
        (
            HOME_TEMPLATE,
            with(
                sample_context(true, largest_galley()),
                json!({"pager": pager}),
            ),
        ),
        (
            HOME_TEMPLATE,
            with(
                sample_context(false, largest_galley()),
                json!({"pager": pager, "archive": archive}),
            ),
        ),
        (
            HOME_TEMPLATE,
            with(sample_context(true, json!([])), json!({})),
        ),
        (NOT_FOUND_TEMPLATE, not_found),
        (FORM_RESULT_TEMPLATE, form_result),
        (SEARCH_TEMPLATE, search),
    ]
}

/// The built-in theme's engine under `limits`.
fn letterpress(limits: SandboxLimits) -> ThemeEngine {
    let sources = builtin_sources();
    register_engine_within(
        DEFAULT_THEME,
        &sources,
        &sources.settings.defaults(),
        limits,
    )
    .expect("the built-in theme compiles")
}

/// Every page type renders under the default limits, the ones live and preview renders use.
#[test]
fn letterpress_renders_every_page_type_within_the_default_budget() {
    let engine = letterpress(SandboxLimits::default());
    for (template, ctx) in largest_pages() {
        let html = engine
            .render(template, &ctx)
            .unwrap_or_else(|e| panic!("{template} failed within the default budget: {e}"));
        assert!(
            html.contains("Section 49"),
            "{template} rendered the whole menu"
        );
    }
}

/// Headroom: even the largest pages spend under a tenth of the default fuel, so a real theme
/// with several times the built-in's logic still fits.
#[test]
fn letterpress_spends_under_a_tenth_of_the_default_fuel() {
    let engine = letterpress(SandboxLimits {
        fuel: DEFAULT_FUEL / 10,
        // Only fuel is under test; a slow machine must not fail this on time.
        render_cpu_time: Duration::from_secs(30),
        render_wall_time: Duration::from_secs(60),
        ..SandboxLimits::default()
    });
    for (template, ctx) in largest_pages() {
        if let Err(e) = engine.render(template, &ctx) {
            panic!("{template} needs more than a tenth of the default fuel: {e}");
        }
    }
}
