use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};
use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use vitro_syntax::Span;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::json::{JsonValue, parse_json};

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const SHA256_H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// Computes the standard FIPS 180-4 SHA-256 digest as a 64-character lowercase hex string.
pub fn sha256_hex(input: &[u8]) -> String {
    let mut state = SHA256_H0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 64);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (chunks, _) = padded.as_chunks::<64>();
    for chunk in chunks {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut out = String::with_capacity(64);
    for word in state {
        let _ = write!(out, "{word:08x}");
    }
    out
}

pub fn is_builtin_cap_method(cap: &str, method: &str) -> bool {
    matches!(
        (cap, method),
        ("io", "println")
            | ("sys_clock", "now_ms")
            | ("fs", "read_text" | "write_text" | "exists")
            | ("log", "info" | "warn")
            | (
                "json",
                "stringify_str"
                    | "stringify_int"
                    | "pair"
                    | "object"
                    | "parse_object"
                    | "get_str"
                    | "get_int"
                    | "get_bool"
                    | "get_float"
                    | "get_path"
                    | "parse_list"
                    | "encode"
                    | "encode_pretty"
                    | "decode"
            )
            | ("http", "get" | "post" | "request" | "respond_once" | "serve")
            | ("env", "args" | "get")
            | ("hash", "sha256")
            | ("task", "sleep_ms" | "spawn" | "parallel_map")
            | (
                "async_io",
                "sleep_ms"
                    | "yield_now"
                    | "read_text"
                    | "write_text"
                    | "http_get"
                    | "http_post"
                    | "http_request"
                    | "http_serve"
                    | "join_all"
                    | "race"
                    | "block_on"
            )
            | ("sqlite", "exec" | "exec_params" | "query" | "query_params")
            | ("pg", "exec" | "exec_params" | "query" | "query_params")
    )
}

pub fn read_http_request(stream: &mut TcpStream) -> (String, String) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut req_buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                req_buf.extend_from_slice(&chunk[..n]);
                if req_buf.windows(4).any(|w| w == b"\r\n\r\n")
                    || req_buf.windows(2).any(|w| w == b"\n\n")
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let req_text = String::from_utf8_lossy(&req_buf);
    let first_line = req_text.lines().next().unwrap_or("").trim();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    (method, path)
}

pub fn write_http_response(stream: &mut TcpStream, body: &str) -> Result<(), String> {
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(resp.as_bytes())
        .map_err(|e| format!("failed writing HTTP response: {e}"))?;
    let _ = stream.flush();
    Ok(())
}

/// Accepts up to `max_requests` TCP connections and handles each concurrently on its own OS thread,
/// joining all worker threads before returning the served request count.
pub fn serve_http_concurrent<F, H>(
    port: i64,
    max_requests: i64,
    span: Span,
    mut make_worker: F,
) -> Result<Result<i64, String>, RuntimeError>
where
    F: FnMut() -> H,
    H: FnOnce(String, String) -> Result<String, RuntimeError> + Send + 'static,
{
    if !(1..=65535).contains(&port) {
        return Ok(Err(format!("invalid port {port} (must be 1..=65535)")));
    }
    if max_requests < 0 {
        return Ok(Err(format!(
            "invalid max_requests {max_requests} (must be >= 0)"
        )));
    }

    let listener = match TcpListener::bind(("127.0.0.1", port as u16)) {
        Ok(l) => l,
        Err(e) => {
            return Ok(Err(format!("failed to bind 127.0.0.1:{port}: {e}")));
        }
    };

    let mut handles: Vec<std::thread::JoinHandle<Result<Result<(), String>, RuntimeError>>> =
        Vec::with_capacity(max_requests as usize);
    for _ in 0..max_requests {
        let (mut stream, _) = match listener.accept() {
            Ok(conn) => conn,
            Err(e) => {
                drop(listener);
                for h in handles {
                    let _ = h.join();
                }
                return Ok(Err(format!("accept failed on port {port}: {e}")));
            }
        };
        let worker = make_worker();
        let handle = std::thread::spawn(move || -> Result<Result<(), String>, RuntimeError> {
            let (method, path) = read_http_request(&mut stream);
            let body = worker(method, path)?;
            Ok(write_http_response(&mut stream, &body))
        });
        handles.push(handle);
    }
    drop(listener);

    let mut served = 0i64;
    let mut first_runtime_err: Option<RuntimeError> = None;
    let mut first_io_err: Option<String> = None;

    for handle in handles {
        match handle.join() {
            Ok(Ok(Ok(()))) => {
                served += 1;
            }
            Ok(Ok(Err(io_err))) => {
                if first_io_err.is_none() {
                    first_io_err = Some(io_err);
                }
            }
            Ok(Err(rt_err)) => {
                if first_runtime_err.is_none() {
                    first_runtime_err = Some(rt_err);
                }
            }
            Err(_) => {
                if first_runtime_err.is_none() {
                    first_runtime_err = Some(RuntimeError::with_span(
                        RuntimeErrorKind::ControlFlowError,
                        "http.serve worker thread panicked",
                        span,
                    ));
                }
            }
        }
    }

    if let Some(err) = first_runtime_err {
        return Err(err);
    }
    if let Some(io_err) = first_io_err {
        return Ok(Err(io_err));
    }

    Ok(Ok(served))
}

