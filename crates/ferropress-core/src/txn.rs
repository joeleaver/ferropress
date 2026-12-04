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
//! **One exception: an outcome the store cannot know.** A remote store whose
//! connection drops after the transaction was sent cannot tell whether it
//! committed, and fails it with `Unavailable` saying the write's outcome is
//! unknown. It may have committed in full (never in part). The caller must
//! re-read before deciding again, just as after a `Conflict`; it must not
//! assume nothing was written.
//!
//! # Links
//!
//! A [`TxnOp::Link`] sets a relation field in the same commit as the rows
//! around it, so a row and the link that says who wrote it can never be seen
//! (or survive a crash) apart. Either end is a [`RowRef`]: a row that already
//! exists, or a row an earlier create of the same transaction makes
//! ([`Transaction::create_row`] gives the reference). A missing source or
//! target fails the whole transaction with `NotFound`. A link is not guarded:
//! guard the rows it ties together instead.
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
/// rhypedb-server's own cap, kept for the embedded store too so the operation
/// count never decides differently). The remote store has limits the embedded
/// one does not (its `txn` module lists them): a request's size in bytes, and
/// the query language's integers, which stop at `i64::MAX`.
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

impl GuardValue {
    /// The name of the schema scalar type this value compares with exactly
    /// (`String`, `U64`, ...), as the schema's own scalar names spell it.
    pub fn scalar_name(&self) -> &'static str {
        match self {
            GuardValue::String(_) => "String",
            GuardValue::U32(_) => "U32",
            GuardValue::U64(_) => "U64",
            GuardValue::I32(_) => "I32",
            GuardValue::I64(_) => "I64",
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

/// What the canonical schema declares for a field a guard names. Core cannot
/// read the schema itself, so each adapter looks the field up and answers with
/// this for [`check_guard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardedField {
    /// The type has no such field.
    Missing,
    /// A scalar field, by its schema type name (`String`, `U64`, `F64`, ...).
    Scalar(&'static str),
    /// A relation or vector field, which no guard can compare.
    NotScalar,
}

/// Refuse a guard naming a field the type does not have (`Store`), or
/// comparing a field with a value of another type (`TypeMismatch`): that is the
/// caller's mistake, which must not pass for a lost race. `declared` looks a
/// field of `type_name` up in the canonical schema. Both adapters run every
/// guard through this before anything is staged or sent, so they refuse the
/// same guards with the same errors.
pub fn check_guard(
    type_name: &str,
    guard: &Guard,
    declared: impl Fn(&str) -> Result<GuardedField>,
) -> Result<()> {
    for (field, value) in guard.fields() {
        let detail = match declared(field)? {
            GuardedField::Missing => {
                return Err(CoreError::Store(format!(
                    "field not found: '{field}' on type '{type_name}'"
                )));
            }
            GuardedField::Scalar(name) if name == value.scalar_name() => continue,
            GuardedField::Scalar(name) => {
                format!("guard expects {name}, got {}", value.type_name())
            }
            GuardedField::NotScalar => format!(
                "guard needs a scalar field, got {} for a non-scalar field",
                value.type_name()
            ),
        };
        return Err(CoreError::TypeMismatch {
            type_name: String::new(),
            field: field.clone(),
            detail,
        });
    }
    Ok(())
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
    /// Link `from.field` (a relation of `type_name`) to `to`, as
    /// [`link`](crate::store::RhypeStore::link) does with no edge fields.
    Link {
        type_name: TypeName,
        from: RowRef,
        field: String,
        to: RowRef,
    },
}

/// A row an operation names: one that already exists, or the row made by the
/// create at operation index `op` of the same transaction (which must come
/// earlier). [`Transaction::create_row`] makes the second kind; one that names
/// no earlier create of its transaction is refused before anything is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRef {
    Existing(ObjectId),
    Created { op: usize },
}

impl From<ObjectId> for RowRef {
    fn from(id: ObjectId) -> Self {
        RowRef::Existing(id)
    }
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

    /// Create a row of `type_name`, as [`create`](Self::create) does, and give
    /// a [`RowRef`] that later operations of this transaction use to name it.
    pub fn create_row(&mut self, type_name: impl Into<TypeName>, fields: FieldMap) -> RowRef {
        let op = self.ops.len();
        self.create(type_name, fields);
        RowRef::Created { op }
    }

