//! Guarded commits and their retries.
//!
//! Every write of the service is one store [`Transaction`] whose operations each play a
//! [`Role`]. When the transaction loses a race, the role of the operation that lost says
//! what happened:
//!
//! - **State, draft, revision or base:** the state the caller decided on moved (another
//!   publish, revert or deploy; another draft write; another instance recording the same
//!   file base). That is the caller's `conflict`: nothing was
//!   written, and they re-read and decide again.
//! - **Object:** only a blob's reference count moved, because another row started or
//!   stopped naming the same bytes (another theme, another draft). The caller's decision
//!   still stands, so the service re-reads the counts and commits again, without surfacing
//!   a conflict the caller cannot act on. If the caller's own rows moved meanwhile, the
//!   retry fails their guard and reports that conflict instead.
//! - **Activation:** the activation token a delete is guarded on moved (a settings save made
//!   the theme the site's meanwhile, `super::active`). The caller's `conflict`, as for its
//!   own rows: nothing was written, and it re-reads and decides again.
//! - **Audit:** an audit-trail operation (`ferropress_core::theme_audit`) lost: a draft's
//!   rows were already tied to a revision, so another publish of the same draft won.

use std::future::Future;
use std::time::Duration;

use ferropress_core::error::CoreError;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Guard, RowRef, Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, ObjectId};

use super::active::ACTIVATION_TYPE;
use super::error::{Result, StoredThemeError};
use super::records::{BASE_TYPE, DRAFT_TYPE, OBJECT_TYPE, REVISION_TYPE, STATE_TYPE};

/// What an operation of a plan writes, for telling a lost race apart (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    State,
    Draft,
    Revision,
    /// A `ThemeBase` row: a file base being recorded (section 3.3).
    Base,
    Object,
    /// A theme's `ThemeActivation` token (`super::active`).
    Activation,
    Audit,
}

/// A transaction with the role of each of its operations.
#[derive(Default)]
pub(super) struct Plan {
    txn: Transaction,
    roles: Vec<Role>,
}

impl Plan {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// The index the next operation will have (for finding a created row's id).
    pub(super) fn next_op(&self) -> usize {
        self.roles.len()
    }

    pub(super) fn create(&mut self, role: Role, type_name: &str, fields: FieldMap) {
        self.txn.create(type_name, fields);
        self.roles.push(role);
    }

    /// [`create`](Self::create), giving the reference later operations name the row by.
    pub(super) fn create_row(&mut self, role: Role, type_name: &str, fields: FieldMap) -> RowRef {
        let row = self.txn.create_row(type_name, fields);
        self.roles.push(role);
        row
    }

    /// Stage audit-trail operations: `stage` adds them with `ferropress_core::theme_audit`'s
    /// helpers, which write to the transaction itself; each gets the [`Role::Audit`] role.
    pub(super) fn audit(&mut self, stage: impl FnOnce(&mut Transaction)) {
        self.stage(Role::Audit, stage);
    }

    /// Stage operations that a helper writes to the transaction itself (`stage`), each with
    /// the role `role`.
    pub(super) fn stage(&mut self, role: Role, stage: impl FnOnce(&mut Transaction)) {
        stage(&mut self.txn);
        let added = self.txn.len() - self.roles.len();
        self.roles.extend(std::iter::repeat_n(role, added));
    }

    /// An unguarded update, for a row whose writers are all serialized by another
    /// operation's guard in the same plan (a `ThemeBase` row under its theme's
    /// `ThemeState.rev`).
    pub(super) fn update(&mut self, role: Role, type_name: &str, id: ObjectId, patch: FieldMap) {
        self.txn.update(type_name, id, patch);
        self.roles.push(role);
    }

    pub(super) fn update_if(
        &mut self,
        role: Role,
        type_name: &str,
        id: ObjectId,
        patch: FieldMap,
        guard: Guard,
    ) {
        self.txn.update_if(type_name, id, patch, guard);
        self.roles.push(role);
    }

    pub(super) fn delete_if(&mut self, role: Role, type_name: &str, id: ObjectId, guard: Guard) {
        self.txn.delete_if(type_name, id, guard);
        self.roles.push(role);
    }
}

