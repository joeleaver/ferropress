//! What an entry is written as: its fields resolved against what the earlier steps
//! made (its author, featured image, terms, parent page), and the fingerprint of those
//! answers, so an entry whose source is unchanged is still written again when one of
//! them now resolves differently (an image that failed to download on the last run).

use std::collections::BTreeMap;

use ferropress_import::content::{Converted, plain_text};
use ferropress_import::page_template::{WpPageTemplate, page_template_name};
use ferropress_import::report::{Issue, Level};
use ferropress_serve::page_templates::{self, PageTemplateOption};

use super::Conversion;
use super::source::{Entry, Kind};
use super::write::{Request, TemplateChoice};
use super::{EXCERPT_MAX_CHARS, tree_json};
use crate::import::ledger::Hasher;
use crate::import::terms::taxonomy_of;
use crate::import::{Run, decode_slug};

/// The entry's fingerprint: its source, and what its references resolved to here
/// (author, featured image, terms, parent page, and each attachment its body names).
/// Ids are this site's own, so the fingerprint is stable from run to run while those
/// stay as they are; links to other entries are tracked apart ([`links_hash`]), as
/// their paths are only final once the run has written them all.
pub(super) fn main_fingerprint(
    entry: &Entry<'_>,
    request: &Request,
    conversion: &Conversion,
) -> String {
    let mut h = Hasher::new("entry");
    h.str(&entry.fingerprint)
        .u64(request.author.0)
        .opt_i64(request.featured.map(|id| id as i64))
        .opt_i64(request.parent.map(|id| id as i64));
    h.u64(request.terms.len() as u64);
    for t in &request.terms {
        h.u64(*t);
    }
    answers(&mut h, &conversion.media);
    // Only the images from other sites that are shown from a fetched media item, and only
    // when there are any: an entry fingerprinted before images were fetched keeps its
    // fingerprint, and one whose images are fetched now is written again with them.
    let fetched: Vec<(&String, &String)> = conversion
        .external
        .iter()
        .filter_map(|(url, token)| token.as_ref().map(|t| (url, t)))
        .collect();
    if !fetched.is_empty() {
        h.str("external").u64(fetched.len() as u64);
        for (url, token) in fetched {
            h.str(url).str(token);
        }
    }
    // Only the links a site file answers, and only when there are any, for the same reason:
    // an entry whose link got its file here since is written again with it.
    if !conversion.files.is_empty() {
        h.str("files").u64(conversion.files.len() as u64);
        for (href, to) in &conversion.files {
            h.str(href).str(to);
        }
    }
    // Hashed only when the theme offers it, so an entry with no template (every entry
    // fingerprinted before templates were imported) keeps its fingerprint, and declaring a
    // template WordPress named rewrites the pages that use it on the next run.
    if let TemplateChoice::Offered(value) = &request.template {
        h.str(value);
    }
    h.finish()
}

/// The hash of what an entry's links to other entries resolved to.
pub(super) fn links_hash(asked: &BTreeMap<u64, Option<String>>) -> String {
    let mut h = Hasher::new("links");
    answers(&mut h, asked);
    h.finish()
}

fn answers(h: &mut Hasher, map: &BTreeMap<u64, Option<String>>) {
    h.u64(map.len() as u64);
    for (id, answer) in map {
        h.u64(*id)
            .bool(answer.is_some())
            .str(answer.as_deref().unwrap_or(""));
    }
}

/// Everything the write takes besides the body.
pub(super) fn build_request(
    run: &Run<'_>,
    entry: &Entry<'_>,
    converted: &Converted,
) -> (Request, Vec<Issue>) {
    let mut issues = Vec::new();
    let item = entry.item;
    let author = match run.authors.get(item.creator.trim()) {
        Some(id) => *id,
        None if run.deleted_authors.contains(item.creator.trim()) => {
            issues.push(Issue::new(
                Level::Warning,
                "author_deleted",
                format!(
                    "its author {:?} was deleted in Ferropress since the import; it is the importing user's",
                    item.creator
                ),
            ));
            run.who.id
        }
        None => {
            issues.push(Issue::new(
                Level::Warning,
                "author_missing",
                format!(
                    "its author {:?} was not imported; it is the importing user's",
                    item.creator
                ),
            ));
            run.who.id
        }
    };
    let featured = item
        .meta("_thumbnail_id")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|id| *id != 0)
        .and_then(|att| {
            let found = run.media.get(&att).map(|m| m.id);
            if found.is_none() {
                issues.push(Issue::new(
                    Level::Warning,
                    "featured_image_missing",
                    format!("its featured image (attachment {att}) was not imported"),
                ));
            }
            found
        });
    let mut terms = Vec::new();
    for t in &item.terms {
        let Some(taxonomy) = taxonomy_of(&t.domain) else {
            continue;
        };
        if entry.kind == Kind::Page {
            issues.push(Issue::new(
                Level::Note,
                "page_terms_dropped",
                "Ferropress pages have no categories or tags; its terms are not kept",
            ));
            break;
        }
        if let Some(id) = run.terms.get(&(taxonomy, decode_slug(&t.slug))) {
            terms.push(*id);
        }
    }
    terms.sort_unstable();
    terms.dedup();
    let parent = if entry.kind == Kind::Page && item.parent != 0 {
        let found = run
            .items
            .get(&item.parent)
            .filter(|p| p.kind == Kind::Page)
            .map(|p| p.id);
        if found.is_none() {
            issues.push(Issue::new(
                Level::Warning,
                "page_parent_missing",
                format!(
                    "its parent (item {}) is not an imported page; it is a top-level page",
                    item.parent
                ),
            ));
        }
        found
    } else {
        None
    };
    let mut excerpt = plain_text(&item.excerpt);
    if excerpt.chars().count() > EXCERPT_MAX_CHARS {
        excerpt = excerpt.chars().take(EXCERPT_MAX_CHARS).collect();
        issues.push(Issue::new(
            Level::Warning,
            "excerpt_truncated",
            format!("the excerpt is cut to {EXCERPT_MAX_CHARS} characters"),
        ));
    }
    let template = if entry.kind == Kind::Page {
        page_template(
            item.meta("_wp_page_template").unwrap_or(""),
            &run.state.theme.page_templates(),
            &mut issues,
        )
    } else {
        TemplateChoice::Default
    };
    let request = Request {
        title: plain_text(&item.title),
        slug: entry.slug.clone(),
        status: entry.status,
        tree: tree_json(converted),
        excerpt,
        featured,
        terms,
        parent,
        menu_order: item.menu_order,
        template,
        date: entry.date.clone(),
        author,
        comments_open: item.comments_open(),
    };
    (request, issues)
}

