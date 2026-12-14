//! A WordPress page's template (`_wp_page_template` meta), as the name a Ferropress theme
//! would declare it under.
//!
//! WordPress stores the file a classic theme's template lives in, relative to the theme
//! (`templates/chapter.php`, `page-chapter.php`, `template-full-width.php`), `default` for
//! none, or, for a block theme, the template's slug (`page-chapter`,
//! `wp-custom-template-chapter`). Ferropress names a template by a bare name (`chapter`, see
//! `ferropress_serve::page_templates`), so [`page_template_name`] reduces each form to one:
//! the file's own name, without its folders, its extension, and the `page-`, `template-` or
//! `wp-custom-template-` prefix WordPress conventions add. Whether a theme declares that name
//! is the importer's question, not this crate's.

/// What a page's `_wp_page_template` value names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WpPageTemplate {
    /// No template: absent, empty, or `default`.
    Default,
    /// A template, reduced to the name a theme would declare (lowercase, `_` and spaces as
    /// `-`). It may still not be a valid Ferropress template name (`ferropress_serve`
    /// checks that), for example when it held other punctuation.
    Named(String),
}

/// The prefixes WordPress conventions put before a template's own name, longest first.
const PREFIXES: [&str; 3] = ["wp-custom-template-", "template-", "page-"];

/// The extensions a classic theme's template file has.
const EXTENSIONS: [&str; 2] = [".php", ".html"];

/// Reduce a `_wp_page_template` value to the template it names (module docs):
/// `templates/chapter.php`, `page-chapter.php` and `page-chapter` all name `chapter`.
pub fn page_template_name(raw: &str) -> WpPageTemplate {
    let raw = raw.trim();
    let file = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mut name = file.to_ascii_lowercase();
    for ext in EXTENSIONS {
        if let Some(stem) = name.strip_suffix(ext) {
            name = stem.to_owned();
            break;
        }
    }
    if name.is_empty() || name == "default" {
        return WpPageTemplate::Default;
    }
    let name: String = name
        .chars()
        .map(|c| if c == '_' || c == ' ' { '-' } else { c })
        .collect();
    let name = PREFIXES
        .iter()
        .find_map(|p| name.strip_prefix(p).filter(|rest| !rest.is_empty()))
        .unwrap_or(&name)
        .to_owned();
    WpPageTemplate::Named(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> WpPageTemplate {
        WpPageTemplate::Named(name.to_owned())
    }

    #[test]
    fn every_wordpress_form_reduces_to_the_bare_name() {
        for raw in [
            "templates/chapter.php",
            "page-chapter.php",
            "page-chapter",
            "template-chapter.php",
            "page-templates/chapter.php",
            "wp-custom-template-chapter",
            "Templates/Chapter.PHP",
            "  chapter.php  ",
            "chapter",
            "theme\\templates\\chapter.php",
        ] {
            assert_eq!(page_template_name(raw), named("chapter"), "{raw:?}");
        }
        assert_eq!(
            page_template_name("templates/template-full_width.php"),
            named("full-width")
        );
        assert_eq!(page_template_name("page-wide.php"), named("wide"));
        assert_eq!(page_template_name("Two Column.php"), named("two-column"));
    }

    #[test]
    fn no_template_is_the_default() {
        for raw in ["", "  ", "default", "DEFAULT", "default.php", "templates/"] {
            assert_eq!(page_template_name(raw), WpPageTemplate::Default, "{raw:?}");
        }
    }

    #[test]
    fn a_prefix_alone_is_kept_as_the_name() {
        assert_eq!(page_template_name("page-.php"), named("page-"));
        assert_eq!(page_template_name("page.php"), named("page"));
        assert_eq!(page_template_name("template.php"), named("template"));
    }
}
