//! **Page templates**: the alternate layouts a Page may choose instead of the default
//! `single.html`.
//!
//! One rule covers every template. A page template has a NAME (`wide`, `chapter`), a label for
//! people (`Full width`, `Chapter`) and a template file `page-<name>.html`; a Page stores the
//! file's stem, `page-<name>`, as its `template` value, and the empty value is the default
//! (`single.html`). Every theme has two built-in choices:
//!
//! - **Default** (`""`, rendered by `single.html`);
//! - **Full width** (name `wide`, value `page-wide`, rendered by the required `page-wide.html`).
//!
//! A theme adds its own in `theme.toml`, as a `[page_templates]` table of `name = "Label"`
//! (`chapter = "Chapter"` makes the value `page-chapter`, rendered by `page-chapter.html` with
//! the same context as a single page). An entry may instead be a table,
//! `showcase = { label = "Showcase", recent_posts = 5 }`, whose `recent_posts` (1 to
//! [`MAX_RECENT_POSTS`]) puts the site's newest published posts in that template's context
//! as `recent_posts`, shaped like a listing's `posts`. A name is lowercase ASCII letters and digits in
//! hyphen-separated runs ([`is_valid_name`]), at most [`MAX_NAME_BYTES`] bytes; `wide` is the
//! built-in's and cannot be declared again. A theme declares at most [`MAX_PAGE_TEMPLATES`].
//!
//! A stored value the rendering theme does not offer (the theme that declared it was switched
//! away from, or a draft dropped it) renders with the default, never an error:
//! [`template_name_for`] resolves a value against the engine actually rendering. The admin API
//! and MCP report such a value as unavailable ([`is_offered`]) rather than hiding it.

use std::borrow::Cow;

use serde::Serialize;

use crate::templates::{PAGE_WIDE_TEMPLATE, SINGLE_TEMPLATE};

/// The label of the default choice (the empty value, rendered by `single.html`).
pub const DEFAULT_LABEL: &str = "Default";
/// The built-in Full width template's name (`page-wide.html`).
pub const WIDE_NAME: &str = "wide";
/// The built-in Full width template's label.
pub const WIDE_LABEL: &str = "Full width";
/// The most page templates one theme may declare (the built-ins not counted). Bounds how many
/// text files a theme tree can hold, which the theme archive limits rely on.
pub const MAX_PAGE_TEMPLATES: usize = 32;
/// The most recent posts a page template may list (`recent_posts` in its `[page_templates]`
/// entry). Each is shaped like a listing row, its whole body included, so the bound keeps one
/// page's render and its cached rows small.
pub const MAX_RECENT_POSTS: usize = 20;
/// The longest page template name, in bytes.
pub const MAX_NAME_BYTES: usize = 40;

/// The prefix of a page template's value and file.
const PREFIX: &str = "page-";
/// The suffix of a page template's file.
const SUFFIX: &str = ".html";

/// One choice a Page author has: the value stored on the Page and its label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageTemplateOption {
    /// The Page `template` value: `""` for the default, else `page-<name>`.
    pub value: String,
    /// The label shown to people.
    pub label: String,
}

/// Whether `name` is a valid page template name: one or more runs of lowercase ASCII letters
/// and digits joined by single hyphens (`chapter`, `two-column`), at most [`MAX_NAME_BYTES`].
/// The grammar keeps a name safe as a file name, a URL-free value and an HTML attribute.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name.split('-').all(|run| {
            !run.is_empty()
                && run
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// The Page `template` value of the template named `name`: `page-<name>`.
pub fn value_of(name: &str) -> String {
    format!("{PREFIX}{name}")
}

/// The template file of the template named `name`: `page-<name>.html`.
pub fn file_of(name: &str) -> String {
    format!("{PREFIX}{name}{SUFFIX}")
}

/// The template name a Page `template` value names (`page-chapter` → `chapter`), when the
/// value has the page template shape with a valid name.
pub fn name_of_value(value: &str) -> Option<&str> {
    value
        .strip_prefix(PREFIX)
        .filter(|name| is_valid_name(name))
}

/// The template name a theme file path names (`page-chapter.html` → `chapter`), when the path
/// is a page template file with a valid name, `page-wide.html` included.
pub fn name_of_file(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_suffix(SUFFIX))
        .filter(|name| is_valid_name(name))
}

/// The choices a theme that declares `declared` (`(name, label)`, in declaration order) offers:
/// Default, Full width, then the theme's own.
pub fn offered(declared: &[(String, String)]) -> Vec<PageTemplateOption> {
    let mut out = vec![
        PageTemplateOption {
            value: String::new(),
            label: DEFAULT_LABEL.to_owned(),
        },
        PageTemplateOption {
            value: value_of(WIDE_NAME),
            label: WIDE_LABEL.to_owned(),
        },
    ];
    out.extend(declared.iter().map(|(name, label)| PageTemplateOption {
        value: value_of(name),
        label: label.clone(),
    }));
    out
}

