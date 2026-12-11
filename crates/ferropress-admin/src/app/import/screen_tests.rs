//! The Import screen's reads of a running job belong to one visit: they stop when
//! the user leaves the screen, or opens it again (a new visit, with reads of its own).

use rinch::Scope;

use super::*;

fn screen_in(state: &Scope) -> ImportScreen {
    state.run(|| {
        let auth = AuthCtx::default();
        ImportScreen::new(auth.view, auth)
    })
}

fn running(id: &str) -> ImportJob {
    ImportJob {
        id: id.to_owned(),
        status: "running".to_owned(),
        ..ImportJob::default()
    }
}

#[test]
fn following_a_job_ends_when_the_user_leaves_or_comes_back() {
    let state = Scope::new();
    let screen = screen_in(&state);
    state.run(|| {
        screen.view.set(View::Import);
        let visit = screen.begin_visit();
        let generation = screen.generation.get();
        assert!(screen.following(generation, visit));

        screen.view.set(View::Home);
        assert!(!screen.following(generation, visit), "left the screen");

        screen.view.set(View::Import);
        let next = screen.begin_visit();
        assert!(
            !screen.following(generation, visit),
            "back on the screen, but a newer visit"
        );
        assert!(screen.following(generation, next));

        // A new run on the screen starts its own.
        screen.generation.update(|g| *g += 1);
        assert!(!screen.following(generation, next));
    });
    state.dispose();
}

#[test]
fn watching_someone_elses_job_ends_with_the_visit_or_a_newer_watch() {
    let state = Scope::new();
    let screen = screen_in(&state);
    state.run(|| {
        screen.view.set(View::Import);
        let visit = screen.begin_visit();
        screen.busy.set(Some(running("a")));
        let poll = screen.busy_poll.get();
        assert!(screen.watching_busy(poll, visit, "a"));
        assert!(!screen.watching_busy(poll, visit, "b"), "another job");

        screen.view.set(View::Settings);
        assert!(!screen.watching_busy(poll, visit, "a"), "left the screen");

        screen.view.set(View::Import);
        let next = screen.begin_visit();
        assert!(!screen.watching_busy(poll, visit, "a"), "a newer visit");
        assert!(screen.watching_busy(poll, next, "a"));

        // A newer watch of the same job takes over.
        screen.busy_poll.update(|p| *p += 1);
        assert!(!screen.watching_busy(poll, next, "a"));

        // Once it has ended, nothing watches it.
        screen.busy.set(None);
        assert!(!screen.watching_busy(screen.busy_poll.get(), next, "a"));
    });
    state.dispose();
}
