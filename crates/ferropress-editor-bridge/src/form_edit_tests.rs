//! The form cards' edits (`form_edit`).

use ferropress_core::block::{BlockKind, BlockTree, ChoiceDisplay, FieldControl};

use crate::form_edit::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_name_is_proposed_from_the_label() {
    assert_eq!(propose_name("Your email", &[]), "your_email");
    assert_eq!(propose_name("  E-mail (work)! ", &[]), "e_mail_work");
    assert_eq!(propose_name("2nd choice", &[]), "field_2nd_choice");
    assert_eq!(propose_name("FP thing", &[]), "field_fp_thing");
    assert_eq!(propose_name("¿Qué?", &[]), "qu");
    assert_eq!(propose_name("!!!", &[]), "field");
    assert_eq!(
        propose_name("Email", &names(&["email", "email_2"])),
        "email_3"
    );
    let long = propose_name(&"a".repeat(200), &[]);
    assert!(long.len() <= 59, "{long}");
    assert!(ferropress_core::block::is_field_name(&propose_name(
        "Ünïcode only",
        &[]
    )));
}

#[test]
fn a_name_follows_its_label_only_while_it_is_the_proposal() {
    assert!(name_follows_label("your_email", "Your email"));
    assert!(name_follows_label("your_email_2", "Your email"));
    assert!(!name_follows_label("contact", "Your email"));
    assert!(!name_follows_label("your_email_x", "Your email"));
}

#[test]
fn a_new_field_of_each_kind_is_a_valid_form_body() {
    let mut blocks = Vec::new();
    for ty in FieldType::ALL {
        let taken = field_names(&blocks);
        blocks.push(new_field(ty, &taken));
    }
    blocks.push(new_submit());
    let names = field_names(&blocks);
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 10);
    BlockTree::from_blocks(blocks).validate_form_body().unwrap();
}

#[test]
fn a_label_moves_the_name_only_when_told_to() {
    let field = new_field(FieldType::Email, &[]);
    let moved = edit_field(
        &field,
        FieldEdit::Label {
            label: "Work email".to_owned(),
            follow: true,
        },
    )
    .unwrap();
    let kept = edit_field(
        &field,
        FieldEdit::Label {
            label: "Work email".to_owned(),
            follow: false,
        },
    )
    .unwrap();
    assert_eq!(field_view(&moved).unwrap().name, "work_email");
    assert_eq!(field_view(&kept).unwrap().name, "email");
    assert_eq!(field_view(&kept).unwrap().label, "Work email");
    assert!(
        edit_field(
            &field,
            FieldEdit::Label {
                label: "  ".to_owned(),
                follow: false
            }
        )
        .is_err()
    );
}

#[test]
fn bad_input_is_refused_at_the_field() {
    let text = new_field(FieldType::Text, &[]);
    assert!(edit_field(&text, FieldEdit::Name("fp_x".to_owned())).is_err());
    assert!(edit_field(&text, FieldEdit::Name("Name".to_owned())).is_err());
    assert!(edit_field(&text, FieldEdit::MaxLen("5000".to_owned())).is_err());
    let capped = edit_field(&text, FieldEdit::MaxLen("80".to_owned())).unwrap();
    assert_eq!(field_view(&capped).unwrap().max_len, "80");
    let uncapped = edit_field(&capped, FieldEdit::MaxLen(String::new())).unwrap();
    assert_eq!(field_view(&uncapped).unwrap().max_len, "");

    let number = new_field(FieldType::Number, &[]);
    let low = edit_field(&number, FieldEdit::Min("10".to_owned())).unwrap();
    assert!(edit_field(&low, FieldEdit::Max("2".to_owned())).is_err());
    assert!(edit_field(&number, FieldEdit::Step("0".to_owned())).is_err());
    assert!(edit_field(&number, FieldEdit::Min("ten".to_owned())).is_err());

    let day = new_field(FieldType::Date, &[]);
    assert!(edit_field(&day, FieldEdit::Min("2026-02-30".to_owned())).is_err());
    let from = edit_field(&day, FieldEdit::Min("2026-03-01".to_owned())).unwrap();
    assert!(edit_field(&from, FieldEdit::Max("2026-02-01".to_owned())).is_err());

    let hidden = new_field(FieldType::Hidden, &[]);
    assert!(edit_field(&hidden, FieldEdit::Required(true)).is_err());
    assert!(edit_field(&hidden, FieldEdit::Placeholder("x".to_owned())).is_err());
}

