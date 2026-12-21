//! The first-party **site-settings** form schema — the single source of truth for
//! which `Setting` keys the admin's Settings page exposes, their widgets, and
//! their defaults. WordPress's General + Reading + Formatting, retyped as a
//! declarative [`FormSchema`]. The HTTP layer calls [`schema_for_settings`] to
//! (a) ship the schema to the admin and (b) validate a submission against it; the
//! wasm admin renders the very same schema. Adding a setting is a data edit here,
//! not new UI code.

use crate::analytics::{AnalyticsProvider, ID_KEY, PROVIDER_KEY, PROVIDER_NONE};
use crate::schema::{Choice, Condition, ControlKind, Field, FormSchema, FormSection, TextFormat};
use ferropress_core::comments_open::SITE_COMMENTS_OPEN_KEY;
use ferropress_core::typography::TEXTURIZE_SETTING_KEY;
use serde_json::Value;

fn text(key: &str, label: &str, help: &str, format: TextFormat) -> Field {
    Field {
        key: key.to_owned(),
        label: label.to_owned(),
        help: Some(help.to_owned()),
        default: Value::String(String::new()),
        widget: ControlKind::Text { format },
        visible_when: None,
    }
}

fn choice(value: &str, label: &str) -> Choice {
    Choice {
        value: value.to_owned(),
        label: label.to_owned(),
    }
}

/// The id of the built-in theme — the always-present default that ships with the core
/// (its label + template sources live in `ferropress_serve`'s theme registry, which owns
/// the built-in theme). Every other selectable theme is discovered at runtime from the
/// themes directory; this crate no longer enumerates them — the Appearance picker's choices
/// are passed into [`schema_for_settings`] by the caller (which holds the loaded registry).
pub const THEME_LETTERPRESS: &str = "letterpress";
/// The public theme a site uses before any `appearance.theme` is stored — the built-in.
pub const DEFAULT_THEME: &str = THEME_LETTERPRESS;

/// A small, curated set of common IANA zones (not the full ~350-entry database —
/// enough to be useful, trivially extended). `UTC` is the safe default.
fn timezones() -> Vec<Choice> {
    [
        "UTC",
        "America/New_York",
        "America/Chicago",
        "America/Denver",
        "America/Los_Angeles",
        "America/Sao_Paulo",
        "Europe/London",
        "Europe/Paris",
        "Europe/Berlin",
        "Europe/Moscow",
        "Africa/Johannesburg",
        "Asia/Dubai",
        "Asia/Kolkata",
        "Asia/Shanghai",
        "Asia/Tokyo",
        "Australia/Sydney",
        "Pacific/Auckland",
    ]
    .iter()
    .map(|z| choice(z, z))
    .collect()
}

