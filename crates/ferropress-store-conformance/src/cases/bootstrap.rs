//! Provisioning the first administrator from deployment configuration
//! (`ferropress_core::bootstrap::provision_first_admin`): created only on a
//! store with no users, never touching an existing one, finished after an
//! interrupted start, exactly one account however many starts race, and the
//! claim released once it is done, so a store emptied of users later
//! bootstraps again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use futures_util::stream::BoxStream;

use ferropress_core::USER_TYPE;
use ferropress_core::bootstrap::{
    BOOTSTRAP_CLAIM_KEY, BootstrapError, FirstAdmin, claim_holder, provision_first_admin,
};
use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::role::Role;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::users::{NewUser, new_user_fields};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use crate::{fields, s};

/// A stand-in password hash: the store keeps it verbatim, and this suite
/// checks the store, not Argon2.
const HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$conformance$fixture";

fn user_type() -> TypeName {
    TypeName::from(USER_TYPE)
}

/// The account a start configured with `username` provisions.
fn admin(username: &str) -> NewUser {
    NewUser {
        username: username.to_owned(),
        display_name: username.to_owned(),
        email: format!("{username}@localhost"),
        role: Role::Administrator,
        password_hash: HASH.to_owned(),
    }
}

/// Provision `username`'s admin.
async fn provision(store: &dyn RhypeStore, username: &str) -> Result<FirstAdmin, BootstrapError> {
    provision_first_admin(store, username, || Ok(admin(username))).await
}

/// Every user row.
async fn users(store: &dyn RhypeStore) -> Vec<Object> {
    store.scan(&user_type()).await.expect("scan users")
}

/// Write the bootstrap claim for `username` directly, as a start that stopped
/// right after claiming would have left it.
async fn write_claim(store: &dyn RhypeStore, username: &str) {
    store
        .create(
            &TypeName::from(ferropress_core::SETTING_TYPE),
            fields([
                ("key", s(BOOTSTRAP_CLAIM_KEY)),
                ("value", s(&serde_json::to_string(username).expect("json"))),
                ("autoload", Value::Bool(false)),
            ]),
        )
        .await
        .expect("write the claim");
}

/// A fresh store gets the administrator, and the claim is released once it
/// exists; the next start finds users and does not even build the account.
pub async fn fresh_store_gets_one_admin(store: &dyn RhypeStore) {
    let FirstAdmin::Created(id) = provision(store, "root").await.expect("first start") else {
        panic!("a fresh store must get its admin");
    };
    let row = store.get(&user_type(), id).await.expect("get the admin");
    assert_eq!(row.get("slug"), Some(&s("root")));
    assert_eq!(row.get("role"), Some(&s("administrator")));
    assert_eq!(row.get("password_hash"), Some(&s(HASH)));
    assert_eq!(claim_holder(store).await.expect("claim"), None);

    let again = provision_first_admin(store, "root", || -> Result<NewUser, String> {
        panic!("a store with users must not build the account")
    })
    .await
    .expect("second start");
    assert_eq!(again, FirstAdmin::UsersExist);
    assert_eq!(users(store).await.len(), 1);
}

/// A store whose only user is not an administrator is left exactly as it is:
/// no admin, no claim, the user unchanged.
pub async fn existing_user_is_left_alone(store: &dyn RhypeStore) {
    let mut reader = admin("reader");
    reader.role = Role::Subscriber;
    reader.password_hash = "kept".to_owned();
    let id = store
        .create(&user_type(), new_user_fields(reader))
        .await
        .expect("seed a subscriber");
    let before = store.get(&user_type(), id).await.expect("get");

    assert_eq!(
        provision(store, "root").await.expect("start"),
        FirstAdmin::UsersExist
    );
    let after = users(store).await;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0], before);
    assert_eq!(claim_holder(store).await.expect("claim"), None);
}

/// A start that claimed and then stopped before creating the user is finished
/// by the next start with the same configuration, which then releases the
/// claim.
pub async fn interrupted_bootstrap_is_finished(store: &dyn RhypeStore) {
    write_claim(store, "root").await;
    assert!(matches!(
        provision(store, "root").await.expect("restart"),
        FirstAdmin::Created(_)
    ));
    let rows = users(store).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("slug"), Some(&s("root")));
    assert_eq!(claim_holder(store).await.expect("claim"), None);
}

/// A start that stopped after creating its user but before releasing the
/// claim: the next start, with any configuration, finds users, creates
/// nothing, and drops the leftover claim, so an emptied store can bootstrap
/// again under another username.
pub async fn claim_left_beside_a_user_is_dropped(store: &dyn RhypeStore) {
    store
        .create(&user_type(), new_user_fields(admin("root")))
        .await
        .expect("seed the admin");
    write_claim(store, "root").await;
    assert_eq!(
        provision(store, "bob").await.expect("restart"),
        FirstAdmin::UsersExist
    );
    assert_eq!(claim_holder(store).await.expect("claim"), None);
    assert_eq!(users(store).await.len(), 1);
}

