//! The download guard against local servers: refused hosts are never connected to,
//! a redirect to one is refused at its hop, and size and time are bounded.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::*;

/// A server on `ip` answering every connection with `response`; counts connections.
fn serve(ip: &str, response: Vec<u8>) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind((ip, 0)).expect("bind");
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&hits);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            seen.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(&response);
        }
    });
    (port, hits)
}

fn ok(body: &[u8]) -> Vec<u8> {
    let mut r = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    r.extend_from_slice(body);
    r
}

fn local() -> HostPolicy {
    HostPolicy::Only(vec!["127.0.0.1".parse().unwrap()])
}

#[test]
fn public_addresses_are_told_from_the_rest() {
    for ip in [
        "93.184.215.14",
        "8.8.8.8",
        "2606:4700::6810:84e5",
        "2a00:1450:4001::200e",
        "2002:5db8:d70e::1",
    ] {
        assert!(is_public(ip.parse().unwrap()), "{ip}");
    }
    for ip in [
        "127.0.0.1",
        "127.9.9.9",
        "0.0.0.0",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "198.18.0.1",
        "192.0.2.1",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "ff02::1",
        "64:ff9b::a9fe:a9fe",
        "2001:db8::1",
        "2001::1",
        "2002:7f00:1::1",
        "2002:a9fe:a9fe::1",
    ] {
        assert!(!is_public(ip.parse().unwrap()), "{ip}");
    }
}

#[test]
fn a_loopback_or_metadata_address_is_refused_before_any_connection() {
    let (port, hits) = serve("127.0.0.1", ok(b"secret"));
    for url in [
        format!("http://127.0.0.1:{port}/a.png"),
        format!("http://localhost:{port}/a.png"),
        format!("http://[::ffff:127.0.0.1]:{port}/a.png"),
        "http://169.254.169.254/latest/meta-data/".to_owned(),
        "http://[fe80::1]/a.png".to_owned(),
    ] {
        let err = download(&url, 1024, HostPolicy::PublicOnly).unwrap_err();
        assert!(err.contains("not a public address"), "{url}: {err}");
        assert!(
            !err.contains("other:"),
            "the refusal is said as it is: {err}"
        );
    }
    let err = download("http://169.254.169.254/x", 1024, HostPolicy::PublicOnly).unwrap_err();
    assert_eq!(
        err,
        "fetching http://169.254.169.254/x: 169.254.169.254 is not a public address; \
         the import does not fetch from it"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "no connection was made");
}

#[test]
fn a_redirect_to_a_refused_address_is_refused_at_that_hop() {
    let (inner, inner_hits) = serve("127.0.0.2", ok(b"secret"));
    let redirect = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.2:{inner}/meta\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let (outer, outer_hits) = serve("127.0.0.1", redirect.into_bytes());
    let err = download(&format!("http://127.0.0.1:{outer}/a.png"), 1024, local()).unwrap_err();
    assert!(err.contains("127.0.0.2"), "{err}");
    assert_eq!(outer_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        inner_hits.load(Ordering::SeqCst),
        0,
        "the hop was never made"
    );
}

#[test]
fn an_allowed_host_is_fetched_within_the_size_limit() {
    let (port, _) = serve("127.0.0.1", ok(b"0123456789"));
    let url = format!("http://127.0.0.1:{port}/a.png");
    assert_eq!(download(&url, 10, local()).unwrap(), b"0123456789");
    let err = download(&url, 9, local()).unwrap_err();
    assert!(err.contains("larger than"), "{err}");
    // No length declared: cut off while reading.
    let (port, _) = serve(
        "127.0.0.1",
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n0123456789".to_vec(),
    );
    let err = download(&format!("http://127.0.0.1:{port}/b.png"), 9, local()).unwrap_err();
    assert!(err.contains("larger than"), "{err}");
}

#[test]
fn a_download_that_stalls_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        let held: Vec<_> = listener.incoming().take(1).collect();
        thread::sleep(Duration::from_secs(10));
        drop(held);
    });
    let started = std::time::Instant::now();
    let err = download_within(
        &format!("http://127.0.0.1:{port}/a.png"),
        1024,
        local(),
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5), "{err}");
}

#[test]
fn only_web_urls_are_fetched() {
    assert!(download("file:///etc/passwd", 10, HostPolicy::Any).is_err());
    assert!(download("gopher://127.0.0.1/", 10, HostPolicy::Any).is_err());
}
