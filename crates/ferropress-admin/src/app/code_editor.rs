//! The theme code editor's groundwork (theme editing P0, `docs/design/theme-editing-surface.md`
//! section 6.3): rinch-ce's `CodeEditor` mounted in the admin's wasm build, with
//! the six grammars a theme's text files need.
//!
//! Two pieces:
//! - [`language_for`]: which bundled grammar highlights a theme file, by its path.
//!   P1's theme editor opens every text file through it.
//! - [`code_editor_view`]: the P0 spike screen, an Administrator-only view reached
//!   by opening the admin at `/admin#code-editor`. It shows one sample file per
//!   grammar in tabs (the template exercises Jinja and its injected HTML), so
//!   each grammar is exercised in a real browser build. It has no nav entry and
//!   saves nothing; P1's theme screen (file tree, drafts, validate, publish)
//!   supersedes it.
//!
//! Switching tabs remounts the editor (the reactive `match` builds one editor per
//! file), so each file starts with a fresh undo history. P1's tabs instead keep one
//! `rinch_code_editor::EditorDocument` per open file and swap it into one mounted
//! editor with `EditorHandle::set_document` (rinch-ce#15), which keeps each
//! file's undo history, selection and scroll.

use crate::api::UserDto;
use rinch::prelude::*;
use rinch_code_editor::CodeEditor;

use super::{View, is_admin};

/// The URL fragment that opens the spike screen on sign-in (`/admin#code-editor`).
const SPIKE_HASH: &str = "#code-editor";

/// The view a signed-in `user` lands on: the spike screen when the admin was
/// opened at [`SPIKE_HASH`] by an Administrator, else the Post galley.
pub(super) fn landing_view(user: &Option<UserDto>) -> View {
    let hash = web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .unwrap_or_default();
    landing_for(&hash, is_admin(user))
}

/// [`landing_view`]'s rule, given the URL fragment and whether the user is an
/// Administrator.
fn landing_for(hash: &str, admin: bool) -> View {
    if admin && hash == SPIKE_HASH {
        View::CodeEditor
    } else {
        View::List
    }
}

/// The bundled grammar that highlights the theme file at `path`, by its extension
/// (case-insensitive), or `None` for a file with none (shown as plain text).
///
/// Templates are MiniJinja: `.html` and `.htm` files get the Jinja grammar, whose
/// text between tags is highlighted as HTML (rinch-ce's combined injection), so
/// an HTML file with no tags looks exactly as under the HTML grammar. Source maps
/// are JSON.
pub(super) fn language_for(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (_, ext) = name.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" | "jinja" | "jinja2" | "j2" => Some("jinja"),
        "css" => Some("css"),
        "js" | "mjs" => Some("javascript"),
        "json" | "map" => Some("json"),
        "toml" => Some("toml"),
        _ => None,
    }
}

/// The spike's sample files: one per grammar a theme uses.
const SAMPLES: &[(&str, &str)] = &[
    (
        "single.html",
        r#"{% extends "base.html" %}
{% block content %}
<article class="post" data-fp-post="{{ post.id }}">
  <h1 class="post__title">{{ post.title }}</h1>
  <time datetime="{{ post.published_at }}">{{ post.published_at | date }}</time>
  <div class="post__body">{{ post.body | safe }}</div>
</article>
{% endblock %}
"#,
    ),
    (
        "assets/style.css",
        r#":root {
  --ink: #17191c;
  --paper: #eeefea;
}

.post__title {
  font: 600 2rem/1.2 "Zilla Slab", serif;
  color: var(--ink);
}

@media (max-width: 640px) {
  .post__title { font-size: 1.5rem; }
}
"#,
    ),
    (
        "assets/menu.js",
        r#"// Open and close the small-screen menu.
const toggle = document.querySelector("[data-menu-toggle]");
toggle?.addEventListener("click", () => {
  const open = toggle.getAttribute("aria-expanded") === "true";
  toggle.setAttribute("aria-expanded", String(!open));
});
"#,
    ),
    (
        "assets/manifest.json",
        r#"{
  "name": "Minimal",
  "icons": [{ "src": "/icon.png", "sizes": "192x192" }],
  "display": "standalone"
}
"#,
    ),
    (
        "theme.toml",
        r##"name = "Minimal"
version = "1.0.0"

[settings.accent]
label = "Accent colour"
type = "color"
default = "#b5341c"
"##,
    ),
];

