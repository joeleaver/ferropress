//! `connect` against fake servers speaking the binary protocol: one that
//! predates write transactions must be refused before the store is handed out.

use std::time::Duration;

use rhypedb_wire::protocol::{self, read_frame, write_frame};
use tokio::net::TcpListener;

use super::*;

/// Serve the binary protocol on an ephemeral port: answer `Ping` with `Pong`
/// and every other request with an error frame carrying `answer(kind)`.
async fn fake_server(answer: fn(u8) -> String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr").to_string();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                while let Ok(frame) = read_frame(&mut stream).await {
                    let written = if frame.kind == protocol::REQ_PING {
                        write_frame(&mut stream, frame.req_id, protocol::RESP_PONG, &[]).await
                    } else {
                        let payload = protocol::encode_error_payload(&answer(frame.kind));
                        write_frame(&mut stream, frame.req_id, protocol::RESP_ERROR, &payload).await
                    };
                    if written.is_err() {
                        return;
                    }
                }
            });
        }
    });
    addr
}

fn opts() -> RemoteOptions {
    RemoteOptions {
        connect_deadline: Duration::from_secs(5),
        ..RemoteOptions::default()
    }
}

/// The HTTP address is never reached: the transaction check comes first.
const NO_HTTP: &str = "http://127.0.0.1:1";

#[tokio::test]
async fn a_server_without_transactions_is_refused_at_connect() {
    // What a pre-0.3.0 rhypedb-server answers to a request kind it lacks.
    let addr = fake_server(|kind| format!("unknown request type 0x{kind:02x}")).await;
    let err = RemoteStore::connect(&addr, NO_HTTP, opts())
        .await
        .err()
        .expect("an old server is refused");
    assert!(
        matches!(&err, CoreError::Unavailable(m)
            if m.contains(&addr) && m.contains(error::TRANSACTIONS_UNSUPPORTED)),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_failed_transaction_check_is_refused_at_connect() {
    let addr = fake_server(|_| "permission denied: transactions".to_owned()).await;
    let err = RemoteStore::connect(&addr, NO_HTTP, opts())
        .await
        .err()
        .expect("a server whose check fails is refused");
    assert!(
        matches!(&err, CoreError::Unavailable(m)
            if m.contains("checking that it runs write transactions failed")
                && m.contains("permission denied")),
        "{err:?}"
    );
}
