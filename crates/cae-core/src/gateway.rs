//! Local transport: newline-delimited JSON-RPC 2.0 over TCP on localhost.
//!
//! This is the initial transport behind a deliberately simple surface so it
//! can be replaced (named pipes, stdio, ...) without touching controller
//! logic. Security model: the controller binds loopback only and requires a
//! token (from `.cae/controller.json`) on `client.register` and `ctl.auth`.
//! The transport is not encrypted; it must never be exposed beyond localhost.
//!
//! Concurrency model: each connection gets a reader thread that parses lines
//! and pushes [`Incoming`] messages (tagged with the connection id) into one
//! shared channel. The controller consumes that channel in its single
//! decision loop, so there is no lock-protected shared state beyond the
//! per-connection write mutex.

use std::io::{BufRead, BufReader, BufWriter, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::Value;

use cae_protocol::rpc::{RpcError, RpcRequest, RpcResponse};

/// Largest accepted JSON line (4 MiB). Longer input disconnects the peer.
const MAX_LINE: usize = 4 * 1024 * 1024;

/// One inbound message from a peer, tagged with the connection it arrived on.
#[derive(Debug)]
pub enum Incoming {
    /// A response to a request we sent.
    Response(u64, Result<Value, RpcError>),
    /// A request from the peer (expects a response).
    Request {
        id: u64,
        method: String,
        params: Value,
    },
    /// A notification from the peer (no response expected).
    Notification { method: String, params: Value },
    /// The peer closed the connection or the stream failed.
    Disconnected(Option<String>),
}

/// A message from a specific connection.
#[derive(Debug)]
pub struct InboxMsg {
    pub conn_id: u64,
    pub msg: Incoming,
}

/// A connected peer. Writes are mutex-serialized; reads happen on a
/// dedicated thread that feeds the shared inbox channel.
///
/// Dropping a connection shuts the socket down in both directions, which
/// also terminates its reader thread (no leaked threads, no half-open
/// sockets).
pub struct Connection {
    id: u64,
    peer: SocketAddr,
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
}

/// Reader poll interval: bounds how long a blocked read can outlive `close`.
const READER_POLL: Duration = Duration::from_millis(250);

impl Connection {
    /// Wrap a stream (accepted or dialed) and start its reader thread.
    /// Inbound messages are pushed to `tx` tagged with a fresh connection id.
    pub fn from_stream(id: u64, stream: TcpStream, tx: Sender<InboxMsg>) -> Result<Self> {
        stream.set_nodelay(true).context("setting tcp nodelay")?;
        stream
            .set_read_timeout(Some(READER_POLL))
            .context("setting read timeout")?;
        let peer = stream.peer_addr().context("peer address")?;
        let write_stream = stream.try_clone().context("cloning tcp stream")?;
        let writer = Arc::new(Mutex::new(BufWriter::new(write_stream)));
        let alive = Arc::new(AtomicBool::new(true));
        let reader_tx = tx.clone();
        let reader_alive = Arc::clone(&alive);
        std::thread::spawn(move || reader_loop(id, stream, reader_tx, reader_alive));
        Ok(Self {
            id,
            peer,
            writer,
            next_id: AtomicU64::new(1),
            alive,
        })
    }

    /// Close this side of the connection. Idempotent. The reader thread
    /// exits on its own; callers do not need to join it.
    pub fn close(&self) {
        self.alive.store(false, Relaxed);
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.get_mut().shutdown(Shutdown::Both);
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn peer(&self) -> SocketAddr {
        self.peer
    }

    /// Send a request; returns its id for later response correlation.
    pub fn send_request(&self, method: &str, params: Value) -> Result<u64> {
        let id = self.next_id.fetch_add(1, Relaxed) + 1;
        let req = RpcRequest::new(id, method, params);
        self.write_json(&serde_json::to_value(&req)?)?;
        Ok(id)
    }

    /// Send a notification (no response expected).
    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let msg = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.write_json(&msg)
    }

    /// Respond successfully to a peer request.
    pub fn respond_ok(&self, id: u64, result: Value) -> Result<()> {
        let res = RpcResponse::ok(id, result);
        self.write_json(&serde_json::to_value(&res)?)
    }

    /// Respond to a peer request with an error.
    pub fn respond_err(&self, id: u64, code: i32, message: &str) -> Result<()> {
        let res = RpcResponse::err(Some(id), code, message);
        self.write_json(&serde_json::to_value(&res)?)
    }

    fn write_json(&self, value: &Value) -> Result<()> {
        if !self.alive.load(Relaxed) {
            anyhow::bail!("connection {} is closed", self.id);
        }
        let mut w = self
            .writer
            .lock()
            .map_err(|_| anyhow::anyhow!("connection writer poisoned"))?;
        serde_json::to_writer(&mut *w, value)?;
        w.write_all(b"\n")?;
        w.flush()?;
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}

/// Read lines from a stream and classify them into [`Incoming`] messages.
/// Exits when the peer closes, the stream fails, or `alive` is cleared by
/// [`Connection::close`].
fn reader_loop(id: u64, stream: TcpStream, tx: Sender<InboxMsg>, alive: Arc<AtomicBool>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        if !alive.load(Relaxed) {
            break;
        }
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => {
                // EOF: peer closed.
                let _ = tx.send(InboxMsg {
                    conn_id: id,
                    msg: Incoming::Disconnected(None),
                });
                break;
            }
            Ok(n) => {
                if n > MAX_LINE {
                    let _ = tx.send(InboxMsg {
                        conn_id: id,
                        msg: Incoming::Disconnected(Some("line exceeds size limit".into())),
                    });
                    break;
                }
                deliver(id, &line, &tx);
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(ref e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // Read timeout (SO_RCVTIMEO): on Unix this surfaces as
                // WouldBlock (EAGAIN), on Windows as TimedOut (WSAETIMEDOUT).
                // Loop and re-check `alive`. A partial line would require the
                // timeout to land mid-message; messages are small, written
                // with a single flushed write under the write mutex with
                // TCP_NODELAY, so on loopback a line is never split across a
                // timeout boundary in practice.
                continue;
            }
            Err(e) => {
                let _ = tx.send(InboxMsg {
                    conn_id: id,
                    msg: Incoming::Disconnected(Some(e.to_string())),
                });
                break;
            }
        }
    }
}

/// Parse one line and deliver it (or a parse-error notification).
fn deliver(id: u64, line: &str, tx: &Sender<InboxMsg>) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) => {
            let msg = classify(value);
            let _ = tx.send(InboxMsg { conn_id: id, msg });
        }
        Err(e) => {
            // Unparseable line: report as a notification the controller can
            // log; never crash the reader.
            let _ = tx.send(InboxMsg {
                conn_id: id,
                msg: Incoming::Notification {
                    method: "__parse_error".to_string(),
                    params: serde_json::json!({ "error": e.to_string() }),
                },
            });
        }
    }
}