/// The tab button class for sample `index` while `open` is showing.
fn tab_class(open: usize, index: usize) -> &'static str {
    if open == index { "tab is-on" } else { "tab" }
}

/// The spike screen: the sample files in tabs over one `CodeEditor`.
#[component]
pub(super) fn code_editor_view() -> NodeHandle {
    let open = Signal::new(0usize);
    let tabs: Vec<NodeHandle> = SAMPLES
        .iter()
        .enumerate()
        .map(|(index, (path, _))| {
            rsx! {
                button {
                    class: {move || tab_class(open.get(), index)},
                    role: "tab",
                    aria-selected: {move || if open.get() == index { "true" } else { "false" }},
                    onclick: move || open.set(index),
                    {*path}
                }
            }
        })
        .collect();
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here", "Code editor" }
                    span { class: "masthead__spacer" }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 { class: "galley__title", "Code editor" }
                    span { class: "galley__count", "sample theme files \u{00B7} nothing is saved" }
                }
                div { class: "tabs", role: "tablist", {tabs} }
                match open.get() {
                    index => {
                        let (path, text) = SAMPLES[index];
                        div { class: "code-file",
                            div { class: "code-file__head",
                                span { class: "code-file__path", {path} }
                                span { class: "code-file__lang", {language_for(path).unwrap_or("plain text")} }
                            }
                            div { class: "code-file__editor",
                                CodeEditor {
                                    text: text.to_owned(),
                                    language: language_for(path).unwrap_or_default(),
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SAMPLES, View, landing_for, language_for};
    use rinch_code_editor_model::languages;

    #[test]
    fn only_an_administrator_at_the_hash_lands_on_the_spike() {
        assert_eq!(landing_for("#code-editor", true), View::CodeEditor);
        assert_eq!(landing_for("#code-editor", false), View::List);
        assert_eq!(landing_for("", true), View::List);
        assert_eq!(landing_for("#code-editor-x", true), View::List);
    }

    #[test]
    fn theme_files_map_to_their_grammar() {
        for (path, want) in [
            ("base.html", Some("jinja")),
            ("partials/nav.htm", Some("jinja")),
            ("feed.J2", Some("jinja")),
            ("feed.jinja2", Some("jinja")),
            ("assets/style.css", Some("css")),
            ("assets/app.js", Some("javascript")),
            ("assets/module.mjs", Some("javascript")),
            ("assets/data.json", Some("json")),
            ("assets/app.js.map", Some("json")),
            ("theme.toml", Some("toml")),
            ("assets/logo.svg", None),
            ("LICENSE", None),
            ("static.d/README", None),
        ] {
            assert_eq!(language_for(path), want, "{path}");
        }
    }

    /// Every grammar `language_for` names is compiled into the admin: a `lang-*`
    /// feature dropped from Cargo.toml would otherwise show those files as plain
    /// text with no error anywhere.
    #[test]
    fn every_named_grammar_is_compiled_in() {
        // `html` is named by no extension, but Jinja injects it into templates.
        for name in ["jinja", "html", "css", "javascript", "json", "toml"] {
            assert!(
                languages::by_name(name).is_some(),
                "{name} is not compiled in"
            );
        }
        for (path, _) in SAMPLES {
            let name = language_for(path).expect("every sample has a grammar");
            assert!(languages::by_name(name).is_some(), "{path}: {name}");
        }
    }
}
