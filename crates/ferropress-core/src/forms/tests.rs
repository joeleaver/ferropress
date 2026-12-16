//! The form model's rules: the block placement rules, the whole-form rules, the size
//! budget and its constants, the definition, and the settings.

use super::*;
use crate::block::{
    ChoiceDisplay, ChoiceOption, FORM_BODY_MAX, FORM_CHOICE_OPTIONS_MAX, FORM_FIELDS_MAX,
    FORM_KEYS_MAX, FORM_RESERVED_MAX, form_body_worst_case,
};

fn block(uid: &str, kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: uid.to_owned(),
        kind,
        children,
        style: None,
    }
}

fn field(name: &str, control: FieldControl) -> Block {
    block(
        &format!("f-{name}"),
        BlockKind::FormField {
            name: name.to_owned(),
            label: format!("Your {name}"),
            label_hidden: false,
            help: String::new(),
            required: false,
            control,
        },
        vec![],
    )
}

fn text(max_len: Option<u32>) -> FieldControl {
    FieldControl::Text {
        placeholder: String::new(),
        min_len: None,
        max_len,
        autocomplete: None,
    }
}

fn textarea(max_len: u32) -> FieldControl {
    FieldControl::Textarea {
        placeholder: String::new(),
        rows: None,
        min_len: None,
        max_len: Some(max_len),
    }
}

fn submit() -> Block {
    block(
        "submit",
        BlockKind::FormSubmit {
            label: "Send".to_owned(),
        },
        vec![],
    )
}

fn body(mut blocks: Vec<Block>) -> BlockTree {
    blocks.push(submit());
    BlockTree::from_blocks(blocks)
}

fn err(tree: &BlockTree) -> String {
    tree.validate_form_body().unwrap_err().to_string()
}

#[test]
fn the_intake_limits_are_pinned() {
    // These never go down: a lower one would refuse forms already saved
    // (docs/design/forms.md, 2.2). Raising one is a release-notes change.
    assert_eq!(FORM_BODY_MAX, 1_048_576);
    assert_eq!(FORM_KEYS_MAX, 1_112);
    assert_eq!(FORM_RESERVED_MAX, 32_768);
    assert_eq!(FORM_FIELDS_MAX, 100);
    assert_eq!(FORM_CHOICE_OPTIONS_MAX, 1_000);
    // The key cap covers every field, every option and the 12 reserved keys.
    assert_eq!(
        FORM_KEYS_MAX,
        FORM_FIELDS_MAX + FORM_CHOICE_OPTIONS_MAX + 12
    );
}

#[test]
fn a_simple_form_is_valid_and_its_fields_stay_out_of_posts() {
    let tree = body(vec![field(
        "email",
        FieldControl::Email {
            placeholder: String::new(),
        },
    )]);
    tree.validate_form_body().unwrap();
    // The same blocks in a post body: a field there would post nowhere.
    let e = tree.validate().unwrap_err().to_string();
    assert!(e.contains("belong only in a form"), "{e}");
}

#[test]
fn fields_in_layout_cells_count_and_embeds_inside_forms_are_refused() {
    let cell = |b: Block, uid: &str| block(uid, BlockKind::cell(), vec![b]);
    let layout = block(
        "row",
        BlockKind::layout(),
        vec![
            cell(field("first", text(None)), "c1"),
            cell(field("last", text(None)), "c2"),
        ],
    );
    let tree = body(vec![layout]);
    let budget = tree.validate_form_body().unwrap();
    assert_eq!(budget.fields.len(), 2);
    assert_eq!(
        definition_of(&tree)
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["first", "last"]
    );

    let embed = block(
        "e",
        BlockKind::FormEmbed {
            form: "0193aa".to_owned(),
        },
        vec![],
    );
    let e = err(&body(vec![field("a", text(None)), embed.clone()]));
    assert!(e.contains("can't hold another form"), "{e}");
    // In a post, an embed is an ordinary block.
    BlockTree::from_blocks(vec![embed]).validate().unwrap();
}