#[test]
fn a_kind_change_keeps_the_placeholder_and_drops_what_the_kind_cannot_have() {
    let text = new_field(FieldType::Text, &[]);
    let text = edit_field(&text, FieldEdit::Placeholder("Ann".to_owned())).unwrap();
    let text = edit_field(&text, FieldEdit::Required(true)).unwrap();
    let email = edit_field(&text, FieldEdit::Type(FieldType::Email)).unwrap();
    assert_eq!(field_view(&email).unwrap().placeholder, "Ann");
    assert_eq!(
        field_view(&email).unwrap().name,
        "name",
        "a kind change keeps the name"
    );
    let hidden = edit_field(&email, FieldEdit::Type(FieldType::Hidden)).unwrap();
    assert!(!field_view(&hidden).unwrap().required);
    let same = edit_field(&email, FieldEdit::Type(FieldType::Email)).unwrap();
    assert_eq!(same, email);
}

#[test]
fn a_choice_edits_its_options_and_shape() {
    let choice = new_field(FieldType::Choice, &[]);
    let more = edit_field(&choice, FieldEdit::AddOption).unwrap();
    assert_eq!(field_view(&more).unwrap().options.len(), 3);
    assert_eq!(field_view(&more).unwrap().options[2].value, "option_3");
    assert!(edit_field(&more, FieldEdit::OptionValue(0, "option_2".to_owned())).is_err());
    assert!(edit_field(&more, FieldEdit::OptionValue(0, "has space".to_owned())).is_err());
    assert!(edit_field(&more, FieldEdit::OptionLabel(0, " ".to_owned())).is_err());
    let renamed = edit_field(&more, FieldEdit::OptionValue(0, "order".to_owned())).unwrap();
    assert_eq!(field_view(&renamed).unwrap().options[0].value, "order");
    let fewer = edit_field(&renamed, FieldEdit::RemoveOption(1)).unwrap();
    let one = edit_field(&fewer, FieldEdit::RemoveOption(1)).unwrap();
    assert!(edit_field(&one, FieldEdit::RemoveOption(0)).is_err());
    // After a removal, the next option added takes a value not in use.
    let again = edit_field(&fewer, FieldEdit::AddOption).unwrap();
    let values: Vec<_> = field_view(&again)
        .unwrap()
        .options
        .into_iter()
        .map(|o| o.value)
        .collect();
    assert_eq!(values, ["order", "option_3", "option_4"]);

    let boxes = edit_field(&choice, FieldEdit::Shape(ChoiceShape::Boxes)).unwrap();
    let BlockKind::FormField {
        control: FieldControl::Choice {
            display, multiple, ..
        },
        ..
    } = &boxes.kind
    else {
        panic!("a choice");
    };
    assert_eq!((*display, *multiple), (ChoiceDisplay::Checkboxes, true));
    assert_eq!(field_view(&boxes).unwrap().shape, ChoiceShape::Boxes);
}

#[test]
fn a_submit_and_an_embed_are_edited() {
    let submit = new_submit();
    assert_eq!(submit_label(&submit).as_deref(), Some(SUBMIT_LABEL_DEFAULT));
    let relabelled = edit_submit(&submit, "Book my place".to_owned()).unwrap();
    assert_eq!(submit_label(&relabelled).as_deref(), Some("Book my place"));
    assert!(edit_submit(&submit, String::new()).is_err());

    let uuid = "0193b2f0-0000-7000-8000-000000000001";
    let embed = new_embed(uuid);
    assert_eq!(embedded_form(&embed).as_deref(), Some(uuid));
    let other = change_embed(&embed, "0193b2f0-0000-7000-8000-000000000002").unwrap();
    assert_eq!(other.uid, embed.uid);
    assert!(change_embed(&submit, uuid).is_err());
}

#[test]
fn field_names_and_types_reach_into_layouts() {
    let inner = new_field(FieldType::Email, &[]);
    let mut layout = crate::layout_edit::layout_of(crate::layout_edit::Preset::Halves);
    layout.children[0].children.push(inner);
    let blocks = vec![new_field(FieldType::Text, &[]), layout];
    assert_eq!(field_names(&blocks), ["name", "email"]);
    assert_eq!(
        field_types(&blocks),
        [("name".to_owned(), "text"), ("email".to_owned(), "email")]
    );
}
