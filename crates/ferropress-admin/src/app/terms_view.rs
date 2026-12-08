//! [`TermsViewCtx`]: the state of taxonomy management, the term table
//! (`terms_table`) and the term form beside it (`term_editor`).

use rinch::prelude::*;

use super::{AuthCtx, Load, TermsCtx, View, api};

/// `View::Terms` (the taxonomy management table, and the create/edit form beside
/// it) — a separate bundle from `TermsCtx` (which is the post
/// editor's OWN vocabulary + assignment state): this is the taxonomy MANAGEMENT
/// surface, with its own list (fetched WITH counts — `TermsCtx::hierarchical_terms`
/// is deliberately the `?counts=0` cheap mode the post editor's checklist needs, a
/// different request), its own create/edit form fields, and its own dirty/save
/// state (SF16). `terms: TermsCtx` rides along only so a term
/// create/update/delete can invalidate the shared vocabulary the post editor reads
/// (`invalidate_vocab`) — this view never touches `terms`'s OWN assignment fields.
#[derive(Clone, Copy)]
pub(super) struct TermsViewCtx {
    // The term table.
    /// The active taxonomy's KEY (which tab is showing). Never a raw index: the
    /// server-sorted taxonomy list is the source of truth, and a key survives a
    /// vocabulary reload that a positional index wouldn't.
    pub(super) active_taxonomy: Signal<String>,
    pub(super) list: Signal<Vec<api::TermDto>>,
    pub(super) list_state: Signal<Load>,
    /// C5's fix: a monotonic generation for `load_term_list` — the
    /// `candidates_gen`/`vocab_gen` idiom. Without it, two term-list fetches
    /// (a fast tab switch firing request B before request A resolves) can be
    /// in flight together, and whichever RESOLVES LAST wins regardless of
    /// which taxonomy tab is actually active by then — silently mislabeling
    /// `tv.list` under the WRONG heading.
    pub(super) term_list_gen: Signal<u64>,

    // The create/edit form. `edit_id: None` = create.
    pub(super) edit_id: Signal<Option<u64>>,
    /// The taxonomy this term belongs to (fixed for the life of one form visit —
    /// a term never moves taxonomies). Also determines the Parent field's presence
    /// (flat taxonomies have none).
    pub(super) edit_taxonomy: Signal<String>,
    pub(super) edit_name: Signal<String>,
    /// SF11: `None` on CREATE (empty field, "auto from name" placeholder, NOT
    /// controlled — matches the post/page slug idiom); `Some(current slug)` on
    /// EDIT (pre-filled, controlled — an edit's empty slug means "keep the
    /// current one" server-side, so the UI must show what that current one IS,
    /// never silently re-derive from a changed name).
    pub(super) edit_slug: Signal<String>,
    pub(super) edit_description: Signal<String>,
    pub(super) edit_parent: Signal<Option<u64>>,
    /// SF12: `meta._rev` as loaded/last-saved, snapshotted and echoed back as
    /// `expected_rev` — the server 409s a stale save rather than silently
    /// reverting a rename/re-parent that happened elsewhere.
    pub(super) edit_rev: Signal<i64>,
    pub(super) saving: Signal<bool>,
    /// SF16: sibling to the menu editor's own `dirty`/beforeunload guard.
    pub(super) dirty: Signal<bool>,
    /// One form visit: adding a term, or editing one (`start_new_term` and
    /// `edit_term` bump it). A save or delete that resolves touches the form
    /// only if that same visit is still showing ([`TermsViewCtx::on_visit`]) —
    /// see `MenuCtx::visit`.
    pub(super) visit: Signal<u64>,

    pub(super) terms: TermsCtx,
    pub(super) view: Signal<View>,
    pub(super) notice: Signal<String>,
    pub(super) toast: Signal<bool>,
    pub(super) auth: AuthCtx,
}

impl TermsViewCtx {
    /// A fresh bundle: no taxonomy active, an empty create form.
    pub(super) fn new(
        terms: TermsCtx,
        view: Signal<View>,
        notice: Signal<String>,
        toast: Signal<bool>,
        auth: AuthCtx,
    ) -> Self {
        TermsViewCtx {
            active_taxonomy: Signal::new(String::new()),
            list: Signal::new(Vec::new()),
            list_state: Signal::new(Load::Loading),
            term_list_gen: Signal::new(0),
            edit_id: Signal::new(None),
            edit_taxonomy: Signal::new(String::new()),
            edit_name: Signal::new(String::new()),
            edit_slug: Signal::new(String::new()),
            edit_description: Signal::new(String::new()),
            edit_parent: Signal::new(None),
            edit_rev: Signal::new(0),
            saving: Signal::new(false),
            dirty: Signal::new(false),
            visit: Signal::new(0),
            terms,
            view,
            notice,
            toast,
            auth,
        }
    }

    /// Start a new form visit; returns its generation.
    pub(super) fn begin_visit(self) -> u64 {
        self.visit.update(|g| *g += 1);
        self.visit.get()
    }

    /// Whether form visit `visit` is still the one showing.
    pub(super) fn on_visit(self, visit: u64) -> bool {
        self.view.get() == View::Terms && self.visit.get() == visit
    }
}
