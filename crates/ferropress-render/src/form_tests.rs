//! A form's HTML: the documented markup, every control, a closed form, a form shown again
//! with what was posted, and the embeds that render nothing.

use std::collections::BTreeMap;

use ferropress_core::block::{ChoiceDisplay, ChoiceOption};
use ferropress_core::forms::honeypot_name;
use ferropress_core::{Block, BlockKind, BlockTree, FieldControl, InlineRun};

use crate::{
    EmbeddedForm, Embeds, FormFill, NoCustomBlocks, RenderMode, Typography, render, render_embeds,
    render_form,
};

const UUID: &str = "0193a4b2-7c1e-7000-8000-00000000abcd";

fn block(uid: &str, kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: uid.to_owned(),
        kind,
        style: None,
        children,
    }
}

fn para(text: &str) -> Block {
    block(
        "p",
        BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        vec![],
    )
}

fn field(name: &str, label: &str, required: bool, control: FieldControl) -> Block {
    block(
        name,
        BlockKind::FormField {
            name: name.to_owned(),
            label: label.to_owned(),
            label_hidden: false,
            help: String::new(),
            required,
            control,
        },
        vec![],
    )
}

fn submit(label: &str) -> Block {
    block(
        "s",
        BlockKind::FormSubmit {
            label: label.to_owned(),
        },
        vec![],
    )
}

fn embed(uid: &str) -> Block {
    block(
        uid,
        BlockKind::FormEmbed {
            form: UUID.to_owned(),
        },
        vec![],
    )
}

fn form(body: Vec<Block>) -> EmbeddedForm {
    EmbeddedForm {
        uuid: UUID.to_owned(),
        version: 3,
        open: true,
        closed_message: "This form is closed.".to_owned(),
        body: BlockTree::from_blocks(body),
    }
}

fn forms(form: EmbeddedForm) -> BTreeMap<String, EmbeddedForm> {
    BTreeMap::from([(form.uuid.clone(), form)])
}

fn page(blocks: Vec<Block>, forms: &BTreeMap<String, EmbeddedForm>, path: Option<&str>) -> String {
    let embeds = Embeds {
        custom: &NoCustomBlocks,
        forms,
        page_path: path,
        id_prefix: "",
        typography: Typography::AsTyped,
        frames: crate::EmbedFrames::Shown,
    };
    render_embeds(
        &BlockTree::from_blocks(blocks),
        RenderMode::Publish,
        &embeds,
    )
    .into_string()
}

fn email() -> FieldControl {
    FieldControl::Email {
        placeholder: String::new(),
    }
}

#[test]
fn an_embedded_form_renders_the_documented_markup() {
    let mut email_field = field("email", "Your email", true, email());
    if let BlockKind::FormField { help, .. } = &mut email_field.kind {
        "We never share it.".clone_into(help);
    }
    let known = forms(form(vec![email_field, submit("Subscribe")]));
    let out = page(vec![embed("e1")], &known, Some("/about"));
    let hp = honeypot_name(UUID);
    assert_eq!(
        out,
        format!(
            "<form class=\"fp-form\" method=\"post\" action=\"/_fp/forms/{UUID}\" \
             data-fp-form=\"{UUID}\" data-fp-form-v=\"3\">\
             <input type=\"hidden\" name=\"fp_from\" value=\"/about\">\
             <input type=\"hidden\" name=\"fp_v\" value=\"3\">\
             <div class=\"fp-field fp-field--email\" data-fp-field=\"email\">\
             <label class=\"fp-field__label\" for=\"f-e1-email\">Your email\
             <span class=\"fp-field__required\" aria-hidden=\"true\">*</span></label>\
             <input class=\"fp-field__input\" type=\"email\" id=\"f-e1-email\" name=\"email\" \
             required aria-describedby=\"f-e1-email-help f-e1-email-err\" maxlength=\"254\" \
             autocomplete=\"email\">\
             <p class=\"fp-field__help\" id=\"f-e1-email-help\">We never share it.</p>\
             <p class=\"fp-field__error\" id=\"f-e1-email-err\" data-fp-field-error hidden></p>\
             </div>\
             <button class=\"fp-form__submit\" type=\"submit\">Subscribe</button>\
             <div class=\"fp-form__hp\" aria-hidden=\"true\" style=\"position:absolute;\
             left:-10000px;top:auto;width:1px;height:1px;overflow:hidden\">\
             <label for=\"f-e1-{hp}\">Leave this box empty</label>\
             <input type=\"text\" id=\"f-e1-{hp}\" name=\"{hp}\" value=\"\" tabindex=\"-1\" \
             autocomplete=\"off\" maxlength=\"1000\"></div>\
             <div class=\"fp-form__status\" data-fp-form-status role=\"status\" \
             aria-live=\"polite\"></div></form>\
             <script type=\"module\" src=\"/_fp/forms.js\"></script>"
        )
    );
}

