//! The colour menu's entries, its check and its bar.

use super::*;

fn theme() -> Vec<ColorOption> {
    [("accent", "Accent", "#b23a48"), ("sea", "", "#2f5e8c")]
        .map(|(name, label, swatch)| ColorOption {
            name: name.to_owned(),
            label: label.to_owned(),
            swatch: swatch.to_owned(),
        })
        .to_vec()
}

fn one(color: &str) -> Current {
    Current::One(Some(color.to_owned()))
}

fn labels(now: &Current) -> Vec<String> {
    choices(&theme(), now)
        .into_iter()
        .map(|c| c.label)
        .collect()
}

#[test]
fn the_menu_lists_the_themes_colours_in_its_order() {
    // A colour with no label reads as its name.
    for now in [
        Current::One(None),
        one("accent"),
        Current::Nothing,
        Current::Mixed,
    ] {
        assert_eq!(labels(&now), ["Default colour", "Accent", "sea"], "{now:?}");
    }
    let list = choices(&theme(), &one("accent"));
    assert_eq!(list[1].chip, "#b23a48");
    assert_eq!(checked(&list, &one("accent")), Some(1));
    assert_eq!(checked(&list, &Current::One(None)), Some(0));
    assert_eq!(checked(&list, &Current::Mixed), None);
}

#[test]
fn an_imported_colour_is_listed_and_checked() {
    let now = one("#33cccc");
    assert_eq!(
        labels(&now),
        ["Default colour", "Accent", "sea", "#33cccc (imported)"]
    );
    let list = choices(&theme(), &now);
    assert_eq!(list[3].kind, Kind::Imported);
    assert_eq!(list[3].chip, "#33cccc");
    assert_eq!(checked(&list, &now), Some(3));
    assert_eq!(bar(&theme(), &now), "#33cccc");
}

#[test]
fn a_colour_the_theme_lacks_is_listed_as_such() {
    let now = one("forest");
    let list = choices(&theme(), &now);
    assert_eq!(list[3].label, "forest (not in this theme)");
    assert_eq!(list[3].kind, Kind::Missing);
    assert_eq!(list[3].chip, "");
    assert_eq!(checked(&list, &now), Some(3));
    // The site shows it as normal text, and so does the bar.
    assert_eq!(bar(&theme(), &now), "");
}

#[test]
fn nothing_to_choose_and_nothing_set_leaves_the_menu_out() {
    assert!(choices(&[], &Current::One(None)).is_empty());
    assert!(choices(&[], &Current::Nothing).is_empty());
    // Coloured text can still be put back to the theme's own.
    assert_eq!(choices(&[], &one("#33cccc")).len(), 2);
    assert_eq!(choices(&[], &Current::Mixed).len(), 1);
}

#[test]
fn the_bar_shows_a_theme_colour_in_its_swatch() {
    assert_eq!(bar(&theme(), &one("accent")), "#b23a48");
    assert_eq!(bar(&theme(), &Current::One(None)), "");
    assert_eq!(bar(&theme(), &Current::Mixed), "");
}

#[test]
fn only_good_colours_are_kept_from_the_server() {
    let mut colors = theme();
    colors.push(ColorOption {
        name: "x;color:red".to_owned(),
        label: String::new(),
        swatch: "#000000".to_owned(),
    });
    colors.push(ColorOption {
        name: "bad".to_owned(),
        label: String::new(),
        swatch: "red;x".to_owned(),
    });
    let kept = checked_colors(colors);
    assert_eq!(kept, theme());
    assert_eq!(
        color_vars(&kept),
        "--fp-color-accent:#b23a48;--fp-color-sea:#2f5e8c;"
    );
}
