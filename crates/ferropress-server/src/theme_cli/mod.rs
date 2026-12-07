//! The `theme` subcommands (`docs/design/theme-editing-surface.md`, section 8): read a site's
//! stored themes straight from the store, for operators and deploy scripts, and export a
//! theme's live changes back to git.
//!
//! - `theme status [--theme <id>]`: each theme's kind, whether it is customized, where its
//!   lineage stands against the newest files, what the themes dir here holds for it, its live
//!   revision, and its conflicts (a pending deploy's, and the draft's).
//! - `theme history --theme <id> [--limit <n>]`: the timeline, newest first.
//! - `theme export --theme <id> (--patch <file> | --into <dir>)`: the live tree's changes
//!   against its base, as a git-style patch, or written into a theme folder that must be at
//!   that base.
//! - `theme base-hash <dir>`: a folder's tree hash, to compare with an export's base.
//!
//! None of them edits or reverts a theme: changes go through the validated service, which the
//! admin and MCP reach. Like `create-token`, they open the store directly.

mod text;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{ArgGroup, Args, Subcommand};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_serve::themes::stored::{
    At, LocalThemes, RevisionQuery, StoredThemes, ThemeExport, folder_hash, scan_folders,
};

use crate::config::StoreArgs;
use crate::store_select::select_store;

/// `theme`: read stored themes and export their changes.
#[derive(Debug, Args)]
pub struct ThemeArgs {
    #[command(subcommand)]
    pub command: ThemeCommand,
}

/// The `theme` subcommands. None edits or reverts a theme: use the admin or MCP for that.
#[derive(Debug, Subcommand)]
pub enum ThemeCommand {
    /// Show each stored theme's kind, whether it is customized, its base status, its live
    /// revision and its conflicts.
    Status(StatusArgs),
    /// Show a theme's revisions, newest first.
    History(HistoryArgs),
    /// Export a theme's live changes against its base: as a git-style patch, or written into
    /// a theme folder that is at that base.
    Export(ExportArgs),
    /// Print a theme folder's tree hash, to compare with an export's base.
    BaseHash(BaseHashArgs),
}

/// Where the stored themes live: the store, and the blob dir holding their bytes.
#[derive(Debug, Args)]
pub struct ThemeStoreArgs {
    /// Which store backs the content (and where it is).
    #[command(flatten)]
    pub store: StoreArgs,

    /// Directory holding blobs (the same as `serve --blob-dir`): theme files' bytes live
    /// there.
    #[arg(long, env = "FERROPRESS_BLOB_DIR", default_value = "./data/blobs")]
    pub blob_dir: PathBuf,
}

/// Arguments for `theme status`.
#[derive(Debug, Args)]
pub struct StatusArgs {
    #[command(flatten)]
    pub stored: ThemeStoreArgs,

    /// Show only this theme (by id).
    #[arg(long)]
    pub theme: Option<String>,

    /// The themes dir (the same as `serve --themes-dir`): status says what it holds for each
    /// theme.
    #[arg(long, env = "FERROPRESS_THEMES_DIR", default_value = "./themes")]
    pub themes_dir: PathBuf,
}

/// Arguments for `theme history`.
#[derive(Debug, Args)]
pub struct HistoryArgs {
    #[command(flatten)]
    pub stored: ThemeStoreArgs,

    /// The theme (by id).
    #[arg(long)]
    pub theme: String,

    /// Show at most this many revisions.
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: u32,
}

/// Arguments for `theme export`.
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("target").required(true).args(["patch", "into"])))]
pub struct ExportArgs {
    #[command(flatten)]
    pub stored: ThemeStoreArgs,

    /// The theme (by id).
    #[arg(long)]
    pub theme: String,

    /// Write the patch to this file (`-` for standard output). Apply it from the repo root
    /// with `git apply --directory=themes/<id> <file>`.
    #[arg(long)]
    pub patch: Option<PathBuf>,

    /// Write the changed files into this theme folder, and remove the deleted ones. Refused,
    /// writing nothing, unless the folder's tree hash is the export's base.
    #[arg(long)]
    pub into: Option<PathBuf>,
}

/// Arguments for `theme base-hash`.
#[derive(Debug, Args)]
pub struct BaseHashArgs {
    /// The theme folder.
    pub dir: PathBuf,
}

