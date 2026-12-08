//! The lineage panel above the timeline: where the theme came from, on one line
//! root first and ending at this theme, then every theme forked from it or from
//! its forks, indented by depth. Each theme opens its history; "Compare" diffs
//! this theme's live revision against that revision of the other theme. Deleted
//! themes stay, struck through, with nothing to open.

use rinch::prelude::*;

use super::super::route::ThemeRoute;
use super::super::shared::plate;
use super::HistoryState;
use crate::api::themes::{Ancestor, At, Descendant, Lineage, Side};

/// A theme's label in the panel: its name, else its id.
fn label(name: &str, id: &str) -> String {
    if name.is_empty() {
        id.to_owned()
    } else {
        name.to_owned()
    }
}

/// The small print under an ancestor, beside its Compare: the Ferropress
/// version the built-in came from, or that the theme was deleted.
fn ancestor_meta(a: &Ancestor) -> String {
    if a.built_in {
        match &a.ferropress_version {
            Some(v) if !v.is_empty() => format!("Ferropress {v}"),
            _ => String::new(),
        }
    } else if a.deleted {
        "Deleted".to_owned()
    } else {
        String::new()
    }
}

/// Where a descendant was forked from: "forked from r2" for a fork of this
/// theme, "forked from Night Reader r4" for a fork of a fork.
fn forked_from_line(d: &Descendant, all: &[Descendant]) -> String {
    if d.depth <= 1 {
        return format!("forked from r{}", d.forked_from_revision);
    }
    let parent = all
        .iter()
        .find(|p| p.theme == d.forked_from_theme)
        .map(|p| label(&p.name, &p.theme))
        .unwrap_or_else(|| d.forked_from_theme.clone());
    format!("forked from {parent} r{}", d.forked_from_revision)
}

/// Where a descendant lives, for its tag: a fork kept only in the site's store
/// (nothing on disk brings it back if it is deleted), or one with a folder.
fn fork_home(d: &Descendant) -> (&'static str, &'static str, &'static str) {
    if d.store_owned {
        (
            "Store-owned",
            "tag tag--store",
            "Kept only in this site\u{2019}s store: no folder on disk",
        )
    } else {
        (
            "Has files",
            "tag tag--file",
            "It has a theme folder on disk",
        )
    }
}

/// The panel, once the lineage has loaded and has something to draw.
#[component]
pub(super) fn lineage_panel(state: HistoryState) -> NodeHandle {
    let lineage = state.lineage;
    rsx! {
        div {
            if let Some(l) = lineage.get().filter(|l| !l.is_empty()) {
                {lineage_view(__scope, state, l.clone())}
            }
        }
    }
}

#[component]
fn lineage_view(state: HistoryState, lineage: Lineage) -> NodeHandle {
    let HistoryState { info, ctx, .. } = state;
    let Lineage {
        ancestors,
        descendants,
    } = lineage;
    let chain: Vec<NodeHandle> = ancestors
        .iter()
        .enumerate()
        .map(|(i, a)| ancestor_node(__scope, state, a.clone(), i > 0))
        .collect();
    // The rinch list wrapper sits between the nodes, so a sibling selector can't
    // draw the line between two of them: each node after the first says so.
    let here = if ancestors.is_empty() {
        "lineage__node lineage__node--here"
    } else {
        "lineage__node lineage__node--here lineage__node--joined"
    };
    let forks: Vec<NodeHandle> = descendants
        .iter()
        .map(|d| fork_row(__scope, state, d.clone(), forked_from_line(d, &descendants)))
        .collect();
    // Fixed while the panel shows (a new lineage builds a new panel), so built
    // here rather than in a reactive `if`.
    let below = if forks.is_empty() {
        rsx! { p { class: "lineage__none", "No theme has been forked from this one. Fork a revision below to start one." } }
    } else {
        rsx! { ul { class: "lineage__forks", aria-label: "Forked from this theme", {forks} } }
    };
    let live = info.with(|t| t.live);
    // A deleted theme serves nothing, so its last live number isn't drawn live.
    let (here_meta, here_plate) = if state.access().read_only() {
        ("This theme, deleted", "plate plate--sm")
    } else {
        ("This theme, live", "plate plate--sm plate--live")
    };
    rsx! {
        section { class: "panel lineage", aria-labelledby: "te-lin-title",
            div { class: "lineage__head",
                h2 { id: "te-lin-title", "Lineage" }
                span { class: "small muted", "Where this theme came from, and what was forked from it" }
            }
            ol { class: "lineage__chain", aria-label: "Ancestors, oldest first",
                {chain}
                li { class: here, aria-current: "true",
                    {plate(__scope, live, here_plate)}
                    span {
                        span { class: "lineage__name", {ctx.theme_name()} }
                        span { class: "lineage__meta", {here_meta} }
                    }
                }
            }
            {below}
        }
    }
}

/// A theme's name: a link to its history (a deleted theme's opens read only),
/// or plain text for the built-in, which has none.
#[component]
fn theme_name(state: HistoryState, theme: String, name: String, open: bool) -> NodeHandle {
    let ctx = state.ctx;
    if open {
        rsx! {
            button { class: "linkbtn", r#type: "button",
                onclick: move || ctx.go(ThemeRoute::History(theme.clone())),
                {name}
            }
        }
    } else {
        rsx! { span { {name} } }
    }
}

