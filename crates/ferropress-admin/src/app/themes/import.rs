//! Import a theme from a zip, on the theme list (`POST /admin/api/themes/import`,
//! surface section 7.1, P3): the button opens the browser's file picker, and a slip
//! under the heading follows the upload: importing, imported (what was taken and what
//! was left out), or refused with each problem at its path. The server stores nothing
//! unless the whole import passes.
//!
//! Design: `docs/design/mockups/theme-editing/themes.html` (states Importing, Imported
//! and Import refused).

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::media_upload::{file_bytes, human_size, open_file_picker};
use super::route::ThemeRoute;
use super::shared::{Ctx, plate};
use super::timeline::problem_where;
use crate::api::themes::{self as api, ImportedTheme, Issue, MAX_IMPORT_ARCHIVE_BYTES};

/// Where an import is.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Import {
    /// No import on screen.
    #[default]
    Idle,
    /// The archive is uploading, or the server is checking it.
    Importing { file: String, size: u64 },
    /// The theme exists now.
    Imported {
        file: String,
        size: u64,
        theme: Box<ImportedTheme>,
    },
    /// Nothing was stored: why, and each problem the server named.
    Refused {
        file: String,
        size: u64,
        message: String,
        problems: Vec<Issue>,
    },
}

/// The import's state. A signal, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ImportState {
    import: Signal<Import>,
    ctx: Ctx,
}

impl ImportState {
    pub(super) fn new(ctx: Ctx) -> Self {
        ImportState {
            import: Signal::new(Import::Idle),
            ctx,
        }
    }

    /// Clear the slip (the list was opened afresh).
    pub(super) fn reset(self) {
        if !matches!(self.import.get(), Import::Importing { .. }) {
            self.import.set(Import::Idle);
        }
    }

    fn busy(self) -> bool {
        matches!(self.import.get(), Import::Importing { .. })
    }

    /// Open the file picker; upload the zip picked. Call from a click handler (the
    /// browser opens a picker only within a user gesture). `on_imported` runs once the
    /// theme exists, to read the list again.
    pub(super) fn pick(self, on_imported: Callback) {
        if self.busy() {
            return;
        }
        open_file_picker(".zip,application/zip", false, move |files| {
            if let Some(file) = files.into_iter().next() {
                self.upload(file, on_imported);
            }
        });
    }

    fn upload(self, file: web_sys::File, on_imported: Callback) {
        let name = file.name();
        let size = file.size() as u64;
        if size > MAX_IMPORT_ARCHIVE_BYTES {
            self.import.set(Import::Refused {
                file: name,
                size,
                message: too_large(size),
                problems: Vec::new(),
            });
            return;
        }
        self.import.set(Import::Importing {
            file: name.clone(),
            size,
        });
        let ctx = self.ctx;
        spawn_local(async move {
            let bytes = match file_bytes(&file).await {
                Ok(bytes) => bytes,
                Err(message) => {
                    self.import.set(Import::Refused {
                        file: name,
                        size,
                        message,
                        problems: Vec::new(),
                    });
                    return;
                }
            };
            match api::import_theme(&bytes, "").await {
                Ok(theme) => {
                    self.import.set(Import::Imported {
                        file: name,
                        size,
                        theme: Box::new(theme),
                    });
                    on_imported.invoke();
                }
                Err(e) => match ctx.failed(&e) {
                    Some(message) => self.import.set(Import::Refused {
                        file: name,
                        size,
                        message,
                        problems: e.problems.clone(),
                    }),
                    None => self.import.set(Import::Idle),
                },
            }
        });
    }
}

/// The refusal of an archive past the import route's limit, before uploading it.
fn too_large(size: u64) -> String {
    format!(
        "The archive is {}; an import takes at most {}, which holds the largest theme a site accepts.",
        human_size(size),
        human_size(MAX_IMPORT_ARCHIVE_BYTES)
    )
}

/// The "Taken" line: what the theme holds, counted from revision 1's added paths.
fn taken_line(added: &[String], folder: Option<&str>) -> String {
    let templates = added.iter().filter(|p| p.ends_with(".html")).count();
    let assets = added.iter().filter(|p| p.starts_with("assets/")).count();
    let count = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    let mut line = format!(
        "theme.toml, {}, {}",
        count(templates, "template", "templates"),
        count(assets, "asset", "assets")
    );
    if let Some(folder) = folder {
        line.push_str(&format!(", from the folder {folder}/"));
    }
    line
}

/// The "Left out" line, or `None` when the archive held nothing else.
fn left_out_line(ignored: &[String]) -> Option<String> {
    (!ignored.is_empty()).then(|| {
        format!(
            "{}: only theme.toml, templates and assets/ belong to a theme",
            ignored.join(", ")
        )
    })
}

/// The import button, for the list's heading.
#[component]
pub(super) fn import_button(state: ImportState, on_imported: Callback) -> NodeHandle {
    let import = state.import;
    rsx! {
        div { class: "galley__actions",
            button { class: "btn btn--ghost", r#type: "button",
                disabled: {move || matches!(import.get(), Import::Importing { .. })},
                onclick: move || state.pick(on_imported.clone()),
                "Import a theme from a zip"
            }
        }
    }
}

