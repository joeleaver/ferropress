//! `ferropress-server import wordpress <export.xml>`: apply a WordPress export
//! (`docs/import.md`, *Applying an export*) to the store, as an existing user, then
//! print the report and what was done to each kind of object.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::store::RhypeStore;
use ferropress_http::AppState;
use ferropress_http::import::{self, MediaSource, Options};
use ferropress_sched_tokiocron::TokioCronScheduler;
use ferropress_serve::{
    Clock, ContentIndexHandle, MediaAliasHandle, RedirectHandle, ScheduledPublisher,
    SettingsHandle, TaxonomyHandle, load_content_index, load_media_aliases, load_redirects,
    load_site_settings, load_taxonomies,
};

use crate::config::StoreArgs;
use crate::store_select::{seed_on_start, select_store};

/// `import`: bring another system's content in.
#[derive(Debug, Args)]
pub struct ImportArgs {
    #[command(subcommand)]
    pub source: ImportSource,
}

#[derive(Debug, Subcommand)]
pub enum ImportSource {
    /// Import a WordPress export file (Tools → Export → All content). Safe to run
    /// again: a re-run writes only what changed in the export.
    Wordpress(WordpressArgs),
}

#[derive(Debug, Args)]
pub struct WordpressArgs {
    /// The WordPress export (WXR) file.
    pub file: PathBuf,

    /// The existing user the import acts as; every write is authorized as theirs.
    /// Creating users, other people's posts and redirects needs an administrator.
    #[arg(long = "as", value_name = "USERNAME")]
    pub as_user: String,

    /// The old site's `wp-content/uploads` folder: images are read from it instead of
    /// fetched from the old site.
    #[arg(long)]
    pub uploads_dir: Option<PathBuf>,

    /// The role an imported author's new account gets.
    #[arg(long, default_value = "author")]
    pub author_role: String,

    /// Convert and report everything; write nothing and fetch no media.
    #[arg(long)]
    pub dry_run: bool,

    /// Replace what was edited in Ferropress since the last import, and bring back
    /// what was deleted there.
    #[arg(long)]
    pub overwrite: bool,

    /// Which store backs the content (and where it is). With the embedded store,
    /// stop the server first.
    #[command(flatten)]
    pub store: StoreArgs,

    /// Directory holding blobs (media originals); must match the server's.
    #[arg(long, env = "FERROPRESS_BLOB_DIR", default_value = "./data/blobs")]
    pub blob_dir: PathBuf,
}

pub async fn run(args: ImportArgs) -> Result<()> {
    match args.source {
        ImportSource::Wordpress(args) => wordpress(args).await,
    }
}

async fn wordpress(args: WordpressArgs) -> Result<()> {
    let xml = std::fs::read_to_string(&args.file)
        .with_context(|| format!("reading {}", args.file.display()))?;
    let export = ferropress_import::wxr::parse(&xml)
        .with_context(|| format!("reading {} as a WordPress export", args.file.display()))?;

    let selected = select_store(&args.store).await?;
    let store: Arc<dyn RhypeStore> = Arc::clone(&selected.store);
    seed_on_start(store.as_ref()).await?;
    let state = app_state(&store, &args.blob_dir).await?;
    let who = import::acting_as(&state, &args.as_user)
        .await
        .map_err(|e| anyhow::anyhow!("--as {}: {}", args.as_user, import::describe(&e)))?;

    let opts = Options {
        author_role: args.author_role.clone(),
        dry_run: args.dry_run,
        overwrite: args.overwrite,
    };
    let source = Files {
        uploads_dir: args.uploads_dir.clone(),
    };
    let outcome = import::apply(&state, &who, &export, &opts, &source)
        .await
        .map_err(|e| anyhow::anyhow!("the import stopped: {e:?}"))?;

    print!("{}", outcome.report.render_text());
    println!();
    if outcome.dry_run {
        println!("Dry run of {}: nothing was written.", outcome.source);
    } else {
        println!("Imported {}.", outcome.source);
    }
    print!("{}", outcome.render_tally());
    Ok(())
}

