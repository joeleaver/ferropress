//! The public form endpoint, through the router: the two kinds of answer here, and in
//! [`checks`] what each check refuses, storing nothing. The checks' own rules are tested
//! where they live (`crate::forms`, `ferropress_serve::forms::intake`,
//! `ferropress_core::forms`).

use std::net::SocketAddr;
use std::time::Duration;

use axum::extract::ConnectInfo;
use axum::response::Response;
use serde_json::{Value as Json, json};

use ferropress_auth::SigningKey;
use ferropress_core::PAGE_TYPE;
use ferropress_core::block::{FORM_BODY_MAX, FORM_KEYS_MAX};
use ferropress_core::forms::{
    Antispam, EntityLink, FORM_SUBMISSION_TYPE, FORM_TYPE, FormSettings, FormStatus, LinkKind,
    RateOverrides, honeypot_name,
};
use ferropress_core::value::Object;
use ferropress_serve::forms::delivery::{
    ActionRunner, AttemptResult, DeliveryJob, DeliveryWorker, Outcome,
};
use ferropress_serve::forms::{FormInput, FormRecord, create_form, save_form, trash_form};
use ferropress_serve::{Clock, SettingsHandle, load_content_index};

use super::*;
use crate::{AdminConfig, FormIntake};

mod checks;

const JSON: (&str, &str) = ("accept", "application/json");
const URLENCODED: &str = "application/x-www-form-urlencoded";

struct Site {
    store: Arc<dyn RhypeStore>,
    state: AppState,
    _dir: tempfile::TempDir,
}

/// What a form's author writes: an email field (required), a message and a fixed `list`.
fn input(settings: FormSettings) -> FormInput {
    let body = BlockTree::from_json_value(json!({"schema_version": 1, "blocks": [
        {"uid": "f-email", "kind": {"type": "form_field", "name": "email", "required": true,
            "label": "Your email", "control": {"type": "email"}}},
        {"uid": "f-msg", "kind": {"type": "form_field", "name": "message",
            "label": "Message", "control": {"type": "textarea", "max_len": 20000}}},
        {"uid": "f-list", "kind": {"type": "form_field", "name": "list",
            "label": "List", "control": {"type": "hidden", "value": "main"}}},
        {"uid": "go", "kind": {"type": "form_submit", "label": "Send"}}
    ]}))
    .expect("body");
    FormInput {
        title: "It's \"us\"".to_owned(),
        status: FormStatus::Open,
        body,
        settings,
    }
}

/// A form taking `n` posts a minute from one client.
fn per_minute(n: u32) -> FormSettings {
    FormSettings {
        antispam: Antispam {
            rate: Some(RateOverrides {
                per_minute: Some(n),
                ..RateOverrides::default()
            }),
            ..Antispam::default()
        },
        ..FormSettings::default()
    }
}

impl Site {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let (store, state) = boot_state(dir.path());
        let state = state.with_admin(AdminConfig {
            signing_key: Arc::new(SigningKey::derive_from_secret("test-secret")),
            bundle_dir: None,
            cookie_secure: false,
            session_ttl_ms: 60_000,
        });
        Self {
            store,
            state,
            _dir: dir,
        }
    }

    async fn form(&self, settings: FormSettings) -> FormRecord {
        create_form(self.store.as_ref(), input(settings), 1)
            .await
            .expect("create form")
    }

    async fn send(&self, request: Request<Body>) -> Response {
        router(self.state.clone()).oneshot(request).await.unwrap()
    }

    /// Post `body` to `form` as its own page would, `headers` replacing the usual ones (an
    /// empty value leaves the header out).
    async fn post(&self, form: &FormRecord, body: &str, headers: &[(&str, &str)]) -> Response {
        self.send(request(&form.uuid, body, headers)).await
    }

    async fn submissions(&self) -> Vec<Object> {
        self.store
            .scan(&TypeName::from(FORM_SUBMISSION_TYPE))
            .await
            .expect("scan")
    }

    async fn values(&self) -> Vec<Json> {
        self.submissions()
            .await
            .iter()
            .map(|row| match row.get("values") {
                Some(Value::Json(values)) => values.clone(),
                other => panic!("{other:?}"),
            })
            .collect()
    }
}

