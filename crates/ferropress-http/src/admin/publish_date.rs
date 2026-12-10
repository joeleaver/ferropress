//! The editable publish date on the post and page create/save endpoints, shared by
//! both: the `publish_date` request field, its role gate, the schedule it arms, and
//! the date fields every editor response carries.
//!
//! **Wire format and time zone.** The editor works in the SITE's time zone
//! (`site.timezone`, the zone the public site prints dates in), WordPress-style: it
//! sends `publish_date` as a zone-less wall-clock `YYYY-MM-DDTHH:MM[:SS]` and the
//! server converts it (see [`ferropress_serve::wallclock`]). The date is stored as a
//! UTC instant (`published_at`, epoch millis). Responses carry both, plus the zone:
//! `published_at` (millis), `publish_date` (the site wall-clock, to the second) and
//! `timezone`.
//!
//! **`publish_date` on a request** is three-way: absent keeps the stored date, `null`
//! is "Publish immediately" (no chosen date: a publish is dated when it happens), and
//! a wall-clock string sets it. Status follows the date (see
//! [`resolve_publish`](ferropress_core::publish::resolve_publish)): a publish with a
//! future date is stored as `scheduled` and goes live at that instant.
//!
//! **Who may set it.** Choosing or changing the date is a publish act: it needs the
//! same `Publish*` capability as publishing the entry (an Author for their own
//! content, an Editor for anyone's). A Contributor's saves may leave it untouched.

use serde::{Deserialize, Deserializer, Serialize};
use tokio::sync::MutexGuard;

use ferropress_core::error::CoreError;
use ferropress_core::publish::{DateChoice, PublishResolution, published_at, resolve_publish};
use ferropress_core::status::Status;
use ferropress_core::value::{Object, ObjectId};
use ferropress_serve::wallclock;

use super::{AdminError, AuthedUser, OnField};
use crate::AppState;

/// The request field's JSON key (also the field a refusal names).
pub(super) const FIELD: &str = "publish_date";

/// The `publish_date` request field: absent ([`Keep`](Self::Keep), via
/// `#[serde(default)]`), `null` ([`Immediately`](Self::Immediately)) or a site
/// wall-clock string ([`At`](Self::At)).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DateEdit {
    #[default]
    Keep,
    Immediately,
    At(String),
}

impl<'de> Deserialize<'de> for DateEdit {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<String>::deserialize(deserializer)? {
            None => DateEdit::Immediately,
            Some(local) => DateEdit::At(local),
        })
    }
}

/// The publish-date fields of an editor response (flattened into it).
#[derive(Debug, Serialize)]
pub struct PublishDateDto {
    /// The stored publish date, epoch millis (UTC); `null` when the entry has none.
    pub published_at: Option<i64>,
    /// The same instant as a wall-clock in the site's time zone,
    /// `YYYY-MM-DDTHH:MM:SS` — what the editor shows and sends back.
    pub publish_date: Option<String>,
    /// The site time zone `publish_date` is in (`UTC` when unset or unknown).
    pub timezone: String,
}

impl PublishDateDto {
    pub(super) fn new(state: &AppState, published_at: Option<i64>) -> Self {
        let zone = site_zone(state);
        Self {
            published_at,
            publish_date: published_at.map(|at| wallclock::format_local(at, &zone)),
            timezone: zone,
        }
    }

    /// The date fields of a stored entry.
    pub(super) fn of(state: &AppState, obj: &Object) -> Self {
        Self::new(state, published_at(obj))
    }
}

/// The site's time zone name, as the render resolves it.
pub(crate) fn site_zone(state: &AppState) -> String {
    wallclock::zone_name(&state.settings.current().timezone).to_owned()
}

/// Parse the request's `publish_date` on the site's clock (request shape only; no
/// stored state is read). A malformed or nonexistent time is a 400 on the field.
pub(super) fn parse_choice(state: &AppState, edit: &DateEdit) -> Result<DateChoice, AdminError> {
    match edit {
        DateEdit::Keep => Ok(DateChoice::Keep),
        DateEdit::Immediately => Ok(DateChoice::Clear),
        DateEdit::At(local) => wallclock::parse_local(local, &site_zone(state))
            .map(DateChoice::At)
            .map_err(|e| AdminError::BadRequest(e.to_string()))
            .on_field(FIELD),
    }
}

/// Resolve what the write stores and authorize a date change: choosing a date
/// needs publish rights over the entry (`author`; on create, the creator).
pub(super) fn resolve(
    who: &AuthedUser,
    author: Option<ObjectId>,
    requested: Status,
    choice: DateChoice,
    current: Option<&Object>,
    now: i64,
) -> Result<PublishResolution, AdminError> {
    let resolved = resolve_publish(requested, choice, current, now)
        .map_err(|e| AdminError::BadRequest(e.to_string()))
        .on_field(FIELD)?;
    if resolved.date_changed {
        who.require_publish(author)?;
    }
    Ok(resolved)
}

/// Hold the scheduled publisher's write lock (when one is wired) across a save's
/// read-check-write, so a firing of the same entry can't interleave with it.
pub(super) async fn lock_writes(state: &AppState) -> Option<MutexGuard<'_, ()>> {
    match &state.publisher {
        Some(publisher) => Some(publisher.lock_writes().await),
        None => None,
    }
}

/// Before the write: a Scheduled result needs a publisher to arm it. Without one it
/// would never go live, so refuse rather than store a schedule that never fires.
pub(super) fn ensure_schedulable(
    state: &AppState,
    resolved: &PublishResolution,
) -> Result<(), AdminError> {
    if resolved.status == Status::Scheduled && state.publisher.is_none() {
        return Err(AdminError::Internal(CoreError::Validation(
            "scheduled publishing is not configured".to_owned(),
        )));
    }
    Ok(())
}

/// After the write: arm the entry's scheduled publish if it is Scheduled, disarm
/// it otherwise.
pub(super) async fn sync_schedule(
    state: &AppState,
    type_name: &'static str,
    id: ObjectId,
    resolved: &PublishResolution,
) -> Result<(), AdminError> {
    if let Some(publisher) = &state.publisher {
        publisher
            .sync(type_name, id, resolved.status, resolved.published_at)
            .await?;
    }
    Ok(())
}

/// After an entry leaves every publishable state for good (the trash): drop any scheduled
/// publish it had, so it can't go live from the trash.
pub(super) async fn disarm(
    state: &AppState,
    type_name: &'static str,
    id: ObjectId,
) -> Result<(), AdminError> {
    if let Some(publisher) = &state.publisher {
        publisher.sync(type_name, id, Status::Trashed, None).await?;
    }
    Ok(())
}
