//! The Posts and Pages screens (`design/revamp/layout.html`): the page bar with
//! "New post"/"New page", the status tabs with their counts, the search, and a
//! dense full-width table (thumbnail, title over its address, author, status,
//! date, and Edit/View on hover). Pages keep their tree order, each indented by
//! its depth. Below 900px the secondary columns fold away.
//!
//! Rows open in the editor. There are no bulk actions or trash here: the admin
//! API has no bulk or delete route for posts and pages, so the table offers
//! only what the server can do.

use rinch::prelude::*;

use super::content_list::EntityKind;
use super::content_rows::{Row, StatusTab, page_rows, post_rows, tabs};
use super::icons::{Icon, icon};
use super::page_editor::{PageMeta, new_page, open_page};
use super::post_editor::{new_post, open_post};
use super::{EditorCtx, Load, api};
use crate::api::PostSummary;

/// The nouns of the showing kind: (singular, plural).
fn nouns(kind: EntityKind) -> (&'static str, &'static str) {
    match kind {
        EntityKind::Post => ("post", "posts"),
        EntityKind::Page => ("page", "pages"),
    }
}

/// The count line under the table: how many rows show, out of how many when a filter hides some.
fn count_line(kind: EntityKind, shown: usize, total: usize) -> String {
    let (one, many) = nouns(kind);
    let noun = if total == 1 { one } else { many };
    if shown == total {
        format!("{total} {noun}")
    } else {
        format!("{shown} of {total} {noun}")
    }
}

/// The empty-table line: nothing written yet, or nothing the filter lets through.
fn empty_line(kind: EntityKind, total: usize) -> String {
    let (_, many) = nouns(kind);
    if total == 0 {
        format!("No {many} yet.")
    } else {
        format!("No {many} match.")
    }
}

/// A filter value that belongs to one kind: switching Posts ⇄ Pages starts the
/// other list unfiltered, without an effect resetting state behind the view.
fn for_kind<T: Default>(stored: (EntityKind, T), kind: EntityKind) -> T {
    if stored.0 == kind {
        stored.1
    } else {
        T::default()
    }
}

/// The List view. `editor_ctx.kind` picks posts or pages; a row opens its entry
/// in the editor. `tab_pick` is the chosen status tab and the kind it was chosen
/// for, owned by the app so Home can open the list on a given tab.
#[component]
pub(super) fn content_list_view(
    editor_ctx: EditorCtx,
    page_meta: PageMeta,
    posts: Signal<Vec<PostSummary>>,
    page_list: Signal<Vec<api::PageSummary>>,
    list_state: Signal<Load>,
    tab_pick: Signal<(EntityKind, StatusTab)>,
) -> NodeHandle {
    let EditorCtx { kind, notice, .. } = editor_ctx;
    let query_pick = Signal::new((EntityKind::Post, String::new()));
    let tab = Memo::new(move || for_kind(tab_pick.get(), kind.get()));
    let query = Memo::new(move || for_kind(query_pick.get(), kind.get()));

    let statuses = Memo::new(move || -> Vec<String> {
        match kind.get() {
            EntityKind::Post => posts.get().into_iter().map(|p| p.status).collect(),
            EntityKind::Page => page_list.get().into_iter().map(|p| p.status).collect(),
        }
    });
    let rows = Memo::new(move || {
        let now = js_sys::Date::now() as i64;
        match kind.get() {
            EntityKind::Post => post_rows(&posts.get(), tab.get(), &query.get(), now),
            EntityKind::Page => page_rows(&page_list.get(), tab.get(), &query.get(), now),
        }
    });
    let tab_list = Memo::new(move || {
        let statuses = statuses.get();
        tabs(statuses.iter().map(String::as_str), tab.get())
    });
    let ready = move || matches!(list_state.get(), Load::Ready);

    rsx! {
        div {
            header { class: "masthead",
                div { class: "masthead__bar",
                    span { class: "masthead__here",
                        {move || match kind.get() {
                            EntityKind::Post => "Posts",
                            EntityKind::Page => "Pages",
                        }}
                    }
                    span { class: "masthead__spacer" }
                    button {
                        class: "btn btn--primary btn--inline",
                        r#type: "button",
                        onclick: move || match kind.get() {
                            EntityKind::Post => new_post(editor_ctx),
                            EntityKind::Page => new_page(editor_ctx, page_meta),
                        },
                        {icon(__scope, Icon::Plus)}
                        {move || match kind.get() {
                            EntityKind::Post => "New post",
                            EntityKind::Page => "New page",
                        }}
                    }
                }
            }
            div { class: "wrap",
                if !notice.get().is_empty() {
                    div { class: "galley__state err", role: "alert", {move || notice.get()} }
                }
                div { class: "ltabs", role: "tablist",
                    aria-label: move || match kind.get() {
                        EntityKind::Post => "Posts by status",
                        EntityKind::Page => "Pages by status",
                    },
                    for (each, n) in tab_list.get() {
                        button {
                            key: format!("{}:{n}", each.label()),
                            r#type: "button",
                            role: "tab",
                            aria-selected: move || if tab.get() == each { "true" } else { "false" },
                            onclick: move || tab_pick.set((kind.get(), each)),
                            {each.label()}
                            span { class: "n", {move || if ready() { n.to_string() } else { String::new() }} }
                        }
                    }
                }
                div { class: "tools",
                    label { class: "search",
                        {icon(__scope, Icon::Search)}
                        input {
                            r#type: "search",
                            placeholder: move || match kind.get() {
                                EntityKind::Post => "Search posts",
                                EntityKind::Page => "Search pages",
                            },
                            aria-label: move || match kind.get() {
                                EntityKind::Post => "Search posts",
                                EntityKind::Page => "Search pages",
                            },
                            value: move || query.get(),
                            oninput: move |v: String| query_pick.set((kind.get(), v)),
                        }
                    }
                }
                if matches!(list_state.get(), Load::Loading) {
                    div { class: "galley__state", "Loading\u{2026}" }
                }
                if matches!(list_state.get(), Load::Error) {
                    div { class: "galley__state err", role: "alert",
                        {move || format!("The {} couldn't be loaded. Reload to try again.", nouns(kind.get()).1)}
                    }
                }
                if ready() && !rows.get().is_empty() {
                    table { class: "table ctable",
                        thead {
                            tr {
                                th { class: "col-thumb", span { class: "sr-only", "Image" } }
                                th { "Title" }
                                th { class: "col-author", "Author" }
                                th { "Status" }
                                th { class: "col-date", "Date" }
                                th { class: "col-actions", span { class: "sr-only", "Actions" } }
                            }
                        }
                        tbody {
                            // Keyed by the row's every field (the loop's own
                            // `Debug` key, as the body is the row's `tr`): a row
                            // whose data changed is drawn afresh.
                            for row in rows.get() {
                                {content_row(__scope, row.clone(), kind.get(), editor_ctx, page_meta)}
                            }
                        }
                    }
                }
                if ready() && rows.get().is_empty() {
                    div { class: "galley__state",
                        {move || {
                            let total = statuses.get().len();
                            empty_line(kind.get(), total)
                        }}
                    }
                }
                if ready() && !statuses.get().is_empty() {
                    div { class: "tcount",
                        {move || count_line(kind.get(), rows.get().len(), statuses.get().len())}
                    }
                }
            }
        }
    }
}