struct TimerEntry {
    deadline: Instant,
    seq: u64,
    cb: Box<dyn FnOnce() + Send>,
}

impl PartialEq for TimerEntry {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.seq == other.seq
    }
}

impl Eq for TimerEntry {}

impl PartialOrd for TimerEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TimerEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse ordering so BinaryHeap behaves as a min-heap on (deadline, seq).
        other
            .deadline
            .cmp(&self.deadline)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

struct TimerReactor {
    inner: Arc<(Mutex<BinaryHeap<TimerEntry>>, Condvar)>,
    next_seq: AtomicU64,
}

impl TimerReactor {
    fn global() -> &'static Self {
        static REACTOR: OnceLock<TimerReactor> = OnceLock::new();
        REACTOR.get_or_init(|| {
            let inner = Arc::new((Mutex::new(BinaryHeap::<TimerEntry>::new()), Condvar::new()));
            let bg = Arc::clone(&inner);
            std::thread::Builder::new()
                .name("vitro-timer-reactor".to_string())
                .spawn(move || {
                    let (lock, cvar) = &*bg;
                    loop {
                        let due_cbs = {
                            let mut heap = lock.lock().unwrap_or_else(|p| p.into_inner());
                            loop {
                                let now = Instant::now();
                                if let Some(top) = heap.peek() {
                                    if top.deadline <= now {
                                        let mut ready = Vec::new();
                                        while let Some(item) = heap.peek() {
                                            if item.deadline <= now {
                                                ready.push(heap.pop().unwrap().cb);
                                            } else {
                                                break;
                                            }
                                        }
                                        break ready;
                                    } else {
                                        let wait_dur = top.deadline.saturating_duration_since(now);
                                        let (guard, _) = cvar
                                            .wait_timeout(heap, wait_dur)
                                            .unwrap_or_else(|p| p.into_inner());
                                        heap = guard;
                                    }
                                } else {
                                    heap = cvar.wait(heap).unwrap_or_else(|p| p.into_inner());
                                }
                            }
                        };
                        for cb in due_cbs {
                            cb();
                        }
                    }
                })
                .expect("spawn vitro timer reactor");
            TimerReactor {
                inner,
                next_seq: AtomicU64::new(1),
            }
        })
    }

    fn schedule_ms<F>(&self, ms: i64, cb: F)
    where
        F: FnOnce() + Send + 'static,
    {
        if ms <= 0 {
            cb();
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(ms as u64);
        let seq = self.next_seq.fetch_add(1, AtomicOrdering::Relaxed);
        let (lock, cvar) = &*self.inner;
        let mut heap = lock.lock().unwrap_or_else(|p| p.into_inner());
        heap.push(TimerEntry {
            deadline,
            seq,
            cb: Box::new(cb),
        });
        cvar.notify_one();
    }
}

pub fn schedule_timer_ms<F>(ms: i64, cb: F)
where
    F: FnOnce() + Send + 'static,
{
    TimerReactor::global().schedule_ms(ms, cb);
}

pub fn async_http_get_nonblocking(url: &str) -> Result<String, String> {
    http_request_raw("GET", url, &BTreeMap::new(), "", true).map(|(_, body)| body)
}

pub fn bind_async_http_listener(port: i64, max_requests: i64) -> Result<TcpListener, String> {
    if !(1..=65535).contains(&port) {
        return Err(format!("invalid port {port} (must be 1..=65535)"));
    }
    if max_requests < 0 {
        return Err(format!(
            "invalid max_requests {max_requests} (must be >= 0)"
        ));
    }
    let listener = TcpListener::bind(("127.0.0.1", port as u16))
        .map_err(|e| format!("failed to bind 127.0.0.1:{port}: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to set non-blocking listener: {e}"))?;
    Ok(listener)
}

