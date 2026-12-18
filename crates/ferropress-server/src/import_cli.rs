//! `ferropress-server import wordpress <export.xml>`: apply a WordPress export
//! (`docs/import.md`, *Applying an export*) to the store, as an existing user, then
//! print the report and what was done to each kind of object.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Args, Subcommand};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::store::RhypeStore;
use ferropress_http::AppState;
use ferropress_http::import::{self, HostPolicy, MediaSource, Options, Stop, WebFetch};
use ferropress_sched_tokiocron::TokioCronScheduler;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;
use ferropress_serve::{
    Clock, ContentIndexHandle, MediaAliasHandle, RedirectHandle, ScheduledPublisher,
    SettingsHandle, TaxonomyHandle, ThemeHandle, ThemeRegistry, load_content_index,
    load_media_aliases, load_redirects, load_site_settings, load_taxonomies, load_theme_values,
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

    /// The existing user the import acts as; every write is authorized as theirs. Only
    /// an Administrator may import: anyone else is refused before anything is written.
    #[arg(long = "as", value_name = "USERNAME")]
    pub as_user: String,

    /// The old site's `wp-content/uploads` folder: images are read from it instead of
    /// fetched from the old site.
    #[arg(long)]
    pub uploads_dir: Option<PathBuf>,

    /// Let downloads reach hosts on private, loopback and other non-public addresses
    /// (an old site on the local network). Off by default: an export names the URLs
    /// fetched, so an export from elsewhere could point them at this machine's own
    /// services.
    #[arg(long)]
    pub allow_private_hosts: bool,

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

    /// Convert every post and page again whose export entry is unchanged since the last
    /// import, so they take this version's conversion. What was edited in Ferropress
    /// since is left alone unless --overwrite. Without it, a re-run converts again only
    /// what this version carries over better than the one that imported it.
    #[arg(long)]
    pub reconvert: bool,

    /// Download the images posts show from other sites (a CDN, an image host) into the
    /// media library, so they stay images; without it they become links to where they
    /// were. Under the same host rules as other downloads (--allow-private-hosts), and
    /// from the web even with --uploads-dir. A re-run reuses what it downloaded.
    #[arg(long)]
    pub fetch_external_images: bool,

    /// The page that listed the posts on the old site, by its path there (`blog`, or
    /// `news/blog` for a page under another): made the posts page
    /// (`reading.page_for_posts`) once the pages are imported. WordPress exports don't
    /// include it. It must be a published page of the export.
    #[arg(long, value_name = "PATH", value_parser = posts_page)]
    pub posts_page: Option<String>,

    /// Which store backs the content (and where it is). With the embedded store,
    /// stop the server first.
    #[command(flatten)]
    pub store: StoreArgs,

    /// Directory holding blobs (media originals); must match the server's.
    #[arg(long, env = "FERROPRESS_BLOB_DIR", default_value = "./data/blobs")]
    pub blob_dir: PathBuf,

    /// Directory of installed public themes; must match the server's. The import
    /// converts for the site's active theme (its page templates, the block styles a
    /// block's look maps to), found here or in its stored revision, as the server finds it.
    #[arg(long, env = "FERROPRESS_THEMES_DIR", default_value = "./themes")]
    pub themes_dir: PathBuf,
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
    let state = app_state(&store, &args.blob_dir, &args.themes_dir).await?;
    let importer = import::acting_as(&state, &args.as_user)
        .await
        .map_err(|e| anyhow::anyhow!("--as {}: {}", args.as_user, import::describe(&e)))?;

    // Ctrl-C stops the import between objects, as a cancel in the admin does, rather
    // than killing it partway through writing one. A second Ctrl-C quits at once, for
    // a run stuck inside one object (130: ended by SIGINT).
    let stop = Arc::new(Stop::default());
    let interrupt = tokio::spawn({
        let stop = Arc::clone(&stop);
        let who = args.as_user.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                eprintln!(
                    "Stopping after the object being imported now… (Ctrl-C again to quit at once)"
                );
                stop.request(&who);
                if tokio::signal::ctrl_c().await.is_ok() {
                    eprintln!("Quit: the object being imported may be left part-written.");
                    std::process::exit(130);
                }
            }
        }
    });
    let opts = Options {
        author_role: args.author_role.clone(),
        dry_run: args.dry_run,
        overwrite: args.overwrite,
        reconvert: args.reconvert,
        fetch_external_images: args.fetch_external_images,
        posts_page: args.posts_page.clone(),
        progress: None,
        stop: Some(stop),
    };
    let source = Files {
        uploads_dir: args.uploads_dir.clone(),
        web: WebFetch {
            policy: if args.allow_private_hosts {
                HostPolicy::Any
            } else {
                HostPolicy::PublicOnly
            },
        },
    };
    let outcome = import::apply(&state, &importer, &export, &opts, &source)
        .await
        .map_err(|e| anyhow::anyhow!("the import stopped: {e:?}"))?;
    interrupt.abort();

    print!("{}", outcome.report.render_text());
    println!();
    if let Some(step) = outcome.stopped_in {
        if outcome.dry_run {
            println!("Dry run cancelled during the {step} step: nothing was written.");
        } else {
            println!(
                "Cancelled during the {step} step: what was imported before then stays; run it again to finish."
            );
        }
    } else if outcome.dry_run {
        println!("Dry run of {}: nothing was written.", outcome.source);
    } else {
        println!("Imported {}.", outcome.source);
    }
    print!("{}", outcome.render_tally());
    // A script must not take a cancelled run for a finished one.
    if outcome.stopped_in.is_some() {
        anyhow::bail!("the import was cancelled before it finished");
    }
    Ok(())
}

