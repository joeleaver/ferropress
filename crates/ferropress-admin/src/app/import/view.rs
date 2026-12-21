//! The Import screen's view: the masthead, the three stages, the export (a drop zone
//! before one is chosen, then what it holds), the options and the run buttons, the
//! running job's bar (this user's, or someone else's that keeps theirs back), with
//! Cancel, and the ended job's report; for anyone but an Administrator, only a notice
//! that they can't import. State and requests: the parent module.

use rinch::prelude::*;

use super::super::media_upload::human_size;
use super::ImportScreen;
use super::archive::archive_row;
use super::model::{self, LEVELS, ROLES, STEPS};
use crate::api::{ImportJob, ImportResult};

/// The import being cancelled, or not.
fn cancel_label(job: Option<&ImportJob>, asked: bool) -> &'static str {
    if asked || job.is_some_and(|j| j.cancelled_by.is_some()) {
        "Cancelling\u{2026}"
    } else {
        "Cancel"
    }
}

/// The whole Import view.
#[component]
pub(in super::super) fn import_view(screen: ImportScreen) -> NodeHandle {
    let error = screen.error;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Import from WordPress" }
                    span { class: "masthead__spacer" }
                }
            }
            if !screen.may_import() {
                div { class: "wrap imp",
                    div { class: "imp__denied", role: "alert",
                        p { class: "imp__denied-title", "Only Administrators can import." }
                        p {
                            "Importing a WordPress site makes accounts, categories, menus and \
                             redirects, and writes posts in every author\u{2019}s name, so it is for \
                             Administrators. Ask one to run it."
                        }
                    }
                }
            } else {
                div { class: "wrap imp",
                    p { class: "imp__intro",
                        "Bring a WordPress site\u{2019}s posts, pages, images, documents, comments and menus here from \
                         its export file (in WordPress: Tools \u{203a} Export \u{203a} All content). Try it \
                         first: a dry run shows everything the import would do and changes nothing. \
                         Running it again later brings only what changed."
                    }
                    {stages(__scope, screen)}
                    {chooser(__scope, screen)}
                    if let Some(message) = error.get() {
                        p { class: "imp__err", role: "alert", {message} }
                    }
                    {controls(__scope, screen)}
                    if screen.blocked() {
                        {run_box(__scope, screen, screen.busy)}
                    }
                    if screen.running() {
                        {run_box(__scope, screen, screen.job)}
                    }
                    if let Some((job, result)) = screen.report() {
                        {report(__scope, screen, job, result)}
                    }
                }
            }
        }
    }
}

impl ImportScreen {
    /// The ended job and its report.
    fn report(self) -> Option<(ImportJob, ImportResult)> {
        self.job.with(|j| {
            let j = j.as_ref().filter(|j| j.status != "running")?;
            Some((j.clone(), j.result.clone()?))
        })
    }

    /// Whether nothing can be started now: a job runs, or the archive is on its way.
    fn held_back(self) -> bool {
        self.running() || self.blocked() || self.archive.sending()
    }

    /// Whether the last import (not a dry run) went through: a cancelled one did not.
    fn imported(self) -> bool {
        self.report()
            .is_some_and(|(job, _)| !job.dry_run && job.status == "done")
    }
}

/// "1 Choose the export · 2 Dry run · 3 Import", each marked done or under way.
#[component]
fn stages(screen: ImportScreen) -> NodeHandle {
    let class = move |stage: usize| {
        let has_upload = screen.upload.with(Option::is_some);
        let tried = screen.tried.get();
        let (done, now) = match stage {
            1 => (has_upload, !has_upload),
            2 => (tried, has_upload && !tried),
            _ => (screen.imported(), tried && !screen.imported()),
        };
        if done {
            "imp__stage imp__stage--done"
        } else if now {
            "imp__stage imp__stage--now"
        } else {
            "imp__stage"
        }
    };
    rsx! {
        ol { class: "imp__stages",
            li { class: {move || class(1)}, b { "1" } " Choose the export" }
            li { class: {move || class(2)}, b { "2" } " Dry run" }
            li { class: {move || class(3)}, b { "3" } " Import" }
        }
    }
}