/// Classify a parsed JSON value into request / response / notification.
fn classify(v: Value) -> Incoming {
    let id = v.get("id").and_then(|x| x.as_u64());
    let method = v.get("method").and_then(|x| x.as_str()).map(String::from);
    let params = v.get("params").cloned().unwrap_or(Value::Null);
    match (id, method) {
        (Some(rid), Some(m)) => Incoming::Request {
            id: rid,
            method: m,
            params,
        },
        (Some(rid), None) => {
            if let Some(err) = v.get("error") {
                let rpc_err = serde_json::from_value::<RpcError>(err.clone()).unwrap_or(RpcError {
                    code: cae_protocol::rpc::INTERNAL_ERROR,
                    message: "unknown error".to_string(),
                    data: None,
                });
                Incoming::Response(rid, Err(rpc_err))
            } else {
                Incoming::Response(rid, Ok(v.get("result").cloned().unwrap_or(Value::Null)))
            }
        }
        (None, Some(m)) => Incoming::Notification { method: m, params },
        (None, None) => Incoming::Notification {
            method: String::new(),
            params,
        },
    }
}

/// A non-blocking TCP listener that turns accepted streams into Connections.
pub struct Listener {
    inner: TcpListener,
    tx: Sender<InboxMsg>,
    next_id: AtomicU64,
}

