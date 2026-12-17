//! The public form endpoint (`docs/design/forms.md`, section 2): `POST /_fp/forms/{uuid}`
//! takes a visitor's post, `GET …/sent` is the page a browser lands on afterwards, and
//! `GET …/ticket` gives the enhancer its time-to-submit ticket.
//!
//! Anyone may post here, so each check is cheap before the next and nothing is written until
//! all pass: the form takes posts, the post comes from this site ([`origin`]), the client
//! isn't over its limit ([`limiter`], counting by [`client`] address), the body is of the
//! right type and size, and then what it says
//! ([`ferropress_serve::forms::submit`]).
//!
//! Nothing a visitor typed, and no address, is ever logged.

mod answer;
mod client;
mod limiter;
mod origin;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Json;
use axum::body::{Body, HttpBody};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ferropress_auth::form_keys::{client_hash, mint_ticket};
use ferropress_core::block::FORM_BODY_MAX;
use ferropress_core::forms::{
    FORM_ENDPOINT_PREFIX, FROM_KEY, FormStatus, LinkKind, PostedError, PostedForm, VERSION_KEY,
    form_endpoint, safe_from_path,
};
use ferropress_core::{PAGE_TYPE, POST_TYPE, encode_path};
use ferropress_serve::FormResultStatus;
use ferropress_serve::forms::delivery::DeliveryWaker;
use ferropress_serve::forms::{self, FormError, FormRecord, Intake};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use crate::AppState;

pub(crate) use answer::no_store;
pub use client::TrustedProxy;

use answer::{Answers, Format};
use limiter::{Limits, RateLimiter};
use origin::SiteOrigins;

const CHECK_FIELDS: &str = "Please check the marked fields.";
const CHANGED: &str = "This form has changed since you opened it.";
const RELOAD: &str = "Reload the page to see it as it is now.";
const NOT_CONFIRMED: &str = "We couldn't confirm this submission. Please try again later.";

/// What form intake keeps between requests, and who it wakes.
#[derive(Clone, Default)]
pub struct FormIntake {
    limiter: Arc<RateLimiter>,
    trusted_proxies: Arc<[TrustedProxy]>,
    /// Wakes the delivery worker when a stored submission has an action due. Without one
    /// the worker finds it at its next poll.
    waker: Option<DeliveryWaker>,
    /// Whether the log already says that forwarded addresses are being ignored.
    warned: Arc<AtomicBool>,
}

impl FormIntake {
    /// Intake behind `trusted_proxies` (none: every request's own address counts), waking
    /// `waker`'s delivery worker.
    pub fn new(trusted_proxies: Vec<TrustedProxy>, waker: Option<DeliveryWaker>) -> Self {
        Self {
            trusted_proxies: trusted_proxies.into(),
            waker,
            ..Self::default()
        }
    }

    /// Say once, without the address, that a proxy's word is being ignored: otherwise every
    /// visitor behind it shares one allowance and nothing says why.
    fn note_ignored_proxy(&self, headers: &HeaderMap) {
        if self.trusted_proxies.is_empty()
            && headers.contains_key("x-forwarded-for")
            && !self.warned.swap(true, Ordering::Relaxed)
        {
            tracing::warn!(
                "a form post carried X-Forwarded-For, which is ignored because no \
                 --trusted-proxy is set: if the server is behind a proxy, all its visitors \
                 share one form rate limit"
            );
        }
    }
}

