//! The built-in theme as a theme folder (`docs/design/theme-editing.md`, section 3.7): its
//! templates as files, with a `theme.toml` generated for them, so the built-in can be forked
//! into a store-owned theme like any other tree. The built-in itself is never stored and has
//! no revisions; this is only the tree a fork of it starts from.

use std::collections::BTreeMap;

use ferropress_render_form::DEFAULT_THEME;
use toml_edit::{DocumentMut, Item, Table, value};

use super::builtin_sources;
use super::files::{MANIFEST, ThemeFiles};
use crate::templates::{
    BASE_TEMPLATE, FORM_RESULT_TEMPLATE, HOME_TEMPLATE, NOT_FOUND_TEMPLATE, PAGE_WIDE_TEMPLATE,
    SEARCH_TEMPLATE, SINGLE_TEMPLATE,
};

/// The built-in theme's display name.
pub fn builtin_name() -> String {
    builtin_sources().label
}

/// The built-in theme's tree: its seven templates (`search.html` among them) and a
/// `theme.toml` declaring its id, name, nav locations and widget areas, so the tree loads as
/// exactly the theme the built-in is.
pub fn builtin_files() -> ThemeFiles {
    let sources = builtin_sources();
    let mut files = BTreeMap::new();
    files.insert(MANIFEST.to_owned(), builtin_manifest().into_bytes());
    files.insert(BASE_TEMPLATE.to_owned(), sources.base.into_bytes());
    files.insert(SINGLE_TEMPLATE.to_owned(), sources.single.into_bytes());
    files.insert(HOME_TEMPLATE.to_owned(), sources.home.into_bytes());
    files.insert(
        PAGE_WIDE_TEMPLATE.to_owned(),
        sources.page_wide.into_bytes(),
    );
    if let Some(not_found) = sources.not_found {
        files.insert(NOT_FOUND_TEMPLATE.to_owned(), not_found.into_bytes());
    }
    if let Some(form_result) = sources.form_result {
        files.insert(FORM_RESULT_TEMPLATE.to_owned(), form_result.into_bytes());
    }
    if let Some(search) = sources.search {
        files.insert(SEARCH_TEMPLATE.to_owned(), search.into_bytes());
    }
    ThemeFiles::new(files).expect("the built-in's paths are tree paths")
}

/// The generated `theme.toml` (module docs). The built-in has no options and no assets.
fn builtin_manifest() -> String {
    let sources = builtin_sources();
    let mut doc = DocumentMut::new();
    doc["id"] = value(DEFAULT_THEME);
    doc["name"] = value(sources.label.as_str());
    doc["menus"] = Item::Table(table(&sources.locations));
    doc["widget_areas"] = Item::Table(table(&sources.widget_areas));
    format!(
        "# Generated from Ferropress {}'s built-in theme.\n{doc}",
        env!("CARGO_PKG_VERSION")
    )
}

fn table(pairs: &[(String, String)]) -> Table {
    let mut table = Table::new();
    for (key, label) in pairs {
        table[key.as_str()] = value(label.as_str());
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::load::load_theme_detailed;

    #[test]
    fn the_built_in_folder_loads_as_the_built_in() {
        let loaded = load_theme_detailed(builtin_files()).expect("the built-in tree loads");
        let builtin = builtin_sources();
        assert_eq!(loaded.id, DEFAULT_THEME);
        assert_eq!(loaded.sources.label, builtin.label);
        assert_eq!(loaded.sources.base, builtin.base);
        assert_eq!(loaded.sources.single, builtin.single);
        assert_eq!(loaded.sources.home, builtin.home);
        assert_eq!(loaded.sources.page_wide, builtin.page_wide);
        assert_eq!(loaded.sources.not_found, builtin.not_found);
        assert_eq!(loaded.sources.form_result, builtin.form_result);
        assert_eq!(loaded.sources.search, builtin.search);
        let sorted = |mut v: Vec<(String, String)>| {
            v.sort();
            v
        };
        assert_eq!(
            sorted(loaded.sources.locations),
            sorted(builtin.locations.clone())
        );
        assert_eq!(
            sorted(loaded.sources.widget_areas),
            sorted(builtin.widget_areas.clone())
        );
    }
}
