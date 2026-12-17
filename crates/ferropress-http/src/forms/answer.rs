//! What a form post is answered with (`docs/design/forms.md`, 2.6): a page of the site for a
//! browser, or JSON for the enhancer, which asks for it with `Accept: application/json`.
//! Every answer is `Cache-Control: no-store`.

use std::collections::BTreeMap;

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ferropress_render::{Html, Typography};
use ferropress_serve::{FormResult, FormResultStatus};
use serde::Serialize;

use crate::{AppState, error_pages};

/// Which of the two a client gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Page,
    Json,
}

impl Format {
    pub(super) fn of(headers: &HeaderMap) -> Self {
        let json = headers
            .get_all(header::ACCEPT)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .filter_map(|range| range.split(';').next())
            .any(|range| range.trim().eq_ignore_ascii_case("application/json"));
        if json { Format::Json } else { Format::Page }
    }
}

/// The JSON body. `redirect` is always there on `sent` (null when the message is to be
/// shown), `errors` on `invalid`.
#[derive(Serialize)]
struct Body<'a> {
    status: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    redirect: Option<Option<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    errors: Option<&'a BTreeMap<String, String>>,
}

/// Answers for one request to a form's endpoint.
pub(super) struct Answers<'a> {
    pub(super) state: &'a AppState,
    /// The request's path.
    pub(super) path: &'a str,
    pub(super) format: Format,
    /// The form's title.
    pub(super) title: &'a str,
    /// Where the page's "back" goes.
    pub(super) back: &'a str,
}

impl Answers<'_> {
    /// `message` with `status`, under `code`.
    pub(super) async fn say(
        &self,
        code: StatusCode,
        status: FormResultStatus,
        message: &str,
    ) -> Response {
        match self.format {
            Format::Json => self.json(code, status, message, None, None),
            Format::Page => self.page(code, status, message, Html(String::new())).await,
        }
    }

    /// The post was stored: the enhancer is told where to go or what to show.
    pub(super) fn sent_json(&self, message: &str, redirect: Option<&str>) -> Response {
        self.json(
            StatusCode::OK,
            FormResultStatus::Sent,
            message,
            Some(redirect),
            None,
        )
    }

    /// Some fields were wrong, for the enhancer.
    pub(super) fn invalid_json(
        &self,
        message: &str,
        errors: &BTreeMap<String, String>,
    ) -> Response {
        self.json(
            StatusCode::UNPROCESSABLE_ENTITY,
            FormResultStatus::Invalid,
            message,
            None,
            Some(errors),
        )
    }

    /// Some fields were wrong: the page showing `form` again.
    pub(super) async fn invalid_page(&self, message: &str, form: Html) -> Response {
        self.page(
            StatusCode::UNPROCESSABLE_ENTITY,
            FormResultStatus::Invalid,
            message,
            form,
        )
        .await
    }

    /// The message is the owner's or core's text, so it is shown with the site's quotes and
    /// dashes, as the page shows it. Field names and errors are for the script to match and
    /// place, and go as they are.
    fn json(
        &self,
        code: StatusCode,
        status: FormResultStatus,
        message: &str,
        redirect: Option<Option<&str>>,
        errors: Option<&BTreeMap<String, String>>,
    ) -> Response {
        let texturize = self.state.settings.current().texturize;
        let body = Body {
            status: status.as_str(),
            message: Typography::texturized_if(texturize).text(message),
            redirect,
            errors,
        };
        no_store((code, Json(body)).into_response())
    }

    async fn page(
        &self,
        code: StatusCode,
        status: FormResultStatus,
        message: &str,
        form_html: Html,
    ) -> Response {
        let result = FormResult {
            status,
            message: message.to_owned(),
            form_html,
            back_url: self.back.to_owned(),
            form_title: self.title.to_owned(),
        };
        let chrome = self.state.chrome();
        let html = self
            .state
            .theme
            .serving()
            .render_form_result(&chrome.chrome(), self.path, &result)
            .await;
        no_store((code, axum::response::Html(html)).into_response())
    }
}

/// The answer where no form is: the site's not-found page, or JSON saying so.
pub(super) async fn not_found(state: &AppState, path: &str, format: Format) -> Response {
    no_store(match format {
        Format::Json => refused_json(StatusCode::NOT_FOUND, "This form doesn't exist."),
        Format::Page => error_pages::page_not_found(state, path).await,
    })
}

/// The answer when the store fails (the caller logged why).
pub(super) fn server_error(state: &AppState, format: Format) -> Response {
    no_store(match format {
        Format::Json => refused_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Something went wrong. Please try again in a moment.",
        ),
        Format::Page => error_pages::page_server_error(state),
    })
}

fn refused_json(code: StatusCode, message: &str) -> Response {
    let body = Body {
        status: FormResultStatus::Refused.as_str(),
        message: message.to_owned(),
        redirect: None,
        errors: None,
    };
    (code, Json(body)).into_response()
}

/// `response`, never to be kept by a browser or a cache in between.
pub(crate) fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