/// `POST /_fp/forms/{uuid}`.
pub(crate) async fn submit(State(state): State<AppState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let headers = &parts.headers;
    let path = parts.uri.path();
    let format = Format::of(headers);

    // 1. The form is there and takes posts, and the server can check them.
    let form = match find(&state, path, "").await {
        Ok(Some(form)) => form,
        Ok(None) => return answer::not_found(&state, path, format).await,
        Err(e) => return failed(&state, format, "reading the form", &e),
    };
    let peer = client::peer(&parts.extensions);
    let from_proxy = client::is_trusted(&state.forms.trusted_proxies, peer);
    let origins = {
        let settings = state.settings.current();
        SiteOrigins::of(headers, &settings.url, from_proxy)
    };
    let referrer = origins
        .referring_path(headers)
        .and_then(safe_from_path)
        // An earlier answer to this form: a page that can't be gone back to.
        .filter(|path| !path.starts_with(FORM_ENDPOINT_PREFIX));
    let answers = Answers {
        state: &state,
        path,
        format,
        title: &form.title,
        back: referrer.unwrap_or("/"),
    };
    if form.status == FormStatus::Closed {
        return closed(&answers, &form).await;
    }
    let Some(key) = state.admin.as_ref().map(|admin| &admin.signing_key) else {
        return answers
            .say(
                StatusCode::SERVICE_UNAVAILABLE,
                FormResultStatus::Refused,
                "This site can't take forms right now.",
            )
            .await;
    };

    // 2. A page of this site sent it.
    if !origins.sent(headers) {
        return answers
            .say(
                StatusCode::FORBIDDEN,
                FormResultStatus::Refused,
                "This form can only be sent from its own site.",
            )
            .await;
    }

    // 3. The client isn't over its limit.
    state.forms.note_ignored_proxy(headers);
    let ip = client::client_ip(peer, headers, &state.forms.trusted_proxies);
    let client = client_hash(key, ip);
    let limits = Limits::of(form.settings.antispam.rate);
    let taken = match state.forms.limiter.take(form.id, client, limits) {
        Ok(taken) => taken,
        Err(seconds) => return limited(&answers, seconds).await,
    };

    // 4. A form post, no larger than any form needs.
    let posted = match read(headers, body).await {
        Ok(posted) => posted,
        Err((code, message)) => return answers.say(code, FormResultStatus::Refused, message).await,
    };
    // The body may have been slow to arrive: what it is checked against, and whether it is
    // taken at all, is the form as it is now.
    let form = match find(&state, path, "").await {
        Ok(Some(form)) => form,
        Ok(None) => return answer::not_found(&state, path, format).await,
        Err(e) => return failed(&state, format, "reading the form", &e),
    };
    let from = posted.first(FROM_KEY).and_then(safe_from_path);
    let answers = Answers {
        title: &form.title,
        back: from.or(referrer).unwrap_or("/"),
        ..answers
    };
    if form.status == FormStatus::Closed {
        return closed(&answers, &form).await;
    }

    // 5 to 8. What it says, and storing it.
    let now = state.clock.now_millis();
    let outcome = forms::submit(state.store.as_ref(), key, &form, &posted, from, now).await;
    match outcome {
        Ok(Intake::Stored(stored)) => {
            if stored.actions_due
                && let Some(waker) = &state.forms.waker
            {
                waker.wake();
            }
            sent(&answers, &form)
        }
        Ok(Intake::Invalid(errors)) => {
            state.forms.limiter.give_back(taken);
            let changed = posted
                .first(VERSION_KEY)
                .is_some_and(|v| v != form.definition_version.to_string());
            let message = match (changed, format) {
                (false, _) => CHECK_FIELDS.to_owned(),
                // The page the script runs on may not have the field at all.
                (true, Format::Json) => format!("{CHANGED} {RELOAD}"),
                (true, Format::Page) => format!("{CHANGED} {CHECK_FIELDS}"),
            };
            invalid(&answers, &form, &posted, from, &message, errors).await
        }
        // Not given back, unlike a mistake in a field: guessing at a challenge is limited.
        Ok(Intake::ChallengeFailed) => {
            invalid(
                &answers,
                &form,
                &posted,
                from,
                NOT_CONFIRMED,
                Default::default(),
            )
            .await
        }
        Err(e) => failed(&state, format, "storing a form submission", &e),
    }
}

/// `GET /_fp/forms/{uuid}/sent`: what a browser is redirected to after a stored post, so
/// reloading the page sends nothing again. It says nothing about any submission.
pub(crate) async fn sent_page(State(state): State<AppState>, req: Request) -> Response {
    let path = req.uri().path();
    let form = match find(&state, path, SENT_SUFFIX).await {
        Ok(Some(form)) => form,
        Ok(None) => return answer::not_found(&state, path, Format::Page).await,
        Err(e) => return failed(&state, Format::Page, "reading the form", &e),
    };
    let query = PostedForm::parse(req.uri().query().unwrap_or("").as_bytes()).unwrap_or_default();
    let answers = Answers {
        state: &state,
        path,
        format: Format::Page,
        title: &form.title,
        back: query
            .first(SENT_FROM)
            .and_then(safe_from_path)
            .unwrap_or("/"),
    };
    answers
        .say(
            StatusCode::OK,
            FormResultStatus::Sent,
            &form.settings.success_message,
        )
        .await
}

/// `GET /_fp/forms/{uuid}/ticket`: `{"ticket": "…"}`, issued now. Nothing is stored and no
/// cookie is set.
pub(crate) async fn ticket(State(state): State<AppState>, req: Request) -> Response {
    let path = req.uri().path();
    let form = match find(&state, path, TICKET_SUFFIX).await {
        Ok(Some(form)) => form,
        Ok(None) => return answer::not_found(&state, path, Format::Json).await,
        Err(e) => return failed(&state, Format::Json, "reading the form", &e),
    };
    let Some(admin) = &state.admin else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE.into_response());
    };
    let ticket = mint_ticket(&admin.signing_key, &form.uuid, state.clock.now_millis());
    no_store(Json(serde_json::json!({ "ticket": ticket })).into_response())
}

/// What follows the form's uuid in [`sent_page`]'s path.
pub(crate) const SENT_SUFFIX: &str = "/sent";
/// What follows the form's uuid in [`ticket`]'s path.
pub(crate) const TICKET_SUFFIX: &str = "/ticket";
/// The query key [`sent_page`] reads the posted `fp_from` back from.
const SENT_FROM: &str = "from";