#[test]
fn whole_form_rules() {
    let none = BlockTree::from_blocks(vec![field("a", text(None))]);
    assert!(err(&none).contains("needs a submit button"));

    let mut two = body(vec![field("a", text(None))]);
    let mut second = submit();
    second.uid = "submit-2".to_owned();
    two.blocks.push(second);
    assert!(err(&two).contains("one submit button, not 2"));

    let hidden_only = body(vec![field(
        "list",
        FieldControl::Hidden {
            value: "main".to_owned(),
        },
    )]);
    assert!(err(&hidden_only).contains("at least one field"));

    let mut dup = field("a", text(None));
    dup.uid = "other".to_owned();
    let e = err(&body(vec![field("a", text(None)), dup]));
    assert!(e.contains("name \"a\" is already"), "{e}");

    let many = body(
        (0..=FORM_FIELDS_MAX)
            .map(|i| field(&format!("f{i}"), FieldControl::Checkbox {}))
            .collect(),
    );
    assert!(err(&many).contains("at most 100 fields"));

    let options: Vec<ChoiceOption> = (0..100)
        .map(|i| ChoiceOption {
            value: format!("o{i}"),
            label: format!("Option {i}"),
        })
        .collect();
    let choice = |i: usize| {
        field(
            &format!("c{i}"),
            FieldControl::Choice {
                options: options.clone(),
                display: ChoiceDisplay::Select,
                multiple: false,
                min_choices: None,
                max_choices: None,
            },
        )
    };
    body((0..10).map(choice).collect())
        .validate_form_body()
        .unwrap();
    assert!(err(&body((0..11).map(choice).collect())).contains("at most 1000 options"));
}

#[test]
fn field_attributes_are_checked() {
    let bad = |control: FieldControl| err(&body(vec![field("a", control)]));
    assert!(bad(text(Some(1_001))).contains("max_len 1001"));
    assert!(bad(textarea(20_001)).contains("max_len 20001"));
    assert!(
        bad(FieldControl::Text {
            placeholder: String::new(),
            min_len: Some(300),
            max_len: None,
            autocomplete: None,
        })
        .contains("min_len 300")
    );
    assert!(
        bad(FieldControl::Text {
            placeholder: String::new(),
            min_len: None,
            max_len: None,
            autocomplete: Some("cc-number".to_owned()),
        })
        .contains("autocomplete")
    );
    assert!(
        bad(FieldControl::Date {
            min: Some("2026-02-30".to_owned()),
            max: None,
        })
        .contains("not a date")
    );
    let opts = vec![
        ChoiceOption {
            value: "a".to_owned(),
            label: "A".to_owned(),
        },
        ChoiceOption {
            value: "a".to_owned(),
            label: "Again".to_owned(),
        },
    ];
    assert!(
        bad(FieldControl::Choice {
            options: opts,
            display: ChoiceDisplay::Select,
            multiple: false,
            min_choices: None,
            max_choices: None,
        })
        .contains("used twice")
    );
    for name in ["fp_from", "Email", "1st", "", "a-b"] {
        let e = err(&body(vec![field(name, text(None))]));
        assert!(e.contains("name"), "{name}: {e}");
    }
    let mut unlabelled = field("a", text(None));
    if let BlockKind::FormField { label, .. } = &mut unlabelled.kind {
        label.clear();
    }
    assert!(err(&body(vec![unlabelled])).contains("needs a label"));
}

#[test]
fn the_size_budget_matches_the_design_example() {
    // Four 20,000-character textareas named `message` fit; five don't
    // (docs/design/forms.md, 1.4).
    let areas = |n: usize| {
        body(
            (0..n)
                .map(|i| {
                    let name = if i == 0 {
                        "message".to_owned()
                    } else {
                        format!("message{i}")
                    };
                    field(&name, textarea(20_000))
                })
                .collect(),
        )
    };
    let four = areas(4).validate_form_body().unwrap();
    assert_eq!(four.fields[0].bytes, 240_009);
    assert!(four.total() <= FORM_BODY_MAX);

    let five = form_body_worst_case(&areas(5));
    assert!(!five.fits());
    let e = err(&areas(5));
    assert!(e.contains("the limit is 1,048,576"), "{e}");
    assert!(
        e.contains("Largest: message1 (textarea, 20,000 characters, 240,010 bytes)"),
        "{e}"
    );
    assert!(e.contains("reserved keys 32,768"), "{e}");
}

