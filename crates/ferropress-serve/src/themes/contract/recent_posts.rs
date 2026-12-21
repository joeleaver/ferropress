//! [`Check::RecentPosts`]: a page template that opts in to `recent_posts` (a count in its
//! `[page_templates]` entry) shows them.
//!
//! Each such template is rendered with probe rows of distinctive titles and URLs, and must
//! surface the title and the URL of at least one of them: a template that asks the server for
//! posts and draws none of them has a mistake in it. It must also render with no rows (a site
//! with no posts yet). How the rows look, and which of their fields a template shows, is the
//! theme's own business. A template that does not opt in is not checked here, and a theme that
//! opts in nowhere passes.

use serde_json::{Value, json};

use super::checks::Findings;
use super::{Check, Finding, ThemeUnderCheck, probes};
use crate::page_templates::file_of;
use crate::themes::samples::SECTIONED_BODY;

/// The probe rows: two posts with distinctive titles and URLs. The URLs are slash-free, as the
/// term-chip probe's hrefs are: MiniJinja escapes `/` in `.html` templates, and the check only
/// cares that the value passed through.
fn probe_rows() -> Vec<Value> {
    (1..=2)
        .map(|n| {
            let mut row = probes::row();
            row["title"] = json!(format!("fp-probe-recent-post-{n}"));
            row["url"] = json!(format!("fp-probe-recent-post-{n}-url"));
            row["lead"] = json!("");
            row["has_more"] = json!(false);
            row["more_text"] = Value::Null;
            row
        })
        .collect()
}

/// A page as a page template that lists recent posts gets it, its `recent_posts` set to `rows`.
pub(super) fn page_listing(rows: Vec<Value>) -> Value {
    let mut ctx = probes::page_with_sections(SECTIONED_BODY);
    ctx["recent_posts"] = Value::Array(rows);
    ctx
}

/// The page every other check renders declared page template `name` with: a sectioned page,
/// with probe rows in `recent_posts` when the template opts in to them, as the server always
/// gives such a template a list (so `recent_posts | length` must work in every check).
pub(super) fn page_probe(theme: &ThemeUnderCheck, name: &str) -> Value {
    if theme.recent_posts.iter().any(|(opted, _)| opted == name) {
        page_listing(probe_rows())
    } else {
        probes::page_with_sections(SECTIONED_BODY)
    }
}

pub(super) fn recent_posts(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::RecentPosts);
    for (name, _) in &theme.recent_posts {
        let file = file_of(name);
        f.render(&file, "no recent posts", &page_listing(Vec::new()));
        let rows = probe_rows();
        let Some(html) = f.render(&file, "recent posts", &page_listing(rows.clone())) else {
            continue;
        };
        let shown = rows.iter().any(|row| {
            let (Some(title), Some(url)) = (row["title"].as_str(), row["url"].as_str()) else {
                return false;
            };
            html.contains(title) && html.contains(url)
        });
        if !shown {
            f.push(
                &file,
                "recent posts",
                "opts in to `recent_posts` in theme.toml, so it must show the title and url of \
                 at least one of them"
                    .to_owned(),
                Some(&html),
            );
        }
    }
    f.into_vec()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::themes::files::ThemeFiles;
    use crate::themes::load::load_theme_detailed;

    /// A theme whose `showcase` page template opts in to two recent posts and renders `page`.
    fn opting_in(page: &str) -> ThemeUnderCheck {
        let base = "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>";
        let plain = "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}";
        let files: BTreeMap<String, Vec<u8>> = [
            (
                "theme.toml",
                "id = \"shown\"\n[page_templates]\nshowcase = { recent_posts = 2 }\n",
            ),
            ("base.html", base),
            ("single.html", plain),
            ("page-wide.html", plain),
            ("home.html", plain),
            ("page-showcase.html", page),
        ]
        .into_iter()
        .map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec()))
        .collect();
        let loaded = load_theme_detailed(ThemeFiles::new(files).expect("admissible"))
            .unwrap_or_else(|e| panic!("{}", e.message));
        ThemeUnderCheck::from_sources(&loaded.id, &loaded.sources).expect("builds")
    }

    #[test]
    fn a_template_showing_its_recent_posts_passes() {
        let theme = opting_in(
            "{% extends \"base.html\" %}{% block main %}{% for post in recent_posts %}\
             <a href=\"{{ post.url }}\">{{ post.title }}</a>{% endfor %}{% endblock %}",
        );
        assert_eq!(recent_posts(&theme), Vec::new());
    }

    #[test]
    fn a_template_that_opts_in_and_shows_none_fails() {
        let theme =
            opting_in("{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}");
        let findings = recent_posts(&theme);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].check, Check::RecentPosts);
        assert_eq!(findings[0].template, "page-showcase.html");
    }

    #[test]
    fn a_template_showing_titles_without_links_fails() {
        let theme = opting_in(
            "{% extends \"base.html\" %}{% block main %}{% for post in recent_posts %}\
             {{ post.title }}{% endfor %}{% endblock %}",
        );
        assert_eq!(recent_posts(&theme).len(), 1);
    }

    /// Every check renders an opted-in template with a list, as the server does, so a filter
    /// that needs one (`length` refuses an undefined value) passes them all.
    #[test]
    fn every_check_gives_an_opted_in_template_its_list() {
        let theme = opting_in(
            "{% extends \"base.html\" %}{% block main %}{% if recent_posts | length > 1 %}\
             <h3>More</h3>{% endif %}{% for post in recent_posts %}\
             <a href=\"{{ post.url }}\">{{ post.title }}</a>{% endfor %}{% endblock %}",
        );
        for check in [
            Check::CanonicalShapesRender,
            Check::SearchOmittedWithoutBackend,
            Check::WidgetAreasRender,
            Check::RecentPosts,
        ] {
            assert_eq!(super::super::run(&theme, check), Vec::new(), "{check:?}");
        }
    }
}