/// Run a `theme` subcommand.
pub async fn run(args: ThemeArgs) -> Result<()> {
    match args.command {
        ThemeCommand::Status(args) => {
            let themes = open(&args.stored).await?;
            let local = LocalThemes::from_scan(&scan_folders(&args.themes_dir));
            print!("{}", status(&themes, &local, args.theme.as_deref()).await?);
        }
        ThemeCommand::History(args) => {
            let themes = open(&args.stored).await?;
            print!("{}", history(&themes, &args.theme, args.limit).await?);
        }
        ThemeCommand::Export(args) => {
            let themes = open(&args.stored).await?;
            let export = themes
                .export(&args.theme, At::Live)
                .await
                .with_context(|| format!("exporting theme {}", args.theme))?;
            match (&args.patch, &args.into) {
                (Some(file), None) => {
                    let summary = write_patch(&export, file)?;
                    eprint!("{summary}");
                }
                (None, Some(dir)) => print!("{}", export_into(&export, dir)?),
                _ => unreachable!("clap requires exactly one of --patch and --into"),
            }
        }
        ThemeCommand::BaseHash(args) => println!("{}", folder_hash(&args.dir)?),
    }
    Ok(())
}

/// The stored-theme service over the configured store and blob dir.
async fn open(args: &ThemeStoreArgs) -> Result<StoredThemes> {
    let store = select_store(&args.store).await?.store;
    let blobs = Arc::new(LocalFsBlobStore::new(args.blob_dir.clone()));
    Ok(StoredThemes::new(store, blobs))
}

/// `theme status`: every stored theme (or `only`), and every folder of the themes dir that
/// has no stored lineage yet.
pub(crate) async fn status(
    themes: &StoredThemes,
    local: &LocalThemes,
    only: Option<&str>,
) -> Result<String> {
    let scan = themes.states().await.context("reading the theme states")?;
    let mut states = scan.states;
    states.sort_by(|a, b| a.theme_id.cmp(&b.theme_id));
    if let Some(id) = only {
        states.retain(|s| s.theme_id == id);
        if states.is_empty() && local.theme_ids().any(|t| t == id) {
            return Ok(text::unrecorded_one(id));
        }
        if states.is_empty() {
            anyhow::bail!(
                "theme {id} has no stored revisions (a file theme gets them when the server \
                 first boots with its folder)"
            );
        }
    }
    let mut out = String::new();
    for state in &states {
        let id = &state.theme_id;
        let report = text::StatusReport {
            status: themes
                .status(id, local)
                .await
                .with_context(|| format!("reading the status of {id}"))?,
            pending: themes
                .pending_rebase(id)
                .await
                .with_context(|| format!("reading the pending rebase of {id}"))?,
            draft: themes
                .draft(id)
                .await
                .with_context(|| format!("reading the draft of {id}"))?,
            state,
        };
        out.push_str(&text::status(&report)?);
    }
    if only.is_none() {
        let stored: Vec<&str> = states.iter().map(|s| s.theme_id.as_str()).collect();
        out.push_str(&text::unrecorded(local, &stored));
        for id in &scan.unreadable {
            out.push_str(&text::unreadable(id));
        }
        if out.is_empty() {
            out.push_str("no stored themes\n");
        }
    }
    Ok(out)
}

/// `theme history`: the newest `limit` revisions of `theme_id`.
pub(crate) async fn history(themes: &StoredThemes, theme_id: &str, limit: u32) -> Result<String> {
    let state = themes
        .state(theme_id)
        .await
        .with_context(|| format!("reading theme {theme_id}"))?
        .ok_or_else(|| anyhow::anyhow!("theme {theme_id} has no stored revisions"))?;
    let query = RevisionQuery {
        limit: usize::try_from(limit).expect("a u32 fits in usize"),
        ..RevisionQuery::default()
    };
    let revisions = themes
        .list_revisions(theme_id, query)
        .await
        .with_context(|| format!("reading the revisions of {theme_id}"))?;
    Ok(text::history(&state, &revisions))
}

/// `theme export --patch`: write the patch to `file` (or standard output for `-`), and
/// return the summary for standard error.
pub(crate) fn write_patch(export: &ThemeExport, file: &Path) -> Result<String> {
    if file == Path::new("-") {
        print!("{}", export.patch);
    } else {
        std::fs::write(file, &export.patch)
            .with_context(|| format!("writing {}", file.display()))?;
    }
    Ok(text::patch_summary(export, file))
}

/// `theme export --into`: write the export into `dir`, and say what changed.
pub(crate) fn export_into(export: &ThemeExport, dir: &Path) -> Result<String> {
    let done = export.write_into(dir)?;
    Ok(text::into_summary(export, dir, &done))
}