/// How a commit ended.
pub(super) enum Outcome {
    /// Every operation applied. `created` holds the created rows' ids in operation order,
    /// and `create_ops` the index of each create among the plan's operations.
    Committed(Committed),
    /// The caller's own rows moved: this role's operation lost.
    Lost(Role),
    /// Only a reference count moved; plan again.
    RetryObjects,
}

/// A committed plan.
pub(super) struct Committed {
    created: Vec<ObjectId>,
    create_ops: Vec<usize>,
}

impl Committed {
    /// The id of the row the create at operation `op` made.
    pub(super) fn created_by(&self, op: usize) -> ObjectId {
        let at = self
            .create_ops
            .iter()
            .position(|&o| o == op)
            .expect("the operation is one of the plan's creates");
        self.created[at]
    }
}

/// Commit `plan`, classifying a lost race by the role of the operation that lost.
pub(super) async fn commit(store: &dyn RhypeStore, plan: Plan) -> Result<Outcome> {
    let create_ops: Vec<usize> = plan
        .txn
        .ops()
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(op, ferropress_core::txn::TxnOp::Create { .. }))
        .map(|(i, _)| i)
        .collect();
    match store.transaction(plan.txn).await {
        Ok(TxnCommitted { created }) => Ok(Outcome::Committed(Committed {
            created,
            create_ops,
        })),
        Err(CoreError::Conflict(Conflict::Guard { op })) => match plan.roles.get(op) {
            Some(Role::Object) => Ok(Outcome::RetryObjects),
            Some(role) => Ok(Outcome::Lost(*role)),
            None => Err(StoredThemeError::corrupt(format!(
                "the store reported a failed guard on operation {op}, which the plan lacks"
            ))),
        },
        Err(CoreError::Conflict(Conflict::Unique { type_name, field })) => {
            match type_name.as_str() {
                OBJECT_TYPE => Ok(Outcome::RetryObjects),
                STATE_TYPE => Ok(Outcome::Lost(Role::State)),
                DRAFT_TYPE => Ok(Outcome::Lost(Role::Draft)),
                REVISION_TYPE => Ok(Outcome::Lost(Role::Revision)),
                BASE_TYPE => Ok(Outcome::Lost(Role::Base)),
                ACTIVATION_TYPE => Ok(Outcome::Lost(Role::Activation)),
                _ => Err(StoredThemeError::corrupt(format!(
                    "unexpected unique conflict on {type_name}.{field}"
                ))),
            }
        }
        Err(e) => Err(e.into()),
    }
}

/// One attempt of a retried operation.
pub(super) enum Attempt<T> {
    Done(T),
    /// A reference count moved; try again at once.
    Retry,
    /// A blob's row is being swept; try again shortly.
    WaitForSweep(String),
}

/// How many times an operation re-plans after reference counts moved before giving up.
const MAX_RETRIES: u32 = 64;
/// How long an operation waits, in all, for the sweep to finish with a blob.
const MAX_SWEEP_WAIT: Duration = Duration::from_secs(30);
const SWEEP_POLL: Duration = Duration::from_millis(25);

/// Run `attempt` until it is done, retrying as it asks (see [`Attempt`]).
pub(super) async fn retrying<T, F, Fut>(what: &str, mut attempt: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Attempt<T>>>,
{
    let mut retries = 0;
    let mut waited = Duration::ZERO;
    loop {
        match attempt().await? {
            Attempt::Done(value) => return Ok(value),
            Attempt::Retry => {
                retries += 1;
                if retries > MAX_RETRIES {
                    return Err(StoredThemeError::Store(CoreError::Unavailable(format!(
                        "{what}: blob reference counts kept moving under {MAX_RETRIES} attempts"
                    ))));
                }
                tokio::task::yield_now().await;
            }
            Attempt::WaitForSweep(sha) => {
                if waited >= MAX_SWEEP_WAIT {
                    return Err(StoredThemeError::Store(CoreError::Unavailable(format!(
                        "{what}: blob {sha} is still being swept after {MAX_SWEEP_WAIT:?}"
                    ))));
                }
                tokio::time::sleep(SWEEP_POLL).await;
                waited += SWEEP_POLL;
            }
        }
    }
}