/// Build the site-settings [`FormSchema`]. Deterministic and cheap; call per
/// request rather than caching.
///
/// `themes` is the set of selectable public themes (id + label) the Appearance picker
/// offers — supplied by the caller, which holds the runtime-loaded theme registry
/// (`ferropress_serve`). Pass `&[]` where only the field keys / defaults matter (the
/// `appearance.theme` default is [`DEFAULT_THEME`], independent of the option list) — the
/// only caller that needs real choices is the admin settings API, whose PUT validates the
/// submitted theme against these options.
pub fn schema_for_settings(themes: &[Choice]) -> FormSchema {
    FormSchema {
        sections: vec![
            FormSection {
                id: "identity".to_owned(),
                title: "Site identity".to_owned(),
                help: None,
                fields: vec![
                    text(
                        "site.title",
                        "Site title",
                        "The name of your site — shown in the masthead and the browser tab.",
                        TextFormat::Plain,
                    ),
                    text(
                        "site.tagline",
                        "Tagline",
                        "In a few words, what this site is about.",
                        TextFormat::Plain,
                    ),
                    text(
                        "site.admin_email",
                        "Administration email",
                        "Used for administrative notices.",
                        TextFormat::Email,
                    ),
                    text(
                        "site.url",
                        "Site address",
                        "The public base URL of your site.",
                        TextFormat::Url,
                    ),
                    Field {
                        key: "site.logo".to_owned(),
                        label: "Site logo".to_owned(),
                        help: Some(
                            "Shown in the masthead in place of the site title. Leave unset to \
                             show the title as text."
                                .to_owned(),
                        ),
                        // Null = "no logo"; a set value is the chosen Media's object id.
                        default: Value::Null,
                        widget: ControlKind::MediaPicker,
                        visible_when: None,
                    },
                ],
            },
            FormSection {
                id: "appearance".to_owned(),
                title: "Appearance".to_owned(),
                help: None,
                fields: vec![Field {
                    key: "appearance.theme".to_owned(),
                    label: "Theme".to_owned(),
                    help: Some(
                        "The public theme that frames your content. Only the surrounding \
                         design changes — your posts and pages are untouched."
                            .to_owned(),
                    ),
                    default: Value::String(DEFAULT_THEME.to_owned()),
                    widget: ControlKind::Select {
                        options: themes.to_vec(),
                    },
                    visible_when: None,
                }],
            },
            FormSection {
                id: "reading".to_owned(),
                title: "Reading".to_owned(),
                help: None,
                fields: vec![
                    Field {
                        key: "reading.show_on_front".to_owned(),
                        label: "Your homepage displays".to_owned(),
                        help: None,
                        default: Value::String("posts".to_owned()),
                        widget: ControlKind::Radio {
                            options: vec![
                                choice("posts", "Your latest posts"),
                                choice("page", "A static page"),
                            ],
                        },
                        visible_when: None,
                    },
                    Field {
                        key: "reading.page_on_front".to_owned(),
                        label: "Homepage".to_owned(),
                        help: Some(
                            "The published page to show as the front page. If unset (or the page \
                             is unpublished), the latest-posts galley is shown instead."
                                .to_owned(),
                        ),
                        // Null = "no page chosen"; a set value is the chosen Page's object id.
                        default: Value::Null,
                        widget: ControlKind::EntityRef {
                            entity: "page".to_owned(),
                        },
                        visible_when: Some(Condition {
                            key: "reading.show_on_front".to_owned(),
                            equals: Value::String("page".to_owned()),
                        }),
                    },
                    Field {
                        key: "reading.page_for_posts".to_owned(),
                        label: "Posts page".to_owned(),
                        help: Some(
                            "The published page whose address lists your posts (for example \
                             /blog, with /blog/page/2 and on). The page's own content isn't \
                             shown there. If unset, or the page is unpublished or trashed, the \
                             post listing has no address while the homepage is a static page."
                                .to_owned(),
                        ),
                        // Null = "no posts page"; a set value is the chosen Page's object id.
                        default: Value::Null,
                        widget: ControlKind::EntityRef {
                            entity: "page".to_owned(),
                        },
                        visible_when: Some(Condition {
                            key: "reading.show_on_front".to_owned(),
                            equals: Value::String("page".to_owned()),
                        }),
                    },
                    Field {
                        key: "reading.posts_per_page".to_owned(),
                        label: "Posts per page".to_owned(),
                        help: Some(
                            "How many posts a listing page shows before paginating.".to_owned(),
                        ),
                        default: Value::from(10),
                        widget: ControlKind::Number {
                            min: Some(1.0),
                            max: Some(100.0),
                            step: Some(1.0),
                            unit: Some("posts".to_owned()),
                        },
                        visible_when: None,
                    },
                    Field {
                        key: "reading.feed_items".to_owned(),
                        label: "Feed items".to_owned(),
                        help: Some("Most-recent items included in syndication feeds.".to_owned()),
                        default: Value::from(10),
                        widget: ControlKind::Number {
                            min: Some(1.0),
                            max: Some(100.0),
                            step: Some(1.0),
                            unit: Some("items".to_owned()),
                        },
                        visible_when: None,
                    },
                    Field {
                        key: "reading.date_archives".to_owned(),
                        label: "Date archives".to_owned(),
                        help: Some(
                            "Lists of the posts published in a year, month or day, at /2024, \
                             /2024/03 and /2024/03/15. A post or page at the same address \
                             takes precedence."
                                .to_owned(),
                        ),
                        default: Value::Bool(true),
                        widget: ControlKind::Toggle {
                            text: Some("Serve archives by year, month and day".to_owned()),
                        },
                        visible_when: None,
                    },
                    Field {
                        key: "reading.author_archives".to_owned(),
                        label: "Author archives".to_owned(),
                        help: Some(
                            "A list of each author's published posts at /author/their-name, \
                             with its own feed; bylines link to it. The name in the address \
                             comes from the author's display name, never their username. A \
                             post or page at the same address takes precedence."
                                .to_owned(),
                        ),
                        default: Value::Bool(true),
                        widget: ControlKind::Toggle {
                            text: Some("Serve an archive for each author".to_owned()),
                        },
                        visible_when: None,
                    },
                    Field {
                        key: "reading.search_engine_visible".to_owned(),
                        label: "Search engines".to_owned(),
                        help: Some(
                            "When off, Ferropress asks search engines not to index the site (an \
                             honour-system request)."
                                .to_owned(),
                        ),
                        default: Value::Bool(true),
                        widget: ControlKind::Toggle {
                            text: Some("Allow search engines to index this site".to_owned()),
                        },
                        visible_when: None,
                    },
                ],
            },
            FormSection {
                id: "formatting".to_owned(),
                title: "Formatting".to_owned(),
                help: None,
                fields: vec![
                    Field {
                        key: "site.timezone".to_owned(),
                        label: "Timezone".to_owned(),
                        help: Some(
                            "Choose a city or region that shares your local time.".to_owned(),
                        ),
                        default: Value::String("UTC".to_owned()),
                        widget: ControlKind::Select {
                            options: timezones(),
                        },
                        visible_when: None,
                    },
                    Field {
                        key: "site.date_format".to_owned(),
                        label: "Date format".to_owned(),
                        help: None,
                        default: Value::String("F j, Y".to_owned()),
                        widget: ControlKind::Radio {
                            options: vec![
                                choice("F j, Y", "January 8, 2026"),
                                choice("Y-m-d", "2026-01-08"),
                                choice("d/m/Y", "08/01/2026"),
                                choice("custom", "Custom"),
                            ],
                        },
                        visible_when: None,
                    },
                    Field {
                        key: "site.date_format_custom".to_owned(),
                        label: "Custom format".to_owned(),
                        help: Some(
                            "A PHP date()-style pattern used when \u{201c}Custom\u{201d} is \
                             selected — e.g. l, F jS Y."
                                .to_owned(),
                        ),
                        default: Value::String(String::new()),
                        widget: ControlKind::Text {
                            format: TextFormat::Plain,
                        },
                        visible_when: Some(Condition {
                            key: "site.date_format".to_owned(),
                            equals: Value::String("custom".to_owned()),
                        }),
                    },
                    typography_field(),
                ],
            },
            discussion_section(),
            analytics_section(),
        ],
    }
}