#[test]
fn a_form_in_a_layout_cell_renders_inside_the_cell() {
    let known = forms(form(vec![submit("Go")]));
    let cell = block(
        "c",
        BlockKind::Cell {
            size: None,
            size_medium: None,
            size_narrow: None,
            align: None,
        },
        vec![embed("e2")],
    );
    let out = page(
        vec![block("l", BlockKind::layout(), vec![cell])],
        &known,
        None,
    );
    assert!(
        out.starts_with("<div class=\"fp-layout\" data-stack=\"narrow\"><div class=\"fp-cell\"><form class=\"fp-form\""),
        "{out}"
    );
    assert!(out.ends_with("</script></div></div>"), "{out}");
    // No page path: no `fp_from`.
    assert!(!out.contains("fp_from"), "{out}");
}

#[test]
fn an_embed_nothing_resolves_renders_nothing() {
    // No resolver (the plain entry points), an unknown form, and a trashed one (which the
    // caller leaves out) all render nothing around the page's own content.
    let tree = vec![para("before"), embed("e"), para("after")];
    assert_eq!(
        render(&BlockTree::from_blocks(tree.clone()), RenderMode::Publish).into_string(),
        "<p>before</p><p>after</p>"
    );
    assert_eq!(
        page(tree, &BTreeMap::new(), Some("/x")),
        "<p>before</p><p>after</p>"
    );
}

#[test]
fn fields_outside_a_form_and_forms_inside_a_form_render_nothing() {
    // A field or a submit button in a post's own body would post nowhere.
    assert_eq!(
        page(
            vec![field("email", "E", false, email()), submit("Go")],
            &BTreeMap::new(),
            None
        ),
        ""
    );
    // A form whose body (against the save rules) embeds itself renders once.
    let known = forms(form(vec![embed("inner"), submit("Go")]));
    let out = page(vec![embed("outer")], &known, None);
    assert_eq!(out.matches("<form").count(), 1, "{out}");
}

#[test]
fn a_closed_form_is_disabled_with_its_closed_message_and_no_script() {
    let mut closed = form(vec![field("email", "Email", true, email()), submit("Go")]);
    closed.open = false;
    let out = page(vec![embed("e")], &forms(closed), Some("/about"));
    assert!(
        out.starts_with(&format!(
            "<form class=\"fp-form fp-form--closed\" data-fp-form=\"{UUID}\" \
             data-fp-form-v=\"3\" data-fp-form-closed>"
        )),
        "{out}"
    );
    for absent in ["method=", "action=", "fp_from", "fp_v", "fp_hp_", "<script"] {
        assert!(!out.contains(absent), "{absent} in {out}");
    }
    assert!(out.contains("required disabled"), "{out}");
    assert!(
        out.contains("type=\"submit\" disabled>Go</button>"),
        "{out}"
    );
    assert!(
        out.ends_with("aria-live=\"polite\">This form is closed.</div></form>"),
        "{out}"
    );
}

