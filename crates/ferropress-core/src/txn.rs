//! Guarded multi-row write transactions: the input and output of
//! [`RhypeStore::transaction`](crate::store::RhypeStore::transaction).
//!
//! A [`Transaction`] is an ordered list of creates, updates and deletes, on rows
//! of any types, that the store commits as one: every write or none of them, at
//! one commit, so a reader never sees part of it and a crash never leaves part
//! of it behind. Each operation sees the rows as the earlier operations left
//! them.
//!
//! # Guards
//!
//! An update or delete may carry a [`Guard`]: field values the row must still
//! hold when the transaction commits ("ThemeState 4 still has `rev == 36`").
//! The store decides every guard inside the committing transaction, against
//! the row as that transaction reads it, so a write that commits after the
//! caller read the row and before this transaction commits always fails it: a
//! guard can never pass on a stale read. A guard that does not hold, or whose
//! row is gone, aborts the WHOLE transaction with
//! [`CoreError::Conflict`]`(`[`Conflict::Guard`]`)`, naming the operation.
//!
//! **"No row has key K yet"** is expressed with a `@unique` field: create the
//! row that carries K. If another writer already holds K, or commits it first,
//! the transaction fails with [`Conflict::Unique`]. This is the only absence
//! check the store can decide atomically (a scan for "no matching row" would
//! not see a row a concurrent writer is about to commit), so it is the one the
//! port offers.
//!
//! So two writers racing to apply transactions guarded on the same row or
//! unique value cannot both win: exactly one commits, and the other gets
//! `Conflict`, re-reads, and decides again. A `Conflict` always means nothing
//! was written.
//!
//! Every other failure of an operation (an unguarded update of a missing row
//! is `NotFound`, a wrongly typed value is `TypeMismatch`, ...) also aborts the
//! whole transaction with that operation's own error, and nothing is written.
//!
//! # Change events
//!
//! Subscribers see one change event per row the transaction changed, all at
//! the transaction's commit, delivered only once it has committed.

use std::fmt;

use crate::error::{CoreError, Result};
use crate::value::{FieldMap, ObjectId, TypeName};

/// The most operations one transaction may hold. Both adapters refuse a larger
/// one with [`CoreError::Validation`] before anything is sent or staged (it is
/// rhypedb-server's own cap, kept for the embedded store too so the two never
/// differ).
pub const MAX_TXN_OPS: usize = 10_000;

/// A value a [`Guard`] compares a field with. Only types whose equality is
/// exact and identical in every adapter are offered: no floats, no JSON, no
/// bytes, no timestamps, no null.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardValue {
    String(String),
    U32(u32),
    U64(u64),
    I32(i32),
    I64(i64),
    Bool(bool),
}

impl GuardValue {
    /// The engine's name for the value's type (`String`, `u64`, `Bool`, ...),
    /// as both adapters' type-mismatch messages spell it.
    pub fn type_name(&self) -> &'static str {
        match self {
            GuardValue::String(_) => "String",
            GuardValue::U32(_) => "u32",
            GuardValue::U64(_) => "u64",
            GuardValue::I32(_) => "i32",
            GuardValue::I64(_) => "i64",
            GuardValue::Bool(_) => "Bool",
        }
    }
}

impl fmt::Display for GuardValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GuardValue::String(s) => write!(f, "{s:?}"),
            GuardValue::U32(n) => write!(f, "{n}"),
            GuardValue::U64(n) => write!(f, "{n}"),
            GuardValue::I32(n) => write!(f, "{n}"),
            GuardValue::I64(n) => write!(f, "{n}"),
            GuardValue::Bool(b) => write!(f, "{b}"),
        }
    }
}

/// What a guarded row must still hold for its operation (and so the whole
/// transaction) to apply: every listed field equal to its value. A field must
/// be a scalar of the value's exact type in the schema; anything else is
/// refused before the transaction runs (an unknown field as `Store`, a type
/// that does not match as `TypeMismatch`), never treated as a failed guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    fields: Vec<(String, GuardValue)>,
}

impl Guard {
    /// The row's `field` must equal `value`.
    pub fn field_eq(field: impl Into<String>, value: GuardValue) -> Self {
        Self {
            fields: vec![(field.into(), value)],
        }
    }

    /// And its `field` must equal `value` too.
    pub fn and_eq(mut self, field: impl Into<String>, value: GuardValue) -> Self {
        self.fields.push((field.into(), value));
        self
    }

    /// The `(field, value)` pairs, all of which must hold.
    pub fn fields(&self) -> &[(String, GuardValue)] {
        &self.fields
    }
}

/// One operation of a [`Transaction`].
#[derive(Debug, Clone)]
pub enum TxnOp {
    /// Create a row, as [`RhypeStore::create`](crate::store::RhypeStore::create)
    /// does.
    Create {
        type_name: TypeName,
        fields: FieldMap,
    },
    /// Patch a row's fields, as `update` does; with a guard, only if it holds.
    Update {
        type_name: TypeName,
        id: ObjectId,
        patch: FieldMap,
        guard: Option<Guard>,
    },
    /// Delete a row (and its `@on_delete` cascades), as `delete` does; with a
    /// guard, only if it holds.
    Delete {
        type_name: TypeName,
        id: ObjectId,
        guard: Option<Guard>,
    },
}

