//! The sample render contexts a theme is smoke-rendered with: the boot probe of the loader
//! ([`super::load`]), the theme-editing validation gate's smoke renders (step 4), and the
//! contract checks' not-found probe all read them from here, so every caller validates the
//! same shapes.

use crate::templates::{HOME_TEMPLATE, PAGE_WIDE_TEMPLATE, SINGLE_TEMPLATE};

/// One production page shape a theme is smoke-rendered in: the template, a short stable label
/// naming the shape (for an error message or a gate report), and its context.
pub(crate) struct SmokeShape {
    pub(crate) template: &'static str,
    pub(crate) label: &'static str,
    pub(crate) ctx: serde_json::Value,
}

/// Every production shape a real request can hit, in the order the loader renders them:
/// single and page-wide (only ever framed with `is_home = false`; the front page is the sole
/// `is_home = true`), the home galley populated and empty, and the term-archive branches
/// (populated, paginated, empty). The optional `404.html` has its own context,
/// [`not_found_sample_context`], and each declared page template its own,
/// [`page_template_sample_context`].
pub(crate) fn smoke_shapes() -> Vec<SmokeShape> {
    let empty = serde_json::json!([]);
    let one_post = serde_json::json!([{
        "title": "Sample Post", "url": "/sample-post", "excerpt": "An excerpt.",
        "body": "<p>Sample <strong>body</strong>.</p>",
        "dateline": "January 1, 2026", "author": "A. Writer", "author_url": "/author/a-writer",
        "terms": sample_terms(), "featured_image": "/media/00000000-0000-4000-8000-000000000000",
        "featured_image_srcset": "/media/00000000-0000-4000-8000-000000000000.320w 320w, /media/00000000-0000-4000-8000-000000000000 400w",
        "featured_image_width": 400, "featured_image_height": 300,
        "comments_open": true, "comment_count": 1
    }]);
    let single_ctx = sample_context(false, empty.clone());
    // The same entry with its comments closed, so a theme's `{% if not comments_open %}`
    // branch is rendered at load too, not first on a live closed post.
    let mut single_closed = single_ctx.clone();
    single_closed["comments_open"] = serde_json::json!(false);
    // And with no comments, so a theme's zero case ("No comments") renders at load too.
    single_closed["comment_count"] = serde_json::json!(0);
    // A multi-page home galley (`pager: Some`) — the home twin of the archive-paged shape
    // below; `home_empty` deliberately stays pager-less (an empty galley never paginates).
    let mut home_full = sample_context(true, one_post.clone());
    if let Some(obj) = home_full.as_object_mut() {
        obj.insert(
            "pager".to_owned(),
            serde_json::json!({
                "older": "/page/2",
                "newer": null,
                "page": 1,
                "total_pages": 2
            }),
        );
    }
    let home_empty = sample_context(true, empty.clone());
    // A term-archive listing (`archive: Some`) is a DISTINCT branch of the same HOME_TEMPLATE
    // (the eyebrow swaps for the heading) — exercised here so a theme whose archive markup is
    // structurally broken (bad `{% if %}`/`{% endif %}` nesting) is caught at load, not on a
    // live category/tag page. This shape's `total` (3) fits on one page, so `pager` is
    // deliberately left unset here — the PAGINATED archive shape below is what exercises
    // `pager: Some`.
    // F10 (review finding C13): `compose_archive` NEVER produces `is_home: true` — an archive
    // is never the front page (see `HomeCtx`'s own doc comment) — so every archive probe shape
    // below is built with `is_home = false` from the start (not `sample_context(true, ..)`
    // patched afterward), so it propagates correctly into the sample nav's OWN `aria_current`
    // too, not just the top-level field. Before this fix, all three archive shapes carried a
    // (archive: Some, is_home: true) combination production can never emit, while the converse
    // (archive: Some, is_home: false) it ALWAYS emits was never probed at all — any
    // render-time-only fault gated on `is_home` being false inside the archive branch was
    // invisible to this "registered ⇒ renderable" smoke test.
    // The archive headings come from the real `ArchiveCtx` (`sample_term_archive`), so a field
    // a theme reads (`archive.taxonomy`, `archive.feed.rss`, …) can never be missing here.
    let fiction = |total| {
        crate::content::sample_term_archive(
            "Fiction",
            Some("Stories that could have happened, but didn't."),
            total,
            "category",
            true,
            "/category/fiction",
        )
    };
    // A month archive (`archive.kind == "date"`): no description, no taxonomy, no feed.
    let mut date_archive = sample_context(false, one_post.clone());
    if let Some(obj) = date_archive.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("March 2024 — Sample Site"),
        );
        obj.insert(
            "archive".to_owned(),
            crate::content::sample_date_archive("March 2024", 3, 2024, Some(3), None),
        );
    }
    // An author archive (`archive.kind == "author"`): the author's name, and a feed.
    let mut author_archive = sample_context(false, one_post.clone());
    if let Some(obj) = author_archive.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Ada Lovelace — Sample Site"),
        );
        obj.insert(
            "archive".to_owned(),
            crate::content::sample_author_archive("Ada Lovelace", 3, "/author/ada-lovelace"),
        );
    }
    let mut home_archive = sample_context(false, one_post.clone());
    if let Some(obj) = home_archive.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Fiction — Sample Site"),
        );
        obj.insert("archive".to_owned(), fiction(3));
    }
    // A term archive that SPANS MULTIPLE PAGES (`pager: Some`) — until now NO probe shape ever
    // set `pager` at all, so the whole `{% if pager %}` block (the older/newer links + the D3
    // endless-scroll hooks `data-fp-pager`/`data-fp-next`, which share this exact markup on
    // both home and an archive) was never exercised at theme load; a theme with a broken pager
    // block would pass registration and only blow up on a live paginated request. Page 1 shape:
    // an "older" link, no "newer" (mirrors `build_pager`'s real output for page 1 of N>1).
    let mut home_archive_paged = sample_context(false, one_post); // F10, see home_archive above
    if let Some(obj) = home_archive_paged.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Fiction — Sample Site"),
        );
        obj.insert("archive".to_owned(), fiction(30));
        obj.insert(
            "pager".to_owned(),
            serde_json::json!({
                "older": "/category/fiction/page/2",
                "newer": null,
                "page": 1,
                "total_pages": 3
            }),
        );
    }
    // An EMPTY term archive — `archive: Some` but zero rows and no pager (a category/tag with
    // zero, or only unpublished, posts). Exercises the archive-specific empty-state copy (the
    // twin of `home_empty`'s site-wide empty state), which is a DIFFERENT branch than the
    // plain `is_home` empty shape above (`{% if archive %}...{% else %}...{% endif %}` inside
    // the empty-state paragraph itself).
    let mut archive_empty = sample_context(false, empty); // F10, see home_archive above
    if let Some(obj) = archive_empty.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Fiction — Sample Site"),
        );
        obj.insert(
            "archive".to_owned(),
            crate::content::sample_term_archive(
                "Fiction",
                None,
                0,
                "category",
                true,
                "/category/fiction",
            ),
        );
    }
    vec![
        SmokeShape {
            template: SINGLE_TEMPLATE,
            label: "single",
            ctx: single_ctx.clone(),
        },
        SmokeShape {
            template: SINGLE_TEMPLATE,
            label: "single, comments closed",
            ctx: single_closed,
        },
        SmokeShape {
            template: PAGE_WIDE_TEMPLATE,
            label: "page-wide",
            ctx: single_ctx,
        },
        SmokeShape {
            template: HOME_TEMPLATE,
            label: "home",
            ctx: home_full,
        },
        SmokeShape {
            template: HOME_TEMPLATE,
            label: "home, empty",
            ctx: home_empty,
        },
        SmokeShape {
            template: HOME_TEMPLATE,
            label: "archive",
            ctx: home_archive,
        },
        SmokeShape {
            template: HOME_TEMPLATE,
            label: "archive, paged",
            ctx: home_archive_paged,
        },
        SmokeShape {
            template: HOME_TEMPLATE,
            label: "archive, empty",
            ctx: archive_empty,
        },
        SmokeShape {
            template: HOME_TEMPLATE,
            label: "date archive",
            ctx: date_archive,
        },
        SmokeShape {
            template: HOME_TEMPLATE,
            label: "author archive",
            ctx: author_archive,
        },
    ]
}