/// One ancestor on the line: its revision (or the built-in's tag), its name
/// opening its history, and Compare. `joined` draws the line from the node
/// before it.
#[component]
fn ancestor_node(state: HistoryState, a: Ancestor, joined: bool) -> NodeHandle {
    let name = label(&a.name, &a.theme);
    let meta = ancestor_meta(&a);
    let badge = match a.revision {
        Some(n) => plate(__scope, n, "plate plate--sm"),
        None => rsx! { span { class: "tag tag--builtin", "Built in" } },
    };
    // The built-in has no history to open or revision to compare. A deleted
    // theme's history opens read only; it isn't offered for comparing, nor is
    // anything compared with a deleted theme's live revision.
    let open = !a.built_in;
    let comparable = open && !a.deleted && state.access().compares_with_live(state.live());
    let compare: Option<NodeHandle> = a.revision.filter(|_| comparable).map(|n| {
        let theme = a.theme.clone();
        let sep = if meta.is_empty() { "" } else { " \u{00B7} " };
        let title = format!("Compare r{n} of {name} with this theme\u{2019}s live revision");
        rsx! {
            span {
                {sep}
                button { class: "linkbtn", r#type: "button",
                    title: title,
                    onclick: move || state.compare(Side::of(theme.clone(), At::Revision(n)), At::Live.into()),
                    "Compare"
                }
            }
        }
    });
    let class = match (a.deleted, joined) {
        (true, true) => "lineage__node lineage__node--joined lineage__node--gone",
        (true, false) => "lineage__node lineage__node--gone",
        (false, true) => "lineage__node lineage__node--joined",
        (false, false) => "lineage__node",
    };
    rsx! {
        li { class: class,
            {badge}
            span {
                span { class: "lineage__name", {theme_name(__scope, state, a.theme.clone(), name.clone(), open)} }
                span { class: "lineage__meta", {meta} {compare} }
            }
        }
    }
}

/// One theme forked from this one (or from one of its forks).
#[component]
fn fork_row(state: HistoryState, d: Descendant, from: String) -> NodeHandle {
    let name = label(&d.name, &d.theme);
    let depth = d.depth.saturating_sub(1);
    let deleted: Option<NodeHandle> = d
        .deleted
        .then(|| rsx! { span { class: "stamp stamp--quiet", "Deleted" } });
    let comparable = !d.deleted && state.access().compares_with_live(state.live());
    let compare: Option<NodeHandle> = comparable.then(|| {
        let theme = d.theme.clone();
        let title = format!("Compare this theme\u{2019}s live revision with {name}\u{2019}s");
        rsx! {
            span { class: "lineage__acts",
                button { class: "btn btn--quiet btn--sm", r#type: "button",
                    title: title,
                    onclick: move || state.compare(At::Live.into(), Side::of(theme.clone(), At::Live)),
                    "Compare with live"
                }
            }
        }
    });
    let (home, home_class, home_title) = fork_home(&d);
    let class = if d.deleted {
        "lineage__fork lineage__node--gone"
    } else {
        "lineage__fork"
    };
    rsx! {
        li { style: format!("--depth:{depth}"),
            class: class,
            span { class: "lineage__name", {theme_name(__scope, state, d.theme.clone(), name.clone(), true)} }
            span { class: home_class, title: home_title, {home} }
            {deleted}
            span { class: "small muted", {from} }
            {compare}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fork(theme: &str, from: &str, rev: u64, depth: u32) -> Descendant {
        Descendant {
            theme: theme.into(),
            name: theme.to_uppercase(),
            forked_from_revision: rev,
            forked_from_theme: from.into(),
            depth,
            ..Default::default()
        }
    }

    #[test]
    fn a_fork_of_a_fork_names_the_theme_it_came_from() {
        let all = [fork("night", "dark", 2, 1), fork("large", "night", 4, 2)];
        assert_eq!(forked_from_line(&all[0], &all), "forked from r2");
        assert_eq!(forked_from_line(&all[1], &all), "forked from NIGHT r4");
        // A parent the list doesn't hold is named by its id.
        let orphan = fork("x", "gone", 1, 3);
        assert_eq!(forked_from_line(&orphan, &all), "forked from gone r1");
    }

    #[test]
    fn a_fork_says_whether_it_lives_only_in_the_store() {
        let mut d = fork("night", "dark", 2, 1);
        assert_eq!(fork_home(&d).0, "Has files");
        d.store_owned = true;
        assert_eq!(fork_home(&d).0, "Store-owned");
        assert!(fork_home(&d).2.contains("no folder"));
    }

    #[test]
    fn an_ancestor_says_what_it_is() {
        let built_in = Ancestor {
            theme: "letterpress".into(),
            built_in: true,
            ferropress_version: Some("0.3.0".into()),
            ..Default::default()
        };
        assert_eq!(ancestor_meta(&built_in), "Ferropress 0.3.0");
        let gone = Ancestor {
            theme: "old".into(),
            revision: Some(3),
            deleted: true,
            ..Default::default()
        };
        assert_eq!(ancestor_meta(&gone), "Deleted");
        assert_eq!(label("", "old"), "old");
    }
}