/// The form named by `path` (its uuid between the endpoint prefix and `suffix`), unless it
/// is in the trash.
async fn find(state: &AppState, path: &str, suffix: &str) -> Result<Option<FormRecord>, FormError> {
    let uuid = path
        .strip_prefix(FORM_ENDPOINT_PREFIX)
        .and_then(|rest| rest.strip_suffix(suffix))
        // Only a uuid as core writes them is looked up.
        .filter(|uuid| uuid::Uuid::parse_str(uuid).is_ok_and(|u| u.to_string() == *uuid));
    let Some(uuid) = uuid else {
        return Ok(None);
    };
    match forms::get_form(state.store.as_ref(), uuid).await {
        Ok(form) if form.trashed_at.is_none() => Ok(Some(form)),
        Ok(_) | Err(FormError::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The body as a form post, or the status and message it is refused with.
async fn read(headers: &HeaderMap, body: Body) -> Result<PostedForm, (StatusCode, &'static str)> {
    const TOO_LARGE: (StatusCode, &str) = (
        StatusCode::PAYLOAD_TOO_LARGE,
        "That was too much to send. Please shorten it and try again.",
    );
    const UNREADABLE: (StatusCode, &str) = (
        StatusCode::BAD_REQUEST,
        "The form couldn't be read. Please try again.",
    );
    let urlencoded = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| {
            v.trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        });
    if !urlencoded {
        return Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "This form can't be sent that way.",
        ));
    }
    // A length the request declares is refused before any of it is read.
    if body.size_hint().lower() > FORM_BODY_MAX as u64 {
        return Err(TOO_LARGE);
    }
    let body = match Limited::new(body, FORM_BODY_MAX).collect().await {
        Ok(body) => body.to_bytes(),
        Err(e) if e.is::<LengthLimitError>() => return Err(TOO_LARGE),
        Err(_) => return Err(UNREADABLE),
    };
    PostedForm::parse(&body).map_err(|e| match e {
        PostedError::TooManyKeys => TOO_LARGE,
        PostedError::NotUtf8 => UNREADABLE,
    })
}

async fn limited(answers: &Answers<'_>, seconds: u64) -> Response {
    let mut response = answers
        .say(
            StatusCode::TOO_MANY_REQUESTS,
            FormResultStatus::Limited,
            "You've sent this form several times. Please try again shortly.",
        )
        .await;
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    response
}

async fn closed(answers: &Answers<'_>, form: &FormRecord) -> Response {
    answers
        .say(
            StatusCode::CONFLICT,
            FormResultStatus::Closed,
            &form.settings.closed_message,
        )
        .await
}

/// Stored: on to the page the form names, or to the message.
fn sent(answers: &Answers<'_>, form: &FormRecord) -> Response {
    let redirect = redirect_to(answers.state, form);
    if answers.format == Format::Json {
        return answers.sent_json(&form.settings.success_message, redirect.as_deref());
    }
    let location = redirect.unwrap_or_else(|| {
        format!(
            "{}{SENT_SUFFIX}?{SENT_FROM}={}",
            form_endpoint(&form.uuid),
            utf8_percent_encode(answers.back, QUERY_VALUE)
        )
    });
    no_store((StatusCode::SEE_OTHER, [(header::LOCATION, location)]).into_response())
}

/// What a path is escaped with to be a query value.
const QUERY_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~')
    .remove(b'/');

/// The path of the post or page the form sends visitors to, while it is published. One that
/// no longer is can't be shown, so the visitor gets the message instead.
fn redirect_to(state: &AppState, form: &FormRecord) -> Option<String> {
    let link = form.settings.redirect_to?;
    let type_name = match link.kind {
        LinkKind::Post => POST_TYPE,
        LinkKind::Page => PAGE_TYPE,
    };
    let front_page = state.settings.current().front_page_id;
    state
        .content_index
        .current()
        .canonical_href(type_name, link.id, front_page)
        .map(|href| encode_path(&href))
}

async fn invalid(
    answers: &Answers<'_>,
    form: &FormRecord,
    posted: &PostedForm,
    from: Option<&str>,
    message: &str,
    errors: std::collections::BTreeMap<String, String>,
) -> Response {
    if answers.format == Format::Json {
        return answers.invalid_json(message, &errors);
    }
    let state = answers.state;
    let settings = state.settings.current();
    let html = forms::filled_form(
        &state.store,
        state.custom.as_ref(),
        &settings,
        form,
        posted,
        errors,
        from,
    )
    .await;
    answers.invalid_page(message, html).await
}

/// The store failed while `doing` something: logged here, and a plain 500 for the visitor.
fn failed(state: &AppState, format: Format, doing: &str, error: &FormError) -> Response {
    tracing::error!(%error, "{doing} failed");
    answer::server_error(state, format)
}