/// A page body of several `<h2>` sections, each with a paragraph, as a declared page template
/// is sampled with: a template may split `body` at its headings (a layout of cards, one per
/// section), and that split must be exercised, not just a one-paragraph body.
pub(crate) const SECTIONED_BODY: &str = "<p>An introduction.</p>\
<h2>First section</h2><p>The first section.</p>\
<h2>Second section</h2><p>The second section, <strong>with markup</strong>.</p>\
<h2>Third section</h2><p>The third section.</p>";

/// The sample context a declared page template (`page-<name>.html`) is smoke-rendered with: a
/// Page as `compose_single` frames one (no byline author, no term chips, never the front page
/// through a page template's own shape) with a [`SECTIONED_BODY`].
pub(crate) fn page_template_sample_context() -> serde_json::Value {
    let mut ctx = sample_context(false, serde_json::json!([]));
    if let Some(obj) = ctx.as_object_mut() {
        obj.insert("title".to_owned(), serde_json::json!("Sample Page"));
        obj.insert("kicker".to_owned(), serde_json::Value::Null);
        obj.insert("author".to_owned(), serde_json::Value::Null);
        obj.insert("author_url".to_owned(), serde_json::Value::Null);
        obj.insert("author_initials".to_owned(), serde_json::json!(""));
        obj.insert("terms".to_owned(), serde_json::json!([]));
        obj.insert("older".to_owned(), serde_json::Value::Null);
        obj.insert("newer".to_owned(), serde_json::Value::Null);
        obj.insert("body".to_owned(), serde_json::json!(SECTIONED_BODY));
    }
    ctx
}

