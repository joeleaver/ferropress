//! Loading a theme's own page templates: validating the manifest's `[page_templates]` table
//! and taking each declared template's file out of the theme tree (see
//! [`crate::page_templates`] for the rule every page template follows).
//!
//! An entry is either a label (`chapter = "Chapter"`) or a table with an optional `label` and
//! an optional `recent_posts` count (`showcase = { label = "Showcase", recent_posts = 5 }`, or
//! a `[page_templates.showcase]` table), which puts the site's newest posts in that template's
//! context as `recent_posts`.

use std::collections::BTreeMap;

use super::PageTemplateSource;
use super::files::{MANIFEST, is_page_template_file};
use super::load::{LoadError, LoadStage, first_line_of_name};
use crate::page_templates::{self, MAX_PAGE_TEMPLATES, MAX_RECENT_POSTS, WIDE_NAME};

/// One page template the manifest declares: its name, its label (the name when blank) and how
/// many recent posts it lists, if it opted in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DeclaredPageTemplate {
    pub(super) name: String,
    pub(super) label: String,
    pub(super) recent_posts: Option<usize>,
}

/// The 1-based line declaring page template `name` in `manifest`: its key inside the
/// `[page_templates]` table (bare or quoted), or its own `[page_templates.<name>]` header, else
/// the first line naming the table (a dotted or inline declaration), so the same word elsewhere
/// (`id = "chapter"`) is never pointed at.
pub(super) fn page_template_line(manifest: &str, name: &str) -> Option<usize> {
    let mut in_table = false;
    for (index, line) in manifest.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('[') {
            // A header may end in a comment (`[page_templates] # offered in the editor`).
            let header = line.split('#').next().unwrap_or("").trim();
            let header = header.trim_start_matches('[').trim_end_matches(']').trim();
            if let Some(own) = header.strip_prefix("page_templates.")
                && own.trim().trim_matches(['"', '\'']) == name
            {
                return Some(index + 1);
            }
            in_table = header == "page_templates";
            continue;
        }
        if in_table {
            let key = line
                .split('=')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(['"', '\'']);
            if line.contains('=') && key == name {
                return Some(index + 1);
            }
        }
    }
    first_line_of_name(manifest, "page_templates")
}

/// Validate a manifest's `[page_templates]` table into its declared templates, in name order.
/// A name must follow the page template grammar ([`page_templates::is_valid_name`]) and must
/// not be `wide`, the built-in Full width every theme already has; a blank label falls back to
/// the name. At most [`MAX_PAGE_TEMPLATES`] may be declared. An entry is a label string or a
/// table of `label` and `recent_posts` (an integer from 1 to [`MAX_RECENT_POSTS`]); anything
/// else is refused with the entry's name.
pub(super) fn declared_page_templates(
    table: Option<BTreeMap<String, toml::Value>>,
) -> Result<Vec<DeclaredPageTemplate>, String> {
    let table = table.unwrap_or_default();
    if table.len() > MAX_PAGE_TEMPLATES {
        return Err(format!(
            "[page_templates] declares {} templates; a theme may declare at most \
             {MAX_PAGE_TEMPLATES}",
            table.len()
        ));
    }
    table
        .into_iter()
        .map(|(name, entry)| {
            if name == WIDE_NAME {
                return Err(format!(
                    "[page_templates] declares {WIDE_NAME:?}, the built-in Full width template \
                     (page-wide.html) every theme has; remove it from [page_templates]"
                ));
            }
            if !page_templates::is_valid_name(&name) {
                return Err(format!(
                    "invalid page template name {name:?} in [page_templates] (expected \
                     lowercase letters and digits, runs joined by single hyphens, at most {} \
                     bytes)",
                    page_templates::MAX_NAME_BYTES
                ));
            }
            let (label, recent_posts) = entry_fields(&name, entry)?;
            let label = label.trim();
            let label = if label.is_empty() {
                name.clone()
            } else {
                label.to_owned()
            };
            Ok(DeclaredPageTemplate {
                name,
                label,
                recent_posts,
            })
        })
        .collect()
}