/// Before an export: the drop zone. After: its name, its source and what it holds.
#[component]
fn chooser(screen: ImportScreen) -> NodeHandle {
    let ImportScreen {
        upload, sending, ..
    } = screen;
    rsx! {
        div {
            if let Some(name) = sending.get() {
                div { class: "imp__drop", role: "status",
                    span { class: "imp__drop-title", "Reading the export\u{2026}" }
                    span { class: "imp__drop-note", {name} }
                }
            } else if let Some(u) = upload.get() {
                div { class: "imp__file",
                    span { class: "imp__file-name", {u.name.clone()} }
                    span { class: "imp__file-site",
                        {[model::source_line(&u.title, &u.site_url), human_size(u.size)]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" \u{b7} ")}
                    }
                    button {
                        class: "btn btn--quiet",
                        r#type: "button",
                        disabled: {move || screen.running()},
                        onclick: move || screen.choose(),
                        "Choose another"
                    }
                    ul { class: "imp__holds",
                        for (n, what) in model::holds(&u.counts) {
                            li { key: what, b { {n.to_string()} } {format!(" {what}")} }
                        }
                    }
                }
            } else {
                button {
                    class: "imp__drop",
                    r#type: "button",
                    onclick: move || screen.choose(),
                    span { class: "imp__drop-title", "Choose a WordPress export" }
                    span { class: "imp__drop-note",
                        "An .xml file, up to 64 MB. Larger exports go through the command line."
                    }
                }
            }
        }
    }
}

