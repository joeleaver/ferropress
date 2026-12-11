//! What a menu Save or Delete says once its editor visit is over (the person left, or
//! opened another menu, before the answer came): the editor that would have shown it is
//! gone, so the answer goes to the app's [`Reports`](super::super::reports), naming the
//! menu.

use super::super::reports::quoted;

/// How a report names the menu called `name` (as the server last held it).
fn menu(name: &str) -> String {
    if name.trim().is_empty() {
        "A menu".to_owned()
    } else {
        format!("The {} menu", quoted(name.trim()))
    }
}

/// The save was refused because the menu changed elsewhere since it was opened.
pub(super) fn stale(name: &str) -> String {
    format!(
        "{} was not saved: it was changed somewhere else since you opened it. \
         Open it again and redo your changes.",
        menu(name)
    )
}

/// The save was refused: `error` is the server's reason.
pub(super) fn not_saved(name: &str, error: &str) -> String {
    format!("{} was not saved: {error}", menu(name))
}

/// The items were saved, but the menu's own settings (name, slug, auto-add) were not.
pub(super) fn settings_not_saved(name: &str, error: &str) -> String {
    format!(
        "{}\u{2019}s items were saved, but its name, slug and page setting were not: {error}",
        menu(name)
    )
}

/// The save went through.
pub(super) fn saved(name: &str) -> String {
    format!("{} was saved.", menu(name))
}

/// The delete went through.
pub(super) fn deleted(name: &str) -> String {
    format!("{} was deleted.", menu(name))
}

/// The delete was refused.
pub(super) fn not_deleted(name: &str, error: &str) -> String {
    format!("{} was not deleted: {error}", menu(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_outcome_names_the_menu() {
        assert_eq!(
            not_saved("Main", "slug taken"),
            "The \u{201c}Main\u{201d} menu was not saved: slug taken"
        );
        assert!(stale("Main").starts_with("The \u{201c}Main\u{201d} menu was not saved: "));
        assert_eq!(
            settings_not_saved("Main", "slug taken"),
            "The \u{201c}Main\u{201d} menu\u{2019}s items were saved, but its name, slug and \
             page setting were not: slug taken"
        );
        assert_eq!(saved("Main"), "The \u{201c}Main\u{201d} menu was saved.");
        assert_eq!(
            deleted("Main"),
            "The \u{201c}Main\u{201d} menu was deleted."
        );
        assert_eq!(
            not_deleted("Main", "boom"),
            "The \u{201c}Main\u{201d} menu was not deleted: boom"
        );
    }

    #[test]
    fn a_menu_without_a_name_is_still_named() {
        assert_eq!(not_saved("  ", "boom"), "A menu was not saved: boom");
    }
}