enum AsyncConn {
    Reading {
        stream: TcpStream,
        buf: Vec<u8>,
    },
    Handling {
        stream: TcpStream,
        rx: mpsc::Receiver<Result<Result<String, String>, RuntimeError>>,
    },
    Writing {
        stream: TcpStream,
        resp: Vec<u8>,
        written: usize,
    },
}

pub fn run_async_http_server<F, H>(
    listener: TcpListener,
    max_requests: i64,
    span: Span,
    mut make_worker: F,
) -> Result<Result<i64, String>, RuntimeError>
where
    F: FnMut() -> H,
    H: FnOnce(String, String) -> Result<String, RuntimeError> + Send + 'static,
{
    if max_requests == 0 {
        return Ok(Ok(0));
    }

    let max_req = max_requests as usize;
    let mut accepted = 0usize;
    let mut served = 0i64;
    let mut first_rt_err: Option<RuntimeError> = None;
    let mut first_io_err: Option<String> = None;
    let mut conns: Vec<AsyncConn> = Vec::new();
    let mut tmp = [0u8; 2048];

    while accepted < max_req || !conns.is_empty() {
        let mut progressed = false;

        while accepted < max_req {
            match listener.accept() {
                Ok((stream, _)) => {
                    progressed = true;
                    if let Err(e) = stream.set_nonblocking(true) {
                        if first_io_err.is_none() {
                            first_io_err = Some(format!("set_nonblocking failed: {e}"));
                        }
                        accepted += 1;
                        continue;
                    }
                    conns.push(AsyncConn::Reading {
                        stream,
                        buf: Vec::new(),
                    });
                    accepted += 1;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => {
                    if first_io_err.is_none() {
                        first_io_err = Some(format!("accept failed: {e}"));
                    }
                    accepted = max_req;
                    break;
                }
            }
        }

        let mut next_conns = Vec::with_capacity(conns.len());
        for conn in conns {
            match conn {
                AsyncConn::Reading { mut stream, mut buf } => {
                    let mut done_reading = false;
                    let mut io_failed = false;
                    loop {
                        match stream.read(&mut tmp) {
                            Ok(0) => {
                                done_reading = true;
                                progressed = true;
                                break;
                            }
                            Ok(n) => {
                                progressed = true;
                                buf.extend_from_slice(&tmp[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n")
                                    || buf.windows(2).any(|w| w == b"\n\n")
                                    || buf.len() >= 65536
                                {
                                    done_reading = true;
                                    break;
                                }
                            }
                            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                            Err(e) => {
                                if first_io_err.is_none() {
                                    first_io_err = Some(format!("read failed: {e}"));
                                }
                                io_failed = true;
                                break;
                            }
                        }
                    }
                    if io_failed {
                        continue;
                    }
                    if done_reading {
                        let req_text = String::from_utf8_lossy(&buf);
                        let first_line = req_text.lines().next().unwrap_or("").trim();
                        let mut parts = first_line.split_whitespace();
                        let method = parts.next().unwrap_or("GET").to_string();
                        let path = parts.next().unwrap_or("/").to_string();
                        let worker = make_worker();
                        let (tx, rx) = mpsc::channel();
                        std::thread::spawn(move || {
                            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                worker(method, path)
                            }));
                            let mapped = match res {
                                Ok(Ok(body)) => Ok(Ok(body)),
                                Ok(Err(rt_err)) => Err(rt_err),
                                Err(_) => Err(RuntimeError::with_span(
                                    RuntimeErrorKind::ControlFlowError,
                                    "async_io.http_serve worker panicked",
                                    span,
                                )),
                            };
                            let _ = tx.send(mapped);
                        });
                        next_conns.push(AsyncConn::Handling { stream, rx });
                    } else {
                        next_conns.push(AsyncConn::Reading { stream, buf });
                    }
                }
                AsyncConn::Handling { stream, rx } => match rx.try_recv() {
                    Ok(Ok(Ok(body))) => {
                        progressed = true;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .into_bytes();
                        next_conns.push(AsyncConn::Writing {
                            stream,
                            resp,
                            written: 0,
                        });
                    }
                    Ok(Ok(Err(io_err))) => {
                        progressed = true;
                        if first_io_err.is_none() {
                            first_io_err = Some(io_err);
                        }
                    }
                    Ok(Err(rt_err)) => {
                        progressed = true;
                        if first_rt_err.is_none() {
                            first_rt_err = Some(rt_err);
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        next_conns.push(AsyncConn::Handling { stream, rx });
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        progressed = true;
                        if first_rt_err.is_none() {
                            first_rt_err = Some(RuntimeError::with_span(
                                RuntimeErrorKind::ControlFlowError,
                                "async_io.http_serve worker channel disconnected",
                                span,
                            ));
                        }
                    }
                },
                AsyncConn::Writing {
                    mut stream,
                    resp,
                    mut written,
                } => {
                    let mut finished = false;
                    let mut failed = false;
                    while written < resp.len() {
                        match stream.write(&resp[written..]) {
                            Ok(0) => {
                                failed = true;
                                break;
                            }
                            Ok(n) => {
                                progressed = true;
                                written += n;
                            }
                            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                            Err(e) => {
                                if first_io_err.is_none() {
                                    first_io_err = Some(format!("write failed: {e}"));
                                }
                                failed = true;
                                break;
                            }
                        }
                    }
                    if written >= resp.len() {
                        let _ = stream.flush();
                        served += 1;
                        finished = true;
                    }
                    if !finished && !failed {
                        next_conns.push(AsyncConn::Writing {
                            stream,
                            resp,
                            written,
                        });
                    }
                }
            }
        }
        conns = next_conns;
        if !progressed && (accepted < max_req || !conns.is_empty()) {
            std::thread::sleep(Duration::from_micros(250));
        }
    }

    if let Some(err) = first_rt_err {
        return Err(err);
    }
    if let Some(err) = first_io_err {
        return Ok(Err(err));
    }
    Ok(Ok(served))
}

pub fn http_request_raw(
    method: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: &str,
    nonblocking: bool,
) -> Result<(u16, String), String> {
    if let Some(rest) = url.strip_prefix("http://") {
        let (host_port, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        if host_port.is_empty() {
            return Err(format!("missing host in URL `{url}`"));
        }
        let addr_str = if host_port.contains(':') {
            host_port.to_string()
        } else {
            format!("{host_port}:80")
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        let addr = addr_str
            .to_socket_addrs()
            .map_err(|e| format!("failed to resolve `{addr_str}`: {e}"))?
            .next()
            .ok_or_else(|| format!("no socket address found for `{addr_str}`"))?;
        let mut stream = loop {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
                Ok(s) => break s,
                Err(e)
                    if nonblocking
                        && Instant::now() < deadline
                        && e.kind() == ErrorKind::ConnectionRefused =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(format!("TCP connect failed for `{addr}`: {e}")),
            }
        };
        if nonblocking {
            stream
                .set_nonblocking(true)
                .map_err(|e| format!("set_nonblocking failed: {e}"))?;
        } else {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
        }
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host_port}\r\n");
        let mut has_conn = false;
        let mut has_len = false;
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("connection") {
                has_conn = true;
            }
            if k.eq_ignore_ascii_case("content-length") {
                has_len = true;
            }
            let _ = write!(req, "{k}: {v}\r\n");
        }
        if !has_len && !body.is_empty() {
            let _ = write!(req, "Content-Length: {}\r\n", body.len());
        }
        if !has_conn {
            req.push_str("Connection: close\r\n");
        }
        req.push_str("\r\n");
        let mut payload = req.into_bytes();
        payload.extend_from_slice(body.as_bytes());
        let mut written = 0usize;
        while written < payload.len() {
            match stream.write(&payload[written..]) {
                Ok(0) => return Err("unexpected EOF writing HTTP request".to_string()),
                Ok(n) => written += n,
                Err(e) if nonblocking && e.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err("timed out writing HTTP request".to_string());
                    }
                    std::thread::sleep(Duration::from_micros(250));
                }
                Err(e) => return Err(format!("failed writing HTTP request: {e}")),
            }
        }
        let _ = stream.flush();

        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if nonblocking && e.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err("timed out reading HTTP response".to_string());
                    }
                    std::thread::sleep(Duration::from_micros(250));
                }
                Err(e) => return Err(format!("failed reading HTTP response: {e}")),
            }
        }
        let raw = String::from_utf8_lossy(&buf);
        let (head, resp_body) = if let Some(idx) = raw.find("\r\n\r\n") {
            (&raw[..idx], raw[idx + 4..].to_string())
        } else if let Some(idx) = raw.find("\n\n") {
            (&raw[..idx], raw[idx + 2..].to_string())
        } else {
            return Err("malformed HTTP response (missing header separator)".to_string());
        };
        let status_line = head.lines().next().unwrap_or("");
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(200);
        return Ok((status, resp_body));
    }

    if url.starts_with("https://") {
        let mut cmd = Command::new("curl");
        cmd.args([
            "--silent",
            "--show-error",
            "--location",
            "--max-time",
            "30",
            "-X",
            method,
        ]);
        for (k, v) in headers {
            cmd.arg("-H").arg(format!("{k}: {v}"));
        }
        if !body.is_empty() {
            cmd.args(["--data-binary", "@-"]);
        }
        cmd.args(["-w", "\n__VITRO_HTTP_STATUS__:%{http_code}", "--", url]);
        if !body.is_empty() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn `curl` for HTTPS request: {e}"))?;
        if !body.is_empty()
            && let Some(mut stdin) = child.stdin.take()
        {
            stdin
                .write_all(body.as_bytes())
                .map_err(|e| format!("failed writing body to curl stdin: {e}"))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("failed waiting on curl: {e}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                format!("HTTPS request failed with status {:?}", out.status.code())
            } else {
                stderr
            });
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let marker = "\n__VITRO_HTTP_STATUS__:";
        if let Some(pos) = stdout.rfind(marker) {
            let resp_body = stdout[..pos].to_string();
            let code_str = stdout[pos + marker.len()..].trim();
            let status = code_str.parse::<u16>().unwrap_or(200);
            return Ok((status, resp_body));
        }
        return Ok((200, stdout.into_owned()));
    }

    Err(format!(
        "unsupported URL scheme (expected http:// or https://): `{url}`"
    ))
}

