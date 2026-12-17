//! The webhook: its SSRF guard, its signature, and real deliveries to a local receiver
//! (plain HTTP and TLS) through the delivery worker.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use ferropress_auth::{Sealer, SigningKey};
use ferropress_core::forms::{DeliveryState, Retention, Verdict};
use ferropress_core::store::RhypeStore;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use serde_json::json;
use tokio::net::TcpListener;

use super::guard::{refused, resolve};
use super::*;
use crate::forms::FormRecord;
use crate::forms::delivery::manage::deliveries_of;
use crate::forms::delivery::{DeliveryWorker, LogEntry};
use crate::forms::test_support::{form, store, submit};
use crate::{Clock, ManualTime};

const SERVER_SECRET: &str = "the server secret";

fn sealer() -> Sealer {
    Sealer::new(&SigningKey::derive_from_secret(SERVER_SECRET))
}

fn local_policy() -> WebhookPolicy {
    WebhookPolicy {
        allow_private: true,
        http_hosts: vec!["127.0.0.1".to_owned()],
    }
}

// ---------------------------------------------------------------- the guard

#[test]
fn addresses_are_classified() {
    let never = [
        "169.254.169.254",
        "169.254.1.1",
        "100.100.100.200",
        "168.63.129.16",
        "192.88.99.1",
        "64:ff9b:1::a00:1",
        "64:ff9b:1:5db8:d70e::",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
        "192.0.2.1",
        "::",
        "fe80::1",
        "ff02::1",
        "fd00:ec2::254",
        "::ffff:169.254.169.254",
        "64:ff9b::a9fe:a9fe",
        "2002:a9fe:a9fe::1",
        "2001:db8::1",
        "2001::1",
    ];
    let private = [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "100.64.0.1",
        "::1",
        "fd12:3456::1",
        "fc00::1",
        "::ffff:10.0.0.1",
        "::ffff:127.0.0.1",
        "64:ff9b::a00:1",
        "2002:c0a8:101::1",
    ];
    let public = [
        "93.184.215.14",
        "8.8.8.8",
        "172.32.0.1",
        "100.128.0.1",
        "2606:4700::1111",
        "::ffff:8.8.8.8",
    ];
    for ip in never {
        let ip: IpAddr = ip.parse().unwrap();
        assert!(refused(ip, false).is_some(), "{ip} refused by default");
        assert!(
            refused(ip, true).is_some(),
            "{ip} refused even with private allowed"
        );
    }
    for ip in private {
        let ip: IpAddr = ip.parse().unwrap();
        assert!(refused(ip, false).is_some(), "{ip} refused by default");
        assert!(
            refused(ip, true).is_none(),
            "{ip} allowed with private allowed"
        );
    }
    for ip in public {
        let ip: IpAddr = ip.parse().unwrap();
        assert!(refused(ip, false).is_none(), "{ip} is public");
    }
}