#[test]
fn every_control_renders_its_browser_checks() {
    let options = vec![
        ChoiceOption {
            value: "a".into(),
            label: "Apple".into(),
        },
        ChoiceOption {
            value: "b".into(),
            label: "B & B".into(),
        },
    ];
    let choice = |display, multiple| FieldControl::Choice {
        options: options.clone(),
        display,
        multiple,
        min_choices: None,
        max_choices: None,
    };
    let body = vec![
        field(
            "name",
            "Name",
            false,
            FieldControl::Text {
                placeholder: "Ada".into(),
                min_len: Some(2),
                max_len: None,
                autocomplete: Some("name".into()),
            },
        ),
        field(
            "msg",
            "Message",
            true,
            FieldControl::Textarea {
                placeholder: String::new(),
                rows: Some(6),
                min_len: None,
                max_len: Some(500),
            },
        ),
        field(
            "qty",
            "Qty",
            false,
            FieldControl::Number {
                min: Some(1.0),
                max: Some(9.5),
                step: None,
            },
        ),
        field(
            "day",
            "Day",
            false,
            FieldControl::Date {
                min: Some("2026-01-01".into()),
                max: None,
            },
        ),
        field("ok", "I agree", true, FieldControl::Checkbox {}),
        field("one", "One", true, choice(ChoiceDisplay::Select, false)),
        field("many", "Many", false, choice(ChoiceDisplay::Select, true)),
        field("pick", "Pick", true, choice(ChoiceDisplay::Radios, false)),
        field(
            "tags",
            "Tags",
            true,
            choice(ChoiceDisplay::Checkboxes, true),
        ),
        field(
            "src",
            "Source",
            false,
            FieldControl::Hidden { value: "ad".into() },
        ),
    ];
    let out = page(vec![embed("k")], &forms(form(body)), None);
    for expected in [
        "type=\"text\" id=\"f-k-name\" name=\"name\" aria-describedby=\"f-k-name-err\" \
         minlength=\"2\" maxlength=\"200\" placeholder=\"Ada\" autocomplete=\"name\">",
        "<textarea class=\"fp-field__input\" id=\"f-k-msg\" name=\"msg\" required \
         aria-describedby=\"f-k-msg-err\" rows=\"6\" maxlength=\"500\"></textarea>",
        "type=\"number\" id=\"f-k-qty\" name=\"qty\" aria-describedby=\"f-k-qty-err\" \
         min=\"1\" max=\"9.5\" step=\"any\">",
        "type=\"date\" id=\"f-k-day\" name=\"day\" aria-describedby=\"f-k-day-err\" \
         min=\"2026-01-01\">",
        // A checkbox puts its input before its label.
        "<input class=\"fp-field__input\" type=\"checkbox\" value=\"on\" id=\"f-k-ok\" \
         name=\"ok\" required aria-describedby=\"f-k-ok-err\"><label class=\"fp-field__label\" \
         for=\"f-k-ok\">I agree",
        "<select class=\"fp-field__input\" id=\"f-k-one\" name=\"one\" required \
         aria-describedby=\"f-k-one-err\"><option value=\"\">Choose…</option>\
         <option value=\"a\">Apple</option><option value=\"b\">B &amp; B</option></select>",
        "name=\"many\" aria-describedby=\"f-k-many-err\" multiple><option value=\"a\">",
        "<fieldset class=\"fp-field fp-field--choice\" data-fp-field=\"pick\" \
         aria-describedby=\"f-k-pick-err\"><legend class=\"fp-field__label\">Pick",
        "<label class=\"fp-field__option\"><input class=\"fp-field__input\" type=\"radio\" \
         id=\"f-k-pick-1\" name=\"pick\" value=\"a\" required> Apple</label>",
        // A group of checkboxes carries no `required`: on each box it would require all.
        "type=\"checkbox\" id=\"f-k-tags-2\" name=\"tags\" value=\"b\"> B &amp; B</label>",
    ] {
        assert!(out.contains(expected), "missing {expected}\nin {out}");
    }
    // A hidden field's value is the server's to store; nothing of it is in the page.
    assert!(
        !out.contains("name=\"src\"") && !out.contains("value=\"ad\""),
        "{out}"
    );
}

