//! The fork dialog, opened from a row of the theme list (its live revision, or the
//! built-in) and from a revision in history: it asks the new theme's name and id,
//! forks, and opens the new theme's history. A refusal that names a field shows
//! under that field.
//!
//! Design: `docs/design/mockups/theme-editing/fork.html`.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::route::ThemeRoute;
use super::shared::{Ctx, arm_dialog, plate};
use super::timeline;
use crate::api::themes::{self as api, ForkTheme, Issue};

/// What is forked.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ForkFrom {
    /// The built-in theme, which has no revisions.
    BuiltIn,
    /// The theme's live revision, numbered as the list read it.
    Live(u64),
    /// One revision from history, with its message.
    Revision { number: u64, message: String },
}

/// The open dialog.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ForkDialog {
    theme: String,
    theme_name: String,
    from: ForkFrom,
    name: String,
    new_id: String,
    /// The id is still the one made from the name, so it follows the name.
    id_follows_name: bool,
    error: String,
    /// The request field the refusal names (`"name"`, `"new_id"`), or empty.
    field: String,
    /// The gate's problems, when it refused the forked files.
    problems: Vec<Issue>,
    busy: bool,
}

/// The id a name suggests: lowercase ASCII letters and digits, each other run of
/// characters one hyphen. The server's rule is ASCII letters, digits, `-` and `_`.
pub(super) fn id_from_name(name: &str) -> String {
    let mut id = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    id.trim_end_matches('-').to_owned()
}

/// The dialog's title.
fn title(theme_name: &str, from: &ForkFrom) -> String {
    match from {
        ForkFrom::Revision { number, .. } => format!("Fork revision {number} of {theme_name}"),
        ForkFrom::BuiltIn | ForkFrom::Live(_) => format!("Fork {theme_name}"),
    }
}

/// The source box's first line.
fn source_line(theme_name: &str, from: &ForkFrom) -> String {
    match from {
        ForkFrom::BuiltIn => format!("{theme_name}, as this Ferropress ships it"),
        ForkFrom::Live(n) => format!("{theme_name}, live revision {n}"),
        ForkFrom::Revision { message, .. } if !message.is_empty() => message.clone(),
        ForkFrom::Revision { number, .. } => format!("{theme_name}, revision {number}"),
    }
}

/// The source box's second line: what the fork is.
fn source_note(theme_name: &str, from: &ForkFrom) -> String {
    match from {
        ForkFrom::BuiltIn => "Its templates are copied into a new theme kept in this site\u{2019}s store, which you can edit here. Ferropress updates don\u{2019}t change the copy.".to_owned(),
        ForkFrom::Live(_) => "Its files are copied into a new theme kept in this site\u{2019}s store. It has no folder, so a deploy never changes it.".to_owned(),
        ForkFrom::Revision { .. } => format!("Its files are copied into a new theme kept in this site\u{2019}s store. {theme_name} is not changed."),
    }
}

/// The fork dialog's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ForkState {
    dialog: Signal<Option<ForkDialog>>,
    ctx: Ctx,
}

impl ForkState {
    pub(super) fn new(ctx: Ctx) -> Self {
        ForkState {
            dialog: Signal::new(None),
            ctx,
        }
    }

    /// Open the dialog to fork `theme` (named `theme_name`) from `from`.
    pub(super) fn open(self, theme: String, theme_name: String, from: ForkFrom) {
        let name = format!("{theme_name} copy");
        self.dialog.set(Some(ForkDialog {
            new_id: id_from_name(&name),
            name,
            id_follows_name: true,
            theme,
            theme_name,
            from,
            error: String::new(),
            field: String::new(),
            problems: Vec::new(),
            busy: false,
        }));
    }

    /// Close the dialog (a move to another screen does too).
    pub(super) fn close(self) {
        self.dialog.set(None);
    }

    fn edit(self, change: impl FnOnce(&mut ForkDialog)) {
        self.dialog.update(|d| {
            if let Some(d) = d {
                change(d);
            }
        });
    }

    fn set_name(self, name: String) {
        self.edit(|d| {
            if d.id_follows_name {
                d.new_id = id_from_name(&name);
            }
            d.name = name;
            d.clear_error();
        });
    }

    fn set_id(self, id: String) {
        self.edit(|d| {
            d.new_id = id;
            d.id_follows_name = false;
            d.clear_error();
        });
    }

