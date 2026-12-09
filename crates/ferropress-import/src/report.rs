//! The import report: everything an import changed, could not carry over exactly,
//! or left out — so nothing is ever dropped silently.
//!
//! Each [`Finding`] names what it is about ([`Subject`]), how much it matters
//! ([`Level`]), and a stable machine-readable `code` (`docs/import.md` lists them),
//! with a sentence for people and, where there is one, the raw source it is about
//! (`detail`: a shortcode, a block comment, a URL) so an author can rebuild by hand
//! whatever the importer could not.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

/// How much a finding matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Carried over with a change of form, nothing lost (a layout flattened).
    Note,
    /// Something was lost or changed (a shortcode removed, a table flattened).
    Warning,
    /// An object was not imported at all.
    Error,
}

impl Level {
    fn heading(self) -> &'static str {
        match self {
            Level::Error => "Errors (not imported)",
            Level::Warning => "Warnings (changed or lost in the import)",
            Level::Note => "Notes",
        }
    }
}

/// What a finding is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Subject {
    /// `site`, `author`, `term`, `post`, `page`, `attachment`, `comment`, `menu`,
    /// `menu_item`, or a WordPress post type the import does not carry.
    pub kind: String,
    /// The object's WordPress id, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wp_id: Option<u64>,
    /// What people call it: a title, a login, a slug.
    pub label: String,
}

impl Subject {
    pub fn new(kind: impl Into<String>, wp_id: Option<u64>, label: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            wp_id,
            label: label.into(),
        }
    }

    /// The export as a whole.
    pub fn site() -> Self {
        Self::new("site", None, "")
    }
}

impl std::fmt::Display for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.kind)?;
        if let Some(id) = self.wp_id {
            write!(f, " #{id}")?;
        }
        if !self.label.is_empty() {
            write!(f, " {:?}", self.label)?;
        }
        Ok(())
    }
}

/// A finding about content, before it is tied to the object it came from (the
/// content converter does not know which post it is converting).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub level: Level,
    pub code: &'static str,
    pub message: String,
    pub detail: Option<String>,
}

impl Issue {
    pub fn new(level: Level, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            level,
            code,
            message: message.into(),
            detail: None,
        }
    }

    /// Attach the raw source this issue is about, shortened to a readable length.
    pub fn with_detail(mut self, detail: impl AsRef<str>) -> Self {
        self.detail = Some(clip(detail.as_ref()));
        self
    }
}

/// One entry of the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub level: Level,
    pub code: &'static str,
    pub subject: Subject,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Everything an import found, in the order it found it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub findings: Vec<Finding>,
}

/// How long a `detail` may be before it is cut (with `…`).
const MAX_DETAIL_CHARS: usize = 400;

fn clip(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= MAX_DETAIL_CHARS {
        s.to_owned()
    } else {
        let mut cut: String = s.chars().take(MAX_DETAIL_CHARS).collect();
        cut.push('…');
        cut
    }
}

impl Report {
    pub fn push(
        &mut self,
        level: Level,
        code: &'static str,
        subject: Subject,
        message: impl Into<String>,
    ) {
        self.findings.push(Finding {
            level,
            code,
            subject,
            message: message.into(),
            detail: None,
        });
    }

    /// Record content issues as findings about `subject`.
    pub fn extend_issues(&mut self, subject: &Subject, issues: impl IntoIterator<Item = Issue>) {
        self.findings
            .extend(issues.into_iter().map(|issue| Finding {
                level: issue.level,
                code: issue.code,
                subject: subject.clone(),
                message: issue.message,
                detail: issue.detail,
            }));
    }

    pub fn count(&self, level: Level) -> usize {
        self.findings.iter().filter(|f| f.level == level).count()
    }

    /// The report for people: errors first, then warnings, then notes; within each,
    /// grouped by code, every finding on its own line with its detail beneath.
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        for level in [Level::Error, Level::Warning, Level::Note] {
            let mut by_code: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
            for f in self.findings.iter().filter(|f| f.level == level) {
                by_code.entry(f.code).or_default().push(f);
            }
            if by_code.is_empty() {
                continue;
            }
            let _ = writeln!(out, "\n{} — {}", level.heading(), self.count(level));
            for (code, findings) in by_code {
                let _ = writeln!(out, "  [{code}] ×{}", findings.len());
                for f in findings {
                    let _ = writeln!(out, "    {}: {}", f.subject, f.message);
                    if let Some(detail) = &f.detail {
                        for line in detail.lines() {
                            let _ = writeln!(out, "      | {line}");
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_groups_by_level_then_code() {
        let mut r = Report::default();
        let post = Subject::new("post", Some(7), "Hello");
        r.extend_issues(
            &post,
            [
                Issue::new(Level::Note, "layout_flattened", "columns flattened"),
                Issue::new(Level::Warning, "shortcode_dropped", "removed [foo]")
                    .with_detail("[foo bar=1]"),
            ],
        );
        r.push(
            Level::Error,
            "post_type_skipped",
            Subject::site(),
            "3 products",
        );
        let text = r.render_text();
        let e = text.find("Errors").unwrap();
        let w = text.find("Warnings").unwrap();
        let n = text.find("Notes").unwrap();
        assert!(e < w && w < n, "{text}");
        assert!(text.contains("post #7 \"Hello\": removed [foo]"), "{text}");
        assert!(text.contains("      | [foo bar=1]"), "{text}");
    }

    #[test]
    fn long_details_are_clipped() {
        let issue = Issue::new(Level::Warning, "x", "y").with_detail("a".repeat(1000));
        let detail = issue.detail.unwrap();
        assert_eq!(detail.chars().count(), MAX_DETAIL_CHARS + 1);
        assert!(detail.ends_with('…'));
    }
}