#[test]
fn a_form_shown_again_keeps_what_was_posted_and_shows_the_errors() {
    let body = vec![
        field("email", "Email", true, email()),
        field(
            "msg",
            "Message",
            false,
            FieldControl::Textarea {
                placeholder: String::new(),
                rows: None,
                min_len: None,
                max_len: None,
            },
        ),
        field("ok", "Agree", false, FieldControl::Checkbox {}),
        submit("Send"),
    ];
    let fill = FormFill {
        values: BTreeMap::from([
            ("email".to_owned(), vec!["not-an-\"email".to_owned()]),
            ("msg".to_owned(), vec!["<b>hi</b>".to_owned()]),
            ("ok".to_owned(), vec!["on".to_owned()]),
        ]),
        errors: BTreeMap::from([("email".to_owned(), "Enter an email address.".to_owned())]),
        status: Some("Check the fields marked.".to_owned()),
    };
    let embeds = Embeds {
        page_path: Some("/contact"),
        ..Embeds::none()
    };
    let out =
        render_form(&form(body), "r", RenderMode::Publish, &embeds, Some(&fill)).into_string();
    for expected in [
        "id=\"f-r-email\" name=\"email\" required aria-invalid=\"true\" \
         aria-describedby=\"f-r-email-err\" maxlength=\"254\" autocomplete=\"email\" \
         value=\"not-an-&quot;email\">",
        "<p class=\"fp-field__error\" id=\"f-r-email-err\" data-fp-field-error>\
         Enter an email address.</p>",
        ">&lt;b&gt;hi&lt;/b&gt;</textarea>",
        "value=\"on\" id=\"f-r-ok\" name=\"ok\" aria-describedby=\"f-r-ok-err\" checked>",
        "<input type=\"hidden\" name=\"fp_from\" value=\"/contact\">",
        "aria-live=\"polite\">Check the fields marked.</div>",
    ] {
        assert!(out.contains(expected), "missing {expected}\nin {out}");
    }
    // The message field had no error: its slot stays hidden and empty.
    assert!(
        out.contains("id=\"f-r-msg-err\" data-fp-field-error hidden></p>"),
        "{out}"
    );
}

#[test]
fn what_an_author_wrote_is_escaped_and_an_unsafe_path_or_key_is_dropped() {
    let mut labelled = field("email", "<i>Mail</i>", false, email());
    if let BlockKind::FormField {
        help, label_hidden, ..
    } = &mut labelled.kind
    {
        "a \"b\" <c>".clone_into(help);
        *label_hidden = true;
    }
    let mut known = form(vec![labelled, submit("<Go>")]);
    known.uuid = UUID.to_owned();
    let out = page(
        vec![embed("x\"><script>")],
        &forms(known),
        Some("//evil.example/x"),
    );
    assert!(!out.contains("<i>") && !out.contains("<Go>"), "{out}");
    assert!(out.contains("&lt;i&gt;Mail&lt;/i&gt;"), "{out}");
    assert!(out.contains("a \"b\" &lt;c&gt;"), "{out}");
    assert!(out.contains("&lt;Go&gt;</button>"), "{out}");
    // The embed's uid keys the ids only through its safe characters.
    assert!(out.contains("id=\"f-xscript-email\""), "{out}");
    // A path that isn't on this site is not posted.
    assert!(!out.contains("fp_from"), "{out}");
    // A hidden label is still read: hidden from sight only.
    assert!(
        out.contains("for=\"f-xscript-email\" style=\"position:absolute;"),
        "{out}"
    );
}

