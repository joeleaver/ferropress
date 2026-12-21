//! `widget_specs()` — the closed registry of sidebar/rail widget kinds: each
//! kind's stable snake_case id, admin-facing label/description, and per-kind
//! config [`FormSchema`]. This is the SINGLE source both the admin composite
//! GET's `kinds` list and the write-path's `kind ∈ registry` validator read
//! (later slices) — there is no separate wasm-embedded copy (MF14): the admin
//! renders whatever schema this module ships, never a hand-maintained mirror.
//!
//! Each spec also names its renderer ([`WidgetSpec::render`], in
//! [`super::render`]) and the store data that renderer reads
//! ([`WidgetSpec::needs`]); the widget board ([`super::board`]) loads exactly
//! that data and pre-renders every widget's body HTML once per relevant change.
//!
//! ## The roster (13 kinds)
//!
//! `text`, `custom_html`, `newsletter`, `recent_posts`, `recent_comments`,
//! `archives`, `categories`, `tag_cloud`, `nav_menu`, `pages`, `search`,
//! `meta`, `image`.
//!
//! Calendar, RSS, Gallery, Audio, and Video are absent: a kind is registered
//! here only together with a renderer that really shows it. RSS waits on
//! contained outbound fetching and Gallery on a repeating form control; nobody
//! has built Calendar, Audio or Video.
//!
//! ## `title` is never a schema field (MF24)
//!
//! Every widget's display title is a plain entity column on `Widget` itself
//! (`Widget.title`, rendered by the admin host as one input per row), never a
//! key inside a kind's `config`. A kind schema that declared a `title` field
//! would fork the value across two sources; [`widget_specs_never_declare_a_title_field`]
//! is a permanent regression guard for this rule.

use ferropress_render_form::{ControlKind, Field, FormSchema, FormSection, TextFormat};

use super::render::{self, RenderFn};
use super::sources::Needs;

/// One entry in the widget kind registry: its identity, admin-facing copy,
/// config schema, and the renderer that turns a stored config into body HTML.
#[derive(Debug, Clone)]
pub struct WidgetSpec {
    /// Stable snake_case id, stored verbatim in `Widget.kind`. Never renamed —
    /// a rename would strand every existing row as an "unknown kind" the next
    /// time the admin lists it or the theme composes it (MF9's totality rule).
    pub kind: &'static str,
    /// Short display name for the admin's add-widget picker and widget cards.
    pub label: &'static str,
    /// Longer admin-facing copy shown in the add-widget picker. For
    /// `newsletter` this is one of the T8 ruling's two mandatory places the
    /// submission-backend deferral is communicated (the other is the schema's
    /// own section `help`, below).
    pub description: &'static str,
    pub schema: FormSchema,
    /// The store data [`render`](Self::render) reads. The board loads only the
    /// union of what the widgets actually placed need, and rebuilds only when a
    /// change touches one of those types.
    pub(crate) needs: Needs,
    /// Render one widget's BODY (the theme supplies the wrapper + title) from its
    /// stored `config` and the loaded [`Sources`]. `None` means there is nothing
    /// to show (an image with no picture, a menu that no longer exists, an empty
    /// list), and the widget is left out of its area.
    pub(crate) render: RenderFn,
}

/// The closed widget registry, in the admin add-picker's display order.
/// Deterministic and cheap (a few small static schemas) — call per request
/// rather than caching, mirroring `schema_for_settings`.
pub fn widget_specs() -> Vec<WidgetSpec> {
    vec![
        text_spec(),
        custom_html_spec(),
        newsletter_spec(),
        recent_posts_spec(),
        recent_comments_spec(),
        archives_spec(),
        categories_spec(),
        tag_cloud_spec(),
        nav_menu_spec(),
        pages_spec(),
        search_spec(),
        meta_spec(),
        image_spec(),
    ]
}

/// A `Text` field with the plain (unformatted) `TextFormat`, the common case
/// across the roster (short labels, headlines, button copy — none of which
/// are URLs or emails).
fn plain_text_field(key: &str, label: &str, help: &str, default: &str) -> Field {
    Field {
        key: key.to_owned(),
        label: label.to_owned(),
        help: Some(help.to_owned()),
        default: serde_json::Value::String(default.to_owned()),
        widget: ControlKind::Text {
            format: TextFormat::Plain,
        },
        visible_when: None,
    }
}

/// Wrap a kind's fields in the single [`FormSection`] every non-empty schema
/// here uses (one section per kind — the admin card IS the section header, so
/// a redundant in-form title would just be visual noise).
fn one_section(kind: &str, help: Option<&str>, fields: Vec<Field>) -> FormSchema {
    FormSchema {
        sections: vec![FormSection {
            id: kind.to_owned(),
            title: String::new(),
            help: help.map(str::to_owned),
            fields,
        }],
    }
}