/// The slip under the heading, while an import is on screen.
#[component]
pub(super) fn import_slip(state: ImportState) -> NodeHandle {
    let ImportState { import, ctx } = state;
    rsx! {
        div {
            match import.get() {
                Import::Idle => "",
                Import::Importing { file, size } => section { class: "slip", aria-busy: "true",
                    {slip_file(__scope, file, size)}
                    p { class: "slip__status", role: "status",
                        span { class: "spinner", aria-hidden: "true" }
                        " Checking the archive, then running the full validation gate on this site\u{2019}s pages. Nothing is stored until it all passes."
                    }
                },
                Import::Imported { file, size, theme } => section { class: "slip slip--ok",
                    {slip_file(__scope, file, size)}
                    {imported_body(__scope, ctx, *theme)}
                },
                Import::Refused { file, size, message, problems } => section { class: "slip slip--refused",
                    {slip_file(__scope, file, size)}
                    div { class: "slip__body", role: "alert",
                        strong { {refused_title(problems.len())} }
                        p { {refused_summary(&message, problems.len())} }
                    }
                    if !problems.is_empty() {
                        div { class: "problems",
                            for issue in problems.clone() {
                                {problem_line(__scope, issue)}
                            }
                        }
                    }
                },
            }
        }
    }
}

/// The refused slip's heading.
fn refused_title(problems: usize) -> String {
    match problems {
        0 => "The theme wasn\u{2019}t imported".to_owned(),
        1 => "The theme wasn\u{2019}t imported: 1 problem".to_owned(),
        n => format!("The theme wasn\u{2019}t imported: {n} problems"),
    }
}

/// The refused slip's sentence under its heading. When the server named
/// problems, they are listed below and the message only repeats them, so the
/// sentence says what to do instead.
fn refused_summary(message: &str, problems: usize) -> String {
    if problems > 0 {
        return "Nothing was stored. Fix the archive and import it again.".to_owned();
    }
    let message = message.trim_end();
    let stop = if message.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    format!("{message}{stop} Nothing was stored.")
}

/// The archive's name and size, at the top of the slip.
#[component]
fn slip_file(file: String, size: u64) -> NodeHandle {
    rsx! {
        div { class: "slip__file",
            span { class: "slip__name", {file} }
            span { class: "muted", {human_size(size)} }
        }
    }
}

/// What the import made, and where to go next.
#[component]
fn imported_body(ctx: Ctx, theme: ImportedTheme) -> NodeHandle {
    let name = if theme.name.is_empty() {
        theme.id.clone()
    } else {
        theme.name.clone()
    };
    let taken = taken_line(&theme.revision.changes.added, theme.folder.as_deref());
    let left_out = left_out_line(&theme.ignored);
    let warnings: Vec<String> = theme.warnings.iter().map(warning_text).collect();
    let id = theme.id.clone();
    let title = format!("Imported {name} as a new theme");
    let open_label = format!("Open {name} in the editor");
    let serving =
        format!("The site keeps its current theme until you choose {name} under Appearance.");
    rsx! {
        div { class: "slip__body", role: "status",
            strong { {title} }
            p { "It lives in the site\u{2019}s store, at " {plate(__scope, theme.revision.number, "plate plate--sm")} ". " {serving} }
            dl { class: "slip__ledger",
                dt { "Taken" }
                dd { {taken} }
                if let Some(left_out) = left_out.clone() {
                    dt { "Left out" }
                    dd { {left_out} }
                }
                if !warnings.is_empty() {
                    dt { "Warnings" }
                    dd { {warnings.join("; ")} }
                }
            }
            div { class: "slip__acts",
                button { class: "btn btn--primary btn--sm", r#type: "button",
                    onclick: move || ctx.go(ThemeRoute::Edit(id.clone())),
                    {open_label}
                }
                button { class: "btn btn--quiet btn--sm", r#type: "button",
                    onclick: move || ctx.open_appearance(),
                    "Choose it under Appearance"
                }
            }
        }
    }
}

/// A gate warning as one line: where, then what.
fn warning_text(issue: &Issue) -> String {
    let where_ = problem_where(issue);
    if where_.is_empty() {
        issue.message.clone()
    } else {
        format!("{where_}: {}", issue.message)
    }
}

/// One problem the server named.
#[component]
fn problem_line(issue: Issue) -> NodeHandle {
    let error = issue.is_error();
    let where_ = problem_where(&issue);
    rsx! {
        div { class: if error { "problem" } else { "problem problem--warn" },
            i { class: if error { "sev" } else { "sev sev--warn" }, aria-label: if error { "Error" } else { "Warning" } }
            span { class: "problem__where", {where_} }
            span { {issue.message.clone()} }
            span { class: "problem__check", {issue.check.clone()} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn the_taken_line_counts_templates_and_assets() {
        let added = paths(&[
            "404.html",
            "assets/css/site.css",
            "assets/img/logo.png",
            "base.html",
            "theme.toml",
        ]);
        assert_eq!(
            taken_line(&added, Some("harbor-main")),
            "theme.toml, 2 templates, 2 assets, from the folder harbor-main/"
        );
        assert_eq!(
            taken_line(&paths(&["base.html", "theme.toml"]), None),
            "theme.toml, 1 template, 0 assets"
        );
    }

    #[test]
    fn the_left_out_line_names_each_path_or_is_absent() {
        assert_eq!(left_out_line(&[]), None);
        assert_eq!(
            left_out_line(&paths(&["README.md", ".github/ci.yml"])).unwrap(),
            "README.md, .github/ci.yml: only theme.toml, templates and assets/ belong to a theme"
        );
    }

    #[test]
    fn the_refused_sentence_never_repeats_listed_problems() {
        assert_eq!(
            refused_summary("the archive path \"../x\" climbs out", 1),
            "Nothing was stored. Fix the archive and import it again."
        );
        assert_eq!(
            refused_summary("The server answered 413", 0),
            "The server answered 413. Nothing was stored."
        );
        assert_eq!(
            refused_summary("The archive is too large.", 0),
            "The archive is too large. Nothing was stored."
        );
    }

    #[test]
    fn an_archive_past_the_limit_is_refused_by_size() {
        assert!(too_large(MAX_IMPORT_ARCHIVE_BYTES + 1).contains("at most 144.4 MB"));
    }
}