#[test]
fn urls_must_be_https_unless_the_operator_allows_the_host() {
    let policy = WebhookPolicy {
        allow_private: false,
        http_hosts: vec!["intranet.example".to_owned()],
    };
    assert!(check_url(&policy, "https://hooks.example.org/in?x=1").is_ok());
    assert!(check_url(&policy, "http://INTRANET.example/in").is_ok());
    for bad in [
        "http://hooks.example.org/in",
        "ftp://hooks.example.org/",
        "https://user:pw@hooks.example.org/",
        "https://user@hooks.example.org/",
        "not a url",
        "file:///etc/passwd",
    ] {
        assert!(
            matches!(check_url(&policy, bad), Err(GuardError::Url(_))),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn private_targets_are_refused_by_default_whatever_their_spelling() {
    let policy = WebhookPolicy::default();
    for url in [
        "https://127.0.0.1/in",
        "https://[::1]/in",
        "https://[::ffff:127.0.0.1]/in",
        "https://169.254.169.254/latest/meta-data",
        "https://0x7f.1/in",
        "https://2130706433/in",
        "https://localhost/in",
    ] {
        assert!(
            matches!(resolve(&policy, url).await, Err(GuardError::Blocked { .. })),
            "{url}"
        );
    }
    // Allowed private targets still never include the metadata address.
    assert!(matches!(
        resolve(&local_policy(), "https://169.254.169.254/").await,
        Err(GuardError::Blocked { .. })
    ));
    let target = resolve(&local_policy(), "http://127.0.0.1:9/in")
        .await
        .unwrap();
    assert_eq!(
        target.addrs,
        vec!["127.0.0.1:9".parse::<SocketAddr>().unwrap()]
    );
}

// ---------------------------------------------------------------- signing

#[test]
fn the_signature_is_hmac_sha256_over_t_dot_body() {
    // Computed independently (Python's hmac).
    assert_eq!(
        signature("secret", 1_700_000_000, br#"{"a":1}"#),
        "t=1700000000,v1=49f24e537407743fa4a0242bb63b94b9a47ee99cbbe071ccd8a22550ae411686"
    );
}

#[test]
fn new_secrets_are_64_hex_characters_and_seal_for_their_action() {
    let a = new_secret();
    assert_eq!(a.len(), 64);
    assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(a, new_secret());
    let sealed = seal_secret(&sealer(), "form-1", "a1", &a);
    assert!(!sealed.contains(&a));
    let open = |slot: &str| {
        sealer().open(
            slot,
            &ferropress_auth::SealedSecret::from_stored(sealed.clone()),
        )
    };
    assert_eq!(open("webhook:form-1:a1").unwrap(), a.as_bytes());
    assert!(open("webhook:form-1:a2").is_err());
}

// ---------------------------------------------------------------- a real receiver

/// What the receiver saw.
#[derive(Debug, Clone)]
struct Seen {
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    path: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

type Answer = (u16, Vec<(&'static str, &'static str)>, &'static str);

/// A receiver on 127.0.0.1 answering each request with the next of `answers` (then
/// 200), over TLS when `tls` is given.
async fn receiver(
    answers: Vec<Answer>,
    tls: Option<Arc<rustls::ServerConfig>>,
) -> (SocketAddr, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let answers = Arc::new(Mutex::new(std::collections::VecDeque::from(answers)));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let (log, answers, tls) = (Arc::clone(&log), Arc::clone(&answers), tls.clone());
            tokio::spawn(async move {
                let service =
                    hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                        let (log, answers) = (Arc::clone(&log), Arc::clone(&answers));
                        async move {
                            let path = req.uri().to_string();
                            let headers = req
                                .headers()
                                .iter()
                                .map(|(n, v)| (n.to_string(), v.to_str().unwrap_or("").to_owned()))
                                .collect();
                            let body = req.into_body().collect().await.unwrap().to_bytes().to_vec();
                            log.lock().unwrap().push(Seen {
                                headers,
                                body,
                                path,
                            });
                            let (status, headers, text) = answers
                                .lock()
                                .unwrap()
                                .pop_front()
                                .unwrap_or((200, vec![], "ok"));
                            let mut response = Response::builder().status(status);
                            for (n, v) in headers {
                                response = response.header(n, v);
                            }
                            Ok::<_, Infallible>(
                                response.body(Full::new(Bytes::from(text))).unwrap(),
                            )
                        }
                    });
                let http = hyper::server::conn::http1::Builder::new();
                match tls {
                    Some(tls) => {
                        if let Ok(stream) = tokio_rustls::TlsAcceptor::from(tls).accept(tcp).await {
                            let _ = http.serve_connection(TokioIo::new(stream), service).await;
                        }
                    }
                    None => {
                        let _ = http.serve_connection(TokioIo::new(tcp), service).await;
                    }
                }
            });
        }
    });
    (addr, seen)
}

/// A form whose one webhook action points at `url`, with its secret sealed; answers the
/// form and the plain secret.
async fn webhook_form(store: &dyn RhypeStore, url: &str) -> (FormRecord, String) {
    let placeholder = form(store, Retention::Days(30), json!([])).await;
    let secret = new_secret();
    let sealed = seal_secret(&sealer(), &placeholder.uuid, "a1", &secret);
    store
        .update(
            &ferropress_core::value::TypeName::from(ferropress_core::forms::FORM_TYPE),
            placeholder.id,
            [(
                "actions".to_owned(),
                ferropress_core::value::Value::Json(json!([
                    {"id": "a1", "kind": "webhook", "config": {"url": url}, "secret": sealed}
                ])),
            )]
            .into_iter()
            .collect(),
        )
        .await
        .unwrap();
    let form = crate::forms::get_form(store, &placeholder.uuid)
        .await
        .unwrap();
    (form, secret)
}

fn worker(store: &Arc<dyn RhypeStore>, runner: WebhookRunner, time: &ManualTime) -> DeliveryWorker {
    DeliveryWorker::new(Arc::clone(store), Clock::manual(time), Arc::new(runner))
}

async fn last_log(store: &dyn RhypeStore, sub: &str) -> (DeliveryState, LogEntry) {
    let d = deliveries_of(store, sub).await.unwrap().remove(0);
    (d.state, d.log.last().cloned().unwrap())
}

#[tokio::test]
async fn a_delivery_row_reaches_a_local_receiver_signed() {
    let (addr, seen) = receiver(vec![], None).await;
    let store = store();
    let (form, secret) = webhook_form(
        store.as_ref(),
        &format!("http://127.0.0.1:{}/hook?src=fp", addr.port()),
    )
    .await;
    // One reading for both: a delivery is due from its submission's time on.
    let now = ferropress_core::value::now_millis();
    let time = ManualTime::at(now);
    let sub = submit(
        store.as_ref(),
        &form,
        Verdict::Ok,
        json!({"email": "reader@example.org"}),
        now,
    )
    .await;
    let w = worker(&store, WebhookRunner::new(sealer(), local_policy()), &time);
    let report = w.run_due().await.unwrap();
    assert_eq!(
        report.done,
        1,
        "{report:?} {:?}",
        last_log(store.as_ref(), &sub).await
    );

    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let req = &seen[0];
    assert_eq!(req.path, "/hook?src=fp");
    assert_eq!(req.header("content-type"), Some("application/json"));
    assert_eq!(
        req.header("host"),
        Some(format!("127.0.0.1:{}", addr.port()).as_str())
    );
    assert_eq!(
        req.header("ferropress-delivery"),
        Some(format!("{sub}:a1").as_str())
    );
    // The receiver's check: recompute the MAC over "<t>.<body>" with the secret it was shown.
    let sig = req.header("ferropress-signature").unwrap();
    let t: i64 = sig
        .strip_prefix("t=")
        .and_then(|rest| rest.split(',').next())
        .unwrap()
        .parse()
        .unwrap();
    let now = (ferropress_core::value::now_millis() / 1_000) as i64;
    assert!((now - t).abs() < 60, "t is now");
    assert_eq!(sig, signature(&secret, t, &req.body));
    assert_ne!(sig, signature("another secret", t, &req.body));
    let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
    assert_eq!(body["type"], "form.submission");
    assert_eq!(body["delivery"], format!("{sub}:a1"));
    assert_eq!(body["submission"]["values"]["email"], "reader@example.org");

    let (state, log) = last_log(store.as_ref(), &sub).await;
    assert_eq!(
        (state, log.status, log.message.as_str()),
        (DeliveryState::Done, Some(200), "HTTP 200: ok")
    );
}

#[tokio::test]
async fn statuses_map_to_outcomes_and_redirects_are_not_followed() {
    let (addr, seen) = receiver(
        vec![
            (503, vec![("retry-after", "120")], "busy"),
            (302, vec![("location", "http://169.254.169.254/")], ""),
        ],
        None,
    )
    .await;
    let store = store();
    let url = format!("http://127.0.0.1:{}/", addr.port());
    let (form, _) = webhook_form(store.as_ref(), &url).await;
    let now = ferropress_core::value::now_millis();
    let time = ManualTime::at(now);
    let w = worker(&store, WebhookRunner::new(sealer(), local_policy()), &time);

    let first = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    w.run_due().await.unwrap();
    let d = deliveries_of(store.as_ref(), &first)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(d.state, DeliveryState::Pending);
    assert!(d.next_attempt_at - now >= 120_000, "Retry-After honoured");
    assert_eq!(d.log[0].message, "HTTP 503: busy");

    let second = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    w.run_due().await.unwrap();
    let (state, log) = last_log(store.as_ref(), &second).await;
    assert_eq!((state, log.status), (DeliveryState::Dead, Some(302)));
    assert!(log.message.contains("not followed"), "{}", log.message);
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "nothing went to the redirect's target"
    );
}

