//! [`Check::FormResult`]: a theme's `form.html` shows the result of a form post
//! (`docs/design/forms.md`, 2.6).
//!
//! Run only when the theme ships `form.html` (without one, core's own result page answers).
//! The template is rendered for every `form_result.status` with a distinctive probe message,
//! and must render, show `form_result.message`, and, on `invalid`, write
//! `form_result.form_html` unescaped (`| safe`: it is core's own markup for the form shown
//! again, which escaped would show the visitor tags as text and no form to correct). How the
//! page looks, and anything about its copy, is the theme's own business.

use serde_json::{Value, json};

use super::checks::Findings;
use super::{Check, Finding, ThemeUnderCheck};
use crate::content::FormResultStatus;
use crate::templates::FORM_RESULT_TEMPLATE;
use crate::themes::{FORM_RESULT_SAMPLE_FORM, form_result_sample_context};

/// The probe message for `status`: plain, distinctive text a theme can only show by writing
/// `form_result.message`.
fn probe_message(status: &str) -> String {
    format!("fp-probe-form-result-{status}-message")
}

/// The context for `status`, its message the probe's.
pub(super) fn probe(status: FormResultStatus) -> Value {
    let mut ctx = form_result_sample_context(status.as_str());
    ctx["form_result"]["message"] = json!(probe_message(status.as_str()));
    ctx
}

pub(super) fn form_result(theme: &ThemeUnderCheck) -> Vec<Finding> {
    let mut f = Findings::new(theme, Check::FormResult);
    if !theme.engine.has_template(FORM_RESULT_TEMPLATE) {
        return f.into_vec();
    }
    for status in FormResultStatus::ALL {
        let subject = status.as_str();
        let Some(html) = f.render(FORM_RESULT_TEMPLATE, subject, &probe(status)) else {
            continue;
        };
        if !html.contains(&probe_message(subject)) {
            f.push(
                FORM_RESULT_TEMPLATE,
                subject,
                "must show `form_result.message`".to_owned(),
                Some(&html),
            );
        }
        if status == FormResultStatus::Invalid && !html.contains(FORM_RESULT_SAMPLE_FORM) {
            f.push(
                FORM_RESULT_TEMPLATE,
                &format!("{subject}: form"),
                "must write `form_result.form_html` unescaped (`| safe`) on an invalid result"
                    .to_owned(),
                Some(&html),
            );
        }
    }
    f.into_vec()
}

#[cfg(test)]
mod tests {
    use super::super::check_only;
    use super::super::tests::{copy_dir, example_theme_dir, failing, minimal_with};
    use super::*;

    #[test]
    fn a_result_page_without_the_message_fails_for_every_status() {
        let theme = minimal_with("form.html", "{{ form_result.message }}", "Done.");
        let findings = failing(&theme, Check::FormResult);
        let subjects: Vec<&str> = findings.iter().map(|f| f.subject.as_str()).collect();
        assert_eq!(
            subjects,
            ["sent", "invalid", "closed", "limited", "refused"]
        );
    }

    #[test]
    fn an_escaped_form_fails_on_the_invalid_result() {
        let theme = minimal_with(
            "form.html",
            "{{ form_result.form_html | safe }}",
            "{{ form_result.form_html }}",
        );
        let findings = failing(&theme, Check::FormResult);
        let subjects: Vec<&str> = findings.iter().map(|f| f.subject.as_str()).collect();
        assert_eq!(subjects, ["invalid: form"]);
    }

    #[test]
    fn a_theme_without_form_html_has_nothing_to_check() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dest = tmp.path().join("minimal");
        copy_dir(&example_theme_dir(), &dest);
        std::fs::remove_file(dest.join("form.html")).unwrap();
        let registry = crate::themes::ThemeRegistry::load_dir(tmp.path());
        let theme = ThemeUnderCheck::from_registry(&registry, "minimal").unwrap();
        assert!(check_only(&theme, &[Check::FormResult]).passed());
    }
}
