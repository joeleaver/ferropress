//! The trash, as the Posts and Pages lists and the editor use it
//! (`design/revamp/layout.html`'s Trash tab and notice): what is in it, moving an
//! entry there, restoring one (it comes back as a draft) and deleting one for good,
//! and the notice that says what just happened, with Undo after a move to the trash.
//!
//! Every action goes through the admin API's trash routes, which MCP's
//! `delete_post`/`restore_post`/`delete_post_permanently` (and the page tools) share.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::content_list::{EntityKind, load_pages, load_posts};
use super::{AuthCtx, Load, api, dom};
use crate::api::{Collection, PageSummary, PostSummary};

/// What is in the trash, per kind, and the last trash notice. `Copy`, carried in
/// the editor context so the list, the editor and the loaders share it.
#[derive(Clone, Copy)]
pub(super) struct Trash {
    pub(super) posts: Signal<Vec<PostSummary>>,
    pub(super) pages: Signal<Vec<PageSummary>>,
    /// The notice above the list after a trash action, if any.
    pub(super) flash: Signal<Option<Flash>>,
}

/// A notice above the list: what happened, and what Undo restores (only after a
/// move to the trash).
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Flash {
    pub(super) message: String,
    pub(super) undo: Option<(EntityKind, u64, String)>,
}

impl Trash {
    pub(super) fn new() -> Self {
        Trash {
            posts: Signal::new(Vec::new()),
            pages: Signal::new(Vec::new()),
            flash: Signal::new(None),
        }
    }
}

/// The API collection an entity kind lives in.
pub(super) fn collection(kind: EntityKind) -> Collection {
    match kind {
        EntityKind::Post => Collection::Posts,
        EntityKind::Page => Collection::Pages,
    }
}

/// A title as a notice quotes it (an untitled entry still needs a name).
pub(super) fn quoted(title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        "\u{201C}(no title)\u{201D}".to_owned()
    } else {
        format!("\u{201C}{title}\u{201D}")
    }
}

/// The notice after `title` moved to the trash (with Undo).
pub(super) fn trashed_flash(kind: EntityKind, id: u64, title: &str) -> Flash {
    Flash {
        message: format!("{} is in the trash.", quoted(title)),
        undo: Some((kind, id, title.to_owned())),
    }
}

/// The notice after `title` came back from the trash.
fn restored_flash(title: &str) -> Flash {
    Flash {
        message: format!("{} is back, as a draft.", quoted(title)),
        undo: None,
    }
}

/// The notice after `title` was deleted for good.
fn deleted_flash(title: &str) -> Flash {
    Flash {
        message: format!("{} was deleted permanently.", quoted(title)),
        undo: None,
    }
}

/// The question asked before deleting `title` for good.
pub(super) fn delete_question(kind: EntityKind, title: &str) -> String {
    let noun = match kind {
        EntityKind::Post => "post",
        EntityKind::Page => "page",
    };
    format!(
        "Delete {} permanently? The {noun}, its comments and its revisions will be gone, and this can't be undone.",
        quoted(title)
    )
}