#[tokio::test]
async fn other_4xx_is_failed_and_408_429_are_retried() {
    for (status, expect) in [
        (404, DeliveryState::Dead),
        (400, DeliveryState::Dead),
        (408, DeliveryState::Pending),
        (429, DeliveryState::Pending),
        (500, DeliveryState::Pending),
    ] {
        let (addr, _) = receiver(vec![(status, vec![], "")], None).await;
        let store = store();
        let (form, _) = webhook_form(
            store.as_ref(),
            &format!("http://127.0.0.1:{}/", addr.port()),
        )
        .await;
        let now = ferropress_core::value::now_millis();
        let time = ManualTime::at(now);
        let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
        worker(&store, WebhookRunner::new(sealer(), local_policy()), &time)
            .run_due()
            .await
            .unwrap();
        let (state, log) = last_log(store.as_ref(), &sub).await;
        assert_eq!((state, log.status), (expect, Some(status)), "{status}");
    }
}

#[tokio::test]
async fn the_default_policy_sends_nothing_to_a_local_receiver() {
    let (addr, seen) = receiver(vec![], None).await;
    let store = store();
    let (form, _) = webhook_form(
        store.as_ref(),
        &format!("https://127.0.0.1:{}/", addr.port()),
    )
    .await;
    let now = ferropress_core::value::now_millis();
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    worker(
        &store,
        WebhookRunner::new(sealer(), WebhookPolicy::default()),
        &ManualTime::at(now),
    )
    .run_due()
    .await
    .unwrap();
    let (state, log) = last_log(store.as_ref(), &sub).await;
    assert_eq!(state, DeliveryState::Dead);
    assert!(log.message.contains("loopback"), "{}", log.message);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_secret_sealed_under_another_server_secret_is_retried_not_sent() {
    let (addr, seen) = receiver(vec![], None).await;
    let store = store();
    let (form, _) = webhook_form(
        store.as_ref(),
        &format!("http://127.0.0.1:{}/", addr.port()),
    )
    .await;
    let now = ferropress_core::value::now_millis();
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    let rotated = Sealer::new(&SigningKey::derive_from_secret("a new server secret"));
    worker(
        &store,
        WebhookRunner::new(rotated, local_policy()),
        &ManualTime::at(now),
    )
    .run_due()
    .await
    .unwrap();
    let (state, log) = last_log(store.as_ref(), &sub).await;
    assert_eq!(state, DeliveryState::Pending);
    assert!(log.message.contains("rotate"), "{}", log.message);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn https_verifies_the_receivers_certificate_for_the_url_host() {
    let _ = rustls::crypto::ring::default_provider();
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let der = cert.cert.der().clone();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.key_pair.serialize_der().into());
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![der.clone()], key)
    .unwrap();
    let (addr, seen) = receiver(vec![], Some(Arc::new(server))).await;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der).unwrap();
    let store = store();
    let now = ferropress_core::value::now_millis();

    // The certificate names `localhost`: a URL naming it is verified and delivered.
    let (form, _) = webhook_form(
        store.as_ref(),
        &format!("https://localhost:{}/in", addr.port()),
    )
    .await;
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    let runner = WebhookRunner::new(sealer(), local_policy()).with_roots(roots.clone());
    worker(&store, runner, &ManualTime::at(now))
        .run_due()
        .await
        .unwrap();
    let (state, log) = last_log(store.as_ref(), &sub).await;
    assert_eq!(state, DeliveryState::Done, "{log:?}");
    assert_eq!(seen.lock().unwrap().len(), 1);

    // The same receiver by address: the certificate doesn't name it, so nothing is sent.
    let store = crate::forms::test_support::store();
    let (form, _) = webhook_form(
        store.as_ref(),
        &format!("https://127.0.0.1:{}/in", addr.port()),
    )
    .await;
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    let runner = WebhookRunner::new(sealer(), local_policy()).with_roots(roots);
    worker(&store, runner, &ManualTime::at(now))
        .run_due()
        .await
        .unwrap();
    let (state, log) = last_log(store.as_ref(), &sub).await;
    assert_eq!(state, DeliveryState::Pending);
    assert!(log.message.contains("TLS"), "{}", log.message);
    assert_eq!(seen.lock().unwrap().len(), 1);

    // And with the public roots, the self-signed certificate isn't trusted.
    let store = crate::forms::test_support::store();
    let (form, _) = webhook_form(
        store.as_ref(),
        &format!("https://localhost:{}/in", addr.port()),
    )
    .await;
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    worker(
        &store,
        WebhookRunner::new(sealer(), local_policy()),
        &ManualTime::at(now),
    )
    .run_due()
    .await
    .unwrap();
    let (state, log) = last_log(store.as_ref(), &sub).await;
    assert_eq!(state, DeliveryState::Pending);
    assert!(log.message.contains("TLS"), "{}", log.message);
}