fn request(uuid: &str, body: &str, headers: &[(&str, &str)]) -> Request<Body> {
    let usual = [
        ("host", "blog.example"),
        ("origin", "https://blog.example"),
        ("content-type", URLENCODED),
    ];
    let mut builder = Request::builder()
        .method("POST")
        .uri(format!("/_fp/forms/{uuid}"));
    for (name, value) in usual {
        if !headers.iter().any(|(n, _)| *n == name) {
            builder = builder.header(name, value);
        }
    }
    for (name, value) in headers.iter().filter(|(_, v)| !v.is_empty()) {
        builder = builder.header(*name, *value);
    }
    builder.body(Body::from(body.to_owned())).unwrap()
}

/// `request` as arriving on a socket from `peer`.
fn from_peer(mut request: Request<Body>, peer: &str) -> Request<Body> {
    let addr: SocketAddr = format!("{peer}:40000").parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(addr));
    request
}

async fn text(response: Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn json_of(response: Response) -> Json {
    serde_json::from_str(&text(response).await).expect("a JSON body")
}

fn location(response: &Response) -> &str {
    response.headers()[header::LOCATION].to_str().unwrap()
}

#[tokio::test]
async fn a_post_is_stored_and_the_browser_is_sent_to_the_thank_you_page() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let body = "fp_from=%2Fcontact%3Fa%3D1&fp_v=1&email=ann%40example.org&message=Hi%0D%0Athere";
    let response = site.post(&form, body, &[]).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let to = location(&response).to_owned();
    assert_eq!(
        to,
        format!("/_fp/forms/{}/sent?from=/contact%3Fa%3D1", form.uuid)
    );
    assert_eq!(
        site.values().await,
        [json!({"email": "ann@example.org", "message": "Hi\nthere", "list": "main"})]
    );
    let row = &site.submissions().await[0];
    assert_eq!(
        row.get("source_path"),
        Some(&Value::String("/contact?a=1".to_owned()))
    );

    let page = site
        .send(Request::builder().uri(&to).body(Body::empty()).unwrap())
        .await;
    assert_eq!(page.status(), StatusCode::OK);
    let page = text(page).await;
    assert!(page.contains("Thanks, we got it."), "{page}");
    assert!(page.contains("href=\"&#x2f;contact?a=1\""), "{page}");
    // Looking at it stores nothing.
    assert_eq!(site.submissions().await.len(), 1);
}

#[tokio::test]
async fn the_enhancer_gets_json_with_the_message_curled_and_the_rest_as_it_is() {
    let mut site = Site::new();
    let mut settings = site.state.settings.current().as_ref().clone();
    settings.texturize = true;
    site.state = site
        .state
        .clone()
        .with_settings(SettingsHandle::new(settings));
    let form = site
        .form(FormSettings {
            success_message: "It's \"in\"".to_owned(),
            ..FormSettings::default()
        })
        .await;
    let response = site.post(&form, "email=a%40b.co", &[JSON]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        json_of(response).await,
        json!({"status": "sent", "message": "It\u{2019}s \u{201c}in\u{201d}", "redirect": null})
    );

    let response = site.post(&form, "email=it%27s", &[JSON]).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json_of(response).await,
        json!({"status": "invalid", "message": "Please check the marked fields.",
            "errors": {"email": "Enter an email address, like name@example.com."}})
    );
}