/// After a completed bootstrap, deleting every user leaves a store that a
/// start configured with a DIFFERENT username bootstraps: the old claim is
/// gone, so nothing locks the store out.
pub async fn emptied_store_bootstraps_a_new_username(store: &dyn RhypeStore) {
    let FirstAdmin::Created(root) = provision(store, "root").await.expect("first") else {
        panic!("a fresh store must get its admin");
    };
    store.delete(&user_type(), root).await.expect("delete root");
    let FirstAdmin::Created(bob) = provision(store, "bob").await.expect("second") else {
        panic!("a store with no users must get its admin again");
    };
    let rows = users(store).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, bob);
    assert_eq!(rows[0].get("slug"), Some(&s("bob")));
    assert_eq!(claim_holder(store).await.expect("claim"), None);
}

/// A claim for another username, with no user yet, makes this start create
/// nothing and say why.
pub async fn claim_for_another_username_creates_nothing(store: &dyn RhypeStore) {
    write_claim(store, "alice").await;
    match provision(store, "bob").await {
        Err(BootstrapError::ClaimedForOther {
            claimed,
            configured,
        }) => {
            assert_eq!((claimed.as_str(), configured.as_str()), ("alice", "bob"));
        }
        other => panic!("expected ClaimedForOther, got {other:?}"),
    }
    assert!(users(store).await.is_empty());
    // The claim is untouched, and its own username still finishes the job.
    assert_eq!(
        claim_holder(store).await.expect("claim"),
        Some("alice".to_owned())
    );
    assert!(matches!(
        provision(store, "alice").await.expect("alice restarts"),
        FirstAdmin::Created(_)
    ));
    assert_eq!(claim_holder(store).await.expect("claim"), None);
}

/// Starts racing on one fresh store, through two handles on it (separate
/// connections where the adapter allows it, else the same handle twice):
/// with one configuration exactly one creates the admin; with two
/// configurations still exactly one account lands, and every other start
/// either finds users or is told the claim is another's.
pub async fn concurrent_starts_create_one_admin(a: &dyn RhypeStore, b: &dyn RhypeStore) {
    let same = futures_util::future::join_all(
        (0..8).map(|i| provision(if i % 2 == 0 { a } else { b }, "root")),
    )
    .await;
    let created = same
        .iter()
        .filter(|r| matches!(r, Ok(FirstAdmin::Created(_))))
        .count();
    assert_eq!(created, 1, "{same:?}");
    assert!(
        same.iter()
            .all(|r| matches!(r, Ok(FirstAdmin::Created(_) | FirstAdmin::UsersExist))),
        "{same:?}"
    );
    assert_eq!(users(a).await.len(), 1);
}

/// Like [`concurrent_starts_create_one_admin`], but the racing starts are
/// configured with different usernames: still exactly one account.
pub async fn differently_configured_starts_create_one_admin(
    a: &dyn RhypeStore,
    b: &dyn RhypeStore,
) {
    let names = ["alice", "bob", "carol", "dave"];
    let results = futures_util::future::join_all(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| provision(if i % 2 == 0 { a } else { b }, name)),
    )
    .await;
    let created: Vec<_> = results
        .iter()
        .filter_map(|r| match r {
            Ok(FirstAdmin::Created(id)) => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(created.len(), 1, "{results:?}");
    assert!(
        results.iter().all(|r| matches!(
            r,
            Ok(FirstAdmin::Created(_) | FirstAdmin::UsersExist)
                | Err(BootstrapError::ClaimedForOther { .. })
        )),
        "{results:?}"
    );
    let rows = users(a).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, created[0]);
    // The one account is one of the configured names, and every start that
    // held the claim released it.
    let slug = rows[0].get("slug").cloned();
    assert!(names.iter().any(|n| slug == Some(s(n))), "{slug:?}");
    assert_eq!(claim_holder(a).await.expect("claim"), None);
}

/// A start that read "no users" before the admin existed, then won the claim
/// the admin's start had just released (simulated by hiding the users from
/// its first read): its re-check after claiming sees the admin, so it creates
/// nothing and releases the claim it took. Without the re-check this start
/// would create a second administrator.
pub async fn late_claimant_after_release_sees_the_admin(store: Arc<dyn RhypeStore>) {
    let FirstAdmin::Created(root) = provision(store.as_ref(), "root").await.expect("first") else {
        panic!("a fresh store must get its admin");
    };
    assert_eq!(claim_holder(store.as_ref()).await.expect("claim"), None);

    let late = Interposed::new(store.clone(), Interleaving::StaleFirstUserScan);
    assert_eq!(
        provision(&late, "bob").await.expect("late start"),
        FirstAdmin::UsersExist
    );
    assert!(late.fired(), "the late start never made its stale read");
    let rows = users(store.as_ref()).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, root);
    assert_eq!(claim_holder(store.as_ref()).await.expect("claim"), None);
}

