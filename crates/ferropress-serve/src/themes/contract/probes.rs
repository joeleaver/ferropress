//! The probe contexts the contract checks render: the shared fields every theme's
//! `home.html` / `single.html` consumes, with plain placeholder values. A check that needs a
//! distinctive value (so it cannot match the theme's own chrome by accident) sets its own.

use serde_json::{Value, json};

/// The base context every contract render starts from: the shared chrome fields, none of them
/// specific to any one theme's copy or styling.
pub(crate) fn base_ctx() -> Value {
    json!({
        "page_title": "Sample", "page_description": null, "canonical": null,
        "site": {"title": "Sample Site", "tagline": "", "url": "https://example.com", "logo": null, "noindex": false, "current_year": 2026},
        "preview_status": null, "nav": {}, "widgets": {},
        "features": {"search": true, "semantic_search": false},
    })
}

/// One listing row as core hands it to `home.html`: every `PostSummary` field, with plain
/// placeholder values.
pub(crate) fn row() -> Value {
    json!({
        "title": "A Post", "url": "/a-post", "excerpt": "", "body": "<p>A post.</p>",
        "dateline": null, "author": null, "terms": [], "featured_image": null,
        "comments_open": true, "comment_count": 0
    })
}

/// Give a listing probe its rows and the listing's `total` across all its pages (on an
/// archive, the same count as `archive.total`).
pub(crate) fn set_rows(ctx: &mut Value, rows: Vec<Value>, total: usize) {
    ctx["posts"] = Value::Array(rows);
    ctx["total"] = total.into();
}

/// A single-entity page with no terms and no byline fields.
pub(crate) fn single() -> Value {
    let mut ctx = base_ctx();
    ctx["is_home"] = json!(false);
    ctx["title"] = json!("Sample Post");
    ctx["body"] = json!("<p>Sample body.</p>");
    ctx["terms"] = json!([]);
    ctx["comments_open"] = json!(true);
    ctx["comment_count"] = json!(0);
    ctx
}

/// A Page with `body`, as a page template renders one: no byline author, no term chips.
pub(crate) fn page_with_sections(body: &str) -> Value {
    let mut ctx = single();
    ctx["title"] = json!("Sample Page");
    ctx["dateline"] = json!("January 1, 2026");
    ctx["author"] = Value::Null;
    ctx["older"] = Value::Null;
    ctx["newer"] = Value::Null;
    ctx["body"] = json!(body);
    ctx
}

/// [`single`] with every byline field filled, as a real post renders.
pub(crate) fn single_with_byline() -> Value {
    let mut ctx = single();
    ctx["dateline"] = json!("January 1, 2026");
    ctx["kicker"] = json!("Notes");
    ctx["author"] = json!("A. Writer");
    ctx["author_initials"] = json!("AW");
    ctx["featured_image"] = Value::Null;
    ctx["older"] = json!({"title": "An Older Post", "url": "/an-older-post"});
    ctx["newer"] = json!({"title": "A Newer Post", "url": "/a-newer-post"});
    ctx
}

/// The front page listing `rows` (out of `total`), with `archive` and `pager` left out of the
/// context altogether (undefined, not null).
pub(crate) fn home_bare(rows: Vec<Value>, total: usize) -> Value {
    let mut ctx = base_ctx();
    ctx["is_home"] = json!(true);
    set_rows(&mut ctx, rows, total);
    ctx
}

/// The front page listing `rows` (out of `total`), with no archive and no pager (both null).
pub(crate) fn home(rows: Vec<Value>, total: usize) -> Value {
    let mut ctx = base_ctx();
    ctx["is_home"] = json!(true);
    ctx["archive"] = Value::Null;
    ctx["pager"] = Value::Null;
    set_rows(&mut ctx, rows, total);
    ctx
}

/// A pager for page 1 of 2 of the front page (an older link, no newer one).
pub(crate) fn first_of_two_pager() -> Value {
    json!({"older": "/page/2", "newer": null, "page": 1, "total_pages": 2})
}

/// A pager for page 1 of 3 of a term archive.
pub(crate) fn archive_pager() -> Value {
    json!({"older": "/archive-probe/page/2", "newer": null, "page": 1, "total_pages": 3})
}

/// A term archive's listing: `rows` (out of `total`), named `name`, with `pager`.
pub(crate) fn archive(
    name: &str,
    description: Option<&str>,
    rows: Vec<Value>,
    total: usize,
    pager: Value,
) -> Value {
    let mut ctx = base_ctx();
    ctx["is_home"] = json!(false);
    ctx["pager"] = pager;
    set_rows(&mut ctx, rows, total);
    ctx["archive"] = term_archive_heading(name, description, total);
    ctx
}

/// A term archive's heading in the real context's shape.
pub(crate) fn term_archive_heading(name: &str, description: Option<&str>, total: usize) -> Value {
    crate::content::sample_term_archive(
        name,
        description,
        total,
        "category",
        true,
        "/category/contract-probe",
    )
}

/// A month archive's heading in the real context's shape.
pub(crate) fn date_archive_heading(name: &str, total: usize) -> Value {
    crate::content::sample_date_archive(name, total, 2024, Some(3), None)
}

/// An author archive's heading in the real context's shape.
pub(crate) fn author_archive_heading(name: &str, total: usize) -> Value {
    crate::content::sample_author_archive(name, total, "/author/contract-probe")
}

/// The listing-body probe's text and its opening tag (see [`listing_with_probe_body`]).
pub(crate) const BODY_PROBE_TEXT: &str = "Contract-Probe-Body-b9q4m1";
pub(crate) const BODY_PROBE_TAG: &str = r#"<em class="contract-probe-b9q4m1">"#;
/// The start of [`BODY_PROBE_TAG`] as MiniJinja's HTML escaping writes it. Only escaped markup
/// fails the check: a theme may still use the body as text (`striptags`, a teaser) or not at
/// all.
pub(crate) const BODY_PROBE_TAG_ESCAPED: &str = "&lt;em class=";

/// A listing whose FIRST row carries the probe body: the row a theme that expands any rows
/// expands. `archive` makes it a term archive's listing.
pub(crate) fn listing_with_probe_body(archive: bool) -> Value {
    let mut ctx = base_ctx();
    ctx["is_home"] = json!(!archive);
    ctx["pager"] = Value::Null;
    ctx["archive"] = if archive {
        json!({"name": "Sample Term", "description": null, "total": 2})
    } else {
        Value::Null
    };
    let mut first = row();
    first["body"] = format!("{BODY_PROBE_TAG}{BODY_PROBE_TEXT}</em>").into();
    set_rows(&mut ctx, vec![first, row()], 2);
    ctx
}
