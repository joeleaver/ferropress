//! A theme's files as the screens show them: grouped into the tree (root files,
//! then one group per folder), each marked with its status letter against the
//! theme's files, and highlighted with the grammar its extension names. Pure, so
//! tested here.

use crate::api::themes::FileEntry;

/// The bundled grammar that highlights the theme file at `path`, by its extension
/// (case-insensitive), or `None` for a file with none (shown as plain text).
///
/// Templates are MiniJinja: `.html` and `.htm` files get the Jinja grammar, whose
/// text between tags is highlighted as HTML (rinch-ce's combined injection), so
/// an HTML file with no tags looks exactly as under the HTML grammar. Source maps
/// are JSON. SVG images are XML, and editable as text like any other asset.
pub(crate) fn language_for(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (_, ext) = name.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" | "jinja" | "jinja2" | "j2" => Some("jinja"),
        "css" => Some("css"),
        "js" | "mjs" => Some("javascript"),
        "json" | "map" => Some("json"),
        "toml" => Some("toml"),
        "svg" | "xml" => Some("xml"),
        _ => None,
    }
}

/// One group of the tree: the root's files (`dir` empty), or one folder's
/// (`dir` is its path with a trailing `/`, as the tree labels it).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TreeGroup {
    pub(crate) dir: String,
    pub(crate) files: Vec<FileEntry>,
}

/// The file's name inside its group.
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// Group `files` for the tree: the root's files first, in the order the server
/// lists them, then each folder (by its full path, so `partials/` and
/// `assets/css/` are separate groups) in path order.
pub(crate) fn tree_groups(files: &[FileEntry]) -> Vec<TreeGroup> {
    let mut root = Vec::new();
    let mut dirs: Vec<TreeGroup> = Vec::new();
    for file in files {
        match file.path.rsplit_once('/') {
            None => root.push(file.clone()),
            Some((dir, _)) => {
                let dir = format!("{dir}/");
                match dirs.iter_mut().find(|g| g.dir == dir) {
                    Some(group) => group.files.push(file.clone()),
                    None => dirs.push(TreeGroup {
                        dir,
                        files: vec![file.clone()],
                    }),
                }
            }
        }
    }
    dirs.sort_by(|a, b| a.dir.cmp(&b.dir));
    for group in &mut dirs {
        group.files.sort_by(|a, b| a.path.cmp(&b.path));
    }
    let mut groups = Vec::with_capacity(dirs.len() + 1);
    if !root.is_empty() {
        groups.push(TreeGroup {
            dir: String::new(),
            files: root,
        });
    }
    groups.extend(dirs);
    groups
}

/// A file's mark against the theme's files: its letter, its `fs--*` modifier and
/// what it means (the tooltip). `None` for an unchanged file, which carries none.
pub(crate) fn status_mark(status: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match status {
        "modified" => Some(("M", "fs fs--m", "Modified against the files")),
        "added" => Some(("A", "fs fs--a", "Added against the files")),
        "deleted" => Some(("D", "fs fs--d", "Deleted against the files")),
        "conflict" => Some(("C", "fs fs--c", "Conflicts with the new files")),
        _ => None,
    }
}

/// The letter and modifier a diff or revision lists a path with: `added`,
/// `deleted`, or anything else as modified.
pub(crate) fn change_mark(status: &str) -> (&'static str, &'static str) {
    match status {
        "added" => ("A", "fs fs--a"),
        "deleted" => ("D", "fs fs--d"),
        _ => ("M", "fs fs--m"),
    }
}

/// "1 file" / "3 files".
pub(crate) fn count_files(n: usize) -> String {
    if n == 1 {
        "1 file".to_owned()
    } else {
        format!("{n} files")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rinch_code_editor_model::languages;

    fn entry(path: &str) -> FileEntry {
        FileEntry {
            path: path.to_owned(),
            status: "unchanged".to_owned(),
            ..FileEntry::default()
        }
    }

    #[test]
    fn root_files_come_first_then_each_folder_in_path_order() {
        let files = [
            "theme.toml",
            "partials/post-card.html",
            "base.html",
            "assets/css/site.css",
            "partials/header.html",
            "assets/css/print.css",
        ]
        .map(entry);
        let groups = tree_groups(&files);
        let shape: Vec<(String, Vec<&str>)> = groups
            .iter()
            .map(|g| {
                (
                    g.dir.clone(),
                    g.files.iter().map(|f| f.path.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                (String::new(), vec!["theme.toml", "base.html"]),
                (
                    "assets/css/".to_owned(),
                    vec!["assets/css/print.css", "assets/css/site.css"]
                ),
                (
                    "partials/".to_owned(),
                    vec!["partials/header.html", "partials/post-card.html"]
                ),
            ]
        );
        assert_eq!(file_name("assets/css/site.css"), "site.css");
        assert_eq!(file_name("base.html"), "base.html");
    }

    #[test]
    fn a_theme_with_only_folders_has_no_root_group() {
        let groups = tree_groups(&[entry("a/x.html")]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].dir, "a/");
        assert!(tree_groups(&[]).is_empty());
    }

    #[test]
    fn statuses_mark_their_letter() {
        assert_eq!(status_mark("unchanged"), None);
        assert_eq!(status_mark("modified").map(|m| m.0), Some("M"));
        assert_eq!(status_mark("added").map(|m| m.1), Some("fs fs--a"));
        assert_eq!(status_mark("deleted").map(|m| m.0), Some("D"));
        assert_eq!(status_mark("conflict").map(|m| m.0), Some("C"));
        assert_eq!(change_mark("added").0, "A");
        assert_eq!(change_mark("modified").0, "M");
        assert_eq!(change_mark("deleted").1, "fs fs--d");
        assert_eq!(count_files(1), "1 file");
        assert_eq!(count_files(3), "3 files");
    }

    #[test]
    fn theme_files_map_to_their_grammar() {
        for (path, want) in [
            ("base.html", Some("jinja")),
            ("partials/nav.htm", Some("jinja")),
            ("feed.J2", Some("jinja")),
            ("feed.jinja2", Some("jinja")),
            ("assets/style.css", Some("css")),
            ("assets/app.js", Some("javascript")),
            ("assets/module.mjs", Some("javascript")),
            ("assets/data.json", Some("json")),
            ("assets/app.js.map", Some("json")),
            ("theme.toml", Some("toml")),
            ("assets/logo.svg", Some("xml")),
            ("assets/ICON.SVG", Some("xml")),
            ("feed.xml", Some("xml")),
            ("assets/photo.png", None),
            ("LICENSE", None),
            ("static.d/README", None),
        ] {
            assert_eq!(language_for(path), want, "{path}");
        }
    }

    /// Every grammar `language_for` names is compiled into the admin: a `lang-*`
    /// feature dropped from Cargo.toml would otherwise show those files as plain
    /// text with no error anywhere.
    #[test]
    fn every_named_grammar_is_compiled_in() {
        // `html` is named by no extension, but Jinja injects it into templates.
        for name in ["jinja", "html", "css", "javascript", "json", "toml", "xml"] {
            assert!(
                languages::by_name(name).is_some(),
                "{name} is not compiled in"
            );
        }
    }
}