/// A form's own text is curled when the site curls text, as the blocks around it are, and
/// nothing else is: not a name, a value or a placeholder, nor what a visitor typed or the
/// errors shown by it.
#[test]
fn a_forms_own_text_follows_the_sites_typography_and_its_values_do_not() {
    const TYPED: &str = "it's \"so\"";
    const CURLED: &str = "it\u{2019}s \u{201c}so\u{201d}";
    let options = || {
        vec![ChoiceOption {
            value: "it-s".to_owned(),
            label: TYPED.to_owned(),
        }]
    };
    let choice = |display| FieldControl::Choice {
        options: options(),
        display,
        multiple: false,
        min_choices: None,
        max_choices: None,
    };
    let mut text_field = field(
        "msg",
        TYPED,
        true,
        FieldControl::Email {
            placeholder: TYPED.to_owned(),
        },
    );
    if let BlockKind::FormField { help, .. } = &mut text_field.kind {
        TYPED.clone_into(help);
    }
    let body = vec![
        para(TYPED),
        text_field,
        field("pick", "Pick", false, choice(ChoiceDisplay::Select)),
        field("one", "One", false, choice(ChoiceDisplay::Radios)),
        submit(TYPED),
    ];
    let fill = FormFill {
        values: BTreeMap::from([("msg".to_owned(), vec![TYPED.to_owned()])]),
        errors: BTreeMap::from([("msg".to_owned(), format!("Error: {TYPED}"))]),
        status: Some(format!("Status: {TYPED}")),
    };
    let show = |form: &EmbeddedForm, typography| {
        let embeds = Embeds {
            typography,
            ..Embeds::none()
        };
        render_form(form, "r", RenderMode::Publish, &embeds, Some(&fill)).into_string()
    };
    let open = form(body);
    let out = show(&open, Typography::Texturized);
    for expected in [
        format!("<p>{CURLED}</p>"),
        format!("for=\"f-r-msg\">{CURLED}<span"),
        format!("id=\"f-r-msg-help\">{CURLED}</p>"),
        format!("<option value=\"it-s\">{CURLED}</option>"),
        format!("value=\"it-s\"> {CURLED}</label>"),
        format!("type=\"submit\">{CURLED}</button>"),
        "placeholder=\"it's &quot;so&quot;\"".to_owned(),
        "value=\"it's &quot;so&quot;\"".to_owned(),
        format!("data-fp-field-error>Error: {TYPED}</p>"),
        format!("aria-live=\"polite\">Status: {TYPED}</div>"),
    ] {
        assert!(out.contains(&expected), "{expected}\n{out}");
    }
    assert_eq!(out.matches(CURLED).count(), 6, "{out}");
    assert!(!show(&open, Typography::AsTyped).contains(CURLED));

    let closed = EmbeddedForm {
        open: false,
        closed_message: TYPED.to_owned(),
        ..open
    };
    let out = show(&closed, Typography::Texturized);
    assert!(
        out.contains(&format!("aria-live=\"polite\">{CURLED}</div>")),
        "{out}"
    );
}

/// Two bodies on one page may use the same block uid; their forms' ids still differ.
#[test]
fn an_id_prefix_tells_the_forms_of_two_bodies_apart() {
    let known = forms(form(vec![field("email", "Email", true, email())]));
    let show = |id_prefix| {
        let embeds = Embeds {
            forms: &known,
            id_prefix,
            ..Embeds::none()
        };
        let tree = BlockTree::from_blocks(vec![embed("form")]);
        render_embeds(&tree, RenderMode::Publish, &embeds).into_string()
    };
    for (prefix, key) in [("", "f-form-"), ("7-", "f-7-form-"), ("12-", "f-12-form-")] {
        let out = show(prefix);
        for part in ["for=\"", "id=\"", "aria-describedby=\""] {
            assert!(out.contains(&format!("{part}{key}email")), "{out}");
        }
    }
}

/// A parser drops the newline that opens a textarea, so a posted one is written twice.
#[test]
fn a_textarea_keeps_the_newline_its_value_starts_with() {
    let area = FieldControl::Textarea {
        placeholder: String::new(),
        rows: None,
        min_len: None,
        max_len: None,
    };
    let shown = form(vec![field("msg", "Message", false, area)]);
    for (value, expected) in [("\nhi", ">\n\nhi</textarea>"), ("hi", ">hi</textarea>")] {
        let fill = FormFill {
            values: BTreeMap::from([("msg".to_owned(), vec![value.to_owned()])]),
            ..FormFill::default()
        };
        let embeds = Embeds::none();
        let out = render_form(&shown, "r", RenderMode::Publish, &embeds, Some(&fill));
        assert!(out.as_str().contains(expected), "{}", out.as_str());
    }
}

/// The blocks between the fields render as they do anywhere: aligned, sized, styled.
#[test]
fn a_forms_prose_and_layouts_keep_their_alignment_size_and_style() {
    let mut prose = para("Join us");
    if let BlockKind::Paragraph {
        align, font_size, ..
    } = &mut prose.kind
    {
        *align = Some("center".to_owned());
        *font_size = Some("large".to_owned());
    }
    let mut cell = block(
        "c",
        BlockKind::cell(),
        vec![field("email", "Email", true, email())],
    );
    cell.style = Some("card".to_owned());
    let row = block("l", BlockKind::layout(), vec![cell]);
    let known = forms(form(vec![prose, row, submit("Go")]));
    let out = page(vec![embed("e1")], &known, None);
    assert!(
        out.contains("<p class=\"fp-text-center fp-size-large\">Join us</p>"),
        "{out}"
    );
    assert!(
        out.contains(
            "<div class=\"fp-cell fp-style-card\"><div class=\"fp-field fp-field--email\""
        ),
        "{out}"
    );
}