/// The options and the run buttons, once an export is here.
#[component]
fn controls(screen: ImportScreen) -> NodeHandle {
    let ImportScreen {
        upload,
        tried,
        overwrite,
        reconvert,
        fetch_external,
        author_role,
        posts_page,
        ..
    } = screen;
    rsx! {
        div {
            if upload.with(Option::is_some) {
                {archive_row(__scope, screen)}
                div { class: "imp__opts",
                    div { class: "imp__opt",
                        label {
                            input {
                                r#type: "checkbox",
                                checked: {move || overwrite.get()},
                                disabled: {move || screen.running()},
                                oninput: move |v: String| screen.set_option(|s| s.overwrite.set(v == "true")),
                            }
                            " Replace what was edited here"
                        }
                        small {
                            "Posts and pages changed on this site since an earlier import are left \
                             alone unless you tick this."
                        }
                    }
                    div { class: "imp__opt",
                        label {
                            input {
                                r#type: "checkbox",
                                checked: {move || reconvert.get()},
                                disabled: {move || screen.running()},
                                oninput: move |v: String| screen.set_option(|s| s.reconvert.set(v == "true")),
                            }
                            " Convert unchanged posts again"
                        }
                        small {
                            "Posts and pages imported before are converted again with this \
                             version, as if new. Without it, only those this version converts \
                             better are. What was edited here stays as it is unless you also \
                             tick Replace."
                        }
                    }
                    div { class: "imp__opt",
                        label {
                            input {
                                r#type: "checkbox",
                                checked: {move || fetch_external.get()},
                                disabled: {move || screen.running()},
                                oninput: move |v: String| screen.set_option(|s| s.fetch_external.set(v == "true")),
                            }
                            " Download images from other sites"
                        }
                        small {
                            "Images posts show from another site (a CDN, an image host) are \
                             copied into the media library and stay images. Without it they \
                             become links to where they are. The dry run lists them and \
                             downloads nothing."
                        }
                    }
                    div { class: "imp__opt",
                        label { r#for: "imp-role", "Role for new authors" }
                        select {
                            id: "imp-role",
                            class: "input",
                            disabled: {move || screen.running()},
                            value: {move || author_role.get()},
                            oninput: move |v: String| screen.set_option(|s| s.author_role.set(v)),
                            for (value, label) in ROLES {
                                option { key: value, value: value, {label} }
                            }
                        }
                    }
                    div { class: "imp__opt",
                        label { r#for: "imp-posts-page", "Posts page" }
                        input {
                            id: "imp-posts-page",
                            class: "input",
                            r#type: "text",
                            placeholder: "blog",
                            disabled: {move || screen.running()},
                            value: {move || posts_page.get()},
                            oninput: move |v: String| screen.set_option(|s| s.posts_page.set(v)),
                        }
                        small {
                            "The path of the page that lists your posts on the old site (for \
                             example blog). WordPress exports don't include it."
                        }
                    }
                }
                div { class: "imp__go",
                    button {
                        class: {move || if tried.get() { "btn btn--ghost" } else { "btn btn--primary" }},
                        r#type: "button",
                        disabled: {move || screen.held_back()},
                        onclick: move || screen.run(true),
                        {move || if tried.get() { "Dry run again" } else { "Dry run" }}
                    }
                    button {
                        class: "btn btn--primary",
                        r#type: "button",
                        disabled: {move || screen.held_back() || !tried.get()},
                        onclick: move || screen.run(false),
                        "Import"
                    }
                    span { class: "imp__go-note",
                        {move || if screen.archive.sending() {
                            "The uploads archive is on its way: wait for it, or cancel it."
                        } else if tried.get() {
                            "The dry run\u{2019}s report is below: importing does what it shows."
                        } else {
                            "Start with a dry run: it changes nothing."
                        }}
                    }
                }
            }
        }
    }
}

/// A running job (`job`: this user's, or someone else's keeping theirs back): whose and
/// what it is doing, a bar of seven steps, and Cancel.
#[component]
fn run_box(screen: ImportScreen, job: Signal<Option<ImportJob>>) -> NodeHandle {
    let cancelling = screen.cancelling;
    let me = screen.me();
    let progress = move || job.with(|j| j.as_ref().map(|j| j.progress.clone()).unwrap_or_default());
    rsx! {
        section { class: "imp__run", aria-live: "polite",
            div { class: "imp__run-head",
                span { class: "imp__run-title",
                    {move || job.with(|j| j.as_ref().map(|j| model::run_title(j, me.as_deref())).unwrap_or_default())}
                }
                span { class: "imp__run-count", {move || model::run_count(&progress())} }
                button {
                    class: "btn btn--quiet imp__cancel",
                    r#type: "button",
                    // Until the server has the job, there is nothing to cancel.
                    disabled: {move || cancelling.get()
                        || job.with(|j| j.as_ref().is_none_or(|j| j.cancelled_by.is_some()))},
                    onclick: move || screen.cancel(),
                    {move || job.with(|j| cancel_label(j.as_ref(), cancelling.get()))}
                }
            }
            if let Some(line) = job.with(|j| j.as_ref().filter(|j| !model::is_mine(j, screen.me().as_deref())).map(model::busy_line)) {
                p { class: "imp__run-note", {line} }
            }
            div { class: "imp__bar",
                for (index, (name, _)) in STEPS.into_iter().enumerate() {
                    div {
                        key: name,
                        class: {move || if model::step_fill(&progress(), index) == 100 {
                            "imp__seg imp__seg--done"
                        } else {
                            "imp__seg"
                        }},
                        i { style: {move || format!("width:{}%", model::step_fill(&progress(), index))} }
                    }
                }
            }
            div { class: "imp__steps",
                for (index, (name, label)) in STEPS.into_iter().enumerate() {
                    span {
                        key: name,
                        class: {move || if progress().step_number == index + 1 { "is-now" } else { "" }},
                        {label}
                    }
                }
            }
        }
    }
}

/// The ended job's report.
#[component]
fn report(screen: ImportScreen, job: ImportJob, result: ImportResult) -> NodeHandle {
    let rows = model::tally_rows(&result);
    let failed = job
        .error
        .clone()
        .map(|e| rsx! { p { class: "imp__err", role: "alert", {e} } });
    rsx! {
        section { class: "imp__report",
            div { class: "imp__verdict",
                h2 { {model::verdict_title(&job, &result)} }
                p { {model::verdict_line(&job, &result)} }
            }
            {failed}
            if !rows.is_empty() {
                table { class: "table imp__tally",
                    thead {
                        tr {
                            th { "What" }
                            th { class: "t-num", "New" }
                            th { class: "t-num", "Updated" }
                            th { class: "t-num", "Unchanged" }
                            th { class: "t-num", "Conflicts" }
                            th { class: "t-num", "Failed" }
                            th { class: "t-num", "Skipped" }
                        }
                    }
                    tbody {
                        for (kind, counts) in rows.clone() {
                            tr { key: kind.clone(),
                                td { class: "imp__kind", {kind.clone()} }
                                for (column, n) in counts.into_iter().enumerate() {
                                    td { key: column, class: tally_class(column, n), {n.to_string()} }
                                }
                            }
                        }
                    }
                }
            }
            {findings(__scope, screen, result)}
        }
    }
}

/// A tally cell's class: zero fades, new is marked, conflicts and failures stand out.
fn tally_class(column: usize, n: usize) -> &'static str {
    match (column, n) {
        (_, 0) => "t-num is-zero",
        (0, _) => "t-num is-made",
        (3, _) => "t-num is-conflict",
        (4, _) => "t-num is-failed",
        _ => "t-num",
    }
}

/// The findings tabs: position, level, words.
fn level_tabs() -> Vec<(usize, &'static str, &'static str)> {
    LEVELS
        .iter()
        .enumerate()
        .map(|(index, (value, label))| (index, *value, *label))
        .collect()
}

/// The findings, a tab per level, with the codes of the tab showing and a page at a time.
#[component]
fn findings(screen: ImportScreen, result: ImportResult) -> NodeHandle {
    let ImportScreen {
        level,
        findings,
        reading,
        ..
    } = screen;
    let total: usize = result.errors + result.warnings + result.notes;
    let counts = LEVELS.map(|(l, _)| model::level_count(&result, l));
    let codes = result.codes.clone();
    rsx! {
        div {
            if total == 0 {
                p { class: "imp__empty", "Nothing to report: every item came across as it was." }
            } else {
                div { class: "imp__tabs", role: "tablist",
                    for (index, value, label) in level_tabs() {
                        button {
                            key: value,
                            class: "imp__tab",
                            role: "tab",
                            r#type: "button",
                            aria-selected: {move || if level.get() == value { "true" } else { "false" }},
                            onclick: move || screen.show_level(str::to_owned(value)),
                            {label} " " span { {format!("{}", counts[index])} }
                        }
                    }
                }
                div { class: "imp__codes",
                    for c in codes.iter().filter(|c| c.level == level.get()).cloned().collect::<Vec<_>>() {
                        span { key: format!("{}:{}", c.level, c.code), class: "imp__code",
                            {c.code.clone()} " " b { {c.count.to_string()} }
                        }
                    }
                }
                ul { class: "imp__findings",
                    for (index, badge, word, f) in findings.get().into_iter().enumerate().map(|(i, f)| {
                        (i, format!("imp__lvl imp__lvl--{}", f.level), model::level_word(&f.level), f)
                    }) {
                        li { key: index, class: "imp__finding",
                            span { class: badge, {word} }
                            span { class: "imp__subject",
                                {f.subject.label.clone()} " "
                                small { {model::subject_ref(&f.subject.kind, f.subject.wp_id)} }
                            }
                            span { class: "imp__msg", {f.message.clone()} }
                            if let Some(detail) = f.detail.clone() {
                                code { class: "imp__detail", {detail} }
                            }
                        }
                    }
                }
                div { class: "imp__more",
                    if findings.with(Vec::len) < counts[LEVELS.iter().position(|(l, _)| *l == level.get()).unwrap_or(0)] {
                        button {
                            class: "btn btn--ghost",
                            r#type: "button",
                            disabled: {move || reading.get()},
                            onclick: move || screen.read_findings(),
                            {format!("Show {} more", model::PAGE)}
                        }
                    }
                    span {
                        {move || {
                            let of = LEVELS.iter().position(|(l, _)| *l == level.get()).map_or(0, |i| counts[i]);
                            format!("Showing {} of {of}", findings.with(Vec::len))
                        }}
                    }
                }
            }
        }
    }
}