/// The typography toggle: quotes, apostrophes and dashes shown curled, as WordPress's
/// `wptexturize` shows them. Off by default; a site imported from WordPress is switched on
/// once, when it has never been stored (`ferropress_core::typography`).
fn typography_field() -> Field {
    Field {
        key: TEXTURIZE_SETTING_KEY.to_owned(),
        label: "Typography".to_owned(),
        help: Some(
            "Shows \"quotes\", apostrophes and -- dashes as \u{201c}curly quotes\u{201d}, \
             apostrophes and \u{2014} dashes, the way WordPress does. Only how pages look \
             changes: what you write is kept as you typed it, and code is never changed."
                .to_owned(),
        ),
        default: Value::Bool(false),
        widget: ControlKind::Toggle {
            text: Some("Curl quotes and dashes".to_owned()),
        },
        visible_when: None,
    }
}

/// The Discussion section: whether the site takes new comments at all. Closed, it closes
/// comments on every post and page, old ones included, whatever each one's own setting says;
/// open (the default) leaves each one's own setting in force (`ferropress_core::comments_open`).
fn discussion_section() -> FormSection {
    FormSection {
        id: "discussion".to_owned(),
        title: "Discussion".to_owned(),
        help: None,
        fields: vec![Field {
            key: SITE_COMMENTS_OPEN_KEY.to_owned(),
            label: "Comments".to_owned(),
            help: Some(
                "Turn it off to close comments on every post and page, old ones included: \
                 visitors still see the approved comments, with no form, and you can still \
                 moderate them. Turned on, each post and page takes comments unless its own \
                 Discussion setting closes them."
                    .to_owned(),
            ),
            default: Value::Bool(true),
            widget: ControlKind::Toggle {
                text: Some("Allow comments".to_owned()),
            },
            visible_when: None,
        }],
    }
}

/// The Analytics section: the provider (none by default) and its id, shown once GA4 is
/// chosen. The id's format is checked against the provider by the settings API, since it
/// depends on the other field (`ferropress_render_form::analytics`).
fn analytics_section() -> FormSection {
    let mut providers = vec![choice(PROVIDER_NONE, "None")];
    providers.extend(
        AnalyticsProvider::ALL
            .iter()
            .map(|p| choice(p.as_str(), p.label())),
    );
    FormSection {
        id: "analytics".to_owned(),
        title: "Analytics".to_owned(),
        help: Some(
            "Ferropress measures nothing unless you choose a provider here. Asking visitors \
             for consent, where the law requires it, is up to your site."
                .to_owned(),
        ),
        fields: vec![
            Field {
                key: PROVIDER_KEY.to_owned(),
                label: "Provider".to_owned(),
                help: Some(
                    "Adds the provider's script to the head of every public page. The admin \
                     and previews never load it."
                        .to_owned(),
                ),
                default: Value::String(PROVIDER_NONE.to_owned()),
                widget: ControlKind::Select { options: providers },
                visible_when: None,
            },
            Field {
                key: ID_KEY.to_owned(),
                label: "Measurement ID".to_owned(),
                help: Some(
                    "From Google Analytics: Admin \u{203a} Data streams \u{203a} your web \
                     stream. It looks like G-ABC123XYZ9."
                        .to_owned(),
                ),
                default: Value::String(String::new()),
                widget: ControlKind::Text {
                    format: TextFormat::Plain,
                },
                visible_when: Some(Condition {
                    key: PROVIDER_KEY.to_owned(),
                    equals: Value::String(AnalyticsProvider::Ga4.as_str().to_owned()),
                }),
            },
        ],
    }
}