    /// Fork, then open the new theme's history.
    fn send(self) {
        let Some(dialog) = self.dialog.get() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let body = ForkTheme {
            revision: match dialog.from {
                ForkFrom::Revision { number, .. } => Some(number),
                ForkFrom::BuiltIn | ForkFrom::Live(_) => None,
            },
            new_id: dialog.new_id.trim().to_owned(),
            name: dialog.name.trim().to_owned(),
        };
        self.edit(|d| {
            d.busy = true;
            d.clear_error();
        });
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::fork(&dialog.theme, &body).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(forked) => {
                    self.dialog.set(None);
                    self.ctx.go(ThemeRoute::History(forked.id));
                }
                Err(e) => {
                    let field = e.field.clone().unwrap_or_default();
                    let problems = e.problems.clone();
                    let message = self.ctx.failed(&e);
                    self.edit(|d| {
                        d.busy = false;
                        if let Some(message) = message {
                            d.error = message;
                            d.field = field;
                            d.problems = problems;
                        }
                    });
                }
            }
        });
    }
}

impl ForkDialog {
    fn clear_error(&mut self) {
        self.error.clear();
        self.field.clear();
        self.problems.clear();
    }

    /// The error box's heading: what failed.
    fn refusal_heading(&self) -> String {
        if self.problems.is_empty() {
            "The fork didn\u{2019}t work.".to_owned()
        } else {
            format!(
                "The forked files don\u{2019}t pass validation: {}.",
                timeline::problems_summary(&self.problems)
            )
        }
    }

    /// The error box's detail: the first error the gate found, or the refusal.
    fn refusal_detail(&self) -> String {
        self.problems
            .iter()
            .find(|p| p.is_error())
            .map(|p| format!("{}: {}", timeline::problem_where(p), p.message))
            .unwrap_or_else(|| self.error.clone())
    }
}

/// The dialog, while one is open.
#[component]
pub(super) fn fork_dialog(state: ForkState) -> NodeHandle {
    let dialog = state.dialog;
    // Only opening and closing rebuild the dialog; typing updates it in place.
    let open = Memo::new(move || dialog.with(Option::is_some));
    rsx! {
        div {
            if open.get() {
                div { class: "scrim",
                    {dialog_body(__scope, state)}
                }
            }
        }
    }
}