#[tokio::test]
async fn a_refused_connection_is_retried() {
    // Bind and drop: nothing listens on the port.
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let store = store();
    let (form, _) = webhook_form(store.as_ref(), &format!("http://127.0.0.1:{port}/")).await;
    let now = ferropress_core::value::now_millis();
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), now).await;
    worker(
        &store,
        WebhookRunner::new(sealer(), local_policy()),
        &ManualTime::at(now),
    )
    .run_due()
    .await
    .unwrap();
    let (state, log) = last_log(store.as_ref(), &sub).await;
    assert_eq!((state, log.status), (DeliveryState::Pending, None));
    assert!(log.message.contains("connect"), "{}", log.message);
}

#[test]
fn retry_after_reads_seconds_and_dates() {
    use super::client::parse_retry_after;
    assert_eq!(
        parse_retry_after("120"),
        Some(std::time::Duration::from_secs(120))
    );
    assert_eq!(
        parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT"),
        Some(std::time::Duration::ZERO)
    );
    let later =
        httpdate::fmt_http_date(std::time::SystemTime::now() + std::time::Duration::from_secs(600));
    let d = parse_retry_after(&later).unwrap();
    assert!(d.as_secs() > 590 && d.as_secs() <= 600, "{d:?}");
    assert_eq!(parse_retry_after("soon"), None);
}
