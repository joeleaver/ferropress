//! The Posts and Pages screens (`design/revamp/layout.html`): the page bar with
//! "New post"/"New page", the status tabs with their counts (the trash among
//! them), the search, and a dense full-width table (thumbnail, title over its
//! address, author, status, date, and Edit/View/Trash on hover). Pages keep
//! their tree order, each indented by its depth. Below 900px the secondary
//! columns fold away and the actions always show; at phone width each row
//! becomes a card with its actions on a line of their own, sized for touch.
//!
//! Rows open in the editor. A row in the Trash tab can't be edited: it offers
//! Restore and Delete permanently, always shown. A trash action's notice sits
//! above the tabs, with Undo after a move to the trash. There are no bulk
//! actions: the admin API has no bulk route for posts and pages.

use rinch::prelude::*;

use super::content_list::EntityKind;
use super::content_rows::{Row, StatusTab, TRASHED, page_rows, post_rows, statuses, tabs};
use super::content_trash::{TrashCall, trash_flash};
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

/// The empty-table line: nothing written yet (or nothing in the trash), or
/// nothing the filter lets through.
fn empty_line(kind: EntityKind, total: usize, trash: bool) -> String {
    let (_, many) = nouns(kind);
    match (total, trash) {
        (0, true) => "The trash is empty.".to_owned(),
        (0, false) => format!("No {many} yet."),
        _ => format!("No {many} match."),
    }
}

/// The note above the Trash tab's table: what being in the trash means.
fn trash_note(kind: EntityKind) -> String {
    let (one, many) = nouns(kind);
    let many = capitalized(many);
    format!(
        "{many} in the trash are off the site and can't be edited. Restore a {one} to bring it back as a draft."
    )
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// How many entries the tab's universe holds: the trash's for the Trash tab,
/// the site's for every other.
fn universe(statuses: &[String], tab: StatusTab) -> usize {
    statuses
        .iter()
        .filter(|s| (s.as_str() == TRASHED) == tab.is_trash())
        .count()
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
    let EditorCtx {
        kind,
        notice,
        trash: call,
        ..
    } = editor_ctx;
    let trash = call.trash;
    let query_pick = Signal::new((EntityKind::Post, String::new()));
    let tab = Memo::new(move || for_kind(tab_pick.get(), kind.get()));
    let query = Memo::new(move || for_kind(query_pick.get(), kind.get()));

    let statuses = Memo::new(move || -> Vec<String> {
        match kind.get() {
            EntityKind::Post => statuses(&posts.get(), &trash.posts.get(), |p| p.status.as_str()),
            EntityKind::Page => {
                statuses(&page_list.get(), &trash.pages.get(), |p| p.status.as_str())
            }
        }
    });
    let rows = Memo::new(move || {
        let now = js_sys::Date::now() as i64;
        match kind.get() {
            EntityKind::Post => post_rows(
                &posts.get(),
                &trash.posts.get(),
                tab.get(),
                &query.get(),
                now,
            ),
            EntityKind::Page => page_rows(
                &page_list.get(),
                &trash.pages.get(),
                tab.get(),
                &query.get(),
                now,
            ),
        }
    });
    let total = Memo::new(move || universe(&statuses.get(), tab.get()));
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
                {trash_flash(__scope, call)}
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
                if tab.get().is_trash() {
                    p { class: "trash-note", {move || trash_note(kind.get())} }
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
                    table { class: {move || if tab.get().is_trash() { "table ctable is-trash" } else { "table ctable" }},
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
                                {content_row(__scope, row.clone(), kind.get(), editor_ctx, page_meta, call)}
                            }
                        }
                    }
                }
                if ready() && rows.get().is_empty() {
                    div { class: "galley__state",
                        {move || empty_line(kind.get(), total.get(), tab.get().is_trash())}
                    }
                }
                if ready() && total.get() > 0 {
                    div { class: "tcount",
                        {move || count_line(kind.get(), rows.get().len(), total.get())}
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
    call: TrashCall,
) -> NodeHandle {
    if row.trashed {
        return trashed_row(__scope, row, kind, call);
    }
    let id = row.id;
    let open = move || match kind {
        EntityKind::Post => open_post(id, editor_ctx),
        EntityKind::Page => open_page(id, editor_ctx, page_meta),
    };
    let title = row.shown_title();
    let edit_label = format!("Edit \u{201C}{title}\u{201D}");
    let view_label = format!("View \u{201C}{title}\u{201D}");
    let trash_label = format!("Move \u{201C}{title}\u{201D} to the trash");
    let raw_title = row.title.clone();
    let trash_warning = row.trash_warning.clone();
    // A page sits under its parent: the title cell indents by its depth
    // (`.t-indent` in styles/lists.rs, which sets the step and the base).
    let indent = format!("--depth: {}", row.depth);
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
            td { class: "t-indent", style: indent,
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
                    button {
                        class: "btn btn--quiet danger",
                        r#type: "button",
                        aria-label: trash_label,
                        onclick: move || call.move_row_to_trash(kind, id, raw_title.clone(), trash_warning.as_deref()),
                        "Trash"
                    }
                }
            }
        }
    }
}