/// The template a page's `_wp_page_template` value `raw` maps to: the template of the same
/// name (`templates/chapter.php` → `chapter` → `page-chapter`) when the active theme offers it
/// (`offered`), else [`TemplateChoice::Unmatched`] with an issue saying how to carry it.
fn page_template(
    raw: &str,
    offered: &[PageTemplateOption],
    issues: &mut Vec<Issue>,
) -> TemplateChoice {
    let name = match page_template_name(raw) {
        WpPageTemplate::Default => return TemplateChoice::Default,
        WpPageTemplate::Named(name) => name,
    };
    if !page_templates::is_valid_name(&name) {
        issues.push(Issue::new(
            Level::Warning,
            "page_template_unmatched",
            format!(
                "its WordPress page template {raw:?} has no name a Ferropress theme can \
                 declare ({name:?}); it is not applied (a new page uses the default template, an \
                 existing one keeps its own)"
            ),
        ));
        return TemplateChoice::Unmatched;
    }
    let value = page_templates::value_of(&name);
    if offered.iter().any(|o| o.value == value) {
        return TemplateChoice::Offered(value);
    }
    issues.push(Issue::new(
        Level::Warning,
        "page_template_unmatched",
        format!(
            "its WordPress page template {raw:?} is {name:?}, which the active theme does not \
             declare; it is not applied (a new page uses the default template, an existing one \
             keeps its own): declare `{name} = \"<label>\"` in the theme's [page_templates] \
             and import again, or choose a template in the editor"
        ),
    ));
    TemplateChoice::Unmatched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered() -> Vec<PageTemplateOption> {
        page_templates::offered(&[("chapter".to_owned(), "Chapter".to_owned())])
    }

    fn choose(raw: &str) -> (TemplateChoice, Vec<Issue>) {
        let mut issues = Vec::new();
        let choice = page_template(raw, &offered(), &mut issues);
        (choice, issues)
    }

    #[test]
    fn a_wordpress_template_maps_to_the_declared_one_of_the_same_name() {
        for raw in ["templates/chapter.php", "page-chapter.php", "page-chapter"] {
            let (choice, issues) = choose(raw);
            assert_eq!(
                choice,
                TemplateChoice::Offered("page-chapter".to_owned()),
                "{raw:?}"
            );
            assert!(issues.is_empty(), "{issues:?}");
        }
        // The built-in Full width is the template named `wide`.
        assert_eq!(
            choose("page-wide.php").0,
            TemplateChoice::Offered("page-wide".to_owned())
        );
    }

    #[test]
    fn no_template_is_the_default_without_a_word() {
        for raw in ["", "default"] {
            let (choice, issues) = choose(raw);
            assert_eq!(choice, TemplateChoice::Default);
            assert!(issues.is_empty());
        }
    }

    #[test]
    fn a_template_the_theme_does_not_declare_is_reported() {
        let (choice, issues) = choose("templates/full-width.php");
        assert_eq!(choice, TemplateChoice::Unmatched);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code, "page_template_unmatched");
        assert!(
            issues[0].message.contains("\"full-width\""),
            "{}",
            issues[0].message
        );
        assert!(
            issues[0].message.contains("full-width = "),
            "{}",
            issues[0].message
        );

        let (choice, issues) = choose("templates/chapter (old).php");
        assert_eq!(choice, TemplateChoice::Unmatched);
        assert!(
            issues[0].message.contains("no name"),
            "{}",
            issues[0].message
        );
    }
}