pub fn bind_sqlite_params(sql: &str, params: &[String]) -> Result<String, String> {
    let mut out = String::with_capacity(sql.len() + params.len() * 8);
    let mut chars = sql.chars().peekable();
    let mut in_single_quote = false;
    let mut param_idx = 0usize;

    while let Some(ch) = chars.next() {
        if in_single_quote {
            out.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.push(chars.next().unwrap());
                } else {
                    in_single_quote = false;
                }
            }
        } else if ch == '\'' {
            in_single_quote = true;
            out.push(ch);
        } else if ch == '?' {
            let Some(val) = params.get(param_idx) else {
                return Err(format!(
                    "SQL parameter count mismatch: more `?` placeholders than {} provided parameter(s)",
                    params.len()
                ));
            };
            param_idx += 1;
            out.push('\'');
            for vch in val.chars() {
                if vch == '\'' {
                    out.push_str("''");
                } else {
                    out.push(vch);
                }
            }
            out.push('\'');
        } else {
            out.push(ch);
        }
    }
    if param_idx != params.len() {
        return Err(format!(
            "SQL parameter count mismatch: found {param_idx} `?` placeholder(s), provided {}",
            params.len()
        ));
    }
    Ok(out)
}

fn run_sqlite_cli(db_path: &str, script: &str, json_mode: bool) -> Result<String, String> {
    let mut cmd = Command::new("sqlite3");
    if json_mode {
        cmd.arg("-json");
    }
    cmd.args(["-bail", "-cmd", ".timeout 5000", db_path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn `sqlite3`: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(script.as_bytes())
            .map_err(|e| format!("failed writing SQL to sqlite3: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("failed waiting on sqlite3: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("sqlite3 exited with status {:?}", out.status.code())
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn sqlite_exec_impl(db_path: &str, sql: &str, params: Option<&[String]>) -> Result<i64, String> {
    let bound = match params {
        Some(p) => bind_sqlite_params(sql, p)?,
        None => sql.to_string(),
    };
    let trimmed = bound.trim_end().trim_end_matches(';');
    let script = format!("{trimmed};\nSELECT changes();\n");
    let stdout = run_sqlite_cli(db_path, &script, false)?;
    let last_line = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .unwrap_or("0");
    Ok(last_line.parse::<i64>().unwrap_or(0))
}

pub fn sqlite_query_impl(
    db_path: &str,
    sql: &str,
    params: Option<&[String]>,
) -> Result<Vec<BTreeMap<String, String>>, String> {
    let bound = match params {
        Some(p) => bind_sqlite_params(sql, p)?,
        None => sql.to_string(),
    };
    let trimmed = bound.trim_end().trim_end_matches(';');
    let script = format!("{trimmed};\n");
    let stdout = run_sqlite_cli(db_path, &script, true)?;
    let trimmed_out = stdout.trim();
    if trimmed_out.is_empty() {
        return Ok(Vec::new());
    }
    let json = parse_json(trimmed_out).map_err(|e| e.message)?;
    let JsonValue::Array(rows) = json else {
        return Err("expected JSON array from sqlite3 -json".to_string());
    };
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let JsonValue::Object(obj) = row else {
            return Err("expected JSON object row from sqlite3 -json".to_string());
        };
        let mut map = BTreeMap::new();
        for (k, v) in obj {
            let s = match v {
                JsonValue::String(s) => s,
                JsonValue::Int(i) => i.to_string(),
                JsonValue::Float(f) => f.to_string(),
                JsonValue::Bool(b) => b.to_string(),
                JsonValue::Null => "null".to_string(),
                other => other.to_compact_string(),
            };
            map.insert(k, s);
        }
        result.push(map);
    }
    Ok(result)
}

#[derive(Debug)]
struct PgUrl {
    host: String,
    port: u16,
    user: String,
    password: String,
    database: String,
}

fn parse_pg_url(url: &str) -> Result<PgUrl, String> {
    let rest = url
        .strip_prefix("postgres://")
        .or_else(|| url.strip_prefix("postgresql://"))
        .ok_or_else(|| format!("invalid PostgreSQL URL scheme (expected postgres://): `{url}`"))?;
    let (without_query, _query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, db_part) = without_query.split_once('/').unwrap_or((without_query, "postgres"));
    let database = if db_part.is_empty() { "postgres" } else { db_part }.to_string();
    let (auth, host_port) = match authority.rsplit_once('@') {
        Some((a, h)) => (Some(a), h),
        None => (None, authority),
    };
    let (user, password) = match auth {
        Some(a) => match a.split_once(':') {
            Some((u, p)) => (u.to_string(), p.to_string()),
            None => (a.to_string(), String::new()),
        },
        None => ("postgres".to_string(), String::new()),
    };
    if host_port.is_empty() {
        return Err(format!("missing host in PostgreSQL URL `{url}`"));
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => {
            let parsed_port = p
                .parse::<u16>()
                .map_err(|_| format!("invalid PostgreSQL port `{p}`"))?;
            (h.to_string(), parsed_port)
        }
        None => (host_port.to_string(), 5432),
    };
    Ok(PgUrl {
        host,
        port,
        user,
        password,
        database,
    })
}

fn md5_digest(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20,
        5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    let orig_bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(input.len() + 64);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&orig_bit_len.to_le_bytes());

    let (chunks, _) = msg.as_chunks::<64>();
    for chunk in chunks {
        let mut m = [0u32; 16];
        for i in 0..16 {
            m[i] = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(K[i])
                    .wrapping_add(m[g])
                    .rotate_left(S[i]),
            );
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn pg_md5_password(user: &str, password: &str, salt: [u8; 4]) -> String {
    let mut inner_input = Vec::with_capacity(password.len() + user.len());
    inner_input.extend_from_slice(password.as_bytes());
    inner_input.extend_from_slice(user.as_bytes());
    let inner_hex = hex_lower(&md5_digest(&inner_input));

    let mut outer_input = Vec::with_capacity(inner_hex.len() + 4);
    outer_input.extend_from_slice(inner_hex.as_bytes());
    outer_input.extend_from_slice(&salt);
    let outer_hex = hex_lower(&md5_digest(&outer_input));
    format!("md5{outer_hex}")
}

fn pg_write_msg(stream: &mut TcpStream, tag: Option<u8>, body: &[u8]) -> Result<(), String> {
    let total_len = (body.len() + 4) as i32;
    let mut pkt = Vec::with_capacity(body.len() + 5);
    if let Some(t) = tag {
        pkt.push(t);
    }
    pkt.extend_from_slice(&total_len.to_be_bytes());
    pkt.extend_from_slice(body);
    stream
        .write_all(&pkt)
        .map_err(|e| format!("PostgreSQL write error: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("PostgreSQL flush error: {e}"))
}

fn pg_read_msg(stream: &mut TcpStream) -> Result<(u8, Vec<u8>), String> {
    let mut hdr = [0u8; 5];
    stream
        .read_exact(&mut hdr)
        .map_err(|e| format!("PostgreSQL read header error: {e}"))?;
    let tag = hdr[0];
    let len = i32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]);
    if len < 4 {
        return Err(format!("invalid PostgreSQL message length {len}"));
    }
    let body_len = (len - 4) as usize;
    let mut body = vec![0u8; body_len];
    if body_len > 0 {
        stream
            .read_exact(&mut body)
            .map_err(|e| format!("PostgreSQL read body error: {e}"))?;
    }
    Ok((tag, body))
}

fn pg_parse_error_message(body: &[u8]) -> String {
    let mut idx = 0usize;
    let mut msg = None;
    let mut detail = None;
    while idx < body.len() {
        let code = body[idx];
        idx += 1;
        if code == 0 {
            break;
        }
        let end = body[idx..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| idx + p)
            .unwrap_or(body.len());
        let val = String::from_utf8_lossy(&body[idx..end]).into_owned();
        if code == b'M' {
            msg = Some(val);
        } else if code == b'D' {
            detail = Some(val);
        }
        idx = (end + 1).min(body.len());
    }
    match (msg, detail) {
        (Some(m), Some(d)) => format!("PostgreSQL error: {m} ({d})"),
        (Some(m), None) => format!("PostgreSQL error: {m}"),
        _ => "PostgreSQL server error".to_string(),
    }
}

struct PgQueryResult {
    rows: Vec<BTreeMap<String, String>>,
    affected: i64,
}

fn pg_convert_placeholders(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len() + 8);
    let mut chars = sql.chars().peekable();
    let mut in_single_quote = false;
    let mut idx = 1usize;
    while let Some(ch) = chars.next() {
        if in_single_quote {
            out.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.push(chars.next().unwrap());
                } else {
                    in_single_quote = false;
                }
            }
        } else if ch == '\'' {
            in_single_quote = true;
            out.push(ch);
        } else if ch == '?' {
            let _ = write!(out, "${idx}");
            idx += 1;
        } else {
            out.push(ch);
        }
    }
    out
}

fn pg_run_query(
    conn_url: &str,
    sql: &str,
    params: Option<&[String]>,
) -> Result<PgQueryResult, String> {
    let cfg = parse_pg_url(conn_url)?;
    let addr_str = format!("{}:{}", cfg.host, cfg.port);
    let addr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("failed to resolve PostgreSQL `{addr_str}`: {e}"))?
        .next()
        .ok_or_else(|| format!("no socket address found for `{addr_str}`"))?;

    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
        .map_err(|e| format!("PostgreSQL TCP connect `{addr}` failed: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

    let mut startup = Vec::new();
    startup.extend_from_slice(&196608_i32.to_be_bytes());
    startup.extend_from_slice(b"user\0");
    startup.extend_from_slice(cfg.user.as_bytes());
    startup.push(0);
    startup.extend_from_slice(b"database\0");
    startup.extend_from_slice(cfg.database.as_bytes());
    startup.push(0);
    startup.push(0);
    pg_write_msg(&mut stream, None, &startup)?;

    loop {
        let (tag, body) = pg_read_msg(&mut stream)?;
        match tag {
            b'R' => {
                if body.len() < 4 {
                    return Err("malformed PostgreSQL auth packet".to_string());
                }
                let auth_code = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
                match auth_code {
                    0 => {}
                    3 => {
                        let mut p = cfg.password.as_bytes().to_vec();
                        p.push(0);
                        pg_write_msg(&mut stream, Some(b'p'), &p)?;
                    }
                    5 => {
                        if body.len() < 8 {
                            return Err("missing MD5 salt from PostgreSQL server".to_string());
                        }
                        let salt = [body[4], body[5], body[6], body[7]];
                        let hashed = pg_md5_password(&cfg.user, &cfg.password, salt);
                        let mut p = hashed.into_bytes();
                        p.push(0);
                        pg_write_msg(&mut stream, Some(b'p'), &p)?;
                    }
                    other => {
                        return Err(format!(
                            "unsupported PostgreSQL authentication scheme code {other} (supports trust/password/md5)"
                        ));
                    }
                }
            }
            b'Z' => break,
            b'E' => return Err(pg_parse_error_message(&body)),
            _ => {}
        }
    }

    if let Some(param_vals) = params {
        let converted = pg_convert_placeholders(sql);
        let mut parse_body = Vec::new();
        parse_body.push(0); // unnamed prepared statement
        parse_body.extend_from_slice(converted.as_bytes());
        parse_body.push(0);
        parse_body.extend_from_slice(&0_i16.to_be_bytes());
        pg_write_msg(&mut stream, Some(b'P'), &parse_body)?;

        let mut bind_body = Vec::new();
        bind_body.push(0); // unnamed portal
        bind_body.push(0); // unnamed statement
        bind_body.extend_from_slice(&0_i16.to_be_bytes()); // text format for all params
        bind_body.extend_from_slice(&(param_vals.len() as i16).to_be_bytes());
        for p in param_vals {
            bind_body.extend_from_slice(&(p.len() as i32).to_be_bytes());
            bind_body.extend_from_slice(p.as_bytes());
        }
        bind_body.extend_from_slice(&0_i16.to_be_bytes()); // text format for all columns
        pg_write_msg(&mut stream, Some(b'B'), &bind_body)?;

        let desc_body = vec![b'P', 0];
        pg_write_msg(&mut stream, Some(b'D'), &desc_body)?;

        let mut exec_body = Vec::new();
        exec_body.push(0); // unnamed portal
        exec_body.extend_from_slice(&0_i32.to_be_bytes()); // unlimited rows
        pg_write_msg(&mut stream, Some(b'E'), &exec_body)?;
        pg_write_msg(&mut stream, Some(b'S'), &[])?;
    } else {
        let mut q_body = sql.as_bytes().to_vec();
        q_body.push(0);
        pg_write_msg(&mut stream, Some(b'Q'), &q_body)?;
    }

    let mut cols: Vec<String> = Vec::new();
    let mut rows: Vec<BTreeMap<String, String>> = Vec::new();
    let mut affected: i64 = 0;
    let mut server_err: Option<String> = None;

    loop {
        let (tag, body) = pg_read_msg(&mut stream)?;
        match tag {
            b'T' => {
                cols.clear();
                if body.len() >= 2 {
                    let count = i16::from_be_bytes([body[0], body[1]]) as usize;
                    let mut idx = 2usize;
                    for _ in 0..count {
                        let end = body[idx..]
                            .iter()
                            .position(|&b| b == 0)
                            .map(|p| idx + p)
                            .unwrap_or(body.len());
                        cols.push(String::from_utf8_lossy(&body[idx..end]).into_owned());
                        idx = (end + 1 + 18).min(body.len());
                    }
                }
            }
            b'D' => {
                if body.len() >= 2 {
                    let count = i16::from_be_bytes([body[0], body[1]]) as usize;
                    let mut idx = 2usize;
                    let mut row = BTreeMap::new();
                    for col_idx in 0..count {
                        if idx + 4 > body.len() {
                            break;
                        }
                        let len = i32::from_be_bytes([
                            body[idx],
                            body[idx + 1],
                            body[idx + 2],
                            body[idx + 3],
                        ]);
                        idx += 4;
                        let col_name = cols
                            .get(col_idx)
                            .cloned()
                            .unwrap_or_else(|| format!("col_{col_idx}"));
                        if len < 0 {
                            row.insert(col_name, "null".to_string());
                        } else {
                            let end = (idx + len as usize).min(body.len());
                            let val = String::from_utf8_lossy(&body[idx..end]).into_owned();
                            idx = end;
                            row.insert(col_name, val);
                        }
                    }
                    rows.push(row);
                }
            }
            b'C' => {
                let text = String::from_utf8_lossy(
                    body.strip_suffix(&[0]).unwrap_or(&body),
                )
                .into_owned();
                if let Some(last) = text.split_whitespace().last()
                    && let Ok(n) = last.parse::<i64>()
                {
                    affected = n;
                }
            }
            b'E' => {
                if server_err.is_none() {
                    server_err = Some(pg_parse_error_message(&body));
                }
            }
            b'Z' => break,
            _ => {}
        }
    }

    let _ = pg_write_msg(&mut stream, Some(b'X'), &[]);
    if let Some(err) = server_err {
        return Err(err);
    }
    Ok(PgQueryResult { rows, affected })
}

pub fn pg_exec_impl(conn_url: &str, sql: &str, params: Option<&[String]>) -> Result<i64, String> {
    Ok(pg_run_query(conn_url, sql, params)?.affected)
}

pub fn pg_query_impl(
    conn_url: &str,
    sql: &str,
    params: Option<&[String]>,
) -> Result<Vec<BTreeMap<String, String>>, String> {
    Ok(pg_run_query(conn_url, sql, params)?.rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_fips_180_4_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
