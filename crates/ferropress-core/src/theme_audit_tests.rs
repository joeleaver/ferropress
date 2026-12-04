//! What [`stage`] and [`stage_tie`] put into a transaction. Writing and reading rows
//! against a real store is tested where a store is at hand (`ferropress-http`'s
//! admin tests, through `AuthedUser::actor`).

use super::*;
use crate::actor::Credential;
use crate::txn::TxnOp;

fn token_actor() -> Actor {
    Actor {
        user: ObjectId(7),
        name: "Ann".to_owned(),
        credential: Credential::Token(TokenRef {
            id: ObjectId(42),
            hint: "fpat_k3J9xQ…".to_owned(),
        }),
    }
}

#[test]
fn every_action_round_trips_through_its_stored_name() {
    for action in ThemeAction::ALL {
        assert_eq!(ThemeAction::parse(action.as_str()), Some(action));
    }
    assert_eq!(ThemeAction::parse("purge"), None);
}

#[test]
fn a_staged_row_names_its_author_and_token_and_links_the_author() {
    let mut tx = Transaction::new();
    let change = ThemeChange {
        theme_id: "minimal".to_owned(),
        action: ThemeAction::Write,
        paths: vec!["templates/base.html".to_owned()],
        target: ChangeTarget::Draft(ObjectId(3)),
    };
    let row = stage(&mut tx, &token_actor(), &change, 1_000);
    assert_eq!(row, RowRef::Created { op: 0 });
    assert!(tx.validate().is_ok());

    let [
        TxnOp::Create { type_name, fields },
        TxnOp::Link {
            type_name: link_type,
            from,
            field,
            to,
        },
    ] = tx.ops()
    else {
        panic!("expected a create and its author link, got {:?}", tx.ops());
    };
    assert_eq!(type_name.as_str(), THEME_CHANGE_TYPE);
    let field_of = |k: &str| fields.get(k).cloned();
    assert_eq!(field_of("author_name"), Some(Value::String("Ann".into())));
    assert_eq!(
        field_of("via_token"),
        Some(Value::String("42:fpat_k3J9xQ…".into()))
    );
    assert_eq!(field_of("action"), Some(Value::String("write".into())));
    assert_eq!(field_of("revision"), Some(Value::U64(0)));
    assert_eq!(field_of("draft"), Some(Value::U64(3)));
    assert_eq!(field_of("at"), Some(Value::DateTime(1_000)));
    assert_eq!(
        field_of("paths"),
        Some(Value::Json(serde_json::json!(["templates/base.html"])))
    );

    assert_eq!(link_type.as_str(), THEME_CHANGE_TYPE);
    assert_eq!((*from, field.as_str()), (row, AUTHOR_FIELD));
    assert_eq!(*to, RowRef::Existing(ObjectId(7)));
}

#[test]
fn a_change_that_made_a_revision_records_it_and_no_draft() {
    let mut tx = Transaction::new();
    let change = ThemeChange {
        theme_id: "minimal".to_owned(),
        action: ThemeAction::Revert,
        paths: vec![],
        target: ChangeTarget::Revision(37),
    };
    let actor = Actor {
        credential: Credential::Session,
        ..token_actor()
    };
    stage(&mut tx, &actor, &change, 0);
    let TxnOp::Create { fields, .. } = &tx.ops()[0] else {
        panic!("expected a create");
    };
    assert_eq!(fields.get("revision"), Some(&Value::U64(37)));
    assert_eq!(fields.get("draft"), Some(&Value::U64(0)));
    assert_eq!(fields.get("via_token"), Some(&Value::String(String::new())));
}

#[test]
fn a_tie_is_guarded_on_the_row_being_untied() {
    let mut tx = Transaction::new();
    stage_tie(&mut tx, &[ObjectId(5), ObjectId(6)], 14);
    assert_eq!(tx.len(), 2);
    for (op, id) in tx.ops().iter().zip([5, 6]) {
        let TxnOp::Update {
            id: row,
            patch,
            guard: Some(guard),
            ..
        } = op
        else {
            panic!("expected a guarded update, got {op:?}");
        };
        assert_eq!(*row, ObjectId(id));
        assert_eq!(patch.get("revision"), Some(&Value::U64(14)));
        assert_eq!(
            guard.fields(),
            &[("revision".to_owned(), GuardValue::U64(0))]
        );
    }
}
