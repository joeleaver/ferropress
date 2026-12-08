//! Export changes to git (`#themes/<id>/export`): the live revision's changes
//! against its files, as a patch to download, the files in it, and how to
//! apply it in a repo (or write it with the CLI, or fetch it over MCP); and
//! (P3) a zip of the changed files, or of the whole theme for another site to
//! import. A store-owned theme (imported, or forked) has no files, so its
//! export is all of it, for a new folder in the repo; the screen says so.
//!
//! Design: `docs/design/mockups/theme-editing/export.html`. The download is of
//! the live revision by number, so a revision published while the page is open
//! never changes what the link gives.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::Load;
use super::diff_view::size_text;
use super::files::count_files;
use super::route::ThemeRoute;
use super::shared::{Ctx, change_letter, delta, error_box, skeleton_rows, theme_masthead};
use super::timeline::short_hash;
use crate::api::themes::{self as api, At, FileDiff, ThemeError, ZipScope};

/// Lines of the patch shown under "Show the patch's first lines".
const PREVIEW_LINES: usize = 12;

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ExportState {
    theme: Signal<String>,
    load: Signal<Load>,
    error: Signal<String>,
    /// The live revision exported.
    live: Signal<u64>,
    files: Signal<Vec<FileDiff>>,
    /// The patch itself, once read.
    patch: Signal<Option<String>>,
    ctx: Ctx,
}

impl ExportState {
    pub(super) fn new(ctx: Ctx) -> Self {
        ExportState {
            theme: Signal::new(String::new()),
            load: Signal::new(Load::Loading),
            error: Signal::new(String::new()),
            live: Signal::new(0),
            files: Signal::new(Vec::new()),
            patch: Signal::new(None),
            ctx,
        }
    }

    pub(super) fn open(self, id: String) {
        self.theme.set(id);
        self.reload();
    }

    fn reload(self) {
        self.load.set(Load::Loading);
        self.patch.set(None);
        let id = self.theme.get();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = self.read(&id, generation).await;
            if !self.ctx.current(generation) {
                return;
            }
            if let Err(e) = result
                && let Some(message) = self.ctx.failed(&e)
            {
                self.error.set(message);
                self.load.set(Load::Error);
            }
        });
    }

    async fn read(self, id: &str, generation: u64) -> Result<(), ThemeError> {
        let summary = self.ctx.fetch_summary(id).await?;
        // A theme with no revision yet has nothing live to export.
        let Some(live) = summary.live_revision else {
            self.live.set(0);
            self.files.set(Vec::new());
            self.load.set(Load::Ready);
            return Ok(());
        };
        let files = api::diff(id, At::Base, At::Live).await?.files;
        if !self.ctx.current(generation) {
            return Ok(());
        }
        let any = !files.is_empty();
        self.live.set(live);
        self.files.set(files);
        self.load.set(Load::Ready);
        if any {
            let patch = api::export_patch(id, At::Revision(live)).await?;
            if self.ctx.current(generation) {
                self.patch.set(Some(patch));
            }
        }
        Ok(())
    }
}

