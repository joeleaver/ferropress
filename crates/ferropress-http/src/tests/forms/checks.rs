//! What each check of a form post refuses, and that nothing is stored when one does.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

#[tokio::test]
async fn a_post_from_another_site_is_refused() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    for headers in [
        &[("origin", "https://evil.example")][..],
        &[("origin", "null"), ("sec-fetch-site", "cross-site")],
        &[("origin", ""), ("sec-fetch-site", "same-site")],
        &[("origin", ""), ("referer", "https://evil.example/")],
        &[("origin", "")],
        // Only a trusted proxy may say which host was asked for.
        &[
            ("origin", "https://evil.example"),
            ("x-forwarded-host", "evil.example"),
        ],
    ] {
        let response = site.post(&form, "email=a%40b.co", headers).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{headers:?}");
    }
    assert!(site.submissions().await.is_empty());
    // "Site address" counts, whatever host the proxy asked for.
    let mut settings = site.state.settings.current().as_ref().clone();
    settings.url = "https://www.blog.example/".to_owned();
    site.state.settings.set(settings);
    let headers = [
        ("host", "backend:3000"),
        ("origin", "https://www.blog.example"),
    ];
    let response = site.post(&form, "email=a%40b.co", &headers).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn only_a_form_post_within_its_size_is_read() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let padded = |len: usize| format!("email=a%40b.co&x={}", "y".repeat(len - 17));
    assert_eq!(padded(100).len(), 100);
    let keys = |n: usize| format!("email=a%40b.co{}", "&x=1".repeat(n - 1));
    for (code, body, headers) in [
        // Far past what any form needs to hold, but allowed.
        (303, padded(FORM_BODY_MAX), &[][..]),
        (413, padded(FORM_BODY_MAX + 1), &[]),
        (303, keys(FORM_KEYS_MAX), &[]),
        (413, keys(FORM_KEYS_MAX + 1), &[]),
        (400, "email=a%40b.co&x=%FF".to_owned(), &[]),
        (
            303,
            "email=a%40b.co".to_owned(),
            &[(
                "content-type",
                "Application/X-WWW-Form-Urlencoded; charset=UTF-8",
            )],
        ),
        (415, "email=a%40b.co".to_owned(), &[("content-type", "")]),
        (
            415,
            "{\"email\":\"a@b.co\"}".to_owned(),
            &[("content-type", "application/json")],
        ),
        (
            415,
            "email=a%40b.co".to_owned(),
            &[("content-type", "multipart/form-data; boundary=x")],
        ),
        (
            415,
            "email=a%40b.co".to_owned(),
            &[("content-type", "text/plain")],
        ),
    ] {
        let before = site.submissions().await.len();
        let response = site.post(&form, &body, headers).await;
        assert_eq!(response.status(), code, "{headers:?} {}", body.len());
        let stored = site.submissions().await.len() - before;
        assert_eq!(
            stored,
            usize::from(code == 303),
            "{headers:?} {}",
            body.len()
        );
    }
}

/// A body that doesn't say how long it is stops being read at the limit.
#[tokio::test]
async fn an_endless_body_is_cut_off() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&read);
    let chunks = endless(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        "x".repeat(64 * 1024)
    });
    let (parts, _) = request(&form.uuid, "", &[]).into_parts();
    let response = site
        .send(Request::from_parts(parts, Body::from_stream(chunks)))
        .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(read.load(std::sync::atomic::Ordering::Relaxed) <= 18);
}

/// A post whose body arrives slowly is held to the form as it is once it has arrived.
#[tokio::test]
async fn a_form_closed_or_trashed_while_the_body_arrives_takes_nothing() {
    let site = Site::new();
    for (trashed, code) in [(false, StatusCode::CONFLICT), (true, StatusCode::NOT_FOUND)] {
        let form = site.form(FormSettings::default()).await;
        let (store, uuid, rev) = (Arc::clone(&site.store), form.uuid.clone(), form.rev);
        let body = tokio_stream::StreamExt::then(tokio_stream::once(()), move |()| {
            let (store, uuid) = (Arc::clone(&store), uuid.clone());
            async move {
                if trashed {
                    trash_form(store.as_ref(), &uuid, 2).await.unwrap();
                } else {
                    let mut closing = input(FormSettings::default());
                    closing.status = FormStatus::Closed;
                    save_form(store.as_ref(), &uuid, rev, closing, 2)
                        .await
                        .unwrap();
                }
                Ok::<_, std::io::Error>("email=a%40b.co")
            }
        });
        let (parts, _) = request(&form.uuid, "", &[]).into_parts();
        let response = site
            .send(Request::from_parts(parts, Body::from_stream(body)))
            .await;
        assert_eq!(response.status(), code);
    }
    assert!(site.submissions().await.is_empty());
}