fn text_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "text",
        label: "Text",
        description: "Arbitrary text or a short blurb.",
        schema: one_section(
            "text",
            None,
            vec![Field {
                key: "content".to_owned(),
                label: "Content".to_owned(),
                help: Some(
                    "Shown as plain text with paragraphs preserved — it is never rendered as \
                     HTML. For real markup, use the Custom HTML widget instead."
                        .to_owned(),
                ),
                default: serde_json::Value::String(String::new()),
                widget: ControlKind::TextArea,
                visible_when: None,
            }],
        ),
        needs: Needs::NONE,
        render: render::text,
    }
}

fn custom_html_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "custom_html",
        label: "Custom HTML",
        description: "Arbitrary HTML, cleaned automatically when you save.",
        schema: one_section(
            "custom_html",
            None,
            vec![Field {
                key: "html".to_owned(),
                label: "HTML".to_owned(),
                help: Some(
                    "Cleaned when you save: disallowed tags, scripts, and event handlers are \
                     removed; embedded frames are sandboxed and must be served over https."
                        .to_owned(),
                ),
                default: serde_json::Value::String(String::new()),
                widget: ControlKind::TextArea,
                visible_when: None,
            }],
        ),
        needs: Needs::NONE,
        render: render::custom_html,
    }
}

fn newsletter_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "newsletter",
        label: "Newsletter Sign-up",
        // The add-picker's copy — the FIRST of T8's two mandatory deferral
        // locations (worded generically: no provider is named).
        description: "A sign-up form for a newsletter or mailing list. Sign-ups require a \
                       newsletter provider plugin to be installed and active — none ships with \
                       core yet, so the form renders visibly but disabled until one is.",
        schema: one_section(
            "newsletter",
            // The SECOND of T8's two mandatory deferral locations.
            Some(
                "Sign-ups are not yet active on this site: no newsletter provider plugin is \
                 installed. The form will render disabled to visitors until one is activated — \
                 no submissions are silently lost or fake-accepted.",
            ),
            vec![
                plain_text_field(
                    "headline",
                    "Headline",
                    "Shown above the sign-up form.",
                    "Stay in the loop",
                ),
                Field {
                    key: "blurb".to_owned(),
                    label: "Blurb".to_owned(),
                    help: Some("A sentence or two of supporting copy.".to_owned()),
                    default: serde_json::Value::String(
                        "Get the latest posts delivered straight to your inbox.".to_owned(),
                    ),
                    widget: ControlKind::TextArea,
                    visible_when: None,
                },
                plain_text_field(
                    "privacy_line",
                    "Privacy line",
                    "Small print shown beneath the form.",
                    "We respect your privacy. Unsubscribe at any time.",
                ),
                plain_text_field(
                    "button_label",
                    "Button label",
                    "The submit button's text.",
                    "Subscribe",
                ),
            ],
        ),
        needs: Needs::NONE,
        render: render::newsletter,
    }
}

fn recent_posts_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "recent_posts",
        label: "Recent Posts",
        description: "A list of the site's most recently published posts.",
        schema: one_section(
            "recent_posts",
            None,
            vec![
                Field {
                    key: "count".to_owned(),
                    label: "Number of posts".to_owned(),
                    help: None,
                    default: serde_json::Value::from(5),
                    widget: ControlKind::Number {
                        min: Some(1.0),
                        max: Some(20.0),
                        step: Some(1.0),
                        unit: Some("posts".to_owned()),
                    },
                    visible_when: None,
                },
                Field {
                    key: "show_date".to_owned(),
                    label: "Show date".to_owned(),
                    help: None,
                    default: serde_json::Value::Bool(false),
                    widget: ControlKind::Toggle {
                        text: Some("Show the publish date".to_owned()),
                    },
                    visible_when: None,
                },
            ],
        ),
        needs: Needs::RECENT_POSTS,
        render: render::recent_posts,
    }
}

fn recent_comments_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "recent_comments",
        label: "Recent Comments",
        description: "A list of the site's most recently approved comments.",
        schema: one_section(
            "recent_comments",
            None,
            vec![Field {
                key: "count".to_owned(),
                label: "Number of comments".to_owned(),
                help: None,
                default: serde_json::Value::from(5),
                widget: ControlKind::Number {
                    min: Some(1.0),
                    max: Some(20.0),
                    step: Some(1.0),
                    unit: Some("comments".to_owned()),
                },
                visible_when: None,
            }],
        ),
        needs: Needs::RECENT_COMMENTS,
        render: render::recent_comments,
    }
}

fn archives_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "archives",
        label: "Archives",
        description: "A list of the months that have posts, newest first, each linking to that \
                       month's archive.",
        schema: one_section(
            "archives",
            Some("Shows nothing while date archives are turned off in the Reading settings."),
            vec![Field {
                key: "show_counts".to_owned(),
                label: "Show counts".to_owned(),
                help: None,
                default: serde_json::Value::Bool(false),
                widget: ControlKind::Toggle {
                    text: Some("Show a published-post count beside each month".to_owned()),
                },
                visible_when: None,
            }],
        ),
        needs: Needs::ARCHIVES,
        render: render::archives,
    }
}

