//! `RhypeStore::transaction` over the engine's `WriteTxn`.
//!
//! The port's [`Transaction`] maps one to one onto a `WriteTxn`: each create,
//! update and delete is staged in order, a guarded one as `update_if` /
//! `delete_if` with an [`ObjectGuard`] that compares the row's current fields
//! with the guard's values. The engine decides each guard inside the committing
//! transaction and pins the row into its conflict set, so a concurrent write to
//! a guarded row makes this commit retry from a fresh snapshot (and the guard
//! is decided again) rather than land on a stale read. A guard that rejects, or
//! finds its row gone, aborts the whole transaction with
//! `TransactionGuardRejected { op }`, which becomes `Conflict::Guard { op }`.
//!
//! The engine already retries a conflicted commit (64 attempts), so this
//! adapter adds no retry of its own.

use std::sync::Arc;

use rhypedb_engine::database::{Database, GuardView, TxnOpResult};
use rhypedb_engine::error::EngineError;
use rhypedb_engine::object::Value as DbValue;

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::txn::{
    Conflict, Guard, GuardValue, GuardedField, RowRef, Transaction, TxnCommitted, TxnOp,
    check_guard, txn_error,
};
use ferropress_core::value::ObjectId;
use ferropress_schema_sdl::FieldKind;

use crate::{AdapterError, convert};

/// Refuse a guarded operation on a type the schema lacks (`NotFound`, as an
/// unguarded one gets from the engine and the remote store gives either way),
/// then a malformed guard ([`check_guard`]).
fn check_guarded(type_name: &str, guard: &Guard) -> CoreResult<()> {
    let schema_err = |e: String| CoreError::Store(format!("canonical schema failed to parse: {e}"));
    if !ferropress_schema_sdl::has_type(type_name).map_err(schema_err)? {
        return Err(CoreError::NotFound {
            type_name: type_name.to_owned(),
            id: 0,
        });
    }
    check_guard(type_name, guard, |field| {
        Ok(
            match ferropress_schema_sdl::field_kind(type_name, field).map_err(schema_err)? {
                None => GuardedField::Missing,
                Some(FieldKind::Scalar(s)) => GuardedField::Scalar(s.name()),
                Some(_) => GuardedField::NotScalar,
            },
        )
    })
}

/// Whether a stored value equals a guard value. Types are already checked to
/// agree, so a different variant (an unset field reads as absent or `Null`)
/// simply does not match.
fn matches(stored: Option<&DbValue>, want: &GuardValue) -> bool {
    match (stored, want) {
        (Some(DbValue::String(a)), GuardValue::String(b)) => a == b,
        (Some(DbValue::U32(a)), GuardValue::U32(b)) => a == b,
        (Some(DbValue::U64(a)), GuardValue::U64(b)) => a == b,
        (Some(DbValue::I32(a)), GuardValue::I32(b)) => a == b,
        (Some(DbValue::I64(a)), GuardValue::I64(b)) => a == b,
        (Some(DbValue::Bool(a)), GuardValue::Bool(b)) => a == b,
        _ => false,
    }
}

/// The engine guard for a port guard: every field equal.
fn holds(guard: &Guard, view: &GuardView<'_>) -> bool {
    let fields = view.fields();
    guard
        .fields()
        .iter()
        .all(|(field, want)| matches(fields.get(field), want))
}

/// An engine guard, boxed so each guarded operation can own one for the life
/// of the `WriteTxn` that borrows it.
type BoxedGuard<'g> = Box<dyn Fn(&GuardView<'_>) -> bool + 'g>;

/// Validate, stage and commit `txn` (blocking: run it on a blocking thread).
pub(crate) fn commit(db: &Arc<Database>, txn: Transaction) -> CoreResult<TxnCommitted> {
    txn.validate()?;
    for op in txn.ops() {
        if let TxnOp::Update {
            type_name,
            guard: Some(g),
            ..
        }
        | TxnOp::Delete {
            type_name,
            guard: Some(g),
            ..
        } = op
        {
            check_guarded(type_name.as_str(), g)?;
        }
    }

    // The guards the engine borrows for the life of the `WriteTxn`, one per
    // guarded operation, made before it.
    let guards: Vec<Option<BoxedGuard<'_>>> = txn
        .ops()
        .iter()
        .map(|op| match op {
            TxnOp::Update { guard: Some(g), .. } | TxnOp::Delete { guard: Some(g), .. } => {
                Some(Box::new(move |view: &GuardView<'_>| holds(g, view)) as BoxedGuard<'_>)
            }
            _ => None,
        })
        .collect();

    // The id each create will give its row, by operation index, for the links
    // that name it (`validate` has checked each names an earlier create).
    let mut created: Vec<Option<u64>> = vec![None; txn.len()];
    let id_of = |created: &[Option<u64>], r: &RowRef| match *r {
        RowRef::Existing(ObjectId(id)) => id,
        RowRef::Created { op } => created[op].expect("validated: an earlier create"),
    };

    let mut tx = db.write_txn();
    for (at, (op, guard)) in txn.ops().iter().zip(&guards).enumerate() {
        match (op, guard) {
            (TxnOp::Create { type_name, fields }, _) => {
                created[at] =
                    Some(tx.create(type_name.as_str(), convert::to_db_fields(fields.clone())));
            }
            (
                TxnOp::Link {
                    type_name,
                    from,
                    field,
                    to,
                },
                _,
            ) => {
                tx.link(
                    type_name.as_str(),
                    id_of(&created, from),
                    field,
                    id_of(&created, to),
                    None,
                );
            }
            (
                TxnOp::Update {
                    type_name,
                    id,
                    patch,
                    ..
                },
                Some(g),
            ) => {
                tx.update_if(
                    type_name.as_str(),
                    id.0,
                    convert::to_db_fields(patch.clone()),
                    g.as_ref(),
                );
            }
            (
                TxnOp::Update {
                    type_name,
                    id,
                    patch,
                    ..
                },
                None,
            ) => {
                tx.update(
                    type_name.as_str(),
                    id.0,
                    convert::to_db_fields(patch.clone()),
                );
            }
            (TxnOp::Delete { type_name, id, .. }, Some(g)) => {
                tx.delete_if(type_name.as_str(), id.0, g.as_ref());
            }
            (TxnOp::Delete { type_name, id, .. }, None) => {
                tx.delete(type_name.as_str(), id.0);
            }
        }
    }

    let done = tx.commit().map_err(|e| match e {
        EngineError::TransactionGuardRejected { op } => CoreError::Conflict(Conflict::Guard { op }),
        other => txn_error(AdapterError::from(other).into()),
    })?;
    Ok(TxnCommitted {
        created: done
            .results
            .iter()
            .filter_map(|r| match r {
                TxnOpResult::Created(obj) => Some(ObjectId(obj.id)),
                _ => None,
            })
            .collect(),
    })
}
