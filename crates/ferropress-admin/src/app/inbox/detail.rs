//! One submission (see the parent module): its values under the labels they were
//! sent with, as text; the checks' signals; its deliveries; and mark and delete.

use rinch::prelude::*;

use super::super::{Icon, icon};
use super::InboxScreen;
use super::model;
use crate::api::{self, Mark, SubmissionDetail, Verdict};

/// The open submission, `detail` (redrawn whole when it changes: the parent keys it).
#[component]
pub(super) fn submission_view(screen: InboxScreen, detail: SubmissionDetail) -> NodeHandle {
    let row = &detail.row;
    let mut line = row.form.title.clone();
    let age = api::fmt_age(&row.created_at);
    if !age.is_empty() {
        line.push_str(&format!(", {age}"));
    }
    if !row.source_path.is_empty() {
        line.push_str(&format!(", from {}", row.source_path));
    }
    let verdict = row.verdict;
    let read = row.read;
    let values: Vec<NodeHandle> = detail
        .fields
        .iter()
        .map(|f| {
            let label = if f.label.is_empty() {
                f.name.clone()
            } else {
                f.label.clone()
            };
            let dd = match model::value_text(&f.value) {
                Some(text) => rsx! { dd { {text} } },
                None => rsx! { dd { class: "is-empty", "Not filled in" } },
            };
            rsx! { div { class: "fmsub__pair", dt { {label} } {dd} } }
        })
        .collect();
    let signals: Option<NodeHandle> = (!row.signals.is_empty()).then(|| {
        let chips: Vec<NodeHandle> = row
            .signals
            .iter()
            .map(|s| rsx! { span { class: "chip", {model::signal_text(s)} } })
            .collect();
        rsx! {
            div { class: "fmsub__meta",
                "What the checks noticed: "
                span { class: "fmsub__signals", {chips} }
            }
        }
    });
    let deliveries: Option<NodeHandle> = (!detail.deliveries.is_empty()).then(|| {
        let items: Vec<NodeHandle> = detail
            .deliveries
            .iter()
            .map(|d| rsx! { li { {model::delivery_line(d)} } })
            .collect();
        rsx! {
            div {
                h3 { class: "fmsub__head", "Deliveries" }
                ul { class: "fmsub__deliveries", {items} }
            }
        }
    });
    let verdict_note: Option<NodeHandle> = match verdict {
        Verdict::Ok => None,
        Verdict::Suspect => Some(rsx! { span { class: "stamp verdict--suspect", "Suspect" } }),
        Verdict::Spam => Some(rsx! { span { class: "stamp verdict--spam", "Spam" } }),
    };
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    button { class: "btn btn--quiet", r#type: "button",
                        onclick: move || screen.close(),
                        {icon(__scope, Icon::Back)}
                        "Submissions"
                    }
                    span { class: "masthead__here", {line} }
                    {verdict_note}
                    span { class: "masthead__spacer" }
                    button { class: "btn", r#type: "button",
                        onclick: move || screen.mark_open(if read { Mark::Unread } else { Mark::Read }),
                        {if read { "Mark unread" } else { "Mark read" }}
                    }
                    button { class: "btn", r#type: "button",
                        onclick: move || screen.mark_open(if verdict == Verdict::Spam { Mark::NotSpam } else { Mark::Spam }),
                        {if verdict == Verdict::Spam { "Not spam" } else { "Spam" }}
                    }
                    button { class: "btn btn--danger", r#type: "button",
                        onclick: move || screen.delete_open(),
                        "Delete"
                    }
                }
            }
            div { class: "wrap",
                div { class: "fmsub",
                    dl { class: "fmsub__values", {values} }
                    {signals}
                    {deliveries}
                }
            }
        }
    }
}