/// The `recent_posts` rows a page template that opts in to them is smoke-rendered with, beside
/// [`page_template_sample_context`]: one post with a read-more break (`has_more`, a `lead`, its
/// own link text) and one without, every optional field set on the first and left unset on
/// the second, so both branches of a template's rows render at load. A template is also
/// rendered with an empty list, a site with no posts yet.
pub(crate) fn recent_posts_sample() -> serde_json::Value {
    serde_json::json!([
        {
            "title": "Newest Post", "url": "/newest-post", "excerpt": "The newest excerpt.",
            "body": "<p>The newest <strong>body</strong>.</p><span id=\"1-more\" class=\"fp-more\"></span><p>More.</p>",
            "lead": "<p>The newest <strong>body</strong>.</p>",
            "has_more": true, "more_text": "Keep reading",
            "dateline": "January 2, 2026", "author": "A. Writer",
            "terms": sample_terms(), "featured_image": "/media/00000000-0000-4000-8000-000000000000",
            "featured_image_srcset": "/media/00000000-0000-4000-8000-000000000000.320w 320w, /media/00000000-0000-4000-8000-000000000000 400w",
            "featured_image_width": 400, "featured_image_height": 300,
            "comments_open": true
        },
        {
            "title": "", "url": "/an-untitled-post", "excerpt": "",
            "body": "<p>An untitled body.</p>", "lead": "", "has_more": false, "more_text": null,
            "dateline": null, "author": null, "terms": [], "featured_image": null,
            "featured_image_srcset": null, "featured_image_width": null,
            "featured_image_height": null, "comments_open": false
        }
    ])
}

