//! The revert dialog. A revision on the same files as live reverts to exactly
//! itself; one on older files asks which files the new revision sits on:
//! keep the newer files and undo only the edits since, or go back to exactly
//! it, files included. If the result fails validation it can be brought into
//! the (empty) draft instead, to fix there.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::files::count_files;
use super::super::route::ThemeRoute;
use super::super::shared::{arm_dialog, change_letter, delta, plate};
use super::super::timeline::{self, RevertMode};
use super::HistoryState;
use crate::api::themes::{self as api, At, FileDiff, Issue, Rev, RevertOutcome};

/// The open revert dialog.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct RevertDialog {
    target: Rev,
    /// The revision sits on older files than the newest: the dialog asks how.
    needs_mode: bool,
    mode: RevertMode,
    message: String,
    /// What an exact revert changes against live (the server's diff), once read.
    exact: Option<Vec<FileDiff>>,
    /// What an edits-only revert changes: the paths the undone edits touched.
    edits: Vec<(String, Vec<u64>)>,
    /// The newer deploy an exact revert would leave behind, if any: number and
    /// message.
    newer: Option<(u64, String)>,
    error: String,
    problems: Vec<Issue>,
    busy: bool,
}

impl HistoryState {
    /// Open the revert dialog for `target`.
    pub(super) fn open_revert(self, target: Rev) {
        let newest = self
            .ctx
            .summary
            .with(|s| {
                s.as_ref()
                    .and_then(|s| s.base.as_ref())
                    .map(|b| b.newest.clone())
            })
            .unwrap_or_default();
        let live = self.live();
        let (edits, newer) = self.revisions.with(|r| {
            (
                timeline::undone_paths(r, target.number, live),
                timeline::newer_deploy(r, target.number).map(|d| (d.number, d.message.clone())),
            )
        });
        let n = target.number;
        self.revert.set(Some(RevertDialog {
            needs_mode: timeline::needs_mode(&target, &newest),
            mode: RevertMode::EditsOnly,
            message: timeline::default_revert_message(n),
            exact: None,
            edits,
            newer,
            error: String::new(),
            problems: Vec::new(),
            busy: false,
            target,
        }));
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::diff(&id, At::Live, At::Revision(n)).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(diff) => self.edit_revert(|d| d.exact = Some(diff.files)),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.edit_revert(|d| d.error = message);
                    }
                }
            }
        });
    }

    fn edit_revert(self, change: impl FnOnce(&mut RevertDialog)) {
        self.revert.update(|d| {
            if let Some(d) = d {
                change(d);
            }
        });
    }

    /// Send the revert: published, or (`into_draft`) put into the draft.
    fn send_revert(self, into_draft: bool) {
        let Some(dialog) = self.revert.get() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let n = dialog.target.number;
        let body = timeline::revert_body(
            n,
            dialog.needs_mode.then_some(dialog.mode),
            &dialog.message,
            into_draft,
        );
        self.edit_revert(|d| {
            d.busy = true;
            d.error = String::new();
            d.problems = Vec::new();
        });
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::revert(&id, &body).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.edit_revert(|d| d.busy = false);
            match result {
                Ok(RevertOutcome::Published(published)) => {
                    self.revert.set(None);
                    self.done.set(format!(
                        "Reverted to r{n}. Revision {} is live.",
                        published.rev.number
                    ));
                    self.reload();
                }
                Ok(RevertOutcome::IntoDraft { conflicts, .. }) => {
                    self.revert.set(None);
                    if conflicts.is_empty() {
                        self.ctx.go(ThemeRoute::Edit(id));
                    } else {
                        self.ctx.go(ThemeRoute::Conflicts(id));
                    }
                }
                Err(e) => {
                    let problems = e.problems.clone();
                    if let Some(message) = self.ctx.failed(&e) {
                        self.edit_revert(|d| {
                            d.error = message;
                            d.problems = problems;
                        });
                    }
                }
            }
        });
    }
}

/// The dialog, while one is open.
#[component]
pub(super) fn revert_dialog(state: HistoryState) -> NodeHandle {
    let revert = state.revert;
    // Only opening and closing rebuild the dialog: a mode picked or a send
    // under way updates it in place, so the focus stays where it is.
    let open =
        Memo::new(move || revert.with(|d| d.as_ref().map(|d| (d.target.number, d.needs_mode))));
    rsx! {
        div {
            if let Some((n, needs_mode)) = open.get() {
                div { class: "scrim",
                    {dialog_body(__scope, state, n, needs_mode)}
                }
            }
        }
    }
}