/// The dialog itself. What is forked is fixed while it is open; the fields and the
/// refusal are read from the dialog's state.
#[component]
fn dialog_body(state: ForkState) -> NodeHandle {
    let dialog = state.dialog;
    let Some(fixed) = dialog.get() else {
        return rsx! { div {} };
    };
    let read =
        move |f: fn(&ForkDialog) -> String| dialog.with(|d| d.as_ref().map(f).unwrap_or_default());
    let busy = Memo::new(move || dialog.with(|d| d.as_ref().is_some_and(|d| d.busy)));
    let refused = move |field: &'static str| {
        dialog.with(|d| {
            d.as_ref()
                .is_some_and(|d| !d.error.is_empty() && d.field == field)
        })
    };
    let elsewhere = move || {
        dialog.with(|d| {
            d.as_ref()
                .is_some_and(|d| !d.error.is_empty() && d.field != "name" && d.field != "new_id")
        })
    };
    let badge = match &fixed.from {
        ForkFrom::BuiltIn => rsx! { span { class: "tag tag--builtin", "Built in" } },
        ForkFrom::Live(n) | ForkFrom::Revision { number: n, .. } => plate(__scope, *n, "plate"),
    };
    let root = rsx! {
        div { class: "dialog", role: "dialog", aria-modal: "true", tabindex: "-1", aria-labelledby: "te-fk-title",
            style: "width:min(36rem,100%)",
            div { class: "dialog__head",
                h2 { class: "dialog__title", id: "te-fk-title", {title(&fixed.theme_name, &fixed.from)} }
            }
            div { class: "dialog__body",
                div { class: "forkfrom",
                    {badge}
                    p { class: "forkfrom__src", {source_line(&fixed.theme_name, &fixed.from)} }
                    p { {source_note(&fixed.theme_name, &fixed.from)} }
                }
                div { class: "field",
                    label { r#for: "te-fk-name", "Name" }
                    input { class: "input", id: "te-fk-name",
                        aria-invalid: {move || refused("name").to_string()},
                        value: {move || read(|d| d.name.clone())},
                        oninput: move |v: String| state.set_name(v),
                    }
                    if refused("name") {
                        p { class: "field__err", role: "alert", {move || read(|d| d.error.clone())} }
                    }
                }
                div { class: "field",
                    label { r#for: "te-fk-id", "Id" }
                    input { class: "input input--id", id: "te-fk-id",
                        spellcheck: "false", autocomplete: "off",
                        aria-invalid: {move || refused("new_id").to_string()},
                        value: {move || read(|d| d.new_id.clone())},
                        oninput: move |v: String| state.set_id(v),
                    }
                    if refused("new_id") {
                        p { class: "field__err", role: "alert", {move || read(|d| d.error.clone())} }
                    } else {
                        p { class: "field__hint", "Letters, digits and hyphens. It can\u{2019}t be changed later." }
                    }
                }
                if elsewhere() {
                    div { class: "errorbox", role: "alert",
                        strong { {move || read(ForkDialog::refusal_heading)} }
                        p { {move || read(ForkDialog::refusal_detail)} }
                    }
                }
            }
            div { class: "dialog__foot",
                span { class: "muted", "The fork is not active until you activate it." }
                button { class: "btn btn--ghost", r#type: "button",
                    onclick: move || state.close(),
                    "Cancel"
                }
                button { class: "btn btn--primary", r#type: "button",
                    disabled: {move || busy.get()},
                    onclick: move || state.send(),
                    {move || if busy.get() { "Forking\u{2026}" } else { "Fork" }}
                }
            }
        }
    };
    arm_dialog(__scope, &root, move || state.close());
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fork dialog (#186): Escape cancels it wherever the focus is, its
    /// dialog traps Tab, and closing gives the focus back to what opened it.
    #[test]
    fn escape_cancels_the_fork_dialog_and_returns_the_focus() {
        use rinch_core::events::dispatch_dismiss;

        use super::super::test_dom::{Screen, ctx};

        let state = ForkState::new(ctx());
        let s = Screen::mount(|scope| fork_dialog(scope, state));
        assert!(!dispatch_dismiss(), "closed: Escape is not the dialog's");

        s.opener.focus();
        state.open("bold".into(), "Bold".into(), ForkFrom::BuiltIn);
        let dialog = s.dialog().expect("the open dialog");
        assert!(dialog.get_attribute("data-trap-focus").is_some());
        assert_eq!(
            s.focused(),
            Some(dialog.node_id()),
            "opening took the focus in"
        );
        s.lose_focus();

        assert!(dispatch_dismiss(), "the open dialog consumes Escape");
        assert!(state.dialog.with(Option::is_none), "Escape cancelled it");
        assert!(s.dialog().is_none(), "and unmounted it");
        assert_eq!(
            s.focused(),
            Some(s.opener.node_id()),
            "the opener has the focus"
        );
        assert!(!dispatch_dismiss(), "its entry went with it");
    }

    #[test]
    fn a_name_suggests_an_id_the_server_takes() {
        assert_eq!(id_from_name("Big and Bold copy"), "big-and-bold-copy");
        assert_eq!(id_from_name("  Café — Noir!  "), "caf-noir");
        assert_eq!(id_from_name("r2_d2"), "r2-d2");
        assert_eq!(id_from_name("***"), "");
    }

    #[test]
    fn the_dialog_says_what_is_forked() {
        let rev = ForkFrom::Revision {
            number: 30,
            message: "Deploy of 28 November".into(),
        };
        assert_eq!(
            title("Big and Bold", &rev),
            "Fork revision 30 of Big and Bold"
        );
        assert_eq!(source_line("Big and Bold", &rev), "Deploy of 28 November");
        assert_eq!(title("Letterpress", &ForkFrom::BuiltIn), "Fork Letterpress");
        assert_eq!(
            source_line("Big and Bold", &ForkFrom::Live(36)),
            "Big and Bold, live revision 36"
        );
        let untitled = ForkFrom::Revision {
            number: 4,
            message: String::new(),
        };
        assert_eq!(source_line("Bold", &untitled), "Bold, revision 4");
    }

    #[test]
    fn a_gate_refusal_names_its_first_error() {
        let mut dialog = ForkDialog {
            theme: "bold".into(),
            theme_name: "Bold".into(),
            from: ForkFrom::Live(3),
            name: "Bold copy".into(),
            new_id: "bold-copy".into(),
            id_follows_name: true,
            error: "the forked files don't pass validation".into(),
            field: String::new(),
            problems: Vec::new(),
            busy: false,
        };
        assert_eq!(dialog.refusal_heading(), "The fork didn\u{2019}t work.");
        assert_eq!(dialog.refusal_detail(), dialog.error);
        dialog.problems = vec![
            Issue {
                severity: "warning".into(),
                message: "unused".into(),
                ..Issue::default()
            },
            Issue {
                severity: "error".into(),
                path: Some("templates/base.html".into()),
                line: Some(4),
                message: "unknown tag".into(),
                ..Issue::default()
            },
        ];
        assert_eq!(
            dialog.refusal_heading(),
            "The forked files don\u{2019}t pass validation: 1 error, 1 warning."
        );
        assert_eq!(
            dialog.refusal_detail(),
            "templates/base.html:4: unknown tag"
        );
        dialog.clear_error();
        assert!(dialog.problems.is_empty() && dialog.error.is_empty());
    }
}