/// Releasing the claim deletes the row only while it is still the claim: if
/// the claim's id has meanwhile come to name another `Setting` (a store that
/// reuses a released id), the start leaves that row alone.
pub async fn release_never_deletes_a_reused_claim_id(store: Arc<dyn RhypeStore>) {
    let swapped = Interposed::new(store.clone(), Interleaving::ClaimIdReused);
    assert!(matches!(
        provision(&swapped, "root").await.expect("first start"),
        FirstAdmin::Created(_)
    ));
    assert!(swapped.fired(), "the claim id was never swapped");
    assert!(
        !swapped.deleted_reused.load(Ordering::SeqCst),
        "release deleted the row that now holds the claim's old id"
    );
    assert_eq!(users(store.as_ref()).await.len(), 1);
}

/// A store that replays one of two interleavings a real store can produce,
/// otherwise going straight to the wrapped store:
///
/// - [`Interleaving::StaleFirstUserScan`]: the FIRST `User` scan answers
///   "none", as a start sees the store when its read happened before a
///   concurrent start created the admin.
/// - [`Interleaving::ClaimIdReused`]: just before the start creates its user,
///   the claim row vanishes and its id comes back as an unrelated `Setting`
///   (as if the store handed the released id out again). Deleting that id is
///   recorded and refused, so a test can prove the start never tried.
struct Interposed {
    inner: Arc<dyn RhypeStore>,
    mode: Interleaving,
    /// The stale read was served / the claim id was swapped.
    fired: AtomicBool,
    /// The swapped-out claim id, once [`Interleaving::ClaimIdReused`] fired.
    reused: std::sync::Mutex<Option<ObjectId>>,
    /// A delete of the reused id was attempted.
    deleted_reused: AtomicBool,
}

#[derive(Clone, Copy, PartialEq)]
enum Interleaving {
    StaleFirstUserScan,
    ClaimIdReused,
}

impl Interposed {
    fn new(inner: Arc<dyn RhypeStore>, mode: Interleaving) -> Self {
        Self {
            inner,
            mode,
            fired: AtomicBool::new(false),
            reused: std::sync::Mutex::new(None),
            deleted_reused: AtomicBool::new(false),
        }
    }

    /// Whether the interleaving actually happened.
    fn fired(&self) -> bool {
        self.fired.load(Ordering::SeqCst)
    }

    fn reused_id(&self) -> Option<ObjectId> {
        *self.reused.lock().expect("reused lock")
    }
}

#[async_trait]
impl RhypeStore for Interposed {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> CoreResult<ObjectId> {
        if self.mode == Interleaving::ClaimIdReused
            && *type_ == user_type()
            && !self.fired.swap(true, Ordering::SeqCst)
        {
            let setting = TypeName::from(ferropress_core::SETTING_TYPE);
            let claim = self
                .inner
                .filter(FilterSpec {
                    type_name: setting.clone(),
                    field: "key".to_owned(),
                    op: ferropress_core::query::Compare::Eq,
                    value: s(BOOTSTRAP_CLAIM_KEY),
                    limit: None,
                })
                .await?
                .into_iter()
                .next()
                .expect("the start holds the claim when it creates its user");
            self.inner.delete(&setting, claim.id).await?;
            *self.reused.lock().expect("reused lock") = Some(claim.id);
        }
        self.inner.create(type_, fields).await
    }

    async fn create_batch(
        &self,
        type_: &TypeName,
        rows: Vec<FieldMap>,
    ) -> CoreResult<Vec<ObjectId>> {
        self.inner.create_batch(type_, rows).await
    }

    async fn get(&self, type_: &TypeName, id: ObjectId) -> CoreResult<Object> {
        if self.reused_id() == Some(id) {
            return Ok(Object {
                type_name: type_.clone(),
                id,
                fields: fields([
                    ("key", s("site.title")),
                    ("value", s("\"Someone else's setting\"")),
                    ("autoload", Value::Bool(true)),
                ]),
            });
        }
        self.inner.get(type_, id).await
    }

    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.inner.get_many(type_, ids).await
    }

    async fn scan(&self, type_: &TypeName) -> CoreResult<Vec<Object>> {
        if self.mode == Interleaving::StaleFirstUserScan
            && *type_ == user_type()
            && !self.fired.swap(true, Ordering::SeqCst)
        {
            return Ok(Vec::new());
        }
        self.inner.scan(type_).await
    }

    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> CoreResult<()> {
        self.inner.update(type_, id, patch).await
    }

    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.inner.transaction(txn).await
    }
    async fn delete(&self, type_: &TypeName, id: ObjectId) -> CoreResult<()> {
        if self.reused_id() == Some(id) {
            self.deleted_reused.store(true, Ordering::SeqCst);
            return Ok(());
        }
        self.inner.delete(type_, id).await
    }

    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> CoreResult<()> {
        self.inner.link(from, to, edge_fields).await
    }

    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.inner.unlink(from, to).await
    }

    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.inner.get_links(from).await
    }

    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        self.inner.filter(spec).await
    }

    async fn vector_search(&self, query: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        self.inner.vector_search(query).await
    }

    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }

    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.inner.head_version().await
    }

    async fn subscribe(
        &self,
        filter: SubscribeFilter,
    ) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(filter).await
    }
}
