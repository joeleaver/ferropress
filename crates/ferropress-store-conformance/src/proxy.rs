//! A TCP proxy that can black-hole traffic, for the remote feed's liveness
//! tests.
//!
//! Black-holing a connection stops forwarding in both directions but keeps
//! both sockets open and keeps reading (and discarding) what arrives, so
//! neither end sees an error, an EOF or back-pressure. That is what a
//! half-open connection looks like from either end: a peer or middlebox gone
//! without a FIN or RST.
//!
//! [`black_hole_existing`](BlackHoleProxy::black_hole_existing) black-holes
//! every connection open now, for good, and
//! [`black_hole_connection`](BlackHoleProxy::black_hole_connection) just one of
//! them (numbered in accept order; see
//! [`connection_count`](BlackHoleProxy::connection_count)). [`set_black_hole_new`](BlackHoleProxy::set_black_hole_new)
//! decides whether connections accepted from then on are black-holed from the
//! start (a whole path gone dark) or forwarded (the path healed).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

#[derive(Default)]
struct Shared {
    /// One flag per accepted connection, set when it is black-holed.
    connections: Mutex<Vec<Arc<AtomicBool>>>,
    black_hole_new: AtomicBool,
}

/// A loopback proxy in front of `upstream`. Stops on drop.
pub struct BlackHoleProxy {
    addr: SocketAddr,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
}

impl BlackHoleProxy {
    /// Listen on an ephemeral loopback port and forward to `upstream`.
    pub async fn start(upstream: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind the proxy");
        let addr = listener.local_addr().expect("proxy address");
        let shared = Arc::new(Shared::default());
        let upstream = upstream.to_owned();
        let accept = tokio::spawn(accept_loop(listener, upstream, Arc::clone(&shared)));
        Self {
            addr,
            shared,
            accept,
        }
    }

    /// The proxy's address (`host:port`), to connect through instead of the
    /// upstream's.
    pub fn addr(&self) -> String {
        self.addr.to_string()
    }

    /// Black-hole every connection open now. They stay black-holed.
    pub fn black_hole_existing(&self) {
        for flag in self.lock().iter() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// How many connections the proxy has accepted so far. Connections are
    /// numbered from 0 in the order they were accepted.
    pub fn connection_count(&self) -> usize {
        self.lock().len()
    }

    /// Black-hole the connection numbered `index`, for good, leaving every
    /// other connection alone: one flow dropped by a middlebox while the path
    /// itself still works.
    ///
    /// # Panics
    /// If no connection with that number has been accepted.
    pub fn black_hole_connection(&self, index: usize) {
        let connections = self.lock();
        let Some(flag) = connections.get(index) else {
            panic!(
                "the proxy has accepted {} connections; there is no number {index}",
                connections.len()
            );
        };
        flag.store(true, Ordering::SeqCst);
    }

    /// Whether connections accepted from now on are black-holed from the start.
    pub fn set_black_hole_new(&self, on: bool) {
        self.shared.black_hole_new.store(on, Ordering::SeqCst);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Arc<AtomicBool>>> {
        self.shared
            .connections
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }
}

impl Drop for BlackHoleProxy {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn accept_loop(listener: TcpListener, upstream: String, shared: Arc<Shared>) {
    loop {
        let Ok((client, _)) = listener.accept().await else {
            return;
        };
        let Ok(server) = TcpStream::connect(&upstream).await else {
            // Upstream down: refuse by closing, as an absent server would.
            continue;
        };
        let flag = Arc::new(AtomicBool::new(
            shared.black_hole_new.load(Ordering::SeqCst),
        ));
        shared
            .connections
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(Arc::clone(&flag));
        let (client_r, client_w) = client.into_split();
        let (server_r, server_w) = server.into_split();
        tokio::spawn(pipe(client_r, server_w, Arc::clone(&flag)));
        tokio::spawn(pipe(server_r, client_w, flag));
    }
}

/// Copy `from` to `to` until EOF or an error, discarding instead of writing
/// while `black_holed` is set. The write half is held (never shut down) once
/// black-holed, so the other end sees no EOF.
async fn pipe(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, black_holed: Arc<AtomicBool>) {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if black_holed.load(Ordering::SeqCst) {
            continue;
        }
        if to.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
    if black_holed.load(Ordering::SeqCst) {
        // Keep the socket open with nothing more to say, as a vanished peer.
        std::future::pending::<()>().await;
    }
    let _ = to.shutdown().await;
}