/// A stream that never ends, each item made by `next`.
fn endless(
    mut next: impl FnMut() -> String + Unpin,
) -> impl futures_core::Stream<Item = Result<String, std::io::Error>> {
    tokio_stream::iter(std::iter::repeat_with(move || Ok(next())))
}

#[tokio::test]
async fn a_closed_a_trashed_and_an_unknown_form_take_nothing() {
    let site = Site::new();
    let open = site.form(FormSettings::default()).await;
    let mut closing = input(FormSettings {
        closed_message: "Sign-up is over.".to_owned(),
        ..FormSettings::default()
    });
    closing.status = FormStatus::Closed;
    let closed = create_form(site.store.as_ref(), closing, 1).await.unwrap();
    let response = site.post(&closed, "email=a%40b.co", &[]).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(text(response).await.contains("Sign-up is over."));
    let response = site.post(&closed, "email=a%40b.co", &[JSON]).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        json_of(response).await,
        json!({"status": "closed", "message": "Sign-up is over."})
    );

    trash_form(site.store.as_ref(), &open.uuid, 2)
        .await
        .unwrap();
    for uuid in [
        open.uuid.as_str(),
        "0193a4b2-0000-7000-8000-00000000000a",
        "nothing",
        "%FF",
        &open.uuid.to_uppercase(),
    ] {
        for suffix in ["", "/sent", "/ticket"] {
            let mut get = request(&format!("{uuid}{suffix}"), "email=a%40b.co", &[]);
            if !suffix.is_empty() {
                *get.method_mut() = axum::http::Method::GET;
            }
            let response = site.send(get).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uuid}{suffix}");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
    }
    assert!(site.submissions().await.is_empty());
}

#[tokio::test]
async fn a_bot_in_the_honeypot_is_told_all_is_well() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let trap = honeypot_name(&form.uuid);
    let human = json_of(site.post(&form, "email=a%40b.co", &[JSON]).await).await;
    let body = format!("email=a%40b.co&{trap}=http%3A%2F%2Fspam.example");
    let bot = json_of(site.post(&form, &body, &[JSON]).await).await;
    assert_eq!(bot, human);
    let mut verdicts: Vec<_> = site
        .submissions()
        .await
        .iter()
        .filter_map(|row| row.get("verdict").cloned())
        .collect();
    verdicts.sort_by_key(|v| format!("{v:?}"));
    assert_eq!(
        verdicts,
        ["ok", "spam"].map(|v| Value::String(v.to_owned()))
    );
}

#[tokio::test]
async fn the_ticket_is_the_servers_own_and_sets_no_cookie() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let uri = format!("/_fp/forms/{}/ticket", form.uuid);
    let response = site
        .send(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(!response.headers().contains_key(header::SET_COOKIE));
    let ticket = json_of(response).await["ticket"]
        .as_str()
        .unwrap()
        .to_owned();
    // Sent at once: recognized as ours, and too quick.
    let body = format!("email=a%40b.co&fp_ticket={ticket}");
    site.post(&form, &body, &[]).await;
    let row = &site.submissions().await[0];
    assert_eq!(
        row.get("signals"),
        Some(&Value::Json(json!(["ticket_early"])))
    );
    assert_eq!(
        row.get("verdict"),
        Some(&Value::String("suspect".to_owned()))
    );
}

