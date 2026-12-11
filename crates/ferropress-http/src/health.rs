//! The two health probes, `GET /healthz` (liveness) and `GET /readyz` (readiness).
//!
//! Both read the regen loop's health ([`ferropress_serve::RegenHealth`]), but they ask
//! different questions, so an orchestrator can act on each the right way:
//!
//! * **Liveness** (`/healthz`): *would a restart help?* It fails only once the regen loop
//!   has ended, which nothing in the process recovers from. A loop that is merely stalled
//!   (a rebuild it cannot skip keeps failing, typically because the store is unreachable)
//!   recovers by itself once the step succeeds, and a restart during the same outage would
//!   fail at boot instead. So a stall never fails liveness: a short store outage must not
//!   restart every instance at once.
//! * **Readiness** (`/readyz`): *should traffic be routed here?* It fails while the loop is
//!   stalled or ended, since in both the instance's live state may lag the store.
//!
//! Each failure answers `503` with a short reason in the body; success answers `200 ok`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use ferropress_serve::RegenHealth;

use crate::state::AppState;

/// The body of a probe that passes.
const OK: &str = "ok";
/// The reason a probe gives while a retried rebuild keeps failing.
const STALLED: &str = "regen loop stalled";
/// The reason a probe gives once the regen loop has ended.
const ENDED: &str = "regen loop ended";

/// Liveness probe (module docs): `503 regen loop ended` once the regen loop has ended (only
/// a restart recovers), `200 ok` otherwise, a stalled loop included.
pub(crate) async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    liveness(state.cache.health())
}

/// Readiness probe (module docs): `503` with the reason while the regen loop is stalled or
/// once it has ended, `200 ok` while it applies changes as they come.
pub(crate) async fn readyz(State(state): State<AppState>) -> impl IntoResponse {
    readiness(state.cache.health())
}

/// What the liveness probe answers for `health`.
fn liveness(health: RegenHealth) -> (StatusCode, &'static str) {
    match health {
        RegenHealth::Healthy | RegenHealth::Stalled => (StatusCode::OK, OK),
        RegenHealth::Ended => (StatusCode::SERVICE_UNAVAILABLE, ENDED),
    }
}

/// What the readiness probe answers for `health`.
fn readiness(health: RegenHealth) -> (StatusCode, &'static str) {
    match health {
        RegenHealth::Healthy => (StatusCode::OK, OK),
        RegenHealth::Stalled => (StatusCode::SERVICE_UNAVAILABLE, STALLED),
        RegenHealth::Ended => (StatusCode::SERVICE_UNAVAILABLE, ENDED),
    }
}