/// The probe context for `404.html`: the shared chrome fields of [`sample_context`] with the
/// not-found fields `render_not_found` sets (`title`, the requested `path`, `noindex`). Shared
/// with the external-theme contract check so both validate the same shape.
pub(crate) fn not_found_sample_context() -> serde_json::Value {
    let mut ctx = sample_context(false, serde_json::json!([]));
    if let Some(obj) = ctx.as_object_mut() {
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Page not found — Sample Site"),
        );
        obj.insert("title".to_owned(), serde_json::json!("Page not found"));
        obj.insert("path".to_owned(), serde_json::json!("/no-such-page"));
        obj.insert("canonical".to_owned(), serde_json::Value::Null);
        obj.insert("page_description".to_owned(), serde_json::Value::Null);
        if let Some(site) = obj.get_mut("site").and_then(|s| s.as_object_mut()) {
            site.insert("noindex".to_owned(), serde_json::json!(true));
        }
    }
    ctx
}

/// The probe context for `form.html` with `status`: the shared chrome fields of
/// [`sample_context`] with the fields `render_form_result` sets (`title`, `form_result`,
/// `noindex`). `form_result.form_html` is a small form on `invalid` and empty otherwise, as a
/// real result. Shared with the external-theme contract check so both validate the same shape.
pub(crate) fn form_result_sample_context(status: &str) -> serde_json::Value {
    let mut ctx = not_found_sample_context();
    if let Some(obj) = ctx.as_object_mut() {
        obj.remove("path");
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!("Sample Form — Sample Site"),
        );
        obj.insert("title".to_owned(), serde_json::json!("Sample Form"));
        let form_html = if status == "invalid" {
            FORM_RESULT_SAMPLE_FORM
        } else {
            ""
        };
        obj.insert(
            "form_result".to_owned(),
            serde_json::json!({
                "status": status,
                "message": FORM_RESULT_SAMPLE_MESSAGE,
                "form_html": form_html,
                "back_url": "/sample-page",
                "form": { "title": "Sample Form" },
            }),
        );
    }
    ctx
}

/// The query every probe search results page carries.
pub(crate) const SEARCH_SAMPLE_QUERY: &str = "Sample query";

/// The first probe result's byline: `(author, author_url)`.
pub(crate) const SEARCH_SAMPLE_AUTHOR: (&str, &str) =
    ("Sample Searcher", "/author/sample-searcher");

/// The first probe result's terms, `(name, href, taxonomy, hierarchical)`: a category and a tag.
pub(crate) const SEARCH_SAMPLE_TERMS: [(&str, &str, &str, bool); 2] = [
    ("Sample Finds", "/category/sample-finds", "category", true),
    ("Sample Clue", "/tag/sample-clue", "tag", false),
];

/// The `(title, url)` of every probe search result, in order.
pub(crate) const SEARCH_SAMPLE_RESULTS: [(&str, &str); 2] = [
    ("Sample search result", "/sample-search-result"),
    ("Second sample result", "/second-sample-result"),
];