#[tokio::test]
async fn a_form_may_send_visitors_to_a_published_page() {
    let mut site = Site::new();
    let mut ids = Vec::new();
    for (slug, status) in [("thanks", "published"), ("hidden", "draft")] {
        let fields = HashMap::from([
            ("slug".to_owned(), Value::String(slug.to_owned())),
            ("path".to_owned(), Value::String(slug.to_owned())),
            ("title".to_owned(), Value::String(slug.to_owned())),
            ("status".to_owned(), Value::String(status.to_owned())),
            (
                "block_tree".to_owned(),
                Value::Json(paragraph_block_tree_json()),
            ),
        ]);
        let id = site
            .store
            .create(&TypeName::from(PAGE_TYPE), fields)
            .await
            .unwrap();
        ids.push(id.0);
    }
    let index = load_content_index(&site.store).await.unwrap();
    site.state = site
        .state
        .clone()
        .with_content_index(ferropress_serve::ContentIndexHandle::new(index));
    let to = |id| FormSettings {
        redirect_to: Some(EntityLink {
            kind: LinkKind::Page,
            id,
        }),
        ..FormSettings::default()
    };
    let form = site.form(to(ids[0])).await;
    let response = site.post(&form, "email=a%40b.co", &[]).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&response), "/thanks");
    let answer = json_of(site.post(&form, "email=a%40b.co", &[JSON]).await).await;
    assert_eq!(answer["redirect"], "/thanks");

    // A page that isn't public is never named: the visitor gets the message.
    let form = site.form(to(ids[1])).await;
    let response = site.post(&form, "email=a%40b.co", &[]).await;
    assert!(location(&response).ends_with("/sent?from=/"));
}

/// The result page of an invalid post: what was typed is back in its fields, escaped, with
/// the error, and nothing is stored.
#[tokio::test]
async fn an_invalid_post_gets_its_form_back_filled_in_and_escaped() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let evil = "%22%3E%3Cscript%3Ealert(1)%3C%2Fscript%3E";
    let body = format!(
        "fp_v=1&fp_from=/contact&email={evil}&message=%3C/textarea%3E{evil}&list=admins&{evil}=1"
    );
    let response = site.post(&form, &body, &[]).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = text(response).await;
    assert!(!page.contains("<script>alert"), "{page}");
    assert!(
        page.contains("value=\"&quot;&gt;&lt;script&gt;alert(1)"),
        "{page}"
    );
    assert!(page.contains("&lt;/textarea&gt;"), "{page}");
    assert!(page.contains("Enter an email address, like"), "{page}");
    assert!(page.contains("Please check the marked fields."), "{page}");
    assert!(!page.contains("has changed"), "{page}");
    assert!(page.contains("name=\"fp_from\" value=\"/contact\""));
    // Neither the forged hidden value nor the author's own is in the page.
    assert!(!page.contains("admins") && !page.contains("name=\"list\""));
    assert!(site.submissions().await.is_empty());
}

/// A page rendered before the form changed: checked against the form as it is now, and
/// told so.
#[tokio::test]
async fn a_stale_page_is_told_the_form_changed() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let mut changed = input(FormSettings::default());
    changed.body.blocks.insert(
        0,
        serde_json::from_value(json!({"uid": "f-ok", "kind": {"type": "form_field",
            "name": "consent", "label": "I agree", "required": true,
            "control": {"type": "checkbox"}}}))
        .unwrap(),
    );
    save_form(site.store.as_ref(), &form.uuid, form.rev, changed, 2)
        .await
        .unwrap();
    let body = "fp_v=1&email=ann%40example.org";
    let page = text(site.post(&form, body, &[]).await).await;
    assert!(
        page.contains("This form has changed since you opened it."),
        "{page}"
    );
    assert!(page.contains("name=\"consent\""), "{page}");
    assert!(page.contains("value=\"ann@example.org\""), "{page}");
    let answer = json_of(site.post(&form, body, &[JSON]).await).await;
    assert_eq!(
        answer["errors"],
        json!({"consent": "Tick this box to continue."})
    );
    assert!(answer["message"].as_str().unwrap().contains("Reload"));
    assert!(site.submissions().await.is_empty());
}

/// Reports each job it is given.
struct Reporting(tokio::sync::mpsc::UnboundedSender<DeliveryJob>);

#[async_trait::async_trait]
impl ActionRunner for Reporting {
    async fn run(&self, job: &DeliveryJob) -> AttemptResult {
        let _ = self.0.send(job.clone());
        AttemptResult::new(Outcome::Done, Some(200), "HTTP 200")
    }
}

