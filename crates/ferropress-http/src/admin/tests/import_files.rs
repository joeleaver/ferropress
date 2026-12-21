//! Attachments that are not images: documents become site files at their old address,
//! what a browser could run is reported and never fetched, and links to a path a site
//! file holds stay on this site.

use std::sync::Mutex;

use super::import_apply::{SAMPLE, by_field, count, site, snapshot, tally};
use super::*;
use crate::admin::AuthedUser;
use crate::admin::site_files::service::{self as site_files, UploadSiteFile};
use crate::import::{self, MediaSource, Options, Outcome};
use ferropress_core::site_files::MAX_FILES;
use ferropress_core::{PAGE_TYPE, POST_TYPE, SITE_FILE_TYPE};
use ferropress_import::report::Finding;
use ferropress_import::wxr::{self, Export};

const OLD: &str = "https://www.example.org";
const PDF: &[u8] = b"%PDF-1.4\nThe report";
const REPORT: &str = "/wp-content/uploads/2024/03/report.pdf";

/// A source that has every file but the ones named, and notes what it was asked for.
#[derive(Default)]
struct Uploads {
    gone: Vec<&'static str>,
    asked: Mutex<Vec<String>>,
}

impl MediaSource for Uploads {
    async fn fetch(&self, file: &str, _url: &str, limit: usize) -> Result<Vec<u8>, String> {
        self.asked.lock().unwrap().push(file.to_owned());
        assert_eq!(limit, 25 << 20, "both kinds of file stop at 25 MiB");
        if self.gone.iter().any(|g| file.ends_with(g)) {
            return Ok(b"<!DOCTYPE html><title>For sale</title>".to_vec());
        }
        Ok(match file.rsplit('.').next().unwrap() {
            "pdf" => PDF.to_vec(),
            "txt" | "csv" => b"tea,toast\n".to_vec(),
            _ => super::media::tiny_png(),
        })
    }

    fn holds(&self, file: &str) -> Option<bool> {
        Some(!self.gone.iter().any(|g| file.ends_with(g)))
    }
}

fn item(id: u64, kind: &str, link: &str, content: &str, more: &str) -> String {
    format!(
        "<item><title><![CDATA[Item {id}]]></title><link>{OLD}{link}</link>\
         <dc:creator><![CDATA[ada]]></dc:creator>\
         <content:encoded><![CDATA[{content}]]></content:encoded>\
         <wp:post_id>{id}</wp:post_id>\
         <wp:post_date><![CDATA[2024-03-06 09:00:00]]></wp:post_date>\
         <wp:post_date_gmt><![CDATA[2024-03-06 09:00:00]]></wp:post_date_gmt>\
         <wp:post_name><![CDATA[item-{id}]]></wp:post_name>\
         <wp:status><![CDATA[publish]]></wp:status><wp:post_parent>0</wp:post_parent>\
         <wp:menu_order>5</wp:menu_order><wp:post_type><![CDATA[{kind}]]></wp:post_type>\
         {more}</item>"
    )
}

fn meta(key: &str, value: &str) -> String {
    format!(
        "<wp:postmeta><wp:meta_key><![CDATA[{key}]]></wp:meta_key>\
         <wp:meta_value><![CDATA[{value}]]></wp:meta_value></wp:postmeta>"
    )
}

fn attachment(id: u64, host: &str, file: &str) -> String {
    let more = format!(
        "<wp:attachment_url><![CDATA[{host}/wp-content/uploads/{file}]]></wp:attachment_url>{}",
        meta("_wp_attached_file", file)
    );
    item(id, "attachment", &format!("/item-{id}/"), "", &more)
}

/// The sample with `items` added.
fn with(items: &[String]) -> Export {
    let xml = SAMPLE.replace("</channel>", &format!("{}</channel>", items.concat()));
    wxr::parse(&xml).expect("the export parses")
}