fn categories_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "categories",
        label: "Categories",
        description: "A list of the site's categories.",
        schema: one_section(
            "categories",
            None,
            vec![
                Field {
                    key: "show_counts".to_owned(),
                    label: "Show counts".to_owned(),
                    help: None,
                    default: serde_json::Value::Bool(false),
                    widget: ControlKind::Toggle {
                        text: Some("Show a published-post count beside each category".to_owned()),
                    },
                    visible_when: None,
                },
                Field {
                    key: "top_level_only".to_owned(),
                    label: "Top level only".to_owned(),
                    help: Some(
                        "Each top-level category then counts and links the posts of its \
                         subcategories too, as its archive does."
                            .to_owned(),
                    ),
                    default: serde_json::Value::Bool(false),
                    widget: ControlKind::Toggle {
                        text: Some("Show only top-level categories, not subcategories".to_owned()),
                    },
                    visible_when: None,
                },
            ],
        ),
        needs: Needs::TERMS,
        render: render::categories,
    }
}

fn tag_cloud_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "tag_cloud",
        label: "Tag Cloud",
        description: "A cloud of the site's most-used tags, sized by how often each is used.",
        schema: one_section(
            "tag_cloud",
            None,
            vec![Field {
                key: "max_tags".to_owned(),
                label: "Maximum tags shown".to_owned(),
                help: None,
                default: serde_json::Value::from(45),
                widget: ControlKind::Number {
                    min: Some(5.0),
                    max: Some(100.0),
                    step: Some(1.0),
                    unit: Some("tags".to_owned()),
                },
                visible_when: None,
            }],
        ),
        needs: Needs::TERMS,
        render: render::tag_cloud,
    }
}

fn nav_menu_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "nav_menu",
        label: "Navigation Menu",
        description: "Any nav menu you've created, shown as a simple linked list.",
        schema: one_section(
            "nav_menu",
            None,
            vec![Field {
                key: "menu".to_owned(),
                label: "Menu".to_owned(),
                help: Some("The menu to display — managed under Menus.".to_owned()),
                default: serde_json::Value::Null,
                widget: ControlKind::EntityRef {
                    entity: "menu".to_owned(),
                },
                visible_when: None,
            }],
        ),
        needs: Needs::NAV_MENU,
        render: render::nav_menu,
    }
}

/// No config beyond the host-rendered title (MF24) — WP's Pages widget has no
/// meaningful option that maps onto the existing control vocabulary, and
/// fewer fields beats inventing one (per the increment spec's own guidance).
fn pages_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "pages",
        label: "Pages",
        description: "A list of the site's published pages.",
        schema: FormSchema { sections: vec![] },
        needs: Needs::CONTENT,
        render: render::pages,
    }
}

/// The text shown in an empty search box before a visitor types, as WordPress's Search
/// widget showed. A config saved before this field existed has no `placeholder` key
/// and renders with this default (`render::search`); an empty string shows none.
pub(crate) const SEARCH_PLACEHOLDER_DEFAULT: &str = "Search";

fn search_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "search",
        label: "Search",
        description: "A search box.",
        schema: one_section(
            "search",
            None,
            vec![plain_text_field(
                "placeholder",
                "Placeholder",
                "Shown in the empty box before a visitor types. Leave empty for none.",
                SEARCH_PLACEHOLDER_DEFAULT,
            )],
        ),
        needs: Needs::NONE,
        render: render::search,
    }
}

fn meta_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "meta",
        label: "Meta",
        description: "Login/logout, admin, and feed links — the classic \"Meta\" widget.",
        schema: FormSchema { sections: vec![] },
        needs: Needs::NONE,
        render: render::meta,
    }
}

fn image_spec() -> WidgetSpec {
    WidgetSpec {
        kind: "image",
        label: "Image",
        description: "A single image, optionally captioned and linked.",
        schema: one_section(
            "image",
            None,
            vec![
                Field {
                    key: "media".to_owned(),
                    label: "Image".to_owned(),
                    help: Some("The image to display.".to_owned()),
                    default: serde_json::Value::Null,
                    widget: ControlKind::MediaPicker,
                    visible_when: None,
                },
                plain_text_field(
                    "caption",
                    "Caption",
                    "Optional. Shown beneath the image.",
                    "",
                ),
                Field {
                    key: "link_url".to_owned(),
                    label: "Link URL".to_owned(),
                    help: Some("Optional. If set, the image links to this address.".to_owned()),
                    default: serde_json::Value::String(String::new()),
                    widget: ControlKind::Text {
                        format: TextFormat::Url,
                    },
                    visible_when: None,
                },
            ],
        ),
        needs: Needs::MEDIA,
        render: render::image,
    }
}
