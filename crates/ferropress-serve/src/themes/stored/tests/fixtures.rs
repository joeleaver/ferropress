//! The test harness: a store, a blob store that counts its writes, a scripted gate, and a
//! small theme.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::actor::{Actor, Credential, TokenRef};
use ferropress_core::error::Result as CoreResult;
use ferropress_core::ports::{BlobKey, BlobStore, CellVersion, CellWrite, PrefixInvalidation};
use ferropress_core::role::Role;
use ferropress_core::store::RhypeStore;
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::value::ObjectId;
use ferropress_store_embedded::EmbeddedStore;
use parking_lot::Mutex;

use super::super::{
    GateInput, GateReport, NewLineage, Origin, Problem, Result, RevisionMeta, Severity, Source,
    StoredThemes, ThemeState, ValidationGate,
};
use crate::themes::files::ThemeFiles;

pub(crate) const THEME: &str = "bold";
pub(crate) const CSS: &str = "assets/css/site.css";
pub(crate) const LOGO: &str = "assets/img/logo.png";
/// Bytes that are not UTF-8, as a real PNG's are.
pub(crate) const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0xff, 0x00];

/// A store, counting blobs, a scripted gate, and the service over them.
pub(crate) struct Harness {
    pub themes: StoredThemes,
    pub store: Arc<dyn RhypeStore>,
    pub blobs: Arc<CountingBlobs>,
    pub gate: Arc<ScriptedGate>,
    /// The store under [`Harness::themes`], able to hold its next transaction.
    pub interposer: Arc<super::interpose::Interposer>,
    /// Ada, an Administrator, in the admin (her session).
    pub admin: ThemeEditor,
    /// Ada again, over MCP with her API token [`TOKEN_ID`] / [`TOKEN_HINT`].
    pub agent: ThemeEditor,
    _dir: tempfile::TempDir,
    #[cfg(feature = "remote-store-tests")]
    _server: Option<ferropress_store_conformance::server::RhypedbServer>,
}

impl Harness {
    pub(crate) async fn embedded() -> Self {
        let store = Arc::new(EmbeddedStore::open_in_memory().expect("open the store"));
        Self::over(store).await
    }

    #[cfg(feature = "remote-store-tests")]
    pub(crate) async fn remote() -> Self {
        let server = ferropress_store_conformance::server::RhypedbServer::start();
        let store = Arc::new(server.connect().await);
        let mut h = Self::over(store).await;
        h._server = Some(server);
        h
    }

    async fn over(store: Arc<dyn RhypeStore>) -> Self {
        let dir = tempfile::tempdir().expect("blob dir");
        let blobs = Arc::new(CountingBlobs {
            inner: LocalFsBlobStore::new(dir.path().join("blobs")),
            puts: AtomicUsize::new(0),
        });
        let gate = Arc::new(ScriptedGate::default());
        let interposer = Arc::new(super::interpose::Interposer::new(store.clone()));
        let (admin, agent) = editors(store.as_ref()).await;
        Self {
            themes: StoredThemes::new(interposer.clone(), blobs.clone(), gate.clone()),
            store,
            blobs,
            gate,
            interposer,
            admin,
            agent,
            _dir: dir,
            #[cfg(feature = "remote-store-tests")]
            _server: None,
        }
    }

    /// A second service over the same store and blobs that bypasses [`Self::interposer`]:
    /// the competing writer while the harness's own commit is held.
    pub(crate) fn direct(&self) -> StoredThemes {
        StoredThemes::new(self.store.clone(), self.blobs.clone(), self.gate.clone())
    }

    /// Start `theme`'s lineage from [`theme_files`] as a file theme on base `"base-1"`.
    pub(crate) async fn start(&self, theme: &str) -> ThemeState {
        self.themes
            .create_lineage(&lineage(theme), &theme_files(theme))
            .await
            .expect("create the lineage")
            .0
    }

    /// The theme's state, which must exist.
    pub(crate) async fn state(&self, theme: &str) -> ThemeState {
        self.themes
            .state(theme)
            .await
            .unwrap()
            .expect("the theme has a state")
    }
}

/// The first revision's lineage for `theme`: a deploy of its files on `base-1`.
pub(crate) fn lineage(theme: &str) -> NewLineage {
    NewLineage {
        theme_id: theme.to_owned(),
        origin: Origin::Files,
        name: format!("The {theme} theme"),
        meta: {
            let mut meta = RevisionMeta::system(Source::Deploy, "base-1", "First boot");
            meta.deploy = Some(serde_json::json!({ "base_hash": "base-1", "merged": false }));
            meta
        },
        newest_built_at: None,
    }
}