/// A post (id 80) linking to the report in each way WordPress does, and to a file no
/// attachment is.
fn linking_post() -> String {
    let content = format!(
        "<p><a href=\"{OLD}{REPORT}#page=3\">file</a> <a href=\"{OLD}/?attachment_id=70\">page</a> \
         <a href=\"{OLD}/tools/old.html?x=1\">tool</a></p>"
    );
    item(80, "post", "/2024/03/item-80/", &content, "")
}

async fn apply(state: &AppState, who: &AuthedUser, export: &Export, source: &Uploads) -> Outcome {
    apply_as(state, who, export, source, &Options::default()).await
}

async fn apply_as(
    state: &AppState,
    who: &AuthedUser,
    export: &Export,
    source: &Uploads,
    opts: &Options,
) -> Outcome {
    let importer = import::Importer::authorize(who).expect("an Administrator");
    import::apply(state, &importer, export, opts, source)
        .await
        .expect("the import runs")
}

fn under<'a>(o: &'a Outcome, code: &str) -> Vec<&'a Finding> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == code)
        .collect()
}

async fn paths(state: &AppState, who: &AuthedUser) -> Vec<String> {
    let mut paths: Vec<String> = site_files::list(state, who)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.path)
        .collect();
    paths.sort();
    paths
}

async fn put(state: &AppState, who: &AuthedUser, path: &str, bytes: &[u8], replace: bool) -> u64 {
    let input = UploadSiteFile {
        path: path.to_owned(),
        bytes: bytes.to_vec(),
        replace,
    };
    site_files::upload(state, who, input).await.unwrap().1.id
}

/// The post imported as `item-80`, as it is stored.
async fn body(store: &Arc<dyn RhypeStore>) -> String {
    let posts = snapshot(store, POST_TYPE).await;
    let post = posts.into_iter().find(|p| p.contains("item-80"));
    post.expect("the post")
}

#[tokio::test]
async fn documents_become_site_files_and_every_link_to_them_is_local() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let menu_item = item(
        81,
        "nav_menu_item",
        "/?p=81",
        "",
        &format!(
            "<category domain=\"nav_menu\" nicename=\"main\"><![CDATA[Main]]></category>{}{}{}",
            meta("_menu_item_type", "custom"),
            meta("_menu_item_menu_item_parent", "0"),
            meta("_menu_item_url", &format!("{OLD}{REPORT}")),
        ),
    );
    let export = with(&[
        attachment(70, OLD, "2024/03/report.pdf"),
        attachment(71, "https://cdn.example.net", "2024/03/prices.csv"),
        linking_post(),
        menu_item,
    ]);
    let source = Uploads::default();
    let first = apply(&state, &who, &export, &source).await;
    assert_eq!(
        tally(&first, "media").created,
        4,
        "{}",
        first.render_tally()
    );
    assert!(under(&first, "non_image_attachment").is_empty());
    assert!(under(&first, "media_unresolved").is_empty());
    assert_eq!(
        paths(&state, &who).await,
        ["/wp-content/uploads/2024/03/prices.csv", REPORT],
        "one a CDN served goes where WordPress kept it"
    );
    let post = body(&store).await;
    assert!(post.contains(&format!("{REPORT}#page=3")), "{post}");
    assert_eq!(post.matches(REPORT).count(), 2, "its page too: {post}");
    assert!(!post.contains(&format!("{OLD}{REPORT}")), "{post}");
    assert!(
        post.contains(&format!("{OLD}/tools/old.html")),
        "not here: {post}"
    );
    let menu = by_field(&store, "Menu", "slug", "main").await.unwrap();
    let menu = crate::admin::menus::service::get_one(&state, &who, menu)
        .await
        .unwrap();
    let menu = serde_json::to_string(&menu).unwrap();
    assert!(menu.contains(&format!("\"{REPORT}\"")), "{menu}");
    let redirects = snapshot(&store, "Redirect").await.join("\n");
    assert!(
        redirects.contains("item-70") && redirects.contains(REPORT),
        "{redirects}"
    );

    // Again: nothing is fetched or written.
    source.asked.lock().unwrap().clear();
    let before = snapshot(&store, SITE_FILE_TYPE).await;
    let posts = snapshot(&store, POST_TYPE).await;
    let second = apply(&state, &who, &export, &source).await;
    assert!(
        second.tally.values().all(|t| !t.wrote()),
        "{}",
        second.render_tally()
    );
    assert!(source.asked.lock().unwrap().is_empty());
    assert_eq!(snapshot(&store, SITE_FILE_TYPE).await, before);
    assert_eq!(snapshot(&store, POST_TYPE).await, posts);
}