/// The probe context for `search.html`: the shared chrome fields of [`sample_context`] with
/// the fields `render_search` sets (`title`, `search`, `noindex`): two results, on page 2 of 3.
/// The first is a post with every listing-row field a result carries set (byline, a category
/// and a tag, a featured image, open comments with two); the second a page with no date,
/// excerpt, byline or terms, closed to comments. Shared with the external-theme contract check
/// so both validate the same shape.
pub(crate) fn search_sample_context() -> serde_json::Value {
    let mut ctx = not_found_sample_context();
    if let Some(obj) = ctx.as_object_mut() {
        obj.remove("path");
        let title = format!("Search results for \u{201c}{SEARCH_SAMPLE_QUERY}\u{201d}");
        obj.insert(
            "page_title".to_owned(),
            serde_json::json!(format!("{title} — Sample Site")),
        );
        obj.insert("title".to_owned(), serde_json::json!(title));
        let [(first_title, first_url), (second_title, second_url)] = SEARCH_SAMPLE_RESULTS;
        let (author, author_url) = SEARCH_SAMPLE_AUTHOR;
        let terms: Vec<serde_json::Value> = SEARCH_SAMPLE_TERMS
            .iter()
            .map(|&(name, href, taxonomy, hierarchical)| {
                crate::content::sample_chip(name, href, taxonomy, hierarchical)
            })
            .collect();
        obj.insert(
            "search".to_owned(),
            serde_json::json!({
                "query": SEARCH_SAMPLE_QUERY,
                "total": 12,
                "results": [
                    {
                        "title": first_title,
                        "url": first_url,
                        "excerpt": "A sample result's excerpt.",
                        "dateline": "March 5, 2024",
                        "kind": "post",
                        "author": author,
                        "author_url": author_url,
                        "terms": terms,
                        "featured_image": "/media/00000000-0000-0000-0000-000000000000",
                        "featured_image_srcset": null,
                        "featured_image_width": 800,
                        "featured_image_height": 600,
                        "comments_open": true,
                        "comment_count": 2,
                    },
                    {
                        "title": second_title,
                        "url": second_url,
                        "excerpt": "",
                        "dateline": null,
                        "kind": "page",
                        "author": null,
                        "author_url": null,
                        "terms": [],
                        "featured_image": null,
                        "featured_image_srcset": null,
                        "featured_image_width": null,
                        "featured_image_height": null,
                        "comments_open": false,
                        "comment_count": 0,
                    },
                ],
                "pager": {
                    "older": "/?s=Sample+query&paged=3",
                    "newer": "/?s=Sample+query",
                    "page": 2,
                    "total_pages": 3,
                },
            }),
        );
    }
    ctx
}

/// The message every probe result page carries.
pub(crate) const FORM_RESULT_SAMPLE_MESSAGE: &str = "Sample result message.";

/// The form an invalid probe result page shows again: the renderer's markup, small.
pub(crate) const FORM_RESULT_SAMPLE_FORM: &str = "<form class=\"fp-form\" method=\"post\" \
    action=\"/_fp/forms/sample\" data-fp-form=\"sample\" data-fp-form-v=\"1\">\
    <div class=\"fp-field fp-field--email\" data-fp-field=\"email\">\
    <label class=\"fp-field__label\" for=\"f-r-email\">Email</label>\
    <input class=\"fp-field__input\" type=\"email\" id=\"f-r-email\" name=\"email\" \
    aria-invalid=\"true\" aria-describedby=\"f-r-email-err\">\
    <p class=\"fp-field__error\" id=\"f-r-email-err\" data-fp-field-error>Sample error.</p>\
    </div><button class=\"fp-form__submit\" type=\"submit\">Send</button>\
    <div class=\"fp-form__status\" data-fp-form-status role=\"status\" aria-live=\"polite\"></div>\
    </form>";

/// Whether `ctx` pairs `archive`/`is_home` a way production can actually emit (F10 / review
/// finding C13): `compose_archive` always sets `is_home: false` — an archive is never the
/// front page — so `archive: Some` alongside `is_home: true` is a combination no real render
/// ever produces. `false` for that ONE illegal pairing; `true` for every other combination
/// (including a context with no `archive` key at all, treated as `None`). A free function (not
/// inlined into the probe loop) so it is independently unit-testable — see
/// [`super::tests::archive_and_is_home_pairing_rejects_only_the_impossible_combination`].
pub(crate) fn archive_and_is_home_pairing_is_valid(ctx: &serde_json::Value) -> bool {
    let has_archive = ctx.get("archive").is_some_and(|a| !a.is_null());
    let is_home = ctx.get("is_home") == Some(&serde_json::json!(true));
    !(has_archive && is_home)
}