/// A small theme tree: a manifest, two templates, a stylesheet, a copy of it (the same
/// bytes at two paths), and a binary logo.
pub(crate) fn theme_files(theme: &str) -> ThemeFiles {
    let css = b"body { color: black; }\n".to_vec();
    ThemeFiles::new(BTreeMap::from([
        (
            "theme.toml".to_owned(),
            format!("id = \"{theme}\"\nname = \"Bold\"\n").into_bytes(),
        ),
        (
            "base.html".to_owned(),
            b"<html>{% block body %}{% endblock %}</html>\n".to_vec(),
        ),
        (
            "single.html".to_owned(),
            b"{% extends \"base.html\" %}\n".to_vec(),
        ),
        (CSS.to_owned(), css.clone()),
        ("assets/css/copy.css".to_owned(), css),
        (LOGO.to_owned(), PNG.to_vec()),
    ]))
    .expect("a valid tree")
}

/// The API token [`Harness::agent`] uses: its `ApiToken` row id and hint.
pub(crate) const TOKEN_ID: u64 = 7;
pub(crate) const TOKEN_HINT: &str = "fpat_a1b2";

/// Create Ada's `User` row (an Administrator) and give her two editors: her admin session
/// and her API token.
async fn editors(store: &dyn RhypeStore) -> (ThemeEditor, ThemeEditor) {
    let fields = ferropress_core::users::new_user_fields(ferropress_core::users::NewUser {
        username: "ada".into(),
        display_name: "Ada Admin".into(),
        email: "ada@example.test".into(),
        role: Role::Administrator,
        password_hash: String::new(),
    });
    let user = store
        .create(&"User".into(), fields)
        .await
        .expect("create Ada");
    let editor = |credential| {
        let actor = Actor {
            user,
            name: "Ada Admin".to_owned(),
            credential,
        };
        ThemeEditor::authorize(actor, Role::Administrator).expect("an Administrator edits themes")
    };
    let token = TokenRef {
        id: ObjectId(TOKEN_ID),
        hint: TOKEN_HINT.to_owned(),
    };
    (
        editor(Credential::Session),
        editor(Credential::Token(token)),
    )
}

/// A write of `path` with `text`.
pub(crate) fn write(path: &str, text: &str) -> super::super::FileChange {
    super::super::FileChange::Write {
        path: path.to_owned(),
        content: text.as_bytes().to_vec(),
    }
}

/// A gate double: it reports the problems a test sets, and remembers what it was given.
#[derive(Default)]
pub(crate) struct ScriptedGate {
    pub problems: Mutex<Vec<Problem>>,
    pub seen: Mutex<Vec<(ThemeFiles, ThemeFiles)>>,
}

impl ScriptedGate {
    pub(crate) fn report(&self, check: &str, severity: Severity) {
        self.problems.lock().push(Problem {
            check: check.to_owned(),
            path: Some("single.html".to_owned()),
            line: Some(3),
            message: format!("{check} failed"),
            severity,
        });
    }
}

#[async_trait]
impl ValidationGate for ScriptedGate {
    async fn validate(&self, input: GateInput<'_>) -> Result<GateReport> {
        self.seen
            .lock()
            .push((input.live.clone(), input.candidate.clone()));
        Ok(GateReport {
            problems: self.problems.lock().clone(),
            pages_rendered: Vec::new(),
        })
    }
}

/// A local blob store that counts `put`s, so a test can see a stored blob is not written
/// again.
pub(crate) struct CountingBlobs {
    pub inner: LocalFsBlobStore,
    pub puts: AtomicUsize,
}

impl CountingBlobs {
    pub(crate) fn puts(&self) -> usize {
        self.puts.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl BlobStore for CountingBlobs {
    async fn put(&self, key: &BlobKey, bytes: Vec<u8>) -> CoreResult<()> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        self.inner.put(key, bytes).await
    }
    async fn get(&self, key: &BlobKey) -> CoreResult<Vec<u8>> {
        self.inner.get(key).await
    }
    async fn delete(&self, key: &BlobKey) -> CoreResult<()> {
        self.inner.delete(key).await
    }
    async fn exists(&self, key: &BlobKey) -> CoreResult<bool> {
        self.inner.exists(key).await
    }
    async fn delete_prefix(&self, prefix: &BlobKey) -> CoreResult<()> {
        self.inner.delete_prefix(prefix).await
    }
    async fn list_prefix(&self, prefix: &BlobKey) -> CoreResult<Vec<BlobKey>> {
        self.inner.list_prefix(prefix).await
    }
    async fn put_versioned(
        &self,
        key: &BlobKey,
        version: CellVersion,
        write: CellWrite,
    ) -> CoreResult<bool> {
        self.inner.put_versioned(key, version, write).await
    }
    async fn invalidate_prefix(
        &self,
        prefix: &BlobKey,
        how: PrefixInvalidation,
    ) -> CoreResult<CellVersion> {
        self.inner.invalidate_prefix(prefix, how).await
    }
    async fn compact_tombstones(&self, prefix: &BlobKey) -> CoreResult<()> {
        self.inner.compact_tombstones(prefix).await
    }
}

impl Harness {
    /// Open a draft that sets the stylesheet to `css`, and publish it as `actor`.
    pub(crate) async fn publish_css(
        &self,
        css: &str,
        editor: &ThemeEditor,
    ) -> super::super::Revision {
        let draft = self
            .themes
            .write_files(editor, THEME, 0, &[write(CSS, css)])
            .await
            .expect("write the draft");
        self.themes
            .publish(editor, THEME, draft.version, &format!("css: {css}"))
            .await
            .expect("publish")
            .revision
    }

