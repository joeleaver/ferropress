//! Images from other sites (`Options::fetch_external_images`): fetched into the media
//! library and kept as images, keyed by their URL so a re-run fetches nothing again;
//! predicted by a dry run; a failed download stays a link, with a warning.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::import_apply::{SAMPLE, count, field, site, tally};
use super::*;
use crate::admin::AuthedUser;
use crate::import::{self, MediaSource, Options, Outcome};
use ferropress_core::import_records;
use ferropress_import::wxr::{self, Export};

const SOURCE: &str = "wp:www.example.org";
const COVER: &str = "https://cdn.example.net/covers/cover.jpg";

/// The sample with an image from another site in the About page (wp id 11).
fn with_cover() -> Export {
    let about = "<p>Who we are.</p>\n<!-- /wp:paragraph -->";
    let extra = format!(
        "\n<!-- wp:paragraph -->\n<p><img src=\"{COVER}\" width=\"300\" height=\"450\" alt=\"Cover\"></p>\n<!-- /wp:paragraph -->"
    );
    let text = SAMPLE.replacen(about, &format!("{about}{extra}"), 1);
    assert_ne!(text, SAMPLE, "the sample has the About page");
    wxr::parse(&text).expect("parses")
}

/// Attachments are a tiny PNG; images from other sites are `external`, the fetches of
/// [`COVER`] counted; any other is not served (the sample shows another image from
/// another site).
struct Web {
    external: Result<Vec<u8>, String>,
    asked: AtomicUsize,
}

impl Web {
    fn serving(bytes: Vec<u8>) -> Self {
        Web {
            external: Ok(bytes),
            asked: AtomicUsize::new(0),
        }
    }

    fn failing(why: &str) -> Self {
        Web {
            external: Err(why.to_owned()),
            asked: AtomicUsize::new(0),
        }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }
}

impl MediaSource for Web {
    async fn fetch(&self, _file: &str, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        Ok(super::media::tiny_png())
    }

    async fn fetch_external(&self, url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        if url != COVER {
            return Err("not served".to_owned());
        }
        self.asked.fetch_add(1, Ordering::Relaxed);
        self.external.clone()
    }
}

async fn run(state: &AppState, who: &AuthedUser, opts: &Options, web: &Web) -> Outcome {
    let importer = import::Importer::authorize(who).expect("an Administrator");
    import::apply(state, &importer, &with_cover(), opts, web)
        .await
        .expect("the import runs")
}

fn fetching() -> Options {
    Options {
        fetch_external_images: true,
        ..Options::default()
    }
}

/// The findings `code` about [`COVER`].
fn codes<'o>(o: &'o Outcome, code: &str) -> Vec<&'o ferropress_import::report::Finding> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == code)
        .filter(|f| f.message.contains(COVER) || f.detail.as_deref() == Some(COVER))
        .collect()
}

/// The About page's body, as stored.
async fn about(store: &Arc<dyn RhypeStore>) -> String {
    let records = import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap();
    let page = &records[&import_records::record_key(SOURCE, "page", "11")];
    let tree = field(store, PAGE_TYPE, page.target_id, "block_tree")
        .await
        .unwrap();
    let Value::Json(tree) = tree else {
        panic!("a tree: {tree:?}")
    };
    tree.to_string()
}

/// How many media items the import made of the export's attachments.
async fn attachments(store: &Arc<dyn RhypeStore>) -> usize {
    let prefix = format!("{SOURCE}:media:");
    import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .keys()
        .filter(|k| {
            k.strip_prefix(&prefix)
                .is_some_and(|id| !id.starts_with("url:"))
        })
        .count()
}

/// The About page's id here.
async fn about_id(store: &Arc<dyn RhypeStore>) -> u64 {
    import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()[&import_records::record_key(SOURCE, "page", "11")]
        .target_id
}

/// The media item the import fetched from [`COVER`], by its record.
async fn fetched(store: &Arc<dyn RhypeStore>) -> Option<u64> {
    import_records::load_source(store.as_ref(), SOURCE)
        .await
        .unwrap()
        .get(&import_records::record_key(
            SOURCE,
            "media",
            &format!("url:{COVER}"),
        ))
        .map(|r| r.target_id)
}

#[tokio::test]
async fn without_the_option_an_image_from_another_site_is_a_link_and_nothing_is_fetched() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let web = Web::serving(super::media::tiny_png());
    let o = run(&state, &who, &Options::default(), &web).await;
    assert_eq!(web.asked(), 0);
    assert_eq!(
        codes(&o, "external_image").len(),
        1,
        "{:?}",
        o.report.findings
    );
    assert!(codes(&o, "external_image_fetched").is_empty());
    assert!(about(&store).await.contains(COVER));
    assert_eq!(fetched(&store).await, None);
}