/// One table row. A one-shot render: a changed row gets a new key, so nothing
/// in it needs to be reactive.
#[component]
fn content_row(
    row: Row,
    kind: EntityKind,
    editor_ctx: EditorCtx,
    page_meta: PageMeta,
) -> NodeHandle {
    let id = row.id;
    let open = move || match kind {
        EntityKind::Post => open_post(id, editor_ctx),
        EntityKind::Page => open_page(id, editor_ctx, page_meta),
    };
    let title = row.shown_title();
    let edit_label = format!("Edit \u{201C}{title}\u{201D}");
    let view_label = format!("View \u{201C}{title}\u{201D}");
    // A page sits under its parent: indent the title by its depth.
    let indent = format!("padding-left: {:.2}rem", 0.75 + row.depth as f32 * 1.25);
    let thumb: NodeHandle = if row.thumb.is_empty() {
        rsx! { span { class: "t-thumb t-thumb--none", aria-hidden: "true" } }
    } else {
        rsx! { img { class: "t-thumb", src: row.thumb.clone(), alt: "" } }
    };
    let view: Option<NodeHandle> = row.view_url.clone().map(|url| {
        rsx! {
            a {
                class: "btn btn--quiet",
                href: url,
                target: "_blank",
                rel: "noopener",
                aria-label: view_label.clone(),
                "View"
            }
        }
    });
    let date_sub: Option<NodeHandle> =
        (!row.date.sub.is_empty()).then(|| rsx! { small { {row.date.sub.clone()} } });
    rsx! {
        tr {
            td { class: "col-thumb", {thumb} }
            td { style: indent,
                button { class: "t-title", r#type: "button", onclick: open, {title.clone()} }
                span { class: "t-slug", {row.address.clone()} }
            }
            td { class: "col-author t-meta", {row.author.clone()} }
            td { span { class: row.pill_class, {row.status_label.clone()} } }
            td { class: "col-date t-date", {row.date.main.clone()} {date_sub} }
            td { class: "col-actions",
                div { class: "t-row-actions",
                    button {
                        class: "btn btn--quiet",
                        r#type: "button",
                        aria-label: edit_label,
                        onclick: open,
                        "Edit"
                    }
                    {view}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_line_says_how_many_show() {
        assert_eq!(count_line(EntityKind::Post, 3, 3), "3 posts");
        assert_eq!(count_line(EntityKind::Page, 1, 1), "1 page");
        assert_eq!(count_line(EntityKind::Post, 2, 12), "2 of 12 posts");
    }

    #[test]
    fn the_empty_line_tells_nothing_yet_from_no_match() {
        assert_eq!(empty_line(EntityKind::Page, 0), "No pages yet.");
        assert_eq!(empty_line(EntityKind::Post, 4), "No posts match.");
    }

    #[test]
    fn a_filter_belongs_to_the_kind_it_was_set_on() {
        let stored = (EntityKind::Post, StatusTab::Drafts);
        assert_eq!(for_kind(stored, EntityKind::Post), StatusTab::Drafts);
        assert_eq!(for_kind(stored, EntityKind::Page), StatusTab::All);
    }
}