/// The dialog itself. `n` and `needs_mode` are fixed while it is open; the rest
/// is read from the dialog's state.
#[component]
fn dialog_body(state: HistoryState, n: u64, needs_mode: bool) -> NodeHandle {
    let HistoryState {
        revert, info, ctx, ..
    } = state;
    let read = move |f: fn(&RevertDialog) -> String| {
        revert.with(|d| d.as_ref().map(f).unwrap_or_default())
    };
    let mode = move || revert.with(|d| d.as_ref().map_or(RevertMode::EditsOnly, |d| d.mode));
    let busy = Memo::new(move || revert.with(|d| d.as_ref().is_some_and(|d| d.busy)));
    let live = info.with(|t| t.live);
    let next = info.with(|t| t.head) + 1;
    let author = ctx
        .me_user
        .with(|u| u.as_ref().map(|u| u.username.clone()))
        .unwrap_or_default();
    let draft_open = ctx.summary.with(|s| {
        s.as_ref()
            .and_then(|s| s.draft.as_ref())
            .map(|d| d.changed_paths.len())
    });
    let newer = revert.with(|d| d.as_ref().and_then(|d| d.newer.clone()));
    let intro = if !needs_mode {
        format!("r{n} sits on the same files as live, so r{next} will be exactly r{n}.")
    } else {
        match &newer {
            Some((m, msg)) => format!(
                "Since r{n} the theme moved to newer files (r{m}: {msg}). Which files should r{next} sit on?"
            ),
            None => format!(
                "r{n} sits on older files than the newest. Which files should r{next} sit on?"
            ),
        }
    };
    let set_mode = move |m: RevertMode| state.edit_revert(|d| d.mode = m);
    let root = rsx! {
        div { class: "dialog", role: "dialog", aria-modal: "true", tabindex: "-1", aria-labelledby: "te-rv-title",
            div { class: "dialog__head",
                h2 { class: "dialog__title", id: "te-rv-title", {format!("Revert {} to revision {n}", ctx.theme_name())} }
            }
            div { class: "dialog__body",
                p { style: "margin-top:0", {intro} }
                if needs_mode {
                    label { class: "radio",
                        input { r#type: "radio", name: "te-rv-mode",
                            checked: {move || mode() == RevertMode::EditsOnly},
                            oninput: move |_: String| set_mode(RevertMode::EditsOnly),
                        }
                        strong { {format!("Keep the newer files, undo only the edits since r{n}")} }
                        p { {move || {
                            let undone = revert.with(|d| d.as_ref().map(|d| {
                                let mut by: Vec<u64> = d.edits.iter().flat_map(|(_, by)| by.clone()).collect();
                                by.sort_unstable();
                                by.dedup();
                                by
                            })).unwrap_or_default();
                            if undone.is_empty() {
                                "Recommended. No edit since then to undo; the newer files stay.".to_owned()
                            } else {
                                format!("Recommended. Undoes {}. The newer files stay.", timeline::list_revisions(&undone))
                            }
                        }} }
                    }
                    label { class: "radio",
                        input { r#type: "radio", name: "te-rv-mode",
                            checked: {move || mode() == RevertMode::Exact},
                            oninput: move |_: String| set_mode(RevertMode::Exact),
                        }
                        strong { {format!("Go back to exactly r{n}, files included")} }
                        p { "Also takes the theme\u{2019}s files back to the ones r" {n.to_string()} " sat on. The newer files then wait as \u{201C}a different version\u{201D} until someone rebases onto them." }
                    }
                }
                {change_list(__scope, state, needs_mode)}
                div { class: "field", style: "margin-top:1rem",
                    label { r#for: "te-rv-msg", "Message" }
                    input { class: "input", id: "te-rv-msg",
                        value: {move || read(|d| d.message.clone())},
                        oninput: move |v: String| state.edit_revert(|d| d.message = v),
                    }
                }
                div { class: "result",
                    {plate(__scope, next, "plate")}
                    p { span { class: "tag src--revert", "Revert " small { {format!("to r{n}")} } } {format!(" \u{00B7} {author} \u{00B7} parent r{live}")} }
                    p { {format!("Goes live once it passes validation. {}", timeline::kept_in_history(n + 1, live))} }
                }
                if !revert.with(|d| d.as_ref().is_none_or(|d| d.error.is_empty())) {
                    div { class: "errorbox", role: "alert",
                        strong { {move || read(|d| if d.problems.is_empty() { "That didn\u{2019}t work.".to_owned() } else { format!("r{} doesn\u{2019}t pass validation: {}.", d.target.number, timeline::problems_summary(&d.problems)) })} }
                        p { {move || read(|d| d.problems.iter().find(|p| p.is_error()).map(|p| format!("{}: {}", timeline::problem_where(p), p.message)).unwrap_or_else(|| d.error.clone()))} }
                        if revert.with(|d| d.as_ref().is_some_and(|d| !d.problems.is_empty())) {
                            button { class: "btn btn--ghost btn--sm", r#type: "button",
                                disabled: {move || draft_open.is_some() || busy.get()},
                                title: if draft_open.is_some() { "Publish or discard the open draft first" } else { "" },
                                onclick: move || state.send_revert(true),
                                {format!("Bring r{n} into the draft")}
                            }
                        }
                    }
                }
                if let Some(changed) = draft_open {
                    p { class: "small muted", style: "margin-bottom:0",
                        {format!("The open draft ({}) stays as it is; it will need updating before it can publish. Validation runs again first.", count_files(changed))}
                    }
                }
            }
            div { class: "dialog__foot",
                button { class: "btn btn--ghost", r#type: "button",
                    onclick: move || state.revert.set(None),
                    "Cancel"
                }
                button { class: "btn btn--primary", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.send_revert(false),
                    {move || if busy.get() { "Reverting\u{2026}".to_owned() } else { format!("Revert to r{n}") }}
                }
            }
        }
    };
    arm_dialog(__scope, &root, move || state.revert.set(None));
    root
}

/// What the revert changes against live, for the mode chosen.
#[component]
fn change_list(state: HistoryState, needs_mode: bool) -> NodeHandle {
    let revert = state.revert;
    let edits_only = move || {
        needs_mode && revert.with(|d| d.as_ref().is_some_and(|d| d.mode == RevertMode::EditsOnly))
    };
    rsx! {
        div {
            if edits_only() {
                p { class: "field__label",
                    {move || revert.with(|d| d.as_ref().map(|d| format!("Files the undone edits changed ({})", count_files(d.edits.len())))).unwrap_or_default()}
                }
                for (path, by) in revert.with(|d| d.as_ref().map(|d| d.edits.clone()).unwrap_or_default()) {
                    div { key: path.clone(), class: "fileline",
                        b { class: "fs fs--m", "M" }
                        span { {path.clone()} }
                        span { class: "muted small", {format!("undoes {}", timeline::list_revisions(&by))} }
                    }
                }
            } else {
                match revert.with(|d| d.as_ref().and_then(|d| d.exact.clone())) {
                    None => p { class: "field__label", span { class: "spinner", aria-hidden: "true" } " Reading what changes\u{2026}" },
                    Some(files) => div {
                        p { class: "field__label", {format!("What changes against live ({})", count_files(files.len()))} }
                        for file in files.clone() {
                            div { key: file.path.clone(), class: "fileline",
                                {change_letter(__scope, file.status.clone())}
                                span { {file.path.clone()} }
                                {delta(__scope, file.patch.clone(), file.binary.clone())}
                            }
                        }
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rinch_core::events::dispatch_dismiss;

    use super::super::super::test_dom::{Screen, ctx};
    use super::*;

    fn open(state: HistoryState, needs_mode: bool) {
        state.revert.set(Some(RevertDialog {
            target: Rev {
                number: 4,
                ..Rev::default()
            },
            needs_mode,
            mode: RevertMode::EditsOnly,
            message: timeline::default_revert_message(4),
            exact: None,
            edits: Vec::new(),
            newer: None,
            error: String::new(),
            problems: Vec::new(),
            busy: false,
        }));
    }

    /// The revert dialog (#186): Escape cancels it wherever the focus is, its
    /// dialog traps Tab, and closing gives the focus back to what opened it.
    #[test]
    fn escape_cancels_the_revert_dialog_and_returns_the_focus() {
        let state = HistoryState::new(ctx());
        let s = Screen::mount(|scope| revert_dialog(scope, state));
        assert!(!dispatch_dismiss(), "closed: Escape is not the dialog's");

        s.opener.focus();
        open(state, true);
        let dialog = s.dialog().expect("the open dialog");
        assert!(dialog.get_attribute("data-trap-focus").is_some());
        s.lose_focus();

        assert!(dispatch_dismiss(), "the open dialog consumes Escape");
        assert!(state.revert.with(Option::is_none), "Escape cancelled it");
        assert!(s.dialog().is_none(), "and unmounted it");
        assert_eq!(
            s.focused(),
            Some(s.opener.node_id()),
            "the opener has the focus"
        );
    }

    /// Picking a mode updates the open dialog in place: the dialog (and the
    /// radio holding the focus) is not rebuilt under the user.
    #[test]
    fn picking_a_mode_keeps_the_dialog() {
        let state = HistoryState::new(ctx());
        let s = Screen::mount(|scope| revert_dialog(scope, state));
        open(state, true);
        let dialog = s.dialog().expect("the open dialog");

        state.edit_revert(|d| d.mode = RevertMode::Exact);
        let after = s.dialog().expect("still open");
        assert_eq!(after.node_id(), dialog.node_id(), "the same dialog");
        assert!(dialog.is_connected());
    }
}
