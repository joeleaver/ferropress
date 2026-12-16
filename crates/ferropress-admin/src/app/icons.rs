//! The admin's line icons (`design/revamp/layout.html`'s sprite): 24-unit
//! stroked outlines in `currentColor`, so each takes its colour and size from
//! the CSS around it. Rectangles and circles are written as paths, so every
//! icon is one path.

use rinch::prelude::*;

/// One icon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Icon {
    Home,
    Plus,
    Search,
    Post,
    Page,
    Media,
    Comment,
    Brush,
    Plug,
    Redirect,
    SiteFile,
    Import,
    Users,
    Gear,
    Moon,
    Sun,
    SignOut,
    External,
    Menu,
    Widgets,
    Code,
    Tag,
    // The post editor's top bar and formatting toolbar.
    Back,
    Eye,
    Panel,
    Close,
    Link,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignJustify,
    BulletList,
    NumberedList,
    Quote,
    Undo,
    Redo,
    // The block handle and its menus, and the trash.
    Grip,
    Up,
    Down,
    Trash,
}

impl Icon {
    /// The icon's path data, in a 24×24 box. One path per icon: every
    /// sub-path starts with an absolute move, so the outlines join into one `d`.
    fn path(self) -> &'static str {
        match self {
            Icon::Home => "M3 10.5 12 3l9 7.5V21H3z M9.5 21v-6h5v6",
            Icon::Plus => "M12 5v14M5 12h14",
            Icon::Search => "M4 11a7 7 0 1 0 14 0a7 7 0 1 0-14 0 M20 20l-4-4",
            Icon::Post => "M5 3h10l4 4v14H5z M8.5 11h7M8.5 15h7M8.5 7h3",
            Icon::Page => {
                "M5 3h14a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M8 8h8M8 12h8"
            }
            Icon::Media => {
                "M4 4h16a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z M7 10a2 2 0 1 0 4 0a2 2 0 1 0-4 0 M21 16l-5-5-9 9"
            }
            Icon::Comment => "M4 4h16v12H9l-5 4z",
            Icon::Brush => "M14 4l6 6-8 8-6-6z M6 12l-2 8 8-2",
            Icon::Plug => "M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4",
            Icon::Redirect => "M4 7h11a5 5 0 0 1 0 10H8 M11 14l-3 3 3 3",
            // A sheet with a folded corner and a pair of code brackets: a file served as is.
            Icon::SiteFile => {
                "M6 3h8l4 4v14H6z M14 3v4h4 M10.5 11.5 8.5 14l2 2.5 M13.5 11.5l2 2.5-2 2.5"
            }
            // An arrow coming down into a tray.
            Icon::Import => {
                "M12 3v11 M7.5 9.5 12 14l4.5-4.5 M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4"
            }
            Icon::Users => {
                "M5.5 8a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0-7 0 M2.5 20a6.5 6.5 0 0 1 13 0 M16 4.5a3.5 3.5 0 0 1 0 7M18 14.5a6.5 6.5 0 0 1 3.5 5.5"
            }
            Icon::Gear => {
                "M9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0 M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9 7 7M17 17l2.1 2.1M4.9 19.1 7 17M17 7l2.1-2.1"
            }
            Icon::Moon => "M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z",
            Icon::Sun => {
                "M8 12a4 4 0 1 0 8 0a4 4 0 1 0-8 0 M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"
            }
            Icon::SignOut => "M15 4h4v16h-4M10 8l-4 4 4 4M6 12h10",
            Icon::External => "M14 4h6v6M20 4l-9 9M18 14v6H4V6h6",
            Icon::Menu => "M4 7h16M4 12h16M4 17h16",
            Icon::Widgets => "M4 4h7v7H4z M13 4h7v7h-7z M4 13h7v7H4z M13 13h7v7h-7z",
            Icon::Code => "M8 7l-5 5 5 5 M16 7l5 5-5 5",
            Icon::Tag => "M3 3h8l10 10-8 8L3 11z M7 7h.01",
            Icon::Back => "M19 12H5 M11 6l-6 6 6 6",
            Icon::Eye => {
                "M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z M15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0"
            }
            Icon::Panel => {
                "M4.5 4h15A1.5 1.5 0 0 1 21 5.5v13a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5v-13A1.5 1.5 0 0 1 4.5 4z M15 4v16"
            }
            Icon::Close => "M6 6l12 12 M18 6L6 18",
            Icon::Link => {
                "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"
            }
            Icon::AlignLeft => "M4 6h16 M4 12h10 M4 18h13",
            Icon::AlignCenter => "M4 6h16 M7 12h10 M5.5 18h13",
            Icon::AlignRight => "M4 6h16 M10 12h10 M7 18h13",
            Icon::AlignJustify => "M4 6h16 M4 12h16 M4 18h16",
            Icon::BulletList => "M9 6h11M9 12h11M9 18h11 M4.5 6h.01 M4.5 12h.01 M4.5 18h.01",
            Icon::NumberedList => {
                "M10 6h10M10 12h10M10 18h10 M4 5h1.5v3 M4 11.5h2l-2 2.5h2 M4 17h2v3H4"
            }
            Icon::Quote => {
                "M5 18c2-1 3-3 3-6H5V6h5v6c0 4-2 6-5 7z M14 18c2-1 3-3 3-6h-3V6h5v6c0 4-2 6-5 7z"
            }
            Icon::Undo => "M9 14L4 9l5-5 M4 9h10a6 6 0 0 1 0 12h-3",
            Icon::Redo => "M15 14l5-5-5-5 M20 9H10a6 6 0 0 0 0 12h3",
            // Six dots: circles of radius 1, as two arcs each (the mockup's `<circle r="1">`).
            Icon::Grip => concat!(
                "M8 6a1 1 0 1 0 2 0a1 1 0 1 0-2 0 M14 6a1 1 0 1 0 2 0a1 1 0 1 0-2 0 ",
                "M8 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0 M14 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0 ",
                "M8 18a1 1 0 1 0 2 0a1 1 0 1 0-2 0 M14 18a1 1 0 1 0 2 0a1 1 0 1 0-2 0"
            ),
            Icon::Up => "M6 15l6-6 6 6",
            Icon::Down => "M6 9l6 6 6-6",
            Icon::Trash => "M4 7h16 M10 11v6 M14 11v6 M6 7l1 13h10l1-13 M9 7V4h6v3",
        }
    }
}

/// The icon as an inline SVG, hidden from assistive tech: whatever it sits in
/// carries the words (a label, or an `aria-label`).
#[component]
pub(super) fn icon(which: Icon) -> NodeHandle {
    rsx! {
        svg {
            class: "icon",
            viewBox: "0 0 24 24",
            aria-hidden: "true",
            focusable: "false",
            path { d: which.path() }
        }
    }
}