/// Whether `value` (a stored Page `template`, `""` or absent being the default) is one of
/// `offered`. A value that is not renders with the default template.
pub fn is_offered(value: Option<&str>, offered: &[PageTemplateOption]) -> bool {
    let value = value.unwrap_or("");
    value.is_empty() || offered.iter().any(|o| o.value == value)
}

/// The MiniJinja template to render a Page whose `template` value is `value` with, given
/// `has_template` (whether the rendering engine registers a template name). The empty value,
/// `None`, a value without the page template shape, and a value whose file the engine does not
/// register (a template the rendering theme does not declare) all give [`SINGLE_TEMPLATE`], so
/// a theme switch that drops a template degrades to the default instead of failing.
///
/// Only declared templates and `page-wide.html` are ever registered as `page-*.html` (the
/// theme loader refuses an undeclared one), so "registered" and "offered" agree.
pub fn template_name_for(
    value: Option<&str>,
    has_template: impl Fn(&str) -> bool,
) -> Cow<'static, str> {
    let Some(name) = value.and_then(name_of_value) else {
        return Cow::Borrowed(SINGLE_TEMPLATE);
    };
    if name == WIDE_NAME {
        return Cow::Borrowed(PAGE_WIDE_TEMPLATE);
    }
    let file = file_of(name);
    if has_template(&file) {
        Cow::Owned(file)
    } else {
        Cow::Borrowed(SINGLE_TEMPLATE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_grammar_is_lowercase_runs_joined_by_single_hyphens() {
        for good in ["chapter", "two-column", "a", "x9", "9", "a-b-c"] {
            assert!(is_valid_name(good), "{good:?} is valid");
        }
        let long = "a".repeat(MAX_NAME_BYTES + 1);
        for bad in [
            "",
            "Chapter",
            "two_column",
            "-a",
            "a-",
            "a--b",
            "a b",
            "a.b",
            "a/b",
            "../x",
            "é",
            long.as_str(),
        ] {
            assert!(!is_valid_name(bad), "{bad:?} is invalid");
        }
        assert!(is_valid_name(&"a".repeat(MAX_NAME_BYTES)));
    }

    #[test]
    fn values_and_files_round_trip_through_the_name() {
        assert_eq!(value_of("chapter"), "page-chapter");
        assert_eq!(file_of("chapter"), "page-chapter.html");
        assert_eq!(name_of_value("page-chapter"), Some("chapter"));
        assert_eq!(name_of_value("page-wide"), Some("wide"));
        assert_eq!(name_of_value("chapter"), None);
        assert_eq!(name_of_value("page-"), None);
        assert_eq!(name_of_value("page-Bad"), None);
        assert_eq!(name_of_file("page-chapter.html"), Some("chapter"));
        assert_eq!(name_of_file("page-wide.html"), Some("wide"));
        assert_eq!(name_of_file("page-.html"), None);
        assert_eq!(name_of_file("page-x.htm"), None);
        assert_eq!(name_of_file("single.html"), None);
        assert_eq!(name_of_file("page-a/b.html"), None);
    }

    #[test]
    fn a_theme_offers_the_built_ins_then_its_own_in_order() {
        let offered = offered(&[
            ("chapter".to_owned(), "Chapter".to_owned()),
            ("projects".to_owned(), "Projects".to_owned()),
        ]);
        let values: Vec<_> = offered.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(values, ["", "page-wide", "page-chapter", "page-projects"]);
        assert_eq!(offered[0].label, "Default");
        assert_eq!(offered[1].label, "Full width");
        assert!(is_offered(None, &offered));
        assert!(is_offered(Some(""), &offered));
        assert!(is_offered(Some("page-projects"), &offered));
        assert!(!is_offered(Some("page-gone"), &offered));
    }

    #[test]
    fn a_value_resolves_against_the_rendering_engine_and_falls_back_to_single() {
        let has = |name: &str| name == "page-chapter.html";
        assert_eq!(template_name_for(None, has), SINGLE_TEMPLATE);
        assert_eq!(template_name_for(Some(""), has), SINGLE_TEMPLATE);
        assert_eq!(
            template_name_for(Some("page-wide"), has),
            PAGE_WIDE_TEMPLATE
        );
        assert_eq!(
            template_name_for(Some("page-chapter"), has),
            "page-chapter.html"
        );
        // Declared by another theme: the default, not an error.
        assert_eq!(template_name_for(Some("page-gone"), has), SINGLE_TEMPLATE);
        // Not page-template shaped: never a lookup of an arbitrary template name.
        let any = |_: &str| true;
        assert_eq!(template_name_for(Some("base"), any), SINGLE_TEMPLATE);
        assert_eq!(
            template_name_for(Some("page-../base"), any),
            SINGLE_TEMPLATE
        );
    }
}