#[tokio::test]
async fn a_file_edited_or_deleted_here_is_left_so() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = with(&[
        attachment(70, OLD, "2024/03/report.pdf"),
        attachment(71, OLD, "2024/03/notes.txt"),
    ]);
    let source = Uploads::default();
    apply(&state, &who, &export, &source).await;
    put(&state, &who, REPORT, b"%PDF-1.4\nMine", true).await;
    let notes = by_field(
        &store,
        SITE_FILE_TYPE,
        "path",
        "/wp-content/uploads/2024/03/notes.txt",
    )
    .await
    .unwrap();
    site_files::delete(&state, &who, notes).await.unwrap();
    let before = snapshot(&store, SITE_FILE_TYPE).await;

    source.asked.lock().unwrap().clear();
    let again = apply(&state, &who, &export, &source).await;
    assert_eq!(snapshot(&store, SITE_FILE_TYPE).await, before);
    assert_eq!(under(&again, "deleted_locally").len(), 1);
    assert!(source.asked.lock().unwrap().is_empty());

    // Asked to, the deleted one comes back; the edited one is still as it was here.
    let opts = Options {
        overwrite: true,
        ..Options::default()
    };
    apply_as(&state, &who, &export, &source, &opts).await;
    assert_eq!(*source.asked.lock().unwrap(), ["2024/03/notes.txt"]);
    assert_eq!(count(&store, SITE_FILE_TYPE).await, 2);
}

#[tokio::test]
async fn what_a_browser_runs_is_reported_and_never_fetched() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, who) = site(dir.path()).await;
    let risky = ["page.html", "app.js", "logo.svg", "feed.xml", "look.css"];
    let mut items: Vec<String> = (90..)
        .zip(risky)
        .map(|(id, name)| attachment(id, OLD, &format!("2024/03/{name}")))
        .collect();
    items.push(attachment(99, OLD, "2024/03/film.mp4"));
    let source = Uploads::default();
    let o = apply(&state, &who, &with(&items), &source).await;
    assert!(paths(&state, &who).await.is_empty());
    let said = under(&o, "non_image_attachment");
    assert_eq!(said.len(), 6, "{said:#?}");
    assert!(
        under(&o, "media_failed").is_empty(),
        "an SVG is no failed image"
    );
    for (finding, name) in said.iter().zip(risky) {
        let at = format!("Site files at /wp-content/uploads/2024/03/{name}");
        assert!(finding.message.contains(&at), "{}", finding.message);
    }
    let asked = source.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "only the sample's pictures: {asked:?}");
}