/// `--posts-page`, as the path it names (`/news/blog/` is `news/blog`).
fn posts_page(raw: &str) -> Result<String, String> {
    import::normalize_posts_page(raw)?
        .ok_or_else(|| "give the page's path on the old site, like blog".to_owned())
}

/// The app state the admin services need, over the store and blob dir: the live
/// settings (the site's time zone), the site's active theme (what a conversion maps
/// onto), the taxonomies, redirects, media aliases and content index (what the
/// services check new paths against), and a scheduled publisher (a scheduled post is
/// armed again by the server when it starts).
async fn app_state(
    store: &Arc<dyn RhypeStore>,
    blob_dir: &Path,
    themes_dir: &Path,
) -> Result<AppState> {
    let blobs = Arc::new(LocalFsBlobStore::new(blob_dir.to_path_buf()));
    let settings = SettingsHandle::new(
        load_site_settings(store)
            .await
            .context("loading settings")?,
    );
    let theme = active_theme(store, &blobs, themes_dir, &settings.current().theme).await?;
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
/// the attachment's URL. An image from another site is never in the uploads folder, so
/// it always comes from the web.
struct Files {
    uploads_dir: Option<PathBuf>,
    web: WebFetch,
}

impl MediaSource for Files {
    async fn fetch(&self, file: &str, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        match &self.uploads_dir {
            Some(dir) => read_upload(dir, file, limit),
            None => self.web.fetch(file, url, limit).await,
        }
    }

    async fn fetch_external(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        self.web.fetch("", url, limit).await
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
    ferropress_http::import::read_limited(f, limit).map_err(|e| format!("{}: {e}", path.display()))
}

/// The site's active theme `id`, as the server serves it: its folder under
/// `themes_dir` (or the built-in one), then its stored live revision when it has one
/// (theme editing), with each theme's options.
async fn active_theme(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<LocalFsBlobStore>,
    themes_dir: &Path,
    id: &str,
) -> Result<ThemeHandle> {
    let values = load_theme_values(store)
        .await
        .context("reading the stored theme options")?;
    let handle = ThemeHandle::with_values(ThemeRegistry::load_dir(themes_dir), id, values)
        .context("building the active theme")?;
    let blobs: Arc<dyn ferropress_core::BlobStore> = Arc::clone(blobs) as _;
    LiveThemes::new(StoredThemes::new(Arc::clone(store), blobs), handle.clone())
        .refresh_all()
        .await
        .map_err(|e| anyhow::anyhow!("loading the stored themes: {e}"))?;
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wordpress_args(extra: &[&str]) -> Result<WordpressArgs, clap::Error> {
        use clap::Parser;
        let argv = [
            "ferropress-server",
            "import",
            "wordpress",
            "x.xml",
            "--as",
            "admin",
        ];
        let cli = crate::config::Cli::try_parse_from(argv.iter().chain(extra))?;
        match cli.command {
            crate::config::Command::Import(ImportArgs {
                source: ImportSource::Wordpress(args),
            }) => Ok(args),
            other => panic!("not an import: {other:?}"),
        }
    }

    #[test]
    fn the_posts_page_flag_takes_a_path() {
        assert_eq!(wordpress_args(&[]).unwrap().posts_page, None);
        let args = wordpress_args(&["--posts-page", "/news/blog/"]).unwrap();
        assert_eq!(args.posts_page.as_deref(), Some("news/blog"));
        assert!(wordpress_args(&["--posts-page", "/"]).is_err());
        assert!(wordpress_args(&["--posts-page", ""]).is_err());
    }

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
}

#[cfg(test)]
mod theme_tests {
    use std::collections::HashMap;

    use ferropress_core::SETTING_TYPE;
    use ferropress_core::value::{TypeName, Value};
    use ferropress_store_embedded::EmbeddedStore;

    use super::*;

    const EXAMPLE_THEMES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/themes");

    /// The import converts for the site's active theme, found in the themes dir as the
    /// server finds it, not for the built-in one: here the example theme, whose block
    /// styles a block's look maps to.
    #[tokio::test]
    async fn the_import_converts_for_the_sites_active_theme() {
        let store: Arc<dyn RhypeStore> =
            Arc::new(EmbeddedStore::open_in_memory().expect("in-memory store"));
        let mut row: HashMap<String, Value> = HashMap::new();
        row.insert(
            "key".to_owned(),
            Value::String("appearance.theme".to_owned()),
        );
        row.insert("value".to_owned(), Value::String("\"minimal\"".to_owned()));
        row.insert("autoload".to_owned(), Value::Bool(true));
        store
            .create(&TypeName::from(SETTING_TYPE), row)
            .await
            .expect("write the setting");
        let blobs = tempfile::tempdir().unwrap();

        let state = app_state(&store, blobs.path(), Path::new(EXAMPLE_THEMES))
            .await
            .expect("the app state");
        let styles: Vec<String> = state
            .theme
            .block_styles()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(styles, ["card", "outline"]);
        let sizes: Vec<String> = state
            .theme
            .font_sizes()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(sizes, ["small", "medium", "large", "x-large"]);
        let colors: Vec<String> = state.theme.colors().into_iter().map(|c| c.name).collect();
        assert_eq!(colors, ["accent", "muted", "rust"]);

        // A themes dir without it: the built-in theme, as the server falls back to.
        let state = app_state(&store, blobs.path(), &blobs.path().join("none"))
            .await
            .expect("the app state");
        assert!(state.theme.block_styles().is_empty());
        assert!(state.theme.font_sizes().is_empty());
        assert!(state.theme.colors().is_empty());
    }
}
