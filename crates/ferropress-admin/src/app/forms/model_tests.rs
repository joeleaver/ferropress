//! The Forms screen's rules (`model`).

use ferropress_core::forms::{EntityLink, FormSettings, LinkKind, Retention};

use super::*;

#[test]
fn the_settings_fields_round_trip_and_keep_what_they_dont_show() {
    let mut base = FormSettings::default();
    base.antispam.challenge = Some("captcha/check".to_owned());
    base.redirect_to = Some(EntityLink {
        kind: LinkKind::Page,
        id: 7,
    });
    let form = SettingsForm::of(&base);
    assert_eq!(form.redirect, "page:7");
    assert_eq!(form.keep, Keep::Days);
    assert_eq!(form.apply(&base).unwrap(), base);

    let mut edited = form.clone();
    edited.keep = Keep::Forever;
    edited.redirect = String::new();
    edited.min_seconds = "0".to_owned();
    let out = edited.apply(&base).unwrap();
    assert_eq!(out.retention, Retention::Forever);
    assert_eq!(out.redirect_to, None);
    assert_eq!(out.antispam.min_seconds, 0);
    assert_eq!(out.antispam.challenge.as_deref(), Some("captcha/check"));
}

#[test]
fn bad_settings_say_what_to_fix() {
    let base = FormSettings::default();
    let form = SettingsForm::of(&base);
    let with = |f: &dyn Fn(&mut SettingsForm)| {
        let mut x = form.clone();
        f(&mut x);
        x.apply(&base)
    };
    assert!(
        with(&|f| f.success = " ".to_owned())
            .unwrap_err()
            .contains("good submission")
    );
    assert!(
        with(&|f| f.closed = "x".repeat(1_001))
            .unwrap_err()
            .contains("1001")
    );
    assert!(
        with(&|f| f.days = "0".to_owned())
            .unwrap_err()
            .contains("days")
    );
    assert!(with(&|f| f.days = "lots".to_owned()).is_err());
    assert!(with(&|f| f.min_seconds = "4000".to_owned()).is_err());
    assert!(with(&|f| f.redirect = "widget:3".to_owned()).is_err());
}

fn fields(list: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
    list.iter().map(|(n, t)| ((*n).to_owned(), *t)).collect()
}

#[test]
fn a_save_that_drops_or_retypes_answered_fields_asks_first() {
    let saved = fields(&[("email", "email"), ("phone", "tel"), ("age", "text")]);
    let now = fields(&[("email", "email"), ("age", "number"), ("topic", "choice")]);
    let label = |n: &str| format!("\u{201c}{n}\u{201d}");
    let warning = field_change_warning(3, &saved, &now, &label).unwrap();
    assert!(warning.contains("3 submissions"), "{warning}");
    assert!(
        warning.contains("\u{201c}phone\u{201d} is removed"),
        "{warning}"
    );
    assert!(
        warning.contains("\u{201c}age\u{201d} changes from Text to Number"),
        "{warning}"
    );
    assert!(!warning.contains("email"), "{warning}");
    // Nothing answered, or nothing answered touched: no question.
    assert_eq!(field_change_warning(0, &saved, &now, &label), None);
    assert_eq!(field_change_warning(3, &saved, &saved, &label), None);
    let added = fields(&[
        ("email", "email"),
        ("phone", "tel"),
        ("age", "text"),
        ("x", "date"),
    ]);
    assert_eq!(field_change_warning(3, &saved, &added, &label), None);
}

#[test]
fn the_list_says_where_a_form_shows_and_what_a_delete_takes() {
    assert_eq!(shown_on(&[]), "Not shown anywhere");
    let places = vec![
        FormPlace {
            kind: "page".to_owned(),
            id: 4,
            label: "Contact us".to_owned(),
        },
        FormPlace {
            kind: "widget".to_owned(),
            id: 9,
            label: String::new(),
        },
    ];
    assert_eq!(shown_on(&places), "Contact us (page), #9 (widget)");
    let json = r#"{"uuid":"u","title":"Contact","status":"open","rev":1,"definition_version":1,
        "updated_at":"2026-12-01T00:00:00Z","counts":{"total":1,"unread":0,"suspect":0,"spam":0}}"#;
    let form: FormSummary = serde_json::from_str(json).unwrap();
    assert!(delete_question(&form).contains("its 1 submission?"));
    assert_eq!(count(2, "submission", "submissions"), "2 submissions");
}