/// A row in the Trash tab: its title isn't a link (a trashed entry can't be
/// edited), and its actions are Restore and Delete permanently.
#[component]
fn trashed_row(row: Row, kind: EntityKind, call: TrashCall) -> NodeHandle {
    let id = row.id;
    let title = row.shown_title();
    let restore_label = format!("Restore \u{201C}{title}\u{201D}");
    let delete_label = format!("Delete \u{201C}{title}\u{201D} permanently");
    let restore_title = row.title.clone();
    let delete_title = row.title.clone();
    let thumb: NodeHandle = if row.thumb.is_empty() {
        rsx! { span { class: "t-thumb t-thumb--none", aria-hidden: "true" } }
    } else {
        rsx! { img { class: "t-thumb", src: row.thumb.clone(), alt: "" } }
    };
    rsx! {
        tr {
            td { class: "col-thumb", {thumb} }
            td {
                span { class: "t-title t-title--still", {title.clone()} }
                span { class: "t-slug", {row.address.clone()} }
            }
            td { class: "col-author t-meta", {row.author.clone()} }
            td { span { class: row.pill_class, {row.status_label.clone()} } }
            td { class: "col-date t-date", {row.date.main.clone()} }
            td { class: "col-actions",
                div { class: "t-row-actions",
                    button {
                        class: "btn btn--quiet",
                        r#type: "button",
                        aria-label: restore_label,
                        onclick: move || call.restore(kind, id, restore_title.clone()),
                        "Restore"
                    }
                    button {
                        class: "btn btn--quiet danger",
                        r#type: "button",
                        aria-label: delete_label,
                        onclick: move || call.delete_forever(kind, id, delete_title.clone()),
                        "Delete permanently"
                    }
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
        assert_eq!(empty_line(EntityKind::Page, 0, false), "No pages yet.");
        assert_eq!(empty_line(EntityKind::Post, 4, false), "No posts match.");
        assert_eq!(empty_line(EntityKind::Post, 0, true), "The trash is empty.");
        assert_eq!(empty_line(EntityKind::Post, 2, true), "No posts match.");
    }

    #[test]
    fn counts_are_per_tab_universe() {
        let s: Vec<String> = ["published", "draft", "trashed"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(universe(&s, StatusTab::All), 2);
        assert_eq!(universe(&s, StatusTab::Drafts), 2);
        assert_eq!(universe(&s, StatusTab::Trash), 1);
    }

    #[test]
    fn the_trash_note_names_the_kind() {
        assert_eq!(
            trash_note(EntityKind::Page),
            "Pages in the trash are off the site and can't be edited. Restore a page to bring it back as a draft."
        );
    }

    #[test]
    fn a_filter_belongs_to_the_kind_it_was_set_on() {
        let stored = (EntityKind::Post, StatusTab::Drafts);
        assert_eq!(for_kind(stored, EntityKind::Post), StatusTab::Drafts);
        assert_eq!(for_kind(stored, EntityKind::Page), StatusTab::All);
    }
}