/// Ten a minute, and a forged `X-Forwarded-For` buys no more.
#[tokio::test]
async fn a_client_is_limited_whatever_address_it_claims() {
    let site = Site::new();
    let form = site.form(FormSettings::default()).await;
    let post = async |peer: &str, claimed: &str| {
        let headers = [("x-forwarded-for", claimed)];
        let request = request(&form.uuid, "email=a%40b.co", &headers);
        site.send(from_peer(request, peer)).await
    };
    for i in 0..10 {
        let response = post("192.0.2.1", &format!("198.51.100.{i}")).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{i}");
    }
    let response = post("192.0.2.1", "198.51.100.99").await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: u64 = response.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=6).contains(&wait), "{wait}");
    assert!(text(response).await.contains("try again shortly"));
    assert_eq!(site.submissions().await.len(), 10);
    // Someone else is not held up.
    let response = post("192.0.2.2", "").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn behind_a_trusted_proxy_each_visitor_is_limited_apart() {
    let mut site = Site::new();
    let proxy = "10.0.0.0/8".parse().unwrap();
    site.state = site
        .state
        .clone()
        .with_form_intake(FormIntake::new(vec![proxy], None));
    let form = site.form(per_minute(1)).await;
    let post = async |claimed: &str| {
        let headers = [("x-forwarded-for", claimed)];
        let request = request(&form.uuid, "email=a%40b.co", &headers);
        site.send(from_peer(request, "10.0.0.7")).await.status()
    };
    assert_eq!(post("198.51.100.1").await, StatusCode::SEE_OTHER);
    assert_eq!(post("198.51.100.2").await, StatusCode::SEE_OTHER);
    // What the visitor itself wrote comes before what the proxy added.
    assert_eq!(
        post("203.0.113.9, 198.51.100.1").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // The proxy may say which host was asked for, too.
    let headers = [
        ("host", "backend:3000"),
        ("x-forwarded-host", "blog.example"),
        ("x-forwarded-for", "198.51.100.3"),
    ];
    let request = request(&form.uuid, "email=a%40b.co", &headers);
    let response = site.send(from_peer(request, "10.0.0.7")).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
}

/// Correcting a mistake never uses up the limit; every other answer does.
#[tokio::test]
async fn an_invalid_post_is_given_back_to_the_limit() {
    let site = Site::new();
    let form = site.form(per_minute(1)).await;
    for _ in 0..5 {
        let response = site.post(&form, "email=nope", &[]).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    let response = site.post(&form, "email=%FF", &[]).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = site.post(&form, "email=a%40b.co", &[]).await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
}

/// A path that could lead off the site is dropped: it is neither linked to nor stored.
#[tokio::test]
async fn an_unsafe_from_path_is_dropped() {
    let mut site = Site::new();
    let form = site.form(FormSettings::default()).await;
    for bad in [
        "//evil.example/x",
        "/\\evil.example",
        "https://evil.example",
        "javascript:alert(1)",
        "/a\r\nSet-Cookie: x=1",
    ] {
        let bad = bad.bytes().map(|b| format!("%{b:02X}")).collect::<String>();
        let sent = site
            .post(&form, &format!("email=a%40b.co&fp_from={bad}"), &[])
            .await;
        assert_eq!(
            location(&sent),
            format!("/_fp/forms/{}/sent?from=/", form.uuid)
        );
        let invalid = site.post(&form, &format!("fp_from={bad}"), &[]).await;
        let page = text(invalid).await;
        assert!(
            !page.contains("evil") && !page.contains("javascript:"),
            "{page}"
        );
        // Nor does the page itself take one.
        let uri = format!("/_fp/forms/{}/sent?from={bad}", form.uuid);
        let page = text(
            site.send(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await,
        )
        .await;
        assert!(
            !page.contains("evil") && !page.contains("javascript:"),
            "{page}"
        );
        site.state.forms = FormIntake::default();
    }
    for row in site.submissions().await {
        assert_eq!(row.get("source_path"), Some(&Value::String(String::new())));
    }
}

/// The page a limited visitor gets leads back to where they were, never to the answer of an
/// earlier post, which can't be opened again.
#[tokio::test]
async fn back_never_leads_to_an_earlier_answer() {
    let site = Site::new();
    let form = site.form(per_minute(1)).await;
    site.post(&form, "email=a%40b.co", &[]).await;
    let endpoint = format!("https://blog.example/_fp/forms/{}", form.uuid);
    for (referer, back) in [
        ("https://blog.example/contact", "/contact"),
        (endpoint.as_str(), "/"),
        ("https://evil.example/contact", "/"),
    ] {
        let response = site
            .post(&form, "email=a%40b.co", &[("referer", referer)])
            .await;
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        let page = text(response).await.replace("&#x2f;", "/");
        assert!(
            page.contains(&format!("<a href=\"{back}\">&larr; Back")),
            "{referer}: {page}"
        );
    }
}

/// Over a real socket the peer's own address is what counts: 127.0.0.1 and 127.0.0.2 are
/// two clients.
#[tokio::test]
async fn the_serve_loop_tells_clients_apart_by_their_socket() {
    let site = Site::new();
    let form = site.form(per_minute(1)).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let server = tokio::spawn(crate::serve_listener(listener, router(site.state.clone())));
    for (from, code) in [
        ("127.0.0.1", "303"),
        ("127.0.0.1", "429"),
        ("127.0.0.2", "303"),
    ] {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(format!("{from}:0").parse().unwrap()).unwrap();
        let mut stream: TcpStream = socket.connect(addr).await.expect("connect");
        let request = format!(
            "POST /_fp/forms/{} HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\n\
             Content-Type: {URLENCODED}\r\nContent-Length: 14\r\nConnection: close\r\n\r\n\
             email=a%40b.co",
            form.uuid
        );
        stream.write_all(request.as_bytes()).await.expect("send");
        let mut response = String::new();
        stream.read_to_string(&mut response).await.expect("read");
        assert!(
            response.starts_with(&format!("HTTP/1.1 {code} ")),
            "{from}: {response}"
        );
    }
    server.abort();
}
