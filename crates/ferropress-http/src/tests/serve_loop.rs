//! The real serve loop over a socket: what the server binary runs, as opposed to
//! the `oneshot` calls every other test makes into the router.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use ferropress_core::error::CoreError;

use super::*;
use crate::{serve, serve_listener};

/// Send one HTTP/1.1 GET over a fresh TCP connection and return the raw response.
async fn raw_get(addr: std::net::SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("send the request");
    let mut response = String::new();
    tokio::time::timeout(
        Duration::from_secs(30),
        stream.read_to_string(&mut response),
    )
    .await
    .expect("the server answers in time")
    .expect("read the response");
    response
}

#[tokio::test]
async fn the_serve_loop_answers_over_a_socket_and_keeps_serving() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let server = tokio::spawn(serve_listener(listener, router(state)));

    for _ in 0..2 {
        let response = raw_get(addr, "/healthz").await;
        assert!(
            response.starts_with("HTTP/1.1 200 OK\r\n"),
            "response was:\n{response}"
        );
        let body = response.split("\r\n\r\n").nth(1).expect("a body");
        assert_eq!(body, "ok");
    }
    assert!(
        !server.is_finished(),
        "the serve loop must keep running, not return after a request"
    );
    server.abort();
}

#[tokio::test]
async fn serving_on_an_address_in_use_is_an_unavailable_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());
    let taken = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = taken.local_addr().expect("local addr");

    let result = tokio::time::timeout(Duration::from_secs(30), serve(state, addr))
        .await
        .expect("a bind failure returns at once");
    match result {
        Err(CoreError::Unavailable(message)) => {
            assert!(message.contains(&addr.to_string()), "{message}")
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
}