/// The patch's first lines, for the preview.
fn preview(patch: &str) -> String {
    patch
        .lines()
        .take(PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The note under the download button: the patch's size, and how many of its
/// files are images or fonts (carried as git binary patches, which `git apply`
/// writes like the rest).
fn size_note(patch: Option<&str>, binaries: usize) -> String {
    let size = patch.map_or_else(
        || "Reading the patch\u{2026}".to_owned(),
        |p| size_text(p.len() as u64),
    );
    match binaries {
        0 => size,
        1 => format!("{size} \u{00B7} includes 1 binary file, which git apply writes too."),
        n => format!("{size} \u{00B7} includes {n} binary files, which git apply writes too."),
    }
}

/// The screen.
#[component]
pub(super) fn export_view(state: ExportState) -> NodeHandle {
    let ExportState {
        load,
        error,
        files,
        ctx,
        ..
    } = state;
    let id = ctx.theme_id();
    rsx! {
        div {
            {theme_masthead(__scope, ctx, "Export", vec![
                ThemeRoute::Edit(id.clone()),
                ThemeRoute::History(id.clone()),
                ThemeRoute::Modified(id),
            ])}
            main { class: "wrap",
                div { class: "galley__head",
                    div {
                        h1 { class: "galley__title",
                            {move || if store_owned(ctx) { "Export to git" } else { "Export changes to git" }}
                        }
                        p { class: "galley__sub", {move || export_sub(state)} }
                    }
                }
                match load.get() {
                    Load::Loading => div {
                        {skeleton_rows(__scope, "fitem", "Reading the changes")}
                    },
                    Load::Error => div {
                        {error_box(__scope, "The export didn\u{2019}t load.", error, Callback::new(move || state.reload()))}
                    },
                    Load::Ready => div {
                        if files.with(Vec::is_empty) {
                            {nothing_to_export(__scope, state)}
                        } else {
                            {export_body(__scope, state)}
                        }
                    },
                }
            }
        }
    }
}

/// Whether the routed theme is store-owned: no folder, so its base is empty.
fn store_owned(ctx: Ctx) -> bool {
    ctx.summary
        .with(|s| s.as_ref().is_some_and(|s| s.kind == "store"))
}

/// What is exported, against what.
fn export_sub(state: ExportState) -> String {
    let ExportState { live, ctx, .. } = state;
    ctx.summary.with(|s| {
        let Some(s) = s.as_ref() else {
            return String::new();
        };
        let tree = s.base.as_ref().map(|b| short_hash(&b.hash));
        sub_text(&s.name, live.get(), tree.as_deref(), s.kind == "store")
    })
}

/// The line under the title: a file theme's export is against its files
/// (tree `tree`), a store-owned theme's is everything it holds.
fn sub_text(name: &str, live: u64, tree: Option<&str>, store: bool) -> String {
    if store {
        return format!(
            "Live revision {live}. {name} has no files on disk, so this is all of it: add it to your repo as a new theme folder, or take it to another site."
        );
    }
    let tree = tree.map(|t| format!(" (tree {t})")).unwrap_or_default();
    format!(
        "Live revision {live} against its files{tree}. Commit the result to your repo and deploy; once the files match, {name} stops being customized."
    )
}

/// The download, the files in the patch, and how to apply it.
#[component]
fn export_body(state: ExportState) -> NodeHandle {
    let ExportState {
        files,
        patch,
        live,
        ctx,
        ..
    } = state;
    let id = ctx.theme_id();
    let n = live.get();
    let href = api::export_path(&id, At::Revision(n));
    let filename = api::export_filename(&id, At::Revision(n), Some(n));
    let count = count_files(files.with(Vec::len));
    let binaries = files.with(|f| {
        f.iter()
            .filter(|f| f.patch.is_none() && f.status != "deleted")
            .count()
    });
    let folder = format!("themes/{id}");
    let download_label = format!("Download {filename}");
    let apply_cmd = format!("git apply --directory={folder} {filename}");
    let base_cmd = format!("ferropress-server theme base-hash {folder}   ");
    let into_cmd = format!("ferropress-server theme export --theme {id} --into ./{folder}");
    let mcp_cmd = format!("export_theme_changes {{ \"theme\": \"{id}\" }}");
    let mcp_zip_cmd = format!(
        "export_theme_changes {{ \"theme\": \"{id}\", \"format\": \"zip\", \"scope\": \"theme\" }}"
    );
    let deleted = files.with(|f| f.iter().filter(|f| f.status == "deleted").count());
    let zipped = files.with(Vec::len) - deleted;
    let intro = format!(
        "A git-style diff of the {count} changed, with paths inside the theme folder. Apply it from your repo\u{2019}s root."
    );
    let rows: Vec<NodeHandle> = files
        .get()
        .into_iter()
        .map(|f| {
            rsx! {
                div { class: "fileline",
                    {change_letter(__scope, f.status.clone())}
                    {f.path.clone()}
                    {delta(__scope, f.patch.clone(), f.binary.clone())}
                }
            }
        })
        .collect();
    let store = store_owned(ctx);
    let base_line = ctx.summary.with(|s| {
        s.as_ref()
            .and_then(|s| s.base.as_ref())
            .map(|b| short_hash(&b.hash))
            .unwrap_or_default()
    });
    rsx! {
        div {
            div { class: "two",
                section { class: "panel",
                    h2 { class: "panel__title", "A patch" }
                    p { class: "small", {intro} }
                    a { class: "btn btn--primary", href: href, download: filename, {download_label} }
                    p { class: "small muted", style: "margin:.5rem 0 0",
                        {move || patch.with(|p| size_note(p.as_deref(), binaries))}
                    }
                }
                {zip_panel(__scope, id.clone(), n, zipped, deleted)}
            }
            section { class: "panel",
                h2 { class: "panel__title", "In the patch" }
                div { style: "display:grid;gap:.2rem", {rows} }
                if patch.with(Option::is_some) {
                    details { style: "margin-top:.8rem",
                        summary { class: "small", "Show the patch\u{2019}s first lines" }
                        div { class: "cmd", {move || patch.with(|p| p.as_deref().map(preview).unwrap_or_default())} }
                    }
                }
            }
            section { class: "panel",
                h2 { class: "panel__title", "Apply it in your repo" }
                if store {
                    p { class: "small", {format!("The patch only adds files, so {folder} must not exist yet.")} }
                } else {
                    p { class: "small", "Check that your folder is still the files this patch was made against. " code { "git apply" } " checks each change\u{2019}s surrounding lines, not the whole folder." }
                }
                if !store {
                    div { class: "cmd", {base_cmd.clone()} span { class: "c", {format!("# should print {base_line}")} } }
                }
                div { class: "cmd", {apply_cmd} }
                p { class: "small", {cli_note(store)} }
                div { class: "cmd", {into_cmd} }
                p { class: "small", "An agent over MCP gets the same files and patch, or either zip:" }
                div { class: "cmd", {mcp_cmd} }
                div { class: "cmd", {mcp_zip_cmd} }
            }
        }
    }
}

/// What `theme export --into` checks before writing, said for the theme's kind.
fn cli_note(store: bool) -> &'static str {
    if store {
        "Or let the CLI write the files. It refuses if the folder already holds files, so it never writes over another theme:"
    } else {
        "Or let the CLI write the files and remove deleted ones. It refuses if the folder isn\u{2019}t the export\u{2019}s base, so it never writes old versions over newer files:"
    }
}

/// The two zips of live revision `n`: its `zipped` changed files (and `deleted`
/// ones listed in the archive's comment), and the whole theme.
#[component]
fn zip_panel(id: String, n: u64, zipped: usize, deleted: usize) -> NodeHandle {
    let at = At::Revision(n);
    let changes_href = api::export_zip_path(&id, at, ZipScope::Changes);
    let changes_name = api::export_zip_filename(&id, at, Some(n), ZipScope::Changes);
    let theme_href = api::export_zip_path(&id, at, ZipScope::Theme);
    let theme_name = api::export_zip_filename(&id, at, Some(n), ZipScope::Theme);
    let changes_label = format!("Download {changes_name}");
    let theme_label = format!("Download {theme_name}");
    let changes_note = zip_changes_note(&id, zipped, deleted);
    rsx! {
        section { class: "panel",
            h2 { class: "panel__title", "A zip" }
            div { class: "zipchoice",
                div { class: "zipchoice__row",
                    a { class: "btn btn--ghost", href: changes_href, download: changes_name, {changes_label} }
                    p { class: "small", {changes_note} }
                }
                div { class: "zipchoice__row",
                    a { class: "btn btn--ghost", href: theme_href, download: theme_name, {theme_label} }
                    p { class: "small", "The whole theme as it is live, every file. Another Ferropress site imports it from its theme list." }
                }
            }
        }
    }
}

/// What the changes zip holds.
fn zip_changes_note(id: &str, zipped: usize, deleted: usize) -> String {
    let files = match zipped {
        1 => "The 1 changed file as it is live".to_owned(),
        n => format!("The {n} changed files as they are live"),
    };
    let gone = match deleted {
        0 => String::new(),
        1 => " The deleted one is listed in the archive\u{2019}s comment.".to_owned(),
        n => format!(" The {n} deleted ones are listed in the archive\u{2019}s comment."),
    };
    format!("{files}, in a {id}/ folder.{gone}")
}

/// Live is exactly its files.
#[component]
fn nothing_to_export(state: ExportState) -> NodeHandle {
    let ExportState { live, ctx, .. } = state;
    let name = ctx.theme_name();
    let id = ctx.theme_id();
    let n = live.get();
    // A theme with a live revision can still be taken whole to another site.
    let whole = (n > 0).then(|| {
        let at = At::Revision(n);
        let href = api::export_zip_path(&id, at, ZipScope::Theme);
        let filename = api::export_zip_filename(&id, at, Some(n), ZipScope::Theme);
        let label = format!("download all of it as {filename}");
        rsx! {
            p { class: "small", style: "margin-top:.75rem",
                "To take the theme to another site, "
                a { href: href, download: filename, {label} }
                "."
            }
        }
    });
    rsx! {
        div { class: "empty",
            h3 { "Nothing to export" }
            p { {format!("{name}\u{2019}s live revision is exactly its files, so git already has everything. Exporting is never required: a theme can stay customized, it just risks conflicts when a deploy changes the same files.")} }
            button { class: "btn btn--ghost", r#type: "button",
                onclick: move || ctx.go(ThemeRoute::History(id.clone())),
                "See the history"
            }
            {whole}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_owned_theme_is_exported_whole_not_against_files() {
        let store = sub_text("Harbor", 1, None, true);
        assert!(store.contains("no files on disk"), "{store}");
        assert!(!store.contains("against its files"), "{store}");
        assert_eq!(
            sub_text("Minimal", 3, Some("ab12cd3"), false),
            "Live revision 3 against its files (tree ab12cd3). Commit the result to your repo and deploy; once the files match, Minimal stops being customized."
        );
        assert!(cli_note(true).contains("already holds files"));
        assert!(cli_note(false).contains("export\u{2019}s base"));
    }

    #[test]
    fn the_preview_is_the_patch_s_first_lines() {
        let patch: String = (1..=20).map(|n| format!("line {n}\n")).collect();
        let shown = preview(&patch);
        assert_eq!(shown.lines().count(), PREVIEW_LINES);
        assert!(shown.starts_with("line 1\n"));
        assert!(shown.ends_with("line 12"));
    }

    #[test]
    fn the_changes_zip_note_counts_its_files_and_the_deleted_ones() {
        assert_eq!(
            zip_changes_note("bb", 4, 1),
            "The 4 changed files as they are live, in a bb/ folder. The deleted one is listed in the archive\u{2019}s comment."
        );
        assert_eq!(
            zip_changes_note("bb", 1, 0),
            "The 1 changed file as it is live, in a bb/ folder."
        );
    }

    #[test]
    fn the_size_note_says_how_many_files_are_binary_patches() {
        assert_eq!(size_note(Some(&"x".repeat(4200)), 0), "4.1 KB");
        assert_eq!(
            size_note(None, 1),
            "Reading the patch\u{2026} \u{00B7} includes 1 binary file, which git apply writes too."
        );
        assert_eq!(
            size_note(Some("x"), 2),
            "1 B \u{00B7} includes 2 binary files, which git apply writes too."
        );
    }
}