/// The owner looked at it and uploaded it: the import takes it as the attachment, and an
/// entry imported before that is written again with its links local.
#[tokio::test]
async fn a_file_uploaded_here_later_makes_old_links_local() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = with(&[attachment(70, OLD, "2024/03/report.pdf"), linking_post()]);
    let source = Uploads {
        gone: vec!["report.pdf"],
        ..Uploads::default()
    };
    let first = apply(&state, &who, &export, &source).await;
    let failed = under(&first, "file_failed");
    assert_eq!(failed.len(), 1, "a web page is not the PDF");
    assert!(failed[0].message.contains(REPORT), "{}", failed[0].message);
    assert!(paths(&state, &who).await.is_empty());
    assert!(
        body(&store)
            .await
            .contains(&format!("{OLD}{REPORT}#page=3"))
    );

    let mine = b"%PDF-1.4\nMy copy";
    let id = put(&state, &who, REPORT, mine, false).await;
    put(&state, &who, "/tools/old.html", b"<p>A tool</p>", false).await;
    source.asked.lock().unwrap().clear();
    let second = apply(&state, &who, &export, &source).await;
    assert_eq!(
        tally(&second, "media").adopted,
        1,
        "{}",
        second.render_tally()
    );
    assert!(source.asked.lock().unwrap().is_empty());
    let post = body(&store).await;
    assert!(!post.contains(OLD), "{post}");
    assert!(post.contains("/tools/old.html?x=1"), "{post}");
    let rows = site_files::list(&state, &who).await.unwrap();
    let kept = rows.iter().find(|r| r.path == REPORT).unwrap();
    assert_eq!((kept.id, kept.byte_size), (id, mine.len() as u64));

    let third = apply(&state, &who, &export, &source).await;
    assert!(
        third.tally.values().all(|t| !t.wrote()),
        "{}",
        third.render_tally()
    );
}

#[tokio::test]
async fn a_dry_run_says_what_it_would_do_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = with(&[
        attachment(70, OLD, "2024/03/report.pdf"),
        attachment(71, OLD, "2024/03/lost.pdf"),
        attachment(72, OLD, "2024/03/bad name.pdf"),
        linking_post(),
    ]);
    let source = Uploads {
        gone: vec!["lost.pdf"],
        ..Uploads::default()
    };
    let opts = Options {
        dry_run: true,
        ..Options::default()
    };
    let o = apply_as(&state, &who, &export, &source, &opts).await;
    assert_eq!(tally(&o, "media").created, 4, "{}", o.render_tally());
    let missing = under(&o, "media_not_in_archive");
    assert_eq!(missing.len(), 1);
    assert!(missing[0].message.contains("lost.pdf"));
    let refused = under(&o, "file_failed");
    assert_eq!(refused.len(), 1, "a path no site file may have");
    assert!(
        under(&o, "media_unresolved").is_empty(),
        "the report would be here"
    );
    assert!(source.asked.lock().unwrap().is_empty());
    assert_eq!(count(&store, SITE_FILE_TYPE).await, 0);
}

/// What holds the path here is found before the file is fetched.
#[tokio::test]
async fn a_file_with_no_place_here_is_reported_without_fetching_it() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let source = Uploads::default();
    let export = with(&[attachment(70, OLD, "2024/03/report.pdf")]);
    let full = site_files::check_new(&state, &who, REPORT, MAX_FILES).await;
    assert!(import::describe(&full.unwrap_err()).contains("most it may hold"));

    let redirect = crate::admin::redirects::service::RedirectInput {
        from_path: REPORT.to_owned(),
        to_path: "/about".to_owned(),
        status_code: None,
    };
    crate::admin::redirects::service::create(&state, &who, redirect)
        .await
        .unwrap();
    let o = apply(&state, &who, &export, &source).await;
    assert_eq!(under(&o, "file_failed").len(), 1);
    assert_eq!(count(&store, SITE_FILE_TYPE).await, 0);
    assert_eq!(source.asked.lock().unwrap().len(), 2, "the pictures only");
    assert!(count(&store, PAGE_TYPE).await > 0, "the rest is imported");
}

/// The export says where a file was, and may be made up to claim this site's domain.
#[tokio::test]
async fn a_file_outside_an_uploads_folder_is_for_a_person_to_place() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, who) = site(dir.path()).await;
    let at = |id, path: &str| {
        let url = format!(
            "<wp:attachment_url><![CDATA[{OLD}{path}]]></wp:attachment_url>{}",
            meta("_wp_attached_file", "2024/03/notes.txt")
        );
        item(id, "attachment", &format!("/item-{id}/"), "", &url)
    };
    let export = with(&[
        at(70, "/.well-known/pki-validation/fileauth.txt"),
        at(71, "/ads.txt"),
        at(72, "/%2Ewell-known/security.txt"),
    ]);
    let source = Uploads::default();
    let o = apply(&state, &who, &export, &source).await;
    assert!(paths(&state, &who).await.is_empty());
    assert_eq!(under(&o, "non_image_attachment").len(), 3);
    assert_eq!(source.asked.lock().unwrap().len(), 2, "the pictures only");
}