    /// Link `from.field`, a relation of `type_name`, to `to`. Either end may be
    /// a row created earlier in this transaction. A missing row at either end
    /// fails the transaction with `NotFound`.
    pub fn link(
        &mut self,
        type_name: impl Into<TypeName>,
        from: impl Into<RowRef>,
        field: impl Into<String>,
        to: impl Into<RowRef>,
    ) -> &mut Self {
        self.ops.push(TxnOp::Link {
            type_name: type_name.into(),
            from: from.into(),
            field: field.into(),
            to: to.into(),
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

    /// Refuse a transaction past [`MAX_TXN_OPS`], or one whose link names a
    /// created row that is not an earlier create of this transaction (a
    /// [`RowRef`] carried over from another transaction). Adapters call this
    /// before doing anything else, so both refuse the same transactions with
    /// [`CoreError::Validation`].
    pub fn validate(&self) -> Result<()> {
        if self.ops.len() > MAX_TXN_OPS {
            return Err(CoreError::Validation(format!(
                "transaction has {} operations (max {MAX_TXN_OPS})",
                self.ops.len()
            )));
        }
        for (at, op) in self.ops.iter().enumerate() {
            if let TxnOp::Link { from, to, .. } = op {
                for end in [from, to] {
                    if let RowRef::Created { op: made } = *end {
                        let is_earlier_create =
                            made < at && matches!(self.ops[made], TxnOp::Create { .. });
                        if !is_earlier_create {
                            return Err(CoreError::Validation(format!(
                                "operation {at} links a row that operation {made} of this \
                                 transaction does not create"
                            )));
                        }
                    }
                }
            }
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
    fn a_link_must_name_an_earlier_create_of_the_same_transaction() {
        let mut tx = Transaction::new();
        let made = tx.create_row("Setting", FieldMap::new());
        tx.link("Revision", made, "author", ObjectId(1));
        assert!(tx.validate().is_ok());

        // A reference made by another transaction names no create here.
        let mut other = Transaction::new();
        other.delete("Post", ObjectId(1));
        other.link("Revision", made, "author", ObjectId(1));
        assert!(matches!(other.validate(), Err(CoreError::Validation(_))));

        // Nor does one pointing at itself or at a later operation.
        let mut tx = Transaction::new();
        tx.link("Revision", RowRef::Created { op: 0 }, "author", ObjectId(1));
        assert!(matches!(tx.validate(), Err(CoreError::Validation(_))));
    }

    #[test]
    fn the_size_cap_is_enforced() {
        let mut tx = Transaction::new();
        for _ in 0..MAX_TXN_OPS {
            tx.delete("Post", ObjectId(1));
        }
        assert!(tx.validate().is_ok());
        tx.delete("Post", ObjectId(1));
        assert!(matches!(tx.validate(), Err(CoreError::Validation(_))));
    }

    #[test]
    fn a_guard_is_checked_field_by_field_against_the_schema() {
        let schema = |field: &str| {
            Ok(match field {
                "rev" => GuardedField::Scalar("U64"),
                "score" => GuardedField::Scalar("F64"),
                "terms" => GuardedField::NotScalar,
                _ => GuardedField::Missing,
            })
        };
        let ok = Guard::field_eq("rev", GuardValue::U64(3));
        assert!(check_guard("Post", &ok, schema).is_ok());

        let wrong = Guard::field_eq("rev", GuardValue::U64(3)).and_eq("rev", GuardValue::I64(3));
        assert!(matches!(
            check_guard("Post", &wrong, schema),
            Err(CoreError::TypeMismatch { ref field, ref detail, .. })
                if field == "rev" && detail == "guard expects U64, got i64"
        ));
        let float = Guard::field_eq("score", GuardValue::U64(1));
        assert!(matches!(
            check_guard("Post", &float, schema),
            Err(CoreError::TypeMismatch { ref detail, .. }) if detail == "guard expects F64, got u64"
        ));
        let relation = Guard::field_eq("terms", GuardValue::U64(1));
        assert!(matches!(
            check_guard("Post", &relation, schema),
            Err(CoreError::TypeMismatch { ref detail, .. }) if detail.contains("non-scalar")
        ));
        let missing = Guard::field_eq("nope", GuardValue::Bool(true));
        assert!(matches!(
            check_guard("Post", &missing, schema),
            Err(CoreError::Store(ref m)) if m == "field not found: 'nope' on type 'Post'"
        ));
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