#[test]
fn worst_case_counts_each_control() {
    let tree = body(vec![
        field(
            "hp",
            FieldControl::Hidden {
                value: "x".to_owned(),
            },
        ),
        field("ok", FieldControl::Checkbox {}),
        field(
            "one",
            FieldControl::Choice {
                options: vec![ChoiceOption {
                    value: "abc".to_owned(),
                    label: "Abc".to_owned(),
                }],
                display: ChoiceDisplay::Radios,
                multiple: false,
                min_choices: None,
                max_choices: None,
            },
        ),
        field(
            "many",
            FieldControl::Choice {
                options: vec![
                    ChoiceOption {
                        value: "ab".to_owned(),
                        label: "Ab".to_owned(),
                    },
                    ChoiceOption {
                        value: "cde".to_owned(),
                        label: "Cde".to_owned(),
                    },
                ],
                display: ChoiceDisplay::Checkboxes,
                multiple: true,
                min_choices: None,
                max_choices: None,
            },
        ),
        field("name", text(None)),
    ]);
    let bytes: Vec<usize> = tree
        .validate_form_body()
        .unwrap()
        .fields
        .iter()
        .map(|f| f.bytes)
        .collect();
    // hidden 0; checkbox `ok=on&`; single choice name+2+64; multiple one `many=v&` per
    // option; text name+2+12*200.
    assert_eq!(bytes, [0, 6, 69, 8 + 9, 2_406]);
}

#[test]
fn the_definition_ignores_presentation_and_normalizes_defaults() {
    let tree = body(vec![field("name", text(None))]);
    let mut relabelled_help = tree.clone();
    if let BlockKind::FormField {
        help, label_hidden, ..
    } = &mut relabelled_help.blocks[0].kind
    {
        *help = "We never share it.".to_owned();
        *label_hidden = true;
    }
    assert_eq!(definition_of(&tree), definition_of(&relabelled_help));
    // An explicit default is the same rule as the default left out.
    assert_eq!(
        definition_of(&tree),
        definition_of(&body(vec![field("name", text(Some(200)))]))
    );
    assert_ne!(
        definition_of(&tree),
        definition_of(&body(vec![field("name", text(Some(100)))]))
    );
    assert_eq!(definition_key("0193", 3), "0193:3");
}

#[test]
fn settings_defaults_and_rules() {
    let defaults = FormSettings::from_json(serde_json::json!({})).unwrap();
    assert_eq!(defaults, FormSettings::default());
    assert_eq!(defaults.retention, Retention::Days(180));
    assert_eq!(defaults.antispam.min_seconds, 3);
    defaults.validate(0).unwrap();

    let round = serde_json::to_value(&defaults).unwrap();
    assert_eq!(round["retention"], serde_json::json!({"days": 180}));
    assert_eq!(FormSettings::from_json(round).unwrap(), defaults);

    let until =
        FormSettings::from_json(serde_json::json!({"retention": "until_delivered"})).unwrap();
    assert!(
        until
            .validate(0)
            .unwrap_err()
            .to_string()
            .contains("action")
    );
    until.validate(1).unwrap();

    for bad in [
        serde_json::json!({"retention": {"days": 0}}),
        serde_json::json!({"success_message": " "}),
        serde_json::json!({"antispam": {"challenge": "no-slash"}}),
        serde_json::json!({"antispam": {"rate": {"per_minute": 0}}}),
    ] {
        let parsed = FormSettings::from_json(bad.clone()).unwrap();
        assert!(parsed.validate(0).is_err(), "{bad}");
    }
    assert!(FormSettings::from_json(serde_json::json!({"sucess_message": "typo"})).is_err());
}

#[test]
fn form_types_are_the_schema_names() {
    assert_eq!(
        FORM_TYPES,
        [
            "Form",
            "FormDefinition",
            "FormSubmission",
            "FormDelivery",
            "FormUsage"
        ]
    );
    assert_eq!(FormStatus::parse("open"), Some(FormStatus::Open));
    assert_eq!(FormStatus::Closed.as_str(), "closed");
    assert_eq!(FormStatus::parse("trashed"), None);
}