/// What moving a page to the trash would leave behind, said before it goes (`None`
/// when nothing would).
pub(super) fn page_trash_warning(
    is_front_page: bool,
    is_posts_page: bool,
    live_children: u32,
) -> Option<String> {
    let mut said: Vec<String> = Vec::new();
    if is_front_page {
        said.push(
            "It is your site's homepage: the front page will show your latest posts until you choose another page in Settings."
                .to_owned(),
        );
    }
    if is_posts_page {
        said.push(
            "It is your site's posts page: your post listing will have no address until you choose another posts page in Settings."
                .to_owned(),
        );
    }
    match live_children {
        0 => {}
        1 => said.push("Its child page stays live, at its address under this one.".to_owned()),
        n => said.push(format!(
            "Its {n} child pages stay live, at their addresses under this one."
        )),
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// The question before moving `title` to the trash, or `None` when there is nothing to
/// ask: no `warning` about what it leaves behind, and no `unsaved` changes to lose.
pub(super) fn trash_question(title: &str, unsaved: bool, warning: Option<&str>) -> Option<String> {
    if !unsaved && warning.is_none() {
        return None;
    }
    let mut question = format!("Move {} to the trash?", quoted(title));
    if let Some(warning) = warning {
        question.push(' ');
        question.push_str(warning);
    }
    if unsaved {
        question.push_str(
            " Your unsaved changes will be lost; restoring it brings back the last saved version.",
        );
    }
    Some(question)
}

/// Fetch what is in `kind`'s trash. A 401 routes to login; any other failure leaves
/// the last list (the Trash tab then shows what it last knew, and the next load
/// tries again).
pub(super) fn load_trash(trash: Trash, kind: EntityKind, auth: AuthCtx) {
    spawn_local(async move {
        match kind {
            EntityKind::Post => match api::list_trashed_posts().await {
                Ok(list) => trash.posts.set(list),
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(_)) => {}
            },
            EntityKind::Page => match api::list_trashed_pages().await {
                Ok(list) => trash.pages.set(list),
                Err(api::ApiError::Unauthorized) => auth.session_expired(),
                Err(api::ApiError::Message(_)) => {}
            },
        }
    });
}

/// What a trash action needs around it: where its notice and errors go, and the
/// lists it reloads once it lands.
#[derive(Clone, Copy)]
pub(super) struct TrashCall {
    pub(super) trash: Trash,
    pub(super) notice: Signal<String>,
    pub(super) auth: AuthCtx,
    pub(super) posts: Signal<Vec<PostSummary>>,
    pub(super) pages: Signal<Vec<PageSummary>>,
    pub(super) state: Signal<Load>,
}

impl TrashCall {
    pub(super) fn failed(self, error: api::ApiError, what: String) {
        match error {
            api::ApiError::Unauthorized => self.auth.session_expired(),
            api::ApiError::Message(m) => self.notice.set(format!("{what}: {m}")),
        }
    }

    fn landed(self, kind: EntityKind, flash: Flash) {
        self.notice.set(String::new());
        self.trash.flash.set(Some(flash));
        match kind {
            EntityKind::Post => load_posts(self.posts, self.state, self.trash, self.auth),
            EntityKind::Page => load_pages(self.pages, self.state, self.trash, self.auth),
        }
    }

    /// Move an entry to the trash (from the list, or the editor), then run `then`
    /// once it is there.
    pub(super) fn move_to_trash(
        self,
        kind: EntityKind,
        id: u64,
        title: String,
        then: impl FnOnce() + 'static,
    ) {
        spawn_local(async move {
            match api::trash_entry(collection(kind), id).await {
                Ok(_) => {
                    self.landed(kind, trashed_flash(kind, id, &title));
                    then();
                }
                Err(e) => self.failed(e, format!("Couldn't move {} to the trash", quoted(&title))),
            }
        });
    }

    /// Move a list row's entry to the trash, asking first when `warning` says what
    /// it would leave behind (a page that is the homepage or has live children).
    pub(super) fn move_row_to_trash(
        self,
        kind: EntityKind,
        id: u64,
        title: String,
        warning: Option<&str>,
    ) {
        if let Some(question) = trash_question(&title, false, warning)
            && !dom::confirm(&question)
        {
            return;
        }
        self.move_to_trash(kind, id, title, || {});
    }

    /// Bring an entry back from the trash (Restore, or Undo after a move there).
    pub(super) fn restore(self, kind: EntityKind, id: u64, title: String) {
        spawn_local(async move {
            match api::restore_entry(collection(kind), id).await {
                Ok(_) => self.landed(kind, restored_flash(&title)),
                Err(e) => self.failed(e, format!("Couldn't restore {}", quoted(&title))),
            }
        });
    }

    /// Delete an entry in the trash for good, once the user confirms.
    pub(super) fn delete_forever(self, kind: EntityKind, id: u64, title: String) {
        if !dom::confirm(&delete_question(kind, &title)) {
            return;
        }
        spawn_local(async move {
            match api::delete_entry(collection(kind), id).await {
                Ok(()) => self.landed(kind, deleted_flash(&title)),
                Err(e) => self.failed(e, format!("Couldn't delete {}", quoted(&title))),
            }
        });
    }
}

/// The trash notice above the list, with Undo when the action can be undone.
#[component]
pub(super) fn trash_flash(call: TrashCall) -> NodeHandle {
    let flash = call.trash.flash;
    rsx! {
        div {
            if let Some(shown) = flash.get() {
                div { class: "flash", role: "status",
                    span { {shown.message.clone()} }
                    if let Some((kind, id, title)) = shown.undo.clone() {
                        button {
                            class: "btn btn--quiet flash__undo",
                            r#type: "button",
                            onclick: move || call.restore(kind, id, title.clone()),
                            "Undo"
                        }
                    }
                    button {
                        class: "iconbtn flash__close",
                        r#type: "button",
                        aria-label: "Dismiss",
                        onclick: move || flash.set(None),
                        "\u{00D7}"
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
    fn notices_quote_the_title_and_name_an_untitled_entry() {
        assert_eq!(quoted("  Hello "), "\u{201C}Hello\u{201D}");
        assert_eq!(quoted(""), "\u{201C}(no title)\u{201D}");
        let flash = trashed_flash(EntityKind::Post, 7, "Hello");
        assert_eq!(flash.message, "\u{201C}Hello\u{201D} is in the trash.");
        assert_eq!(flash.undo, Some((EntityKind::Post, 7, "Hello".to_owned())));
        assert_eq!(restored_flash("Hello").undo, None);
        assert!(restored_flash("Hello").message.contains("as a draft"));
        assert!(
            deleted_flash("Hello")
                .message
                .contains("deleted permanently")
        );
    }

    #[test]
    fn the_delete_question_says_it_cannot_be_undone() {
        let q = delete_question(EntityKind::Page, "About");
        assert!(
            q.starts_with("Delete \u{201C}About\u{201D} permanently?"),
            "{q}"
        );
        assert!(q.contains("The page"), "{q}");
        assert!(q.contains("can't be undone"), "{q}");
    }

    #[test]
    fn a_page_warns_when_it_is_the_posts_page() {
        let blog = page_trash_warning(false, true, 0).unwrap();
        assert!(blog.contains("posts page"), "{blog}");
        assert!(blog.contains("no address"), "{blog}");
        assert!(!blog.contains("homepage"), "{blog}");
    }

    #[test]
    fn a_page_warns_when_it_is_the_homepage_or_has_live_children() {
        assert_eq!(page_trash_warning(false, false, 0), None);
        let home = page_trash_warning(true, false, 0).unwrap();
        assert!(home.contains("homepage"), "{home}");
        assert!(!home.contains("child"), "{home}");
        assert!(
            page_trash_warning(false, false, 1)
                .unwrap()
                .contains("Its child page stays live")
        );
        let both = page_trash_warning(true, false, 3).unwrap();
        assert!(
            both.contains("homepage") && both.contains("Its 3 child pages"),
            "{both}"
        );
    }

    #[test]
    fn the_trash_question_asks_only_when_there_is_something_to_say() {
        assert_eq!(trash_question("About", false, None), None);
        let unsaved = trash_question("About", true, None).unwrap();
        assert!(
            unsaved.starts_with("Move \u{201C}About\u{201D} to the trash?"),
            "{unsaved}"
        );
        assert!(
            unsaved.contains("unsaved changes will be lost"),
            "{unsaved}"
        );
        let warned = trash_question("About", false, Some("It is your site's homepage.")).unwrap();
        assert_eq!(
            warned,
            "Move \u{201C}About\u{201D} to the trash? It is your site's homepage."
        );
        let both = trash_question("", true, Some("W.")).unwrap();
        assert!(
            both.starts_with("Move \u{201C}(no title)\u{201D} to the trash? W. Your unsaved"),
            "{both}"
        );
    }

    #[test]
    fn each_kind_has_its_collection() {
        assert_eq!(collection(EntityKind::Post), Collection::Posts);
        assert_eq!(collection(EntityKind::Page), Collection::Pages);
    }
}