/// An ordered list of writes committed as one (see the module docs).
#[derive(Debug, Clone, Default)]
pub struct Transaction {
    ops: Vec<TxnOp>,
}

impl Transaction {
    /// An empty transaction. Committing it writes nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a row of `type_name`. Its id is in [`TxnCommitted::created`].
    pub fn create(&mut self, type_name: impl Into<TypeName>, fields: FieldMap) -> &mut Self {
        self.ops.push(TxnOp::Create {
            type_name: type_name.into(),
            fields,
        });
        self
    }

    /// Patch row `id`. A missing row fails the transaction with `NotFound`.
    pub fn update(
        &mut self,
        type_name: impl Into<TypeName>,
        id: ObjectId,
        patch: FieldMap,
    ) -> &mut Self {
        self.push_update(type_name.into(), id, patch, None)
    }

    /// Patch row `id` if `guard` holds on it; otherwise (or if it is gone) the
    /// transaction fails with [`Conflict::Guard`].
    pub fn update_if(
        &mut self,
        type_name: impl Into<TypeName>,
        id: ObjectId,
        patch: FieldMap,
        guard: Guard,
    ) -> &mut Self {
        self.push_update(type_name.into(), id, patch, Some(guard))
    }

    fn push_update(
        &mut self,
        type_name: TypeName,
        id: ObjectId,
        patch: FieldMap,
        guard: Option<Guard>,
    ) -> &mut Self {
        self.ops.push(TxnOp::Update {
            type_name,
            id,
            patch,
            guard,
        });
        self
    }

    /// Delete row `id`. A missing row fails the transaction with `NotFound`.
    pub fn delete(&mut self, type_name: impl Into<TypeName>, id: ObjectId) -> &mut Self {
        self.ops.push(TxnOp::Delete {
            type_name: type_name.into(),
            id,
            guard: None,
        });
        self
    }

    /// Delete row `id` if `guard` holds on it; otherwise (or if it is gone) the
    /// transaction fails with [`Conflict::Guard`].
    pub fn delete_if(
        &mut self,
        type_name: impl Into<TypeName>,
        id: ObjectId,
        guard: Guard,
    ) -> &mut Self {
        self.ops.push(TxnOp::Delete {
            type_name: type_name.into(),
            id,
            guard: Some(guard),
        });
        self
    }

    /// The operations, in order.
    pub fn ops(&self) -> &[TxnOp] {
        &self.ops
    }

    /// The number of operations.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// Whether there are no operations.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Refuse a transaction past [`MAX_TXN_OPS`]. Adapters call this before
    /// doing anything else.
    pub fn check_size(&self) -> Result<()> {
        if self.ops.len() > MAX_TXN_OPS {
            return Err(CoreError::Validation(format!(
                "transaction has {} operations (max {MAX_TXN_OPS})",
                self.ops.len()
            )));
        }
        Ok(())
    }
}

/// A committed transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnCommitted {
    /// The id of each row the transaction created, in operation order.
    pub created: Vec<ObjectId>,
}

/// Why a transaction lost: the state it was built on moved. Nothing was
/// written; re-read and decide again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conflict {
    /// The guard of operation `op` (its index in the transaction) did not
    /// hold, or its row was gone.
    Guard { op: usize },
    /// A create or update set a `@unique` field to a value another row
    /// already holds.
    Unique { type_name: String, field: String },
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Conflict::Guard { op } => write!(
                f,
                "the guard of operation {op} did not hold (its row changed or is gone)"
            ),
            Conflict::Unique { type_name, field } => {
                write!(f, "{type_name}.{field} is already taken")
            }
        }
    }
}

/// The error a transaction reports for an operation's error: a `@unique`
/// violation is a lost race (the module docs, "No row has key K yet"), so it
/// becomes [`Conflict::Unique`]; everything else is unchanged. Both adapters
/// map their transaction errors through this, so they report identically.
pub fn txn_error(e: CoreError) -> CoreError {
    match e {
        CoreError::UniqueViolation { type_name, field } => {
            CoreError::Conflict(Conflict::Unique { type_name, field })
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unique_violation_becomes_a_conflict_and_nothing_else_changes() {
        let e = txn_error(CoreError::UniqueViolation {
            type_name: "ThemeRevision".into(),
            field: "key".into(),
        });
        assert!(matches!(
            e,
            CoreError::Conflict(Conflict::Unique { ref type_name, ref field })
                if type_name == "ThemeRevision" && field == "key"
        ));
        let e = txn_error(CoreError::NotFound {
            type_name: "Post".into(),
            id: 3,
        });
        assert!(matches!(e, CoreError::NotFound { id: 3, .. }));
    }

    #[test]
    fn the_size_cap_is_enforced() {
        let mut tx = Transaction::new();
        for _ in 0..MAX_TXN_OPS {
            tx.delete("Post", ObjectId(1));
        }
        assert!(tx.check_size().is_ok());
        tx.delete("Post", ObjectId(1));
        assert!(matches!(tx.check_size(), Err(CoreError::Validation(_))));
    }

    #[test]
    fn guards_accumulate_in_order() {
        let g = Guard::field_eq("rev", GuardValue::U64(3))
            .and_eq("theme_id", GuardValue::String("t".into()));
        assert_eq!(
            g.fields(),
            &[
                ("rev".to_owned(), GuardValue::U64(3)),
                ("theme_id".to_owned(), GuardValue::String("t".into())),
            ]
        );
    }
}