#[tokio::test]
async fn an_image_from_another_site_is_fetched_once_and_kept_as_an_image() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let web = Web::serving(super::media::tiny_png());
    let o = run(&state, &who, &fetching(), &web).await;
    assert_eq!(web.asked(), 1);
    let note = codes(&o, "external_image_fetched");
    assert_eq!(note.len(), 1, "{:?}", o.report.findings);
    assert_eq!(note[0].level, ferropress_import::report::Level::Note);
    assert_eq!(note[0].detail.as_deref(), Some(COVER));
    assert_eq!(note[0].subject.wp_id, Some(11));
    assert!(
        codes(&o, "external_image").is_empty(),
        "{:?}",
        o.report.findings
    );
    let id = fetched(&store)
        .await
        .expect("a record of the fetched image");
    let made = attachments(&store).await;
    assert_eq!(count(&store, MEDIA_TYPE).await, made + 1);
    let body = about(&store).await;
    assert!(!body.contains("cdn.example.net"), "{body}");
    assert!(body.contains("\"type\":\"image\""), "{body}");
    let created = tally(&o, "media").created;

    // A re-run finds it by its URL: nothing fetched, nothing duplicated, the page kept.
    let web = Web::serving(super::media::tiny_png());
    let o = run(&state, &who, &fetching(), &web).await;
    assert_eq!(web.asked(), 0);
    assert_eq!(tally(&o, "media").created, 0);
    assert_eq!(tally(&o, "media").unchanged, created);
    assert_eq!(count(&store, MEDIA_TYPE).await, made + 1);
    assert_eq!(fetched(&store).await, Some(id));
    assert!(!o.wrote(), "{:?}", o.report.findings);

    // Without the option, what was fetched is still used: the page doesn't change.
    let o = run(&state, &who, &Options::default(), &web).await;
    assert_eq!(web.asked(), 0);
    assert!(
        codes(&o, "external_image").is_empty(),
        "{:?}",
        o.report.findings
    );
    assert!(!o.wrote(), "{:?}", o.report.findings);
    assert!(!about(&store).await.contains("cdn.example.net"));
}

#[tokio::test]
async fn a_dry_run_predicts_the_fetch_and_fetches_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let web = Web::serving(super::media::tiny_png());
    let opts = Options {
        dry_run: true,
        ..fetching()
    };
    let o = run(&state, &who, &opts, &web).await;
    assert_eq!(web.asked(), 0);
    assert_eq!(
        codes(&o, "external_image_fetched").len(),
        1,
        "{:?}",
        o.report.findings
    );
    assert!(codes(&o, "external_image").is_empty());
    assert_eq!(count(&store, MEDIA_TYPE).await, 0);

    // The run then does what it predicted.
    let o = run(&state, &who, &fetching(), &web).await;
    assert_eq!(web.asked(), 1);
    assert_eq!(codes(&o, "external_image_fetched").len(), 1);
}

#[tokio::test]
async fn a_failed_download_stays_a_link_with_a_warning_and_is_tried_again_later() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let web = Web::failing("the host answered 404");
    let o = run(&state, &who, &fetching(), &web).await;
    assert_eq!(web.asked(), 1);
    let warned = codes(&o, "external_image_not_fetched");
    assert_eq!(warned.len(), 1, "{:?}", o.report.findings);
    assert_eq!(warned[0].level, ferropress_import::report::Level::Warning);
    assert!(warned[0].message.contains(COVER), "{}", warned[0].message);
    assert!(warned[0].message.contains("404"), "{}", warned[0].message);
    assert_eq!(codes(&o, "external_image").len(), 1);
    assert!(about(&store).await.contains(COVER));
    assert_eq!(count(&store, MEDIA_TYPE).await, attachments(&store).await);
    assert_eq!(fetched(&store).await, None);

    // Once the host answers, the next run fetches it and the page shows it.
    let web = Web::serving(super::media::tiny_png());
    let o = run(&state, &who, &fetching(), &web).await;
    assert_eq!(web.asked(), 1);
    assert_eq!(codes(&o, "external_image_fetched").len(), 1);
    assert!(!about(&store).await.contains("cdn.example.net"));
}

#[tokio::test]
async fn what_is_not_an_image_is_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let web = Web::serving(b"<html>not an image</html>".to_vec());
    let o = run(&state, &who, &fetching(), &web).await;
    assert_eq!(
        codes(&o, "external_image_not_fetched").len(),
        1,
        "{:?}",
        o.report.findings
    );
    assert_eq!(count(&store, MEDIA_TYPE).await, attachments(&store).await);
    assert!(about(&store).await.contains(COVER));
}

#[tokio::test]
async fn a_fetched_image_deleted_here_is_not_fetched_again_unless_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let web = Web::serving(super::media::tiny_png());
    run(&state, &who, &fetching(), &web).await;
    let id = fetched(&store).await.unwrap();
    // An image in use cannot be deleted: the page that shows it goes first.
    store
        .delete(&TypeName::from(PAGE_TYPE), ObjectId(about_id(&store).await))
        .await
        .unwrap();
    crate::admin::media::service::delete(&state, &who, id)
        .await
        .expect("the image is deleted");

    // Without the option it is not looked for; with it, its deletion is reported.
    let o = run(&state, &who, &Options::default(), &web).await;
    assert!(
        codes(&o, "deleted_locally").is_empty(),
        "{:?}",
        o.report.findings
    );
    let o = run(&state, &who, &fetching(), &web).await;
    assert_eq!(web.asked(), 1);
    let warned = codes(&o, "deleted_locally");
    assert_eq!(warned.len(), 1, "{:?}", o.report.findings);
    assert_eq!(warned[0].level, ferropress_import::report::Level::Warning);

    // Overwrite without the option brings the page back, as a link: nothing is fetched.
    let opts = Options {
        overwrite: true,
        ..Options::default()
    };
    run(&state, &who, &opts, &web).await;
    assert_eq!(web.asked(), 1);
    assert!(about(&store).await.contains(COVER));

    // Overwrite with the option fetches it again.
    let opts = Options {
        overwrite: true,
        ..fetching()
    };
    let o = run(&state, &who, &opts, &web).await;
    assert_eq!(web.asked(), 2);
    assert_eq!(codes(&o, "external_image_fetched").len(), 1);
    assert_ne!(fetched(&store).await, Some(id));
    assert!(!about(&store).await.contains("cdn.example.net"));
}
