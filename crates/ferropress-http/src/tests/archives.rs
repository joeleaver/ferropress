//! Listings through the real router: term archives (`/category/…`, `/tag/…`) and the front
//! page, each checked for WHAT it lists — the term's own heading, exactly the linked
//! published posts, newest first, split across `/page/N` — not merely that it answers 200.

use super::live_site::{boot_live_over, listed_posts, older_page_link};
use super::*;

/// Seed a taxonomy keyed `key` (its archive URL base). Returns its id.
pub(super) async fn seed_taxonomy(
    store: &Arc<dyn RhypeStore>,
    key: &str,
    hierarchical: bool,
) -> ObjectId {
    let mut t: HashMap<String, Value> = HashMap::new();
    t.insert("key".to_owned(), Value::String(key.to_owned()));
    t.insert("label".to_owned(), Value::String(key.to_owned()));
    t.insert("hierarchical".to_owned(), Value::Bool(hierarchical));
    t.insert("multiple".to_owned(), Value::Bool(true));
    t.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    store
        .create(&TypeName::from(TAXONOMY_TYPE), t)
        .await
        .expect("seed taxonomy")
}

/// Seed a term `slug` named `name` in `taxonomy`. Returns its id.
pub(super) async fn seed_term_in(
    store: &Arc<dyn RhypeStore>,
    taxonomy: ObjectId,
    slug: &str,
    name: &str,
) -> ObjectId {
    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("slug".to_owned(), Value::String(slug.to_owned()));
    f.insert("name".to_owned(), Value::String(name.to_owned()));
    f.insert("description".to_owned(), Value::String(String::new()));
    f.insert("plaintext".to_owned(), Value::String(name.to_owned()));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let term = store
        .create(&TypeName::from(TERM_TYPE), f)
        .await
        .expect("seed term");
    let edge = Edge {
        type_name: TypeName::from(TERM_TYPE),
        id: term,
        field: "taxonomy".to_owned(),
    };
    store
        .link(&edge, taxonomy, HashMap::new())
        .await
        .expect("link term to taxonomy");
    term
}

/// Seed a post with its own title (the shared `seed_post` titles every post alike) and link
/// it to `terms`. Posts are listed newest first, so later seeds list earlier.
async fn seed_listed_post(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    title: &str,
    status: Status,
    terms: &[ObjectId],
) -> ObjectId {
    let id = seed_post(store, slug, status).await;
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("title".to_owned(), Value::String(title.to_owned()));
    store
        .update(&TypeName::from(POST_TYPE), id, patch)
        .await
        .expect("title the post");
    for term in terms {
        link_term(store, id, *term).await;
    }
    id
}

/// A listing row as `listed_posts` reports it.
fn row(slug: &str, title: &str) -> (String, String) {
    (format!("/{slug}"), title.to_owned())
}

/// An archive's heading in the built-in theme.
fn archive_heading(name: &str) -> String {
    format!("<h1 class=\"archive-head__title\">{name}</h1>")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn term_archives_name_the_term_and_list_exactly_its_published_posts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let category = seed_taxonomy(&store, "category", true).await;
    let tag = seed_taxonomy(&store, "tag", false).await;
    let fiction = seed_term_in(&store, category, "fiction", "Fiction").await;
    let poetry = seed_term_in(&store, category, "poetry", "Poetry").await;
    let unsent = seed_term_in(&store, category, "unsent", "Unsent").await;
    let rust = seed_term_in(&store, tag, "rust", "Rust").await;

    let published = Status::Published;
    seed_listed_post(&store, "alpha", "Alpha tale", published, &[fiction, rust]).await;
    seed_listed_post(&store, "beta", "Beta tale", published, &[fiction]).await;
    seed_listed_post(&store, "gamma", "Gamma verse", published, &[poetry]).await;
    seed_listed_post(
        &store,
        "delta",
        "Delta draft",
        Status::Draft,
        &[fiction, unsent],
    )
    .await;
    seed_listed_post(&store, "loose", "Loose post", published, &[]).await;
    let site = boot_live_over(tmp.path(), store).await;

    let (status, _, body) = site.visit("/category/fiction").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&archive_heading("Fiction")), "{body}");
    assert_eq!(
        listed_posts(&body),
        vec![row("beta", "Beta tale"), row("alpha", "Alpha tale")],
        "only Fiction's published posts, newest first"
    );

    let (status, _, body) = site.visit("/category/poetry").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&archive_heading("Poetry")), "{body}");
    assert_eq!(listed_posts(&body), vec![row("gamma", "Gamma verse")]);

    let (status, _, body) = site.visit("/tag/rust").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&archive_heading("Rust")), "{body}");
    assert_eq!(listed_posts(&body), vec![row("alpha", "Alpha tale")]);

    // A term whose only post is a draft is an empty archive, never a leak of the draft.
    let (status, _, body) = site.visit("/category/unsent").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains(&archive_heading("Unsent")), "{body}");
    assert!(listed_posts(&body).is_empty(), "{body}");
    assert!(!body.contains("Delta draft"), "{body}");

    // An unknown term in a real taxonomy is not an archive.
    let (status, _, body) = site.visit("/category/no-such-term").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // The front page lists every published post, newest first, drafts never.
    let (status, _, body) = site.visit("/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        listed_posts(&body),
        vec![
            row("loose", "Loose post"),
            row("gamma", "Gamma verse"),
            row("beta", "Beta tale"),
            row("alpha", "Alpha tale"),
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn archives_and_the_front_page_split_posts_across_numbered_pages() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let category = seed_taxonomy(&store, "category", true).await;
    let fiction = seed_term_in(&store, category, "fiction", "Fiction").await;
    // 12 posts at the default 10 per page: page 1 holds the 10 newest, page 2 the rest.
    for i in 0..12 {
        let slug = format!("tale-{i:02}");
        seed_listed_post(
            &store,
            &slug,
            &format!("Tale {i:02}"),
            Status::Published,
            &[fiction],
        )
        .await;
    }
    let site = boot_live_over(tmp.path(), store).await;
    let tales = |range: std::ops::RangeInclusive<usize>| -> Vec<(String, String)> {
        range
            .rev()
            .map(|i| row(&format!("tale-{i:02}"), &format!("Tale {i:02}")))
            .collect()
    };

    for base in ["/category/fiction", ""] {
        let first = if base.is_empty() { "/" } else { base };
        let (status, _, body) = site.visit(first).await;
        assert_eq!(status, StatusCode::OK, "{first}: {body}");
        assert_eq!(listed_posts(&body), tales(2..=11), "{first}");
        assert_eq!(
            older_page_link(&body),
            Some(format!("{base}/page/2")),
            "{first} links its older page"
        );

        let second = format!("{base}/page/2");
        let (status, _, body) = site.visit(&second).await;
        assert_eq!(status, StatusCode::OK, "{second}: {body}");
        assert_eq!(listed_posts(&body), tales(0..=1), "{second}");
        assert_eq!(older_page_link(&body), None, "{second} is the last page");

        let third = format!("{base}/page/3");
        let (status, _, _) = site.visit(&third).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{third} is past the end");
    }
}
