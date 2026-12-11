//! The Settings screen's state rules, on the native test target.

use ferropress_form_view::OnPickMedia;
use rinch::prelude::Signal;

use super::super::reports::Reports;
use super::super::{AuthCtx, View};
use super::SettingsScreen;

fn screen() -> SettingsScreen {
    let auth = AuthCtx::default();
    SettingsScreen::new(
        Signal::new(String::new()),
        Signal::new(false),
        auth.view,
        Reports::default(),
        auth,
        Signal::new(OnPickMedia::new(|_| {})),
    )
}

/// Issue #95: a Save's answer is written into the form only while that same form is on
/// screen. After another target opened (a load), or once the person left Settings, it
/// is no longer the form on screen, so the answer is reported instead of dropped.
#[test]
fn a_form_is_on_screen_only_until_another_load_or_leaving_settings() {
    let screen = screen();
    screen.view.set(View::Settings);
    let form_load = screen.opened.get();
    assert!(screen.on_screen(form_load));

    // Left for another view: the same form, but not shown.
    screen.view.set(View::List);
    assert!(!screen.on_screen(form_load), "left Settings");

    // Back on Settings, but another target was opened (or the same one, reloaded).
    screen.view.set(View::Settings);
    screen.opened.update(|n| *n += 1);
    assert!(!screen.on_screen(form_load), "another form loaded");
    assert!(screen.on_screen(screen.opened.get()));
}