#[tokio::test]
async fn a_document_whose_address_changed_comes_in_at_the_new_one_unless_edited_here() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, who) = site(dir.path()).await;
    let source = Uploads::default();
    let before = with(&[
        attachment(70, OLD, "2024/03/report.pdf"),
        attachment(71, OLD, "2024/03/plan.pdf"),
    ]);
    apply(&state, &who, &before, &source).await;
    let plan = "/wp-content/uploads/2024/03/plan.pdf";
    put(&state, &who, plan, b"%PDF-1.4\nMine", true).await;

    let after = with(&[
        attachment(70, OLD, "2024/03/report-2.pdf"),
        attachment(71, OLD, "2024/03/plan-2.pdf"),
    ]);
    let o = apply(&state, &who, &after, &source).await;
    let edited = under(&o, "edited_locally");
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].subject.wp_id, Some(71));
    let new = "/wp-content/uploads/2024/03/report-2.pdf";
    assert_eq!(paths(&state, &who).await, [plan, new, REPORT]);
    let again = apply(&state, &who, &after, &source).await;
    assert!(again.tally.values().all(|t| !t.wrote()));
}

/// WordPress keeps an attachment's id when its file is replaced, by one of another type too.
#[tokio::test]
async fn an_image_replaced_with_a_document_and_back_is_not_taken_for_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let source = Uploads::default();
    for file in ["report.png", "report.pdf", "report-2.png"] {
        let export = with(&[attachment(70, OLD, &format!("2024/03/{file}"))]);
        let o = apply(&state, &who, &export, &source).await;
        assert!(under(&o, "deleted_locally").is_empty(), "{file}");
        assert_eq!(tally(&o, "media").conflicts, 0, "{file}");
    }
    assert_eq!(paths(&state, &who).await, [REPORT]);
    assert_eq!(count(&store, "Media").await, 4);
}

/// A WordPress in a folder keeps its uploads there, which a CDN's address doesn't show.
#[tokio::test]
async fn a_cdn_document_of_a_site_in_a_folder_goes_in_that_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, who) = site(dir.path()).await;
    let mut export = with(&[attachment(
        70,
        "https://cdn.example.net",
        "2024/03/report.pdf",
    )]);
    // Only the CDN's: nothing else says where this site's uploads were.
    export
        .items
        .retain(|i| i.post_type != "attachment" || i.id == 70);
    export.base_site_url = format!("{OLD}/blog");
    apply(&state, &who, &export, &Uploads::default()).await;
    assert_eq!(paths(&state, &who).await, [format!("/blog{REPORT}")]);
}

#[tokio::test]
async fn cancelling_while_a_document_downloads_adds_nothing() {
    use super::import_cancel::{cancel, stalled_site, watch};
    use super::import_jobs::{start, upload};
    let dir = tempfile::tempdir().unwrap();
    let (store, state, _, cookie) = stalled_site(dir.path()).await;
    // The sample's first picture, had it been a PDF.
    let xml = SAMPLE.replace("2024/03/cat-scaled.jpg", "2024/03/cat.pdf");
    let (_, body) = upload(&state, &cookie, &xml).await;
    let args = serde_json::json!({ "upload_id": body["upload"]["id"] });
    let (_, body) = start(&state, &cookie, args).await;
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    watch(&state, &cookie, &id, |j| j["progress"]["step"] == "media").await;
    cancel(&state, &cookie, &id).await;
    let stopped = watch(&state, &cookie, &id, |j| j["status"] != "running").await;
    assert_eq!(stopped["status"], "cancelled", "{stopped}");
    assert_eq!(count(&store, SITE_FILE_TYPE).await, 0);
    assert!(!stopped.to_string().contains("file_failed"), "{stopped}");
}