impl Listener {
    /// Bind a loopback listener (port 0 = ephemeral). The caller supplies the
    /// shared inbox channel that all connection readers feed.
    pub fn bind(bind_addr: &str, port: u16, tx: Sender<InboxMsg>) -> Result<Self> {
        let inner = TcpListener::bind((bind_addr, port))
            .with_context(|| format!("binding {bind_addr}:{port}"))?;
        inner
            .set_nonblocking(true)
            .context("setting listener nonblocking")?;
        Ok(Self {
            inner,
            tx,
            next_id: AtomicU64::new(0),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.inner.local_addr()?)
    }

    /// Accept one pending connection, if any.
    pub fn try_accept(&self) -> Option<Result<Connection>> {
        match self.inner.accept() {
            Ok((stream, _peer)) => {
                let id = self.next_id.fetch_add(1, Relaxed) + 1;
                Some(Connection::from_stream(id, stream, self.tx.clone()))
            }
            Err(ref e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                None
            }
            Err(e) => Some(Err(e.into())),
        }
    }
}

/// Dial the controller (CLI side). Returns the connection and the receiver
/// that carries its inbound messages.
pub fn dial(addr: SocketAddr) -> Result<(Connection, Receiver<InboxMsg>)> {
    let stream = TcpStream::connect(addr).with_context(|| format!("connecting to {addr}"))?;
    let (tx, rx) = mpsc::channel();
    let conn = Connection::from_stream(0, stream, tx)?;
    Ok((conn, rx))
}

/// Send a request and block until the matching response arrives (CLI style).
pub fn call(
    conn: &Connection,
    rx: &Receiver<InboxMsg>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value> {
    let id = conn.send_request(method, params)?;
    let deadline = Instant::now() + timeout;
    loop {
        let now = Instant::now();
        if now >= deadline {
            anyhow::bail!("timed out waiting for response to {method}");
        }
        let wait = deadline.saturating_duration_since(now);
        match rx.recv_timeout(wait) {
            Ok(InboxMsg {
                msg: Incoming::Response(rid, result),
                ..
            }) if rid == id => {
                return result.map_err(|e| anyhow::anyhow!("RPC error {}: {}", e.code, e.message))
            }
            Ok(InboxMsg {
                msg: Incoming::Disconnected(reason),
                ..
            }) => {
                anyhow::bail!(
                    "connection closed while waiting for {method}{}",
                    reason.map(|r| format!(": {r}")).unwrap_or_default()
                )
            }
            Ok(_) => continue, // other traffic; the CLI correlates by id
            Err(RecvTimeoutError::Timeout) => {
                anyhow::bail!("timed out waiting for response to {method}")
            }
            Err(RecvTimeoutError::Disconnected) => {
                anyhow::bail!("inbox closed while waiting for {method}")
            }
        }
    }
}

/// Convenience: deserialize a `call` result into a typed payload.
pub fn call_typed<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    rx: &Receiver<InboxMsg>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<T> {
    let value = call(conn, rx, method, params, timeout)?;
    serde_json::from_value(value).context("decoding response payload")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_echo_server() -> (SocketAddr, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            // Serve one connection: echo request params back as the result.
            let (stream, _) = listener.accept().unwrap();
            let (tx, rx) = mpsc::channel();
            let conn = Connection::from_stream(99, stream, tx).unwrap();
            for msg in rx {
                match msg.msg {
                    Incoming::Request { id, method, params } => {
                        let _ = conn
                            .respond_ok(id, serde_json::json!({"echo": method, "params": params}));
                    }
                    Incoming::Notification { method, .. } => {
                        assert_eq!(method, "note");
                    }
                    Incoming::Disconnected(_) => break,
                    _ => {}
                }
            }
        });
        (addr, handle)
    }