/// The app state the admin services need, over the store and blob dir: the live
/// settings (the site's time zone), the taxonomies, redirects, media aliases and
/// content index (what the services check new paths against), and a scheduled
/// publisher (a scheduled post is armed again by the server when it starts).
async fn app_state(store: &Arc<dyn RhypeStore>, blob_dir: &Path) -> Result<AppState> {
    let blobs = Arc::new(LocalFsBlobStore::new(blob_dir.to_path_buf()));
    let theme = ferropress_serve::default_theme_handle().context("loading the built-in theme")?;
    let settings = SettingsHandle::new(
        load_site_settings(store)
            .await
            .context("loading settings")?,
    );
    let taxonomies =
        TaxonomyHandle::new(load_taxonomies(store).await.context("loading taxonomies")?);
    let redirects = RedirectHandle::new(load_redirects(store).await.context("loading redirects")?);
    let aliases = MediaAliasHandle::new(
        load_media_aliases(store)
            .await
            .context("loading media aliases")?,
    );
    let content = ContentIndexHandle::new(
        load_content_index(store)
            .await
            .context("loading the content index")?,
    );
    let publisher = ScheduledPublisher::new(
        Arc::clone(store),
        Arc::new(TokioCronScheduler::new()),
        Clock::system(),
    );
    Ok(AppState::new(Arc::clone(store), blobs, theme)
        .with_settings(settings)
        .with_taxonomies(taxonomies)
        .with_redirects(redirects)
        .with_media_aliases(aliases)
        .with_content_index(content)
        .with_scheduled_publisher(publisher))
}

/// Where an attachment's file comes from: the uploads folder when one was given, else
/// the attachment's URL.
struct Files {
    uploads_dir: Option<PathBuf>,
}

impl MediaSource for Files {
    async fn fetch(&self, file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        match &self.uploads_dir {
            Some(dir) => read_upload(dir, file, limit),
            None => {
                let url = url.to_owned();
                tokio::task::spawn_blocking(move || download(&url, limit))
                    .await
                    .map_err(|e| e.to_string())?
            }
        }
    }
}

/// `file` (`2024/03/cat.jpg`) under the uploads folder; a path that would leave it is
/// refused.
fn read_upload(dir: &Path, file: &str, limit: usize) -> Result<Vec<u8>, String> {
    let rel = Path::new(file);
    if file.is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("{file:?} is not a path inside the uploads folder"));
    }
    // Resolved, so a link in the folder cannot lead out of it.
    let shown = |e: std::io::Error| format!("{}: {e}", dir.join(rel).display());
    let root = dir.canonicalize().map_err(shown)?;
    let path = dir.join(rel).canonicalize().map_err(shown)?;
    if !path.starts_with(&root) {
        return Err(format!("{file:?} leads outside the uploads folder"));
    }
    let f = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    read_limited(f, limit).map_err(|e| format!("{}: {e}", path.display()))
}

/// How long one file's download may take, all told.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// GET `url` (HTTP or HTTPS only), at most `limit` bytes, within [`DOWNLOAD_TIMEOUT`].
fn download(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let scheme = url.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err(format!("{url:?} is not an http(s) URL"));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .into();
    let response = agent
        .get(url)
        .call()
        .map_err(|e| format!("fetching {url}: {e}"))?;
    let reader = response.into_body().into_reader();
    read_limited(reader, limit).map_err(|e| format!("fetching {url}: {e}"))
}

fn read_limited(reader: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(format!("larger than {} MiB", limit / (1024 * 1024)));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_paths_stay_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("2024/03")).unwrap();
        std::fs::write(dir.path().join("2024/03/a.png"), b"12345").unwrap();
        assert_eq!(
            read_upload(dir.path(), "2024/03/a.png", 10).unwrap(),
            b"12345"
        );
        assert!(read_upload(dir.path(), "2024/03/a.png", 4).is_err());
        assert!(read_upload(dir.path(), "../etc/passwd", 10).is_err());
        assert!(read_upload(dir.path(), "/etc/passwd", 10).is_err());
        // A link out of the folder is not followed.
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::fs::write(outside.path().join("secret"), b"x").unwrap();
            let link = dir.path().join("2024/03/b.png");
            std::os::unix::fs::symlink(outside.path().join("secret"), link).unwrap();
            assert!(read_upload(dir.path(), "2024/03/b.png", 10).is_err());
        }
    }

    #[test]
    fn only_web_urls_are_fetched() {
        assert!(download("file:///etc/passwd", 10).is_err());
    }
}
