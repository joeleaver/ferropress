//! One page of every kind a theme's `base.html` frames, for tests of what all of them must
//! show: [`seed`] the content, start the site with [`probe_theme`], then render
//! [`every_page`].

use super::live_site::LiveSite;
use super::*;
use crate::search::{Query, Ranked};
use crate::{FormResult, FormResultStatus, Resolved, ResultLinks, SearchPage};

/// What the probe theme's `base.html` prints on every page: the year, then each primary menu
/// item's label and flags.
const BASE: &str = "<!doctype html><html><body>[year {{ site.current_year }}]\
    {% for i in nav.primary %}[{{ i.label }}{% if i.aria_current %} current{% endif %}\
    {% if i.current_parent %} parent{% endif %}]{% endfor %}\
    {% block main %}{% endblock %}</body></html>";

/// A theme shipping every optional template, all framed by [`BASE`].
pub(super) fn probe_theme() -> ThemeEngine {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("probe");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("theme.toml"), "id = \"probe\"\n").unwrap();
    std::fs::write(dir.join("base.html"), BASE).unwrap();
    for name in [
        "single.html",
        "page-wide.html",
        "home.html",
        "404.html",
        "form.html",
        "search.html",
    ] {
        let source =
            format!("{{% extends \"base.html\" %}}{{% block main %}}<{name}>{{% endblock %}}");
        std::fs::write(dir.join(name), source).unwrap();
    }
    crate::themes::ThemeRegistry::load_dir(tmp.path())
        .build("probe")
        .expect("the probe theme builds")
}

/// Seed two published posts dated 15 March 2024 by one author under one category, a page at
/// `/about` and a draft post, listing one post a page.
pub(super) async fn seed(store: &Arc<dyn RhypeStore>) {
    let mut author: HashMap<String, Value> = HashMap::new();
    author.insert("uuid".to_owned(), Value::String("uuid-ada".to_owned()));
    author.insert("display_name".to_owned(), Value::String("Ada".to_owned()));
    author.insert(
        ferropress_core::author_slug::AUTHOR_SLUG_FIELD.to_owned(),
        Value::String("ada".to_owned()),
    );
    let author = store
        .create(&TypeName::from(USER_TYPE), author)
        .await
        .expect("seed author");
    let term = seed_term(store, "category", "fiction", "Fiction").await;
    for slug in ["one", "two"] {
        let post = seed_post(store, slug, Status::Published).await;
        let dated = HashMap::from([(
            "published_at".to_owned(),
            Value::DateTime(1_710_504_000_000),
        )]);
        store
            .update(&TypeName::from(POST_TYPE), post, dated)
            .await
            .expect("date the post");
        link_author(store, post, author).await;
        link_term(store, post, term).await;
    }
    let about = seed_page(store, "about", Status::Published, "About us.").await;
    let at = HashMap::from([("path".to_owned(), Value::String("about".to_owned()))]);
    store
        .update(&TypeName::from(PAGE_TYPE), about, at)
        .await
        .expect("place the page");
    seed_post(store, "draft", Status::Draft).await;
    seed_setting(store, "reading.posts_per_page", "1").await;
}

/// The cached pages of a [`seed`]ed site other than its front page and posts page: what each
/// is, and its path.
pub(super) const CACHED: [(&str, &str); 6] = [
    ("post", "/one"),
    ("page", "/about"),
    ("term archive", "/category/fiction"),
    ("term archive's older page", "/category/fiction/page/2"),
    ("date archive", "/2024/03"),
    ("author archive", "/author/ada"),
];

/// Every page of a [`seed`]ed site, by what it is: the front page, [`CACHED`], and the pages
/// rendered for one request (404, search, a form's result, the previews of a draft post and
/// of a page).
pub(super) async fn every_page(site: &LiveSite) -> Vec<(&'static str, String)> {
    let mut pages = vec![("front page", site.html("/").await)];
    for (kind, path) in CACHED {
        pages.push((kind, site.html(path).await));
    }

    let snapshot = site.snapshot();
    let chrome = snapshot.chrome();
    pages.push((
        "404",
        crate::render_not_found(&site.theme, &chrome, "/nowhere").await,
    ));
    let (query, ranked) = (Query::parse("zebra"), Ranked::default());
    let search = SearchPage {
        query: &query,
        ranked: &ranked,
        page: 1,
        links: &ResultLinks::none(),
    };
    pages.push((
        "search",
        crate::render_search(&site.theme, &chrome, search).await,
    ));
    let result = FormResult {
        status: FormResultStatus::Sent,
        message: "Thanks.".to_owned(),
        form_html: ferropress_render::Html(String::new()),
        back_url: "/about".to_owned(),
        form_title: "Contact".to_owned(),
    };
    pages.push((
        "form result",
        crate::render_form_result(&site.theme, &chrome, &result).await,
    ));
    for (kind, type_name, slug) in [
        ("post preview", POST_TYPE, "draft"),
        ("page preview", PAGE_TYPE, "about"),
    ] {
        let rows = site.store.scan(&TypeName::from(type_name)).await.unwrap();
        let entry = rows
            .iter()
            .find(|o| o.get("slug") == Some(&Value::String(slug.to_owned())))
            .expect("the seeded entry");
        let preview = crate::render_preview(
            &site.store,
            &site.theme,
            &NoCustomBlocks,
            &chrome,
            type_name,
            entry,
        )
        .await;
        match preview {
            Resolved::Found(html) => pages.push((kind, html)),
            other => panic!("{kind}: {other:?}"),
        }
    }
    pages
}