/// The label and the recent-posts count of the entry for template `name`: a string is the
/// label alone; a table may give `label` and `recent_posts`, and nothing else.
fn entry_fields(name: &str, entry: toml::Value) -> Result<(String, Option<usize>), String> {
    let table = match entry {
        toml::Value::String(label) => return Ok((label, None)),
        toml::Value::Table(table) => table,
        other => {
            return Err(format!(
                "[page_templates] {name:?} is {}; give it a label (`{name} = \"Label\"`) or a \
                 table (`{name} = {{ label = \"Label\", recent_posts = 5 }}`)",
                kind_of(&other)
            ));
        }
    };
    let mut label = String::new();
    let mut recent_posts = None;
    for (key, value) in table {
        match (key.as_str(), value) {
            ("label", toml::Value::String(text)) => label = text,
            ("label", other) => {
                return Err(format!(
                    "[page_templates] {name:?}: label is {}; it must be a string",
                    kind_of(&other)
                ));
            }
            ("recent_posts", toml::Value::Integer(count)) => {
                recent_posts = Some(
                    usize::try_from(count)
                        .ok()
                        .filter(|n| (1..=MAX_RECENT_POSTS).contains(n))
                        .ok_or_else(|| {
                            format!(
                                "[page_templates] {name:?}: recent_posts is {count}; it must be \
                                 from 1 to {MAX_RECENT_POSTS} (leave it out to list none)"
                            )
                        })?,
                );
            }
            ("recent_posts", other) => {
                return Err(format!(
                    "[page_templates] {name:?}: recent_posts is {}; it must be a whole number \
                     from 1 to {MAX_RECENT_POSTS}",
                    kind_of(&other)
                ));
            }
            (other, _) => {
                return Err(format!(
                    "[page_templates] {name:?} has an unknown key {other:?} (expected label or \
                     recent_posts)"
                ));
            }
        }
    }
    Ok((label, recent_posts))
}

/// A TOML value's kind, for an error message.
fn kind_of(value: &toml::Value) -> &'static str {
    match value {
        toml::Value::String(_) => "a string",
        toml::Value::Integer(_) => "a number",
        toml::Value::Float(_) => "a number",
        toml::Value::Boolean(_) => "a boolean",
        toml::Value::Datetime(_) => "a date",
        toml::Value::Array(_) => "a list",
        toml::Value::Table(_) => "a table",
    }
}

/// Take each declared page template's file (`page-<name>.html`) out of `texts`, refusing a
/// declared template with no file (blaming its line in `manifest`, the `theme.toml` text, as
/// there is no file to point at) and a page template file nothing declares (it would never be
/// rendered, silently).
pub(super) fn page_template_sources(
    declared: Vec<DeclaredPageTemplate>,
    manifest: &str,
    texts: &mut BTreeMap<String, String>,
) -> Result<Vec<PageTemplateSource>, LoadError> {
    let mut out = Vec::with_capacity(declared.len());
    for declared in declared {
        let file = page_templates::file_of(&declared.name);
        let source = texts.remove(&file).ok_or_else(|| {
            LoadError::new(
                LoadStage::Templates,
                Some(MANIFEST),
                format!(
                    "theme.toml's [page_templates] declares {:?}, but the theme has no {file}",
                    declared.name
                ),
            )
            .at_line(page_template_line(manifest, &declared.name))
        })?;
        out.push(PageTemplateSource {
            name: declared.name,
            label: declared.label,
            recent_posts: declared.recent_posts,
            source,
        });
    }
    if let Some(stray) = texts.keys().find(|path| is_page_template_file(path)) {
        let name = page_templates::name_of_file(stray).unwrap_or_default();
        return Err(LoadError::new(
            LoadStage::Templates,
            Some(stray),
            format!(
                "{stray} is not declared: add `{name} = \"<label>\"` to theme.toml's \
                 [page_templates], or remove the file"
            ),
        ));
    }
    Ok(out)
}