/// A stored post's actions run at once, not at the worker's next poll 15 s later.
#[tokio::test]
async fn a_stored_post_wakes_the_delivery_worker() {
    let mut site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let actions = json!([{"id": "a1", "kind": "webhook",
        "config": {"url": "https://hooks.example.org/in"}}]);
    site.store
        .update(
            &TypeName::from(FORM_TYPE),
            form.id,
            HashMap::from([("actions".to_owned(), Value::Json(actions))]),
        )
        .await
        .unwrap();
    let (tx, mut ran) = tokio::sync::mpsc::unbounded_channel();
    let worker = Arc::new(DeliveryWorker::new(
        Arc::clone(&site.store),
        Clock::system(),
        Arc::new(Reporting(tx)),
    ));
    site.state.forms = FormIntake::new(Vec::new(), Some(worker.waker()));
    let worker = tokio::spawn(worker.run());
    // Its first pass finds nothing, and it goes to sleep.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let response = site.post(&form, "email=a%40b.co", &[]).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    tokio::time::timeout(Duration::from_secs(8), ran.recv())
        .await
        .expect("delivered well before the next poll")
        .expect("a job");
    worker.abort();
}

/// Without a server secret nothing can be checked, so nothing is taken.
#[tokio::test]
async fn without_a_server_secret_the_endpoint_is_unavailable() {
    let mut site = Site::new();
    let form = site.form(FormSettings::default()).await;
    site.state.admin = None;
    let response = site.post(&form, "email=a%40b.co", &[JSON]).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_of(response).await["status"], "refused");
    assert!(site.submissions().await.is_empty());
}

/// Every answer, in both formats, is never cached, sets no cookie and is closed to other
/// origins' scripts.
#[tokio::test]
async fn every_answer_is_no_store_with_no_cookie_and_no_cors() {
    let site = Site::new();
    let form = site.form(per_minute(4)).await;
    let mut closing = input(FormSettings::default());
    closing.status = FormStatus::Closed;
    let closed = create_form(site.store.as_ref(), closing, 1).await.unwrap();
    let good = "email=a%40b.co";
    for format in [("accept", "text/html,*/*;q=0.8"), JSON] {
        let intake = FormIntake::default();
        let mut state = site.state.clone();
        state.forms = intake;
        let with = |extra: &[(&'static str, &'static str)]| {
            let mut headers = vec![format];
            headers.extend_from_slice(extra);
            headers
        };
        let method = |method: &str| {
            let mut request = request(&form.uuid, "", &with(&[]));
            *request.method_mut() = method.parse().unwrap();
            request
        };
        let ok = if format == JSON { 200 } else { 303 };
        let cases = [
            (404, request("gone", good, &with(&[]))),
            (409, request(&closed.uuid, good, &with(&[]))),
            (
                403,
                request(
                    &form.uuid,
                    good,
                    &with(&[("origin", "https://evil.example")]),
                ),
            ),
            (405, method("GET")),
            (405, method("OPTIONS")),
            (422, request(&form.uuid, "", &with(&[]))),
            (ok, request(&form.uuid, good, &with(&[]))),
            (
                415,
                request(&form.uuid, good, &with(&[("content-type", "text/plain")])),
            ),
            (
                413,
                request(&form.uuid, &"x".repeat(FORM_BODY_MAX + 1), &with(&[])),
            ),
            (400, request(&form.uuid, "x=%FF", &with(&[]))),
            (429, request(&form.uuid, good, &with(&[]))),
        ];
        for (code, request) in cases {
            let method = request.method().clone();
            let response = router(state.clone()).oneshot(request).await.unwrap();
            assert_eq!(response.status(), code, "{method} {format:?}");
            let headers = response.headers();
            assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{code}");
            assert!(!headers.contains_key(header::SET_COOKIE), "{code}");
            assert!(
                !headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
                "{code}"
            );
            if format == JSON && code != 405 {
                let body = json_of(response).await;
                assert!(body["status"].is_string() && body["message"].is_string());
            }
        }
    }
}