    /// Deploy a revision through `themes` that changes only `theme.toml`, as a new image's
    /// files would. Returns the old and new `theme.toml` bytes.
    pub(crate) async fn deploy_new_toml(&self, themes: &StoredThemes) -> (Vec<u8>, Vec<u8>) {
        let state = self.state(THEME).await;
        let live = themes.revision(THEME, state.live).await.unwrap();
        let old = themes
            .read_file(THEME, super::super::At::Live, "theme.toml")
            .await
            .unwrap()
            .bytes;
        let new = format!("id = \"{THEME}\"\nname = \"Bold r{}\"\n", state.head + 1).into_bytes();
        let mut tree = live.tree;
        tree.insert("theme.toml".into(), super::super::TreeEntry::of(&new));
        let bytes = BTreeMap::from([(super::super::sha256_hex(&new), new.clone())]);
        let deploy = RevisionMeta::system(Source::Deploy, "base-1", "deploy");
        themes
            .commit_revision(&state, tree, deploy, Default::default(), None, &bytes)
            .await
            .expect("deploy");
        (old, new)
    }

    /// Leave an opened (version 0) draft row behind: a first write that opens its row, then
    /// loses its write before the commit.
    pub(crate) async fn leave_an_opened_row(&self) {
        let mut held = self.interposer.hold_transaction_after(1);
        let change = [write(CSS, "never landed {}")];
        let (lost, ()) = tokio::join!(
            self.themes.write_files(&self.admin, THEME, 0, &change),
            async {
                held.reached().await;
                held.fail();
            }
        );
        assert!(lost.is_err());
    }

    /// The `ThemeObject` reference count of the blob of `bytes`, if it has a row.
    pub(crate) async fn refs(&self, bytes: &[u8]) -> Option<u64> {
        super::super::blobs::find_object(self.store.as_ref(), &super::super::sha256_hex(bytes))
            .await
            .unwrap()
            .map(|o| o.refs)
    }

    /// Patch the theme's `ThemeState` row directly, as a later wave's operation would.
    pub(crate) async fn patch_state(&self, theme: &str, patch: ferropress_core::value::FieldMap) {
        let state = self.state(theme).await;
        let mut patch = patch;
        patch.insert(
            "rev".to_owned(),
            ferropress_core::value::Value::U64(state.rev + 1),
        );
        self.store
            .update(&"ThemeState".into(), state.id, patch)
            .await
            .unwrap();
    }

    /// Record a file base `hash` for `theme` with the live revision's tree, as an instance
    /// that booted with other folder bytes would have (section 3.3). Its bytes are the live
    /// revision's, so no blob count changes.
    pub(crate) async fn record_base(&self, theme: &str, hash: &str) {
        let state = self.state(theme).await;
        let live = self.themes.revision(theme, state.live).await.unwrap();
        let base = super::super::ThemeBase {
            id: ObjectId(0), // assigned by the store
            tree_hash: hash.to_owned(),
            theme_id: theme.to_owned(),
            tree: live.tree,
            first_seen: 0,
            newest_since: None,
            built_at: None,
        };
        self.store
            .create(&super::super::BASE_TYPE.into(), base.fields())
            .await
            .unwrap();
    }

    /// Patch the theme's draft row directly, as a later wave's rebase or revert would.
    pub(crate) async fn patch_draft(&self, theme: &str, patch: ferropress_core::value::FieldMap) {
        let draft = self.themes.draft(theme).await.unwrap().expect("a draft");
        self.store
            .update(&"ThemeDraft".into(), draft.id, patch)
            .await
            .unwrap();
    }
}
