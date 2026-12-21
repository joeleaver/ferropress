//! The test harness: a store, a blob store that counts its writes, the site the validation
//! gate renders, and a real theme (the bundled example, `examples/themes/minimal`), so every
//! publish runs the real gate.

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
use ferropress_render::NoCustomBlocks;
use ferropress_store_embedded::EmbeddedStore;

use super::super::{NewLineage, Origin, RevisionMeta, Source, StoredThemes, ThemeState};
use crate::themes::files::ThemeFiles;
use crate::themes::gate::GateSite;
use crate::{AuthorDirectory, ChromeSnapshot, Features, MenuSet, WidgetBoard};

pub(crate) const THEME: &str = "bold";
pub(crate) const CSS: &str = "assets/css/site.css";
pub(crate) const LOGO: &str = "assets/img/logo.png";
/// Bytes that are not UTF-8, as a real PNG's are.
pub(crate) const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0xff, 0x00];

/// A store, counting blobs, the gate's site, and the service over them.
pub(crate) struct Harness {
    pub themes: StoredThemes,
    pub store: Arc<dyn RhypeStore>,
    pub blobs: Arc<CountingBlobs>,
    /// The site every publish's gate run renders: the harness's own (empty) site.
    pub site: GateSite,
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
            gets: AtomicUsize::new(0),
        });
        let site = gate_site(&store).await;
        let interposer = Arc::new(super::interpose::Interposer::new(store.clone()));
        let (admin, agent) = editors(store.as_ref()).await;
        Self {
            themes: StoredThemes::new(interposer.clone(), blobs.clone()),
            store,
            blobs,
            site,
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
        StoredThemes::new(self.store.clone(), self.blobs.clone())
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

/// Where [`theme_files`] keeps the example theme's layout rules.
pub(crate) const LAYOUT_CSS: &str = "assets/css/layouts.css";

/// The stylesheet every fixture theme starts with, at [`CSS`] and again at `copy.css` (the
/// same bytes at two paths).
pub(crate) const START_CSS: &[u8] = b"body { color: black; }\n";

/// A real theme, so publishes pass the real gate: the bundled example theme with its id set
/// to `theme`, its stylesheet set to [`START_CSS`] and copied to `assets/css/copy.css`, its
/// layout rules (which the contract requires) moved to [`LAYOUT_CSS`], and a binary logo at
/// [`LOGO`].
pub(crate) fn theme_files(theme: &str) -> ThemeFiles {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal");
    let mut files = ThemeFiles::read_dir(&dir)
        .expect("read the example theme")
        .into_map();
    let manifest = String::from_utf8(files["theme.toml"].clone()).expect("a UTF-8 manifest");
    assert!(
        manifest.contains("id = \"minimal\"\n"),
        "the example theme's id line moved"
    );
    let manifest = manifest.replacen("id = \"minimal\"\n", &format!("id = \"{theme}\"\n"), 1);
    files.insert("theme.toml".to_owned(), manifest.into_bytes());
    let site = String::from_utf8(files[CSS].clone()).expect("a UTF-8 stylesheet");
    let layouts = site
        .find("/* Layouts:")
        .expect("the example stylesheet's layout rules moved");
    files.insert(LAYOUT_CSS.to_owned(), site.as_bytes()[layouts..].to_vec());
    files.insert(CSS.to_owned(), START_CSS.to_vec());
    files.insert("assets/css/copy.css".to_owned(), START_CSS.to_vec());
    files.insert(LOGO.to_owned(), PNG.to_vec());
    ThemeFiles::new(files).expect("a valid tree")
}

/// The file theme `theme`'s `path` with a harmless edit (a template comment): a change the
/// gate passes.
pub(crate) fn edited(theme: &str, path: &str, n: u32) -> String {
    let original = theme_files(theme)
        .get(path)
        .expect("the theme has the file")
        .to_vec();
    format!(
        "{}{{# edit {n} #}}\n",
        String::from_utf8(original).expect("a UTF-8 template")
    )
}

/// The gate's view of the harness's site: its store (read only), no plugin blocks, and the
/// chrome and theme options the store holds.
async fn gate_site(store: &Arc<dyn RhypeStore>) -> GateSite {
    let chrome = ChromeSnapshot {
        now: 0,
        settings: Arc::new(
            crate::settings::load_site_settings(store)
                .await
                .expect("settings"),
        ),
        authors: Arc::new(AuthorDirectory::default()),
        menus: Arc::new(MenuSet::default()),
        comment_counts: Arc::default(),
        index: Arc::new(
            crate::load_content_index(store)
                .await
                .expect("content index"),
        ),
        taxonomies: Arc::new(crate::load_taxonomies(store).await.expect("taxonomies")),
        widgets: Arc::new(WidgetBoard::default()),
        features: Features::default(),
    };
    GateSite {
        store: store.clone(),
        custom: Arc::new(NoCustomBlocks),
        chrome,
        theme_values: crate::load_theme_values(store)
            .await
            .expect("theme options"),
    }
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

/// A local blob store that counts `put`s and `get`s, so a test can see a stored blob is not
/// written again, or that serving a theme read no blob.
pub(crate) struct CountingBlobs {
    pub inner: LocalFsBlobStore,
    pub puts: AtomicUsize,
    pub gets: AtomicUsize,
}

impl CountingBlobs {
    pub(crate) fn puts(&self) -> usize {
        self.puts.load(Ordering::SeqCst)
    }

    pub(crate) fn gets(&self) -> usize {
        self.gets.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl BlobStore for CountingBlobs {
    async fn put(&self, key: &BlobKey, bytes: Vec<u8>) -> CoreResult<()> {
        self.puts.fetch_add(1, Ordering::SeqCst);
        self.inner.put(key, bytes).await
    }
    async fn get(&self, key: &BlobKey) -> CoreResult<Vec<u8>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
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
    async fn compact_tombstones(&self, prefix: &BlobKey, below: CellVersion) -> CoreResult<()> {
        self.inner.compact_tombstones(prefix, below).await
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
            .publish(
                editor,
                THEME,
                draft.version,
                &format!("css: {css}"),
                &self.site,
            )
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