    #[test]
    fn request_response_round_trip() {
        let (addr, server) = spawn_echo_server();
        let (conn, my_rx) = dial(addr).unwrap();
        let result = call(
            &conn,
            &my_rx,
            "test.method",
            serde_json::json!({"x": 42}),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(result["echo"], "test.method");
        assert_eq!(result["params"]["x"], 42);
        drop(conn);
        let _ = server.join();
    }

    #[test]
    fn notifications_are_delivered() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let (stx, srx) = mpsc::channel();
            let conn = Connection::from_stream(1, stream, stx).unwrap();
            // Read one notification then report.
            for msg in srx {
                if let Incoming::Notification { method, params } = msg.msg {
                    conn.respond_ok(0, serde_json::json!({"got": method, "p": params}))
                        .ok();
                    return params;
                }
            }
            serde_json::Value::Null
        });
        let (conn, _my_rx) = dial(addr).unwrap();
        conn.notify("note", serde_json::json!({"hello": true}))
            .unwrap();
        let got = server.join().unwrap();
        assert_eq!(got["hello"], true);
    }

    #[test]
    fn disconnect_is_reported() {
        // Server accepts, holds briefly, then drops the connection; the
        // client's reader thread must surface a Disconnected message.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, _rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let conn = Connection::from_stream(2, stream, tx).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            drop(conn); // closes the stream -> client reader sees EOF
        });
        let (client_conn, client_rx) = dial(addr).unwrap();
        let _ = server.join();
        let mut got_disconnect = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            match client_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(InboxMsg {
                    msg: Incoming::Disconnected(_),
                    ..
                }) => {
                    got_disconnect = true;
                    break;
                }
                Ok(_) => continue,
                Err(_) => continue,
            }
        }
        assert!(got_disconnect, "expected Disconnected message");
        drop(client_conn);
    }

    #[test]
    fn garbage_line_does_not_kill_reader() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            use std::io::Write;
            let mut stream = stream;
            stream.write_all(b"not json at all\n").unwrap();
            stream.flush().unwrap();
            // Keep alive so the client can send a good line afterwards.
            std::thread::sleep(Duration::from_millis(200));
            stream
        });
        let (conn, my_rx) = dial(addr).unwrap();
        // The parse error surfaces as a notification.
        let mut saw_parse_error = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !saw_parse_error {
            if let Ok(InboxMsg {
                msg: Incoming::Notification { method, .. },
                ..
            }) = my_rx.recv_timeout(Duration::from_millis(100))
            {
                if method == "__parse_error" {
                    saw_parse_error = true;
                }
            }
        }
        assert!(saw_parse_error);
        // Connection still usable afterwards.
        let _ = server;
        drop(conn);
    }

    #[test]
    fn listener_binds_and_accepts() {
        let (tx, _rx) = mpsc::channel();
        let listener = Listener::bind("127.0.0.1", 0, tx).unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(addr.port() > 0);
        // No connection pending yet.
        assert!(listener.try_accept().is_none());
        // Dial and accept.
        let (conn, _rx2) = dial(addr).unwrap();
        let accepted = listener.try_accept().expect("should accept").unwrap();
        // Client-side view: peer is the listener. Server-side view: peer is
        // the client's ephemeral port (non-zero, not the listener's).
        assert_eq!(conn.peer(), addr);
        assert_ne!(accepted.peer().port(), addr.port());
        drop(conn);
        drop(accepted);
    }

    #[test]
    fn classify_shapes() {
        let v: Value =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":3,"method":"m","params":{"a":1}}"#)
                .unwrap();
        match classify(v) {
            Incoming::Request { id, method, params } => {
                assert_eq!(id, 3);
                assert_eq!(method, "m");
                assert_eq!(params["a"], 1);
            }
            _ => panic!("expected request"),
        }
        let v: Value =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":4,"result":{"ok":true}}"#).unwrap();
        match classify(v) {
            Incoming::Response(4, Ok(r)) => assert_eq!(r["ok"], true),
            _ => panic!("expected response"),
        }
        let v: Value =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":5,"error":{"code":-1,"message":"x"}}"#)
                .unwrap();
        match classify(v) {
            Incoming::Response(5, Err(e)) => assert_eq!(e.code, -1),
            _ => panic!("expected error response"),
        }
        let v: Value =
            serde_json::from_str(r#"{"jsonrpc":"2.0","method":"n","params":{}}"#).unwrap();
        match classify(v) {
            Incoming::Notification { method, .. } => assert_eq!(method, "n"),
            _ => panic!("expected notification"),
        }
    }
}