/// A representative render context covering the full shared contract (see `content.rs`), used to
/// smoke-render a candidate theme at load. `is_home` + `posts` are varied by the caller so every
/// branch a real request hits is exercised; all other fields are present so a well-formed theme
/// renders cleanly (MiniJinja is lenient on undefined, so the check flags structural errors — bad
/// `extends`/`include`/block/syntax — not missing optional data).
pub(crate) fn sample_context(is_home: bool, posts: serde_json::Value) -> serde_json::Value {
    // A representative nav map covering every shape the theme's `nav.*` loops must render: a
    // current top-level link, an unresolvable PARENT (href:null) that survives as a label-only
    // entry keeping a resolvable child, an external new-tab link and the posts page's item
    // (marked away from home), plus a footer location.
    // So a theme whose masthead/footer loops are structurally broken (bad macro/extends/include)
    // is caught at load, not on a live page (the `registered ⇒ renderable` invariant now covers nav).
    let menus = serde_json::json!({
        "primary": [
            {"label": "Home", "href": "/", "new_tab": false, "aria_current": is_home, "current_parent": false, "children": []},
            {"label": "Guides", "href": null, "new_tab": false, "aria_current": false, "current_parent": false, "children": [
                {"label": "Getting Started", "href": "/guides/start", "new_tab": false, "aria_current": false, "current_parent": false, "children": []}
            ]},
            {"label": "External", "href": "https://example.com", "new_tab": true, "aria_current": false, "current_parent": false, "children": []},
            {"label": "Blog", "href": "/blog", "new_tab": false, "aria_current": false, "current_parent": !is_home, "children": []}
        ],
        "footer": [
            {"label": "Colophon", "href": "/colophon", "new_tab": false, "aria_current": false, "current_parent": false, "children": []}
        ]
    });
    serde_json::json!({
        "page_title": "Sample",
        "page_description": "A sample page.",
        "canonical": "https://example.com/sample",
        "site": {"title": "Sample Site", "tagline": "A tagline", "url": "https://example.com", "logo": null, "noindex": false, "current_year": 2026},
        "is_home": is_home,
        "preview_status": null,
        "nav": menus,
        "features": {"search": true, "semantic_search": false},
        "title": "Sample Post",
        "dateline": "January 1, 2026",
        "kicker": "Notes",
        "author": "A. Writer",
        "author_url": "/author/a-writer",
        "author_initials": "AW",
        "featured_image": null,
        "terms": sample_terms(),
        "older": {"title": "An Older Post", "url": "/an-older-post"},
        "newer": {"title": "A Newer Post", "url": "/a-newer-post"},
        "meta": {
            "title": "Sample Post", "description": "A sample page.", "type": "article",
            "site_name": "Sample Site", "url": "https://example.com/sample",
            "image": "https://example.com/media/00000000-0000-4000-8000-000000000000",
            "twitter_card": "summary_large_image"
        },
        "body": "<p>Sample <strong>body</strong>.</p>",
        "comments_open": true,
        "comment_count": 2,
        "total": posts.as_array().map_or(0, Vec::len),
        "posts": posts,
        "widgets": sample_widgets()
    })
}

/// Representative term chips: one from a hierarchical (category-like) taxonomy and one from a
/// flat (tag-like) one, so a theme that shows the two kinds apart renders both branches.
fn sample_terms() -> serde_json::Value {
    serde_json::json!([
        crate::content::sample_chip("Fiction", "/category/fiction", "category", true),
        crate::content::sample_chip("Space Opera", "/tag/space-opera", "tag", false),
    ])
}

/// A representative `widgets` map: a sidebar with a titled and an untitled widget, and a footer
/// area, so a theme's `{% for w in widgets.<area> %}` loops are smoke-rendered at load.
fn sample_widgets() -> serde_json::Value {
    serde_json::json!({
        "sidebar": [
            {"id": 1, "kind": "recent_posts", "title": "Recent Posts",
             "html": "<ul class=\"fp-widget-list\" data-fp-widget=\"recent_posts\"><li><a href=\"/sample-post\">Sample Post</a></li></ul>"},
            {"id": 2, "kind": "text", "title": "",
             "html": "<div class=\"fp-widget-text\" data-fp-widget=\"text\"><p>Hello.</p></div>"}
        ],
        "footer": [
            {"id": 3, "kind": "meta", "title": "Meta",
             "html": "<ul class=\"fp-widget-list\" data-fp-widget=\"meta\"><li><a href=\"/admin\">Log in</a></li></ul>"}
        ]
    })
}
