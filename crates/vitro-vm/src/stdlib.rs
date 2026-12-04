use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use vitro_syntax::Span;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::json::{JsonValue, parse_json};
use crate::reactor::{Interest, global_reactor, set_fd_nonblocking};
use crate::regex_nfa::Nfa;
use crate::value::{FutureHandle, Value};

#[cfg(unix)]
use std::os::unix::io::AsRawFd;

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

/// Computes the standard FIPS 180-4 SHA-256 digest as 32 raw bytes.
pub fn sha256_bytes(input: &[u8]) -> [u8; 32] {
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

    let mut digest = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// Computes the standard FIPS 180-4 SHA-256 digest as a 64-character lowercase hex string.
pub fn sha256_hex(input: &[u8]) -> String {
    let digest = sha256_bytes(input);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn is_builtin_cap_method(cap: &str, method: &str) -> bool {
    matches!(
        (cap, method),
        ("io", "println")
            | ("sys_clock", "now_ms")
            | (
                "fs",
                "read_text"
                    | "write_text"
                    | "exists"
                    | "read_bytes"
                    | "read_range"
                    | "write_bytes"
                    | "append_bytes"
                    | "sync"
            )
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
            | (
                "bits",
                "and" | "or" | "xor" | "not" | "shl" | "shr" | "u32_be" | "put_u32_be"
            )
            | (
                "tcp",
                "listen"
                    | "local_addr"
                    | "accept"
                    | "connect"
                    | "read"
                    | "write"
                    | "close"
                    | "listen_unix"
                    | "connect_unix"
                    | "accept_async"
                    | "read_async"
                    | "write_async"
            )
            | (
                "crypto",
                "hmac_sha256"
                    | "hmac_sha256_hex"
                    | "constant_time_eq"
                    | "base64_encode"
                    | "base64_decode"
                    | "base64url_encode"
                    | "base64url_decode"
                    | "jwt_sign_hs256"
                    | "jwt_verify_hs256"
                    | "aead_encrypt"
                    | "aead_decrypt"
                    | "random_bytes"
            )
            | ("tls", "connect" | "connect_mtls" | "read" | "write" | "close")
            | (
                "proto",
                "encode_varint"
                    | "decode_varint"
                    | "encode_field_varint"
                    | "encode_field_bytes"
                    | "encode_field_string"
                    | "decode_fields"
                    | "grpc_frame"
                    | "grpc_unframe"
                    | "ws_encode_frame"
                    | "ws_decode_frame"
            )
            | ("compress", "lz4_compress" | "lz4_decompress" | "crc32")
            | ("regex", "is_match" | "find" | "find_all" | "replace_all")
            | ("time", "format_rfc3339" | "parse_rfc3339" | "add_ms" | "diff_ms")
            | (
                "otel",
                "span_start" | "span_end" | "metric_inc" | "metric_gauge" | "export_json"
            )
            | ("sys", "pid" | "install_signal_trap" | "signal_triggered")
            | ("ffi", "call_c" | "call_c_bytes" | "exec_plugin")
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
                    | "with_timeout"
                    | "select_index"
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

pub fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

pub fn hex_decode(hex: &str) -> Result<Vec<u8>, String> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("hex string must have even length".to_string());
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let (pairs, _) = bytes.as_chunks::<2>();
    for pair in pairs {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("invalid hex character `{}`", b as char)),
    }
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

// ---------------------------------------------------------------------------
// TCP & Unix Domain Sockets
// ---------------------------------------------------------------------------

struct ListenerEntry<L> {
    listener: L,
    closed: AtomicBool,
}

#[derive(Clone)]
enum SocketHandle {
    TcpListener(Arc<ListenerEntry<TcpListener>>),
    TcpStream(Arc<Mutex<TcpStream>>),
    #[cfg(unix)]
    UnixListener(Arc<ListenerEntry<std::os::unix::net::UnixListener>>),
    #[cfg(unix)]
    UnixStream(Arc<Mutex<std::os::unix::net::UnixStream>>),
}

static NEXT_SOCKET_ID: AtomicI64 = AtomicI64::new(1);

fn socket_registry() -> &'static Mutex<HashMap<i64, SocketHandle>> {
    static REGISTRY: OnceLock<Mutex<HashMap<i64, SocketHandle>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_socket(handle: SocketHandle) -> i64 {
    let id = NEXT_SOCKET_ID.fetch_add(1, AtomicOrdering::Relaxed);
    let mut guard = socket_registry().lock().unwrap_or_else(|p| p.into_inner());
    guard.insert(id, handle);
    id
}

fn get_socket(id: i64) -> Result<SocketHandle, String> {
    let guard = socket_registry().lock().unwrap_or_else(|p| p.into_inner());
    guard
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("unknown socket handle {id}"))
}

pub fn tcp_listen(addr: &str) -> Result<i64, String> {
    let listener =
        TcpListener::bind(addr).map_err(|e| format!("tcp.listen `{addr}` failed: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("tcp.listen set_nonblocking failed: {e}"))?;
    let id = register_socket(SocketHandle::TcpListener(Arc::new(ListenerEntry {
        listener,
        closed: AtomicBool::new(false),
    })));
    Ok(id)
}

pub fn tcp_local_addr(listener_id: i64) -> Result<String, String> {
    match get_socket(listener_id)? {
        SocketHandle::TcpListener(entry) => entry
            .listener
            .local_addr()
            .map(|a| a.to_string())
            .map_err(|e| format!("tcp.local_addr failed: {e}")),
        SocketHandle::TcpStream(stream) => {
            let guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .local_addr()
                .map(|a| a.to_string())
                .map_err(|e| format!("tcp.local_addr failed: {e}"))
        }
        #[cfg(unix)]
        SocketHandle::UnixListener(entry) => {
            let addr = entry
                .listener
                .local_addr()
                .map_err(|e| format!("tcp.local_addr failed: {e}"))?;
            Ok(addr
                .as_pathname()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "<unix-listener>".to_string()))
        }
        #[cfg(unix)]
        SocketHandle::UnixStream(stream) => {
            let guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            let addr = guard
                .local_addr()
                .map_err(|e| format!("tcp.local_addr failed: {e}"))?;
            Ok(addr
                .as_pathname()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "<unix-stream>".to_string()))
        }
    }
}

pub fn tcp_accept(listener_id: i64, timeout_ms: i64) -> Result<i64, String> {
    let handle = get_socket(listener_id)?;
    let deadline = if timeout_ms > 0 {
        Some(Instant::now() + Duration::from_millis(timeout_ms as u64))
    } else {
        None
    };

    match handle {
        SocketHandle::TcpListener(entry) => loop {
            if entry.closed.load(AtomicOrdering::Acquire) {
                return Err("tcp.accept failed: listener closed".to_string());
            }
            match entry.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    return Ok(register_socket(SocketHandle::TcpStream(Arc::new(
                        Mutex::new(stream),
                    ))));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if timeout_ms == 0 || deadline.is_some_and(|d| Instant::now() >= d) {
                        return Err("tcp.accept timed out".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(format!("tcp.accept failed: {e}")),
            }
        },
        #[cfg(unix)]
        SocketHandle::UnixListener(entry) => loop {
            if entry.closed.load(AtomicOrdering::Acquire) {
                return Err("tcp.accept failed: unix listener closed".to_string());
            }
            match entry.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    return Ok(register_socket(SocketHandle::UnixStream(Arc::new(
                        Mutex::new(stream),
                    ))));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if timeout_ms == 0 || deadline.is_some_and(|d| Instant::now() >= d) {
                        return Err("tcp.accept timed out".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(format!("tcp.accept failed: {e}")),
            }
        },
        _ => Err(format!("handle {listener_id} is not a listener")),
    }
}

pub fn tcp_connect(addr: &str, timeout_ms: i64) -> Result<i64, String> {
    let stream = if timeout_ms >= 0 {
        let addrs: Vec<_> = addr
            .to_socket_addrs()
            .map_err(|e| format!("tcp.connect failed resolving `{addr}`: {e}"))?
            .collect();
        if addrs.is_empty() {
            return Err(format!("tcp.connect found no addresses for `{addr}`"));
        }
        let dur = Duration::from_millis((timeout_ms as u64).max(1));
        let mut last_err = None;
        let mut connected = None;
        for sa in addrs {
            match TcpStream::connect_timeout(&sa, dur) {
                Ok(s) => {
                    connected = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        match connected {
            Some(s) => s,
            None => {
                let err = last_err.map(|e| e.to_string()).unwrap_or_default();
                return Err(format!("tcp.connect `{addr}` failed: {err}"));
            }
        }
    } else {
        TcpStream::connect(addr).map_err(|e| format!("tcp.connect `{addr}` failed: {e}"))?
    };
    let _ = stream.set_nonblocking(false);
    Ok(register_socket(SocketHandle::TcpStream(Arc::new(
        Mutex::new(stream),
    ))))
}

pub fn tcp_read(conn_id: i64, max_bytes: i64) -> Result<Vec<u8>, String> {
    if max_bytes < 0 {
        return Err(format!("tcp.read max_bytes must be >= 0, got {max_bytes}"));
    }
    if max_bytes == 0 {
        return Ok(Vec::new());
    }
    let cap = (max_bytes as usize).min(16 * 1024 * 1024);
    let mut buf = vec![0u8; cap];
    match get_socket(conn_id)? {
        SocketHandle::TcpStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            #[cfg(unix)]
            let _ = set_fd_nonblocking(guard.as_raw_fd(), false);
            let n = guard
                .read(&mut buf)
                .map_err(|e| format!("tcp.read failed: {e}"))?;
            buf.truncate(n);
            Ok(buf)
        }
        #[cfg(unix)]
        SocketHandle::UnixStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            let _ = set_fd_nonblocking(guard.as_raw_fd(), false);
            let n = guard
                .read(&mut buf)
                .map_err(|e| format!("tcp.read failed: {e}"))?;
            buf.truncate(n);
            Ok(buf)
        }
        _ => Err(format!("handle {conn_id} is not a connected stream")),
    }
}

pub fn tcp_write(conn_id: i64, data: &[u8]) -> Result<i64, String> {
    match get_socket(conn_id)? {
        SocketHandle::TcpStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            #[cfg(unix)]
            let _ = set_fd_nonblocking(guard.as_raw_fd(), false);
            guard
                .write_all(data)
                .map_err(|e| format!("tcp.write failed: {e}"))?;
            guard.flush().map_err(|e| format!("tcp.write flush failed: {e}"))?;
            Ok(data.len() as i64)
        }
        #[cfg(unix)]
        SocketHandle::UnixStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            let _ = set_fd_nonblocking(guard.as_raw_fd(), false);
            guard
                .write_all(data)
                .map_err(|e| format!("tcp.write failed: {e}"))?;
            guard.flush().map_err(|e| format!("tcp.write flush failed: {e}"))?;
            Ok(data.len() as i64)
        }
        _ => Err(format!("handle {conn_id} is not a connected stream")),
    }
}

pub fn tcp_close(handle_id: i64) -> Result<(), String> {
    let removed = {
        let mut guard = socket_registry().lock().unwrap_or_else(|p| p.into_inner());
        guard.remove(&handle_id)
    };
    match removed {
        Some(SocketHandle::TcpListener(entry)) => {
            entry.closed.store(true, AtomicOrdering::Release);
            #[cfg(unix)]
            global_reactor().cancel_fd(entry.listener.as_raw_fd());
            Ok(())
        }
        Some(SocketHandle::TcpStream(stream)) => {
            if let Ok(guard) = stream.lock() {
                #[cfg(unix)]
                global_reactor().cancel_fd(guard.as_raw_fd());
                let _ = guard.shutdown(Shutdown::Both);
            }
            Ok(())
        }
        #[cfg(unix)]
        Some(SocketHandle::UnixListener(entry)) => {
            entry.closed.store(true, AtomicOrdering::Release);
            global_reactor().cancel_fd(entry.listener.as_raw_fd());
            Ok(())
        }
        #[cfg(unix)]
        Some(SocketHandle::UnixStream(stream)) => {
            if let Ok(guard) = stream.lock() {
                global_reactor().cancel_fd(guard.as_raw_fd());
                let _ = guard.shutdown(Shutdown::Both);
            }
            Ok(())
        }
        None => Err(format!("unknown socket handle {handle_id}")),
    }
}

fn resolve_future_result(fut: &FutureHandle, res: Result<Value, String>) {
    let wrapped = match res {
        Ok(v) => Ok(Box::new(v)),
        Err(e) => Err(Box::new(Value::String(e))),
    };
    fut.resolve(Ok(Value::Result(wrapped)));
}

pub fn tcp_accept_async(listener_id: i64) -> FutureHandle {
    let fut = FutureHandle::new_pending();
    drive_accept_async(listener_id, fut.clone());
    fut
}

fn drive_accept_async(listener_id: i64, fut: FutureHandle) {
    let handle = match get_socket(listener_id) {
        Ok(h) => h,
        Err(e) => {
            resolve_future_result(&fut, Err(e));
            return;
        }
    };
    match handle {
        SocketHandle::TcpListener(entry) => {
            if entry.closed.load(AtomicOrdering::Acquire) {
                resolve_future_result(
                    &fut,
                    Err("tcp.accept_async failed: listener closed".to_string()),
                );
                return;
            }
            #[cfg(unix)]
            if let Err(e) = set_fd_nonblocking(entry.listener.as_raw_fd(), true) {
                resolve_future_result(&fut, Err(e));
                return;
            }
            match entry.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let conn_id =
                        register_socket(SocketHandle::TcpStream(Arc::new(Mutex::new(stream))));
                    resolve_future_result(&fut, Ok(Value::Int(conn_id)));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    #[cfg(unix)]
                    let fd = entry.listener.as_raw_fd();
                    #[cfg(not(unix))]
                    let fd = 0;
                    global_reactor().register_oneshot(fd, Interest::Read, move |res| match res {
                        Ok(()) => drive_accept_async(listener_id, fut),
                        Err(err) => resolve_future_result(&fut, Err(err)),
                    });
                }
                Err(e) => resolve_future_result(&fut, Err(format!("tcp.accept_async failed: {e}"))),
            }
        }
        #[cfg(unix)]
        SocketHandle::UnixListener(entry) => {
            if entry.closed.load(AtomicOrdering::Acquire) {
                resolve_future_result(
                    &fut,
                    Err("tcp.accept_async failed: unix listener closed".to_string()),
                );
                return;
            }
            if let Err(e) = set_fd_nonblocking(entry.listener.as_raw_fd(), true) {
                resolve_future_result(&fut, Err(e));
                return;
            }
            match entry.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let conn_id =
                        register_socket(SocketHandle::UnixStream(Arc::new(Mutex::new(stream))));
                    resolve_future_result(&fut, Ok(Value::Int(conn_id)));
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    let fd = entry.listener.as_raw_fd();
                    global_reactor().register_oneshot(fd, Interest::Read, move |res| match res {
                        Ok(()) => drive_accept_async(listener_id, fut),
                        Err(err) => resolve_future_result(&fut, Err(err)),
                    });
                }
                Err(e) => resolve_future_result(&fut, Err(format!("tcp.accept_async failed: {e}"))),
            }
        }
        _ => resolve_future_result(&fut, Err(format!("handle {listener_id} is not a listener"))),
    }
}

pub fn tcp_read_async(conn_id: i64, max_bytes: i64) -> FutureHandle {
    let fut = FutureHandle::new_pending();
    if max_bytes < 0 {
        resolve_future_result(
            &fut,
            Err(format!("tcp.read_async max_bytes must be >= 0, got {max_bytes}")),
        );
        return fut;
    }
    if max_bytes == 0 {
        resolve_future_result(&fut, Ok(Value::bytes(Vec::new())));
        return fut;
    }
    let cap = (max_bytes as usize).min(16 * 1024 * 1024);
    drive_read_async(conn_id, cap, fut.clone());
    fut
}

fn drive_read_async(conn_id: i64, cap: usize, fut: FutureHandle) {
    let handle = match get_socket(conn_id) {
        Ok(h) => h,
        Err(e) => {
            resolve_future_result(&fut, Err(e));
            return;
        }
    };
    let mut buf = vec![0u8; cap];
    enum ReadAttempt {
        Done(Vec<u8>),
        WouldBlock(i32),
        Err(String),
    }

    let attempt = match handle {
        SocketHandle::TcpStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            #[cfg(unix)]
            let fd = {
                let raw = guard.as_raw_fd();
                if let Err(e) = set_fd_nonblocking(raw, true) {
                    resolve_future_result(&fut, Err(e));
                    return;
                }
                raw
            };
            #[cfg(not(unix))]
            let fd = 0;
            loop {
                match guard.read(&mut buf) {
                    Ok(n) => {
                        buf.truncate(n);
                        break ReadAttempt::Done(buf);
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        break ReadAttempt::WouldBlock(fd);
                    }
                    Err(e) => break ReadAttempt::Err(format!("tcp.read_async failed: {e}")),
                }
            }
        }
        #[cfg(unix)]
        SocketHandle::UnixStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            let fd = guard.as_raw_fd();
            if let Err(e) = set_fd_nonblocking(fd, true) {
                resolve_future_result(&fut, Err(e));
                return;
            }
            loop {
                match guard.read(&mut buf) {
                    Ok(n) => {
                        buf.truncate(n);
                        break ReadAttempt::Done(buf);
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        break ReadAttempt::WouldBlock(fd);
                    }
                    Err(e) => break ReadAttempt::Err(format!("tcp.read_async failed: {e}")),
                }
            }
        }
        _ => ReadAttempt::Err(format!("handle {conn_id} is not a connected stream")),
    };

    match attempt {
        ReadAttempt::Done(data) => resolve_future_result(&fut, Ok(Value::bytes(data))),
        ReadAttempt::WouldBlock(fd) => {
            global_reactor().register_oneshot(fd, Interest::Read, move |res| match res {
                Ok(()) => drive_read_async(conn_id, cap, fut),
                Err(err) => resolve_future_result(&fut, Err(err)),
            });
        }
        ReadAttempt::Err(e) => resolve_future_result(&fut, Err(e)),
    }
}

pub fn tcp_write_async(conn_id: i64, data: Vec<u8>) -> FutureHandle {
    let fut = FutureHandle::new_pending();
    if data.is_empty() {
        resolve_future_result(&fut, Ok(Value::Int(0)));
        return fut;
    }
    drive_write_async(conn_id, data, 0, fut.clone());
    fut
}

fn drive_write_async(conn_id: i64, data: Vec<u8>, mut offset: usize, fut: FutureHandle) {
    let handle = match get_socket(conn_id) {
        Ok(h) => h,
        Err(e) => {
            resolve_future_result(&fut, Err(e));
            return;
        }
    };
    enum WriteAttempt {
        Done(usize),
        WouldBlock(i32, usize),
        Err(String),
    }

    let attempt = match handle {
        SocketHandle::TcpStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            #[cfg(unix)]
            let fd = {
                let raw = guard.as_raw_fd();
                if let Err(e) = set_fd_nonblocking(raw, true) {
                    resolve_future_result(&fut, Err(e));
                    return;
                }
                raw
            };
            #[cfg(not(unix))]
            let fd = 0;
            loop {
                if offset >= data.len() {
                    break WriteAttempt::Done(data.len());
                }
                match guard.write(&data[offset..]) {
                    Ok(0) => {
                        break WriteAttempt::Err(
                            "tcp.write_async failed: write returned 0 bytes".to_string(),
                        );
                    }
                    Ok(n) => {
                        offset += n;
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        break WriteAttempt::WouldBlock(fd, offset);
                    }
                    Err(e) => break WriteAttempt::Err(format!("tcp.write_async failed: {e}")),
                }
            }
        }
        #[cfg(unix)]
        SocketHandle::UnixStream(stream) => {
            let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
            let fd = guard.as_raw_fd();
            if let Err(e) = set_fd_nonblocking(fd, true) {
                resolve_future_result(&fut, Err(e));
                return;
            }
            loop {
                if offset >= data.len() {
                    break WriteAttempt::Done(data.len());
                }
                match guard.write(&data[offset..]) {
                    Ok(0) => {
                        break WriteAttempt::Err(
                            "tcp.write_async failed: write returned 0 bytes".to_string(),
                        );
                    }
                    Ok(n) => {
                        offset += n;
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        break WriteAttempt::WouldBlock(fd, offset);
                    }
                    Err(e) => break WriteAttempt::Err(format!("tcp.write_async failed: {e}")),
                }
            }
        }
        _ => WriteAttempt::Err(format!("handle {conn_id} is not a connected stream")),
    };

    match attempt {
        WriteAttempt::Done(total) => resolve_future_result(&fut, Ok(Value::Int(total as i64))),
        WriteAttempt::WouldBlock(fd, next_offset) => {
            global_reactor().register_oneshot(fd, Interest::Write, move |res| match res {
                Ok(()) => drive_write_async(conn_id, data, next_offset, fut),
                Err(err) => resolve_future_result(&fut, Err(err)),
            });
        }
        WriteAttempt::Err(e) => resolve_future_result(&fut, Err(e)),
    }
}

pub fn tcp_listen_unix(path: &str) -> Result<i64, String> {
    #[cfg(unix)]
    {
        let listener = std::os::unix::net::UnixListener::bind(path)
            .map_err(|e| format!("tcp.listen_unix `{path}` failed: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("tcp.listen_unix set_nonblocking failed: {e}"))?;
        Ok(register_socket(SocketHandle::UnixListener(Arc::new(
            ListenerEntry {
                listener,
                closed: AtomicBool::new(false),
            },
        ))))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err("unix domain sockets are not supported on this platform".to_string())
    }
}

pub fn tcp_connect_unix(path: &str, timeout_ms: i64) -> Result<i64, String> {
    #[cfg(unix)]
    {
        let _ = timeout_ms;
        let stream = std::os::unix::net::UnixStream::connect(path)
            .map_err(|e| format!("tcp.connect_unix `{path}` failed: {e}"))?;
        let _ = stream.set_nonblocking(false);
        Ok(register_socket(SocketHandle::UnixStream(Arc::new(
            Mutex::new(stream),
        ))))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, timeout_ms);
        Err("unix domain sockets are not supported on this platform".to_string())
    }
}

// ---------------------------------------------------------------------------
// Binary & Durable Filesystem Extensions
// ---------------------------------------------------------------------------

pub fn fs_read_bytes(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("fs.read_bytes `{path}` failed: {e}"))
}

pub fn fs_read_range(path: &str, offset: i64, len: i64) -> Result<Vec<u8>, String> {
    if offset < 0 {
        return Err(format!("fs.read_range offset must be >= 0, got {offset}"));
    }
    if len < 0 {
        return Err(format!("fs.read_range len must be >= 0, got {len}"));
    }
    if len == 0 {
        return Ok(Vec::new());
    }
    let mut file = File::open(path).map_err(|e| format!("fs.read_range `{path}` failed: {e}"))?;
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|e| format!("fs.read_range seek `{path}` failed: {e}"))?;
    let target_len = (len as usize).min(64 * 1024 * 1024);
    let mut buf = vec![0u8; target_len];
    let mut total = 0usize;
    while total < target_len {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("fs.read_range `{path}` failed: {e}")),
        }
    }
    buf.truncate(total);
    Ok(buf)
}

pub fn fs_write_bytes(path: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("fs.write_bytes `{path}` failed: {e}"))
}

pub fn fs_append_bytes(path: &str, data: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("fs.append_bytes `{path}` failed: {e}"))?;
    file.write_all(data)
        .map_err(|e| format!("fs.append_bytes write `{path}` failed: {e}"))?;
    file.flush()
        .map_err(|e| format!("fs.append_bytes flush `{path}` failed: {e}"))?;
    file.sync_data()
        .map_err(|e| format!("fs.append_bytes sync_data `{path}` failed: {e}"))
}

pub fn fs_sync(path: &str) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("fs.sync `{path}` failed: {e}"))?;
    file.sync_all()
        .map_err(|e| format!("fs.sync `{path}` failed: {e}"))
}

// ---------------------------------------------------------------------------
// System & Signal Traps
// ---------------------------------------------------------------------------

static SIGINT_TRIGGERED: AtomicBool = AtomicBool::new(false);
static SIGTERM_TRIGGERED: AtomicBool = AtomicBool::new(false);
static SIGHUP_TRIGGERED: AtomicBool = AtomicBool::new(false);
static SIGUSR1_TRIGGERED: AtomicBool = AtomicBool::new(false);
static SIGUSR2_TRIGGERED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
mod unix_signals {
    use super::*;
    use std::ffi::c_int;

    pub const SIGHUP_NUM: c_int = 1;
    pub const SIGINT_NUM: c_int = 2;
    pub const SIGTERM_NUM: c_int = 15;

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    pub const SIGUSR1_NUM: c_int = 30;
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    pub const SIGUSR1_NUM: c_int = 10;

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    pub const SIGUSR2_NUM: c_int = 31;
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    pub const SIGUSR2_NUM: c_int = 12;

    unsafe extern "C" {
        fn signal(sig: c_int, handler: extern "C" fn(c_int)) -> isize;
    }

    extern "C" fn vitro_signal_handler(sig: c_int) {
        if sig == SIGINT_NUM {
            SIGINT_TRIGGERED.store(true, AtomicOrdering::Release);
        } else if sig == SIGTERM_NUM {
            SIGTERM_TRIGGERED.store(true, AtomicOrdering::Release);
        } else if sig == SIGHUP_NUM {
            SIGHUP_TRIGGERED.store(true, AtomicOrdering::Release);
        } else if sig == SIGUSR1_NUM {
            SIGUSR1_TRIGGERED.store(true, AtomicOrdering::Release);
        } else if sig == SIGUSR2_NUM {
            SIGUSR2_TRIGGERED.store(true, AtomicOrdering::Release);
        }
    }

    pub fn signal_entry(name: &str) -> Option<(c_int, &'static AtomicBool)> {
        match name {
            "SIGINT" => Some((SIGINT_NUM, &SIGINT_TRIGGERED)),
            "SIGTERM" => Some((SIGTERM_NUM, &SIGTERM_TRIGGERED)),
            "SIGHUP" => Some((SIGHUP_NUM, &SIGHUP_TRIGGERED)),
            "SIGUSR1" => Some((SIGUSR1_NUM, &SIGUSR1_TRIGGERED)),
            "SIGUSR2" => Some((SIGUSR2_NUM, &SIGUSR2_TRIGGERED)),
            _ => None,
        }
    }

    pub fn install(name: &str) -> Result<(), String> {
        let Some((signum, flag)) = signal_entry(name) else {
            return Err(format!("unsupported signal `{name}`"));
        };
        flag.store(false, AtomicOrdering::Release);
        let prev = unsafe { signal(signum, vitro_signal_handler) };
        if prev == -1 {
            return Err(format!("failed to install signal trap for `{name}`"));
        }
        Ok(())
    }
}

pub fn sys_pid() -> i64 {
    std::process::id() as i64
}

pub fn sys_install_signal_trap(name: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        unix_signals::install(name)
    }
    #[cfg(not(unix))]
    {
        let _ = name;
        Err("signal traps are only supported on Unix platforms".to_string())
    }
}

pub fn sys_signal_triggered(name: &str) -> bool {
    match name {
        "SIGINT" => SIGINT_TRIGGERED.load(AtomicOrdering::Acquire),
        "SIGTERM" => SIGTERM_TRIGGERED.load(AtomicOrdering::Acquire),
        "SIGHUP" => SIGHUP_TRIGGERED.load(AtomicOrdering::Acquire),
        "SIGUSR1" => SIGUSR1_TRIGGERED.load(AtomicOrdering::Acquire),
        "SIGUSR2" => SIGUSR2_TRIGGERED.load(AtomicOrdering::Acquire),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// FFI (dlopen/dlsym & Subprocess Plugin Execution)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod unix_dl {
    use std::ffi::{CStr, c_char, c_int, c_void};

    const RTLD_NOW: c_int = 0x2;
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    const RTLD_LOCAL: c_int = 0x4;
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    const RTLD_LOCAL: c_int = 0x0;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
        fn dlerror() -> *const c_char;
    }

    fn last_dlerror() -> String {
        let ptr = unsafe { dlerror() };
        if ptr.is_null() {
            "unknown dynamic linker error".to_string()
        } else {
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned()
        }
    }

    struct LoadedSymbol {
        handle: *mut c_void,
        sym_ptr: *mut c_void,
    }

    impl Drop for LoadedSymbol {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    dlclose(self.handle);
                }
            }
        }
    }

    fn load_symbol(lib_path: &str, symbol: &str, ctx: &str) -> Result<LoadedSymbol, String> {
        let lib_cstr = if lib_path.is_empty() {
            None
        } else {
            Some(
                std::ffi::CString::new(lib_path)
                    .map_err(|_| format!("{ctx} lib_path contains NUL byte"))?,
            )
        };
        let sym_cstr = std::ffi::CString::new(symbol)
            .map_err(|_| format!("{ctx} symbol contains NUL byte"))?;

        let _ = unsafe { dlerror() };
        let path_ptr = lib_cstr
            .as_ref()
            .map_or(std::ptr::null(), |c| c.as_ptr());
        let handle = unsafe { dlopen(path_ptr, RTLD_NOW | RTLD_LOCAL) };
        if handle.is_null() {
            return Err(format!("dlopen `{lib_path}` failed: {}", last_dlerror()));
        }

        let _ = unsafe { dlerror() };
        let sym_ptr = unsafe { dlsym(handle, sym_cstr.as_ptr()) };
        let err_ptr = unsafe { dlerror() };
        if !err_ptr.is_null() || sym_ptr.is_null() {
            let msg = if !err_ptr.is_null() {
                unsafe { CStr::from_ptr(err_ptr) }
                    .to_string_lossy()
                    .into_owned()
            } else {
                format!("symbol `{symbol}` resolved to null")
            };
            unsafe {
                dlclose(handle);
            }
            return Err(format!("dlsym `{symbol}` failed: {msg}"));
        }
        Ok(LoadedSymbol { handle, sym_ptr })
    }

    pub fn call_c_i64(lib_path: &str, symbol: &str, args: &[i64]) -> Result<i64, String> {
        if args.len() > 4 {
            return Err(format!(
                "ffi.call_c supports 0..=4 i64 arguments, got {}",
                args.len()
            ));
        }
        let loaded = load_symbol(lib_path, symbol, "ffi.call_c")?;
        let sym_ptr = loaded.sym_ptr;

        let ret = match args.len() {
            0 => {
                let f: extern "C" fn() -> i64 = unsafe { std::mem::transmute(sym_ptr) };
                f()
            }
            1 => {
                let f: extern "C" fn(i64) -> i64 = unsafe { std::mem::transmute(sym_ptr) };
                f(args[0])
            }
            2 => {
                let f: extern "C" fn(i64, i64) -> i64 = unsafe { std::mem::transmute(sym_ptr) };
                f(args[0], args[1])
            }
            3 => {
                let f: extern "C" fn(i64, i64, i64) -> i64 =
                    unsafe { std::mem::transmute(sym_ptr) };
                f(args[0], args[1], args[2])
            }
            4 => {
                let f: extern "C" fn(i64, i64, i64, i64) -> i64 =
                    unsafe { std::mem::transmute(sym_ptr) };
                f(args[0], args[1], args[2], args[3])
            }
            _ => unreachable!(),
        };

        Ok(ret)
    }

    pub fn call_c_bytes(
        lib_path: &str,
        symbol: &str,
        input: &[u8],
        out_cap: i64,
    ) -> Result<Vec<u8>, String> {
        if out_cap < 0 {
            return Err(format!(
                "ffi.call_c_bytes out_cap must be >= 0, got {out_cap}"
            ));
        }
        let cap = (out_cap as usize).min(64 * 1024 * 1024);
        let loaded = load_symbol(lib_path, symbol, "ffi.call_c_bytes")?;
        let f: extern "C" fn(*const u8, usize, *mut u8, usize) -> isize =
            unsafe { std::mem::transmute(loaded.sym_ptr) };
        let mut out_buf = vec![0u8; cap];
        let rc = f(input.as_ptr(), input.len(), out_buf.as_mut_ptr(), cap);
        if rc < 0 {
            return Err(format!(
                "ffi.call_c_bytes `{symbol}` returned error code {rc}"
            ));
        }
        let written = rc as usize;
        if written > cap {
            return Err(format!(
                "ffi.call_c_bytes `{symbol}` returned length {written} exceeding out_cap {cap}"
            ));
        }
        out_buf.truncate(written);
        Ok(out_buf)
    }
}

pub fn ffi_call_c(lib_path: &str, symbol: &str, args: &[i64]) -> Result<i64, String> {
    #[cfg(unix)]
    {
        unix_dl::call_c_i64(lib_path, symbol, args)
    }
    #[cfg(not(unix))]
    {
        let _ = (lib_path, symbol, args);
        Err("ffi.call_c is only supported on Unix platforms".to_string())
    }
}

pub fn ffi_call_c_bytes(
    lib_path: &str,
    symbol: &str,
    input: &[u8],
    out_cap: i64,
) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    {
        unix_dl::call_c_bytes(lib_path, symbol, input, out_cap)
    }
    #[cfg(not(unix))]
    {
        let _ = (lib_path, symbol, input, out_cap);
        Err("ffi.call_c_bytes is only supported on Unix platforms".to_string())
    }
}

pub fn ffi_exec_plugin(
    binary: &str,
    stdin_bytes: &[u8],
    timeout_ms: i64,
) -> Result<Vec<u8>, String> {
    let mut child = Command::new(binary)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffi.exec_plugin `{binary}` failed to spawn: {e}"))?;

    let stdin_data = stdin_bytes.to_vec();
    let stdin_pipe = child.stdin.take();
    let stdin_handle = std::thread::spawn(move || {
        if let Some(mut pipe) = stdin_pipe {
            let _ = pipe.write_all(&stdin_data);
            let _ = pipe.flush();
        }
    });

    let stdout_pipe = child.stdout.take();
    let stdout_handle = std::thread::spawn(move || -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut out);
        }
        out
    });

    let stderr_pipe = child.stderr.take();
    let stderr_handle = std::thread::spawn(move || -> Vec<u8> {
        let mut err = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut err);
        }
        err
    });

    let deadline = if timeout_ms >= 0 {
        Some(Instant::now() + Duration::from_millis(timeout_ms as u64))
    } else {
        None
    };

    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!(
                        "ffi.exec_plugin `{binary}` timed out after {timeout_ms}ms"
                    ));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("ffi.exec_plugin `{binary}` wait failed: {e}"));
            }
        }
    };

    let _ = stdin_handle.join();
    let out_bytes = stdout_handle.join().unwrap_or_default();
    let err_bytes = stderr_handle.join().unwrap_or_default();

    let st = status?;
    if !st.success() {
        let stderr_msg = String::from_utf8_lossy(&err_bytes).trim().to_string();
        return Err(if stderr_msg.is_empty() {
            format!("ffi.exec_plugin `{binary}` exited with status {:?}", st.code())
        } else {
            format!(
                "ffi.exec_plugin `{binary}` exited with status {:?}: {stderr_msg}",
                st.code()
            )
        });
    }
    Ok(out_bytes)
}

// ---------------------------------------------------------------------------
// Crypto (HMAC-SHA256, Base64/URL, HS256 JWT, RFC 8439 ChaCha20-Poly1305)
// ---------------------------------------------------------------------------

pub fn crypto_hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256_bytes(key);
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad_data = Vec::with_capacity(64 + data.len());
    for &b in &k_block {
        ipad_data.push(b ^ 0x36);
    }
    ipad_data.extend_from_slice(data);
    let inner = sha256_bytes(&ipad_data);

    let mut opad_data = Vec::with_capacity(64 + 32);
    for &b in &k_block {
        opad_data.push(b ^ 0x5c);
    }
    opad_data.extend_from_slice(&inner);
    sha256_bytes(&opad_data)
}

pub fn crypto_hmac_sha256_hex(key: &[u8], data: &[u8]) -> String {
    hex_lower(&crypto_hmac_sha256(key, data))
}

pub fn crypto_constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

const B64_STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64_URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64_encode_with(data: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(alphabet[((triple >> 18) & 0x3f) as usize] as char);
        out.push(alphabet[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(alphabet[((triple >> 6) & 0x3f) as usize] as char);
        } else if pad {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(alphabet[(triple & 0x3f) as usize] as char);
        } else if pad {
            out.push('=');
        }
    }
    out
}

fn b64_decode_with(s: &str, url_safe: bool) -> Result<Vec<u8>, String> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !url_safe && !bytes.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_string());
    }
    let trimmed = if let Some(stripped) = s.strip_suffix("==") {
        stripped.as_bytes()
    } else if let Some(stripped) = s.strip_suffix('=') {
        stripped.as_bytes()
    } else {
        bytes
    };
    if trimmed.len() % 4 == 1 {
        return Err("invalid base64 length".to_string());
    }

    let decode_char = |c: u8| -> Result<u8, String> {
        match c {
            b'A'..=b'Z' => Ok(c - b'A'),
            b'a'..=b'z' => Ok(c - b'a' + 26),
            b'0'..=b'9' => Ok(c - b'0' + 52),
            b'+' if !url_safe => Ok(62),
            b'/' if !url_safe => Ok(63),
            b'-' if url_safe => Ok(62),
            b'_' if url_safe => Ok(63),
            _ => Err(format!("invalid base64 character `{}`", c as char)),
        }
    };

    let mut out = Vec::with_capacity((trimmed.len() * 3) / 4);
    for chunk in trimmed.chunks(4) {
        let v0 = decode_char(chunk[0])? as u32;
        let v1 = decode_char(chunk[1])? as u32;
        out.push(((v0 << 2) | (v1 >> 4)) as u8);
        if chunk.len() >= 3 {
            let v2 = decode_char(chunk[2])? as u32;
            out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
            if chunk.len() == 4 {
                let v3 = decode_char(chunk[3])? as u32;
                out.push((((v2 & 0x03) << 6) | v3) as u8);
            }
        }
    }
    Ok(out)
}

pub fn crypto_base64_encode(data: &[u8]) -> String {
    b64_encode_with(data, B64_STD, true)
}

pub fn crypto_base64_decode(s: &str) -> Result<Vec<u8>, String> {
    b64_decode_with(s, false)
}

pub fn crypto_base64url_encode(data: &[u8]) -> String {
    b64_encode_with(data, B64_URL, false)
}

pub fn crypto_base64url_decode(s: &str) -> Result<Vec<u8>, String> {
    b64_decode_with(s, true)
}

pub fn crypto_jwt_sign_hs256(payload_json: &str, secret: &str) -> Result<String, String> {
    let header_b64 = crypto_base64url_encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload_b64 = crypto_base64url_encode(payload_json.as_bytes());
    let signing_input = format!("{header_b64}.{payload_b64}");
    let sig = crypto_hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    let sig_b64 = crypto_base64url_encode(&sig);
    Ok(format!("{signing_input}.{sig_b64}"))
}

pub fn crypto_jwt_verify_hs256(token: &str, secret: &str) -> Result<String, String> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err("invalid JWT: expected 3 dot-separated segments".to_string());
    }
    let header_bytes = crypto_base64url_decode(parts[0])?;
    let header_str = std::str::from_utf8(&header_bytes)
        .map_err(|_| "invalid JWT header encoding".to_string())?;
    let header_json =
        parse_json(header_str).map_err(|e| format!("invalid JWT header JSON: {}", e.message))?;
    if header_json.get("alg").and_then(JsonValue::as_str) != Some("HS256") {
        return Err("unsupported JWT alg (expected HS256)".to_string());
    }
    let sig = crypto_base64url_decode(parts[2])?;
    if sig.len() != 32 {
        return Err("invalid JWT signature length".to_string());
    }
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let expected = crypto_hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
    if !crypto_constant_time_eq(&sig, &expected) {
        return Err("JWT signature verification failed".to_string());
    }
    let payload_bytes = crypto_base64url_decode(parts[1])?;
    String::from_utf8(payload_bytes).map_err(|_| "invalid UTF-8 in JWT payload".to_string())
}

#[inline]
fn chacha_quarter_round(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

fn chacha20_block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut initial = [0u32; 16];
    initial[0] = 0x6170_7865;
    initial[1] = 0x3320_646e;
    initial[2] = 0x7962_2d32;
    initial[3] = 0x6b20_6574;
    for i in 0..8 {
        initial[4 + i] = u32::from_le_bytes([
            key[i * 4],
            key[i * 4 + 1],
            key[i * 4 + 2],
            key[i * 4 + 3],
        ]);
    }
    initial[12] = counter;
    for i in 0..3 {
        initial[13 + i] = u32::from_le_bytes([
            nonce[i * 4],
            nonce[i * 4 + 1],
            nonce[i * 4 + 2],
            nonce[i * 4 + 3],
        ]);
    }

    let mut working = initial;
    for _ in 0..10 {
        chacha_quarter_round(&mut working, 0, 4, 8, 12);
        chacha_quarter_round(&mut working, 1, 5, 9, 13);
        chacha_quarter_round(&mut working, 2, 6, 10, 14);
        chacha_quarter_round(&mut working, 3, 7, 11, 15);
        chacha_quarter_round(&mut working, 0, 5, 10, 15);
        chacha_quarter_round(&mut working, 1, 6, 11, 12);
        chacha_quarter_round(&mut working, 2, 7, 8, 13);
        chacha_quarter_round(&mut working, 3, 4, 9, 14);
    }

    let mut out = [0u8; 64];
    for i in 0..16 {
        let word = working[i].wrapping_add(initial[i]);
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

fn chacha20_xor(key: &[u8; 32], initial_counter: u32, nonce: &[u8; 12], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut counter = initial_counter;
    for chunk in data.chunks(64) {
        let ks = chacha20_block(key, counter, nonce);
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ ks[i]);
        }
        counter = counter.wrapping_add(1);
    }
    out
}

fn poly1305_mac(otk: &[u8; 32], msg: &[u8]) -> [u8; 16] {
    let mut rb = [0u8; 16];
    rb.copy_from_slice(&otk[..16]);
    rb[3] &= 15;
    rb[7] &= 15;
    rb[11] &= 15;
    rb[15] &= 15;
    rb[4] &= 252;
    rb[8] &= 252;
    rb[12] &= 252;

    let r0 = (u32::from_le_bytes([rb[0], rb[1], rb[2], rb[3]]) as u64) & 0x3ff_ffff;
    let r1 = ((u32::from_le_bytes([rb[3], rb[4], rb[5], rb[6]]) >> 2) as u64) & 0x3ff_ffff;
    let r2 = ((u32::from_le_bytes([rb[6], rb[7], rb[8], rb[9]]) >> 4) as u64) & 0x3ff_ffff;
    let r3 = ((u32::from_le_bytes([rb[9], rb[10], rb[11], rb[12]]) >> 6) as u64) & 0x3ff_ffff;
    let r4 = (u32::from_le_bytes([rb[12], rb[13], rb[14], rb[15]]) >> 8) as u64;

    let s1 = r1 * 5;
    let s2 = r2 * 5;
    let s3 = r3 * 5;
    let s4 = r4 * 5;

    let (mut h0, mut h1, mut h2, mut h3, mut h4) = (0u64, 0u64, 0u64, 0u64, 0u64);

    for chunk in msg.chunks(16) {
        let mut blk = [0u8; 16];
        blk[..chunk.len()].copy_from_slice(chunk);
        let hibit = if chunk.len() == 16 {
            1u64 << 24
        } else {
            blk[chunk.len()] = 1;
            0u64
        };

        h0 += (u32::from_le_bytes([blk[0], blk[1], blk[2], blk[3]]) as u64) & 0x3ff_ffff;
        h1 += ((u32::from_le_bytes([blk[3], blk[4], blk[5], blk[6]]) >> 2) as u64) & 0x3ff_ffff;
        h2 += ((u32::from_le_bytes([blk[6], blk[7], blk[8], blk[9]]) >> 4) as u64) & 0x3ff_ffff;
        h3 += ((u32::from_le_bytes([blk[9], blk[10], blk[11], blk[12]]) >> 6) as u64) & 0x3ff_ffff;
        h4 += ((u32::from_le_bytes([blk[12], blk[13], blk[14], blk[15]]) >> 8) as u64) | hibit;

        let d0 = h0 as u128 * r0 as u128
            + h1 as u128 * s4 as u128
            + h2 as u128 * s3 as u128
            + h3 as u128 * s2 as u128
            + h4 as u128 * s1 as u128;
        let mut d1 = h0 as u128 * r1 as u128
            + h1 as u128 * r0 as u128
            + h2 as u128 * s4 as u128
            + h3 as u128 * s3 as u128
            + h4 as u128 * s2 as u128;
        let mut d2 = h0 as u128 * r2 as u128
            + h1 as u128 * r1 as u128
            + h2 as u128 * r0 as u128
            + h3 as u128 * s4 as u128
            + h4 as u128 * s3 as u128;
        let mut d3 = h0 as u128 * r3 as u128
            + h1 as u128 * r2 as u128
            + h2 as u128 * r1 as u128
            + h3 as u128 * r0 as u128
            + h4 as u128 * s4 as u128;
        let mut d4 = h0 as u128 * r4 as u128
            + h1 as u128 * r3 as u128
            + h2 as u128 * r2 as u128
            + h3 as u128 * r1 as u128
            + h4 as u128 * r0 as u128;

        let mut c = (d0 >> 26) as u64;
        h0 = (d0 as u64) & 0x3ff_ffff;
        d1 += c as u128;
        c = (d1 >> 26) as u64;
        h1 = (d1 as u64) & 0x3ff_ffff;
        d2 += c as u128;
        c = (d2 >> 26) as u64;
        h2 = (d2 as u64) & 0x3ff_ffff;
        d3 += c as u128;
        c = (d3 >> 26) as u64;
        h3 = (d3 as u64) & 0x3ff_ffff;
        d4 += c as u128;
        c = (d4 >> 26) as u64;
        h4 = (d4 as u64) & 0x3ff_ffff;
        h0 += c * 5;
        c = h0 >> 26;
        h0 &= 0x3ff_ffff;
        h1 += c;
    }

    // Final full carry and conditional reduction modulo 2^130 - 5.
    let mut c = h1 >> 26;
    h1 &= 0x3ff_ffff;
    h2 += c;
    c = h2 >> 26;
    h2 &= 0x3ff_ffff;
    h3 += c;
    c = h3 >> 26;
    h3 &= 0x3ff_ffff;
    h4 += c;
    c = h4 >> 26;
    h4 &= 0x3ff_ffff;
    h0 += c * 5;
    c = h0 >> 26;
    h0 &= 0x3ff_ffff;
    h1 += c;

    let mut g0 = h0 + 5;
    c = g0 >> 26;
    g0 &= 0x3ff_ffff;
    let mut g1 = h1 + c;
    c = g1 >> 26;
    g1 &= 0x3ff_ffff;
    let mut g2 = h2 + c;
    c = g2 >> 26;
    g2 &= 0x3ff_ffff;
    let mut g3 = h3 + c;
    c = g3 >> 26;
    g3 &= 0x3ff_ffff;
    let mut g4 = h4.wrapping_add(c).wrapping_sub(1u64 << 26);

    let mask = (g4 >> 63).wrapping_sub(1);
    g0 &= mask;
    g1 &= mask;
    g2 &= mask;
    g3 &= mask;
    g4 &= mask;
    let nmask = !mask;
    h0 = (h0 & nmask) | g0;
    h1 = (h1 & nmask) | g1;
    h2 = (h2 & nmask) | g2;
    h3 = (h3 & nmask) | g3;
    h4 = (h4 & nmask) | g4;

    let acc_lo = h0 | (h1 << 26) | (h2 << 52);
    let acc_hi = (h2 >> 12) | (h3 << 14) | (h4 << 40);
    let acc_u128 = (acc_lo as u128) | ((acc_hi as u128) << 64);
    let s_u128 = u128::from_le_bytes(otk[16..32].try_into().unwrap());
    acc_u128.wrapping_add(s_u128).to_le_bytes()
}

fn poly1305_aead_tag(otk: &[u8; 32], aad: &[u8], ciphertext: &[u8]) -> [u8; 16] {
    let mut mac_data = Vec::with_capacity(aad.len() + ciphertext.len() + 48);
    mac_data.extend_from_slice(aad);
    let aad_pad = (16 - (aad.len() % 16)) % 16;
    mac_data.resize(mac_data.len() + aad_pad, 0);
    mac_data.extend_from_slice(ciphertext);
    let ct_pad = (16 - (ciphertext.len() % 16)) % 16;
    mac_data.resize(mac_data.len() + ct_pad, 0);
    mac_data.extend_from_slice(&(aad.len() as u64).to_le_bytes());
    mac_data.extend_from_slice(&(ciphertext.len() as u64).to_le_bytes());
    poly1305_mac(otk, &mac_data)
}

pub fn crypto_aead_encrypt(
    key32: &[u8],
    nonce12: &[u8],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let key: [u8; 32] = key32
        .try_into()
        .map_err(|_| format!("crypto.aead_encrypt expected 32-byte key, got {}", key32.len()))?;
    let nonce: [u8; 12] = nonce12.try_into().map_err(|_| {
        format!(
            "crypto.aead_encrypt expected 12-byte nonce, got {}",
            nonce12.len()
        )
    })?;
    let block0 = chacha20_block(&key, 0, &nonce);
    let otk: [u8; 32] = block0[..32].try_into().unwrap();
    let mut out = chacha20_xor(&key, 1, &nonce, plaintext);
    let tag = poly1305_aead_tag(&otk, aad, &out);
    out.extend_from_slice(&tag);
    Ok(out)
}

pub fn crypto_aead_decrypt(
    key32: &[u8],
    nonce12: &[u8],
    aad: &[u8],
    ciphertext_with_tag: &[u8],
) -> Result<Vec<u8>, String> {
    let key: [u8; 32] = key32
        .try_into()
        .map_err(|_| format!("crypto.aead_decrypt expected 32-byte key, got {}", key32.len()))?;
    let nonce: [u8; 12] = nonce12.try_into().map_err(|_| {
        format!(
            "crypto.aead_decrypt expected 12-byte nonce, got {}",
            nonce12.len()
        )
    })?;
    if ciphertext_with_tag.len() < 16 {
        return Err("crypto.aead_decrypt ciphertext shorter than 16-byte tag".to_string());
    }
    let split = ciphertext_with_tag.len() - 16;
    let (ct, tag) = ciphertext_with_tag.split_at(split);
    let block0 = chacha20_block(&key, 0, &nonce);
    let otk: [u8; 32] = block0[..32].try_into().unwrap();
    let expected = poly1305_aead_tag(&otk, aad, ct);
    if !crypto_constant_time_eq(tag, &expected) {
        return Err("crypto.aead_decrypt authentication tag mismatch".to_string());
    }
    Ok(chacha20_xor(&key, 1, &nonce, ct))
}

pub fn crypto_random_bytes(len: i64) -> Result<Vec<u8>, String> {
    if len < 0 {
        return Err(format!("crypto.random_bytes len must be >= 0, got {len}"));
    }
    if len == 0 {
        return Ok(Vec::new());
    }
    let count = (len as usize).min(16 * 1024 * 1024);
    #[cfg(unix)]
    {
        let mut f = File::open("/dev/urandom")
            .map_err(|e| format!("crypto.random_bytes failed opening /dev/urandom: {e}"))?;
        let mut buf = vec![0u8; count];
        f.read_exact(&mut buf)
            .map_err(|e| format!("crypto.random_bytes failed reading /dev/urandom: {e}"))?;
        Ok(buf)
    }
    #[cfg(not(unix))]
    {
        let _ = count;
        Err("crypto.random_bytes requires /dev/urandom on Unix".to_string())
    }
}

// ---------------------------------------------------------------------------
// TLS (openssl s_client transport + explicit graceful error)
// ---------------------------------------------------------------------------

struct TlsConn {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: std::process::ChildStdout,
}

static NEXT_TLS_ID: AtomicI64 = AtomicI64::new(1);

fn tls_registry() -> &'static Mutex<HashMap<i64, Arc<Mutex<TlsConn>>>> {
    static REG: OnceLock<Mutex<HashMap<i64, Arc<Mutex<TlsConn>>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn tls_spawn_client(
    host: &str,
    port: i64,
    ca_cert_path: &str,
    client_cert: Option<&str>,
    client_key: Option<&str>,
) -> Result<i64, String> {
    if host.is_empty() {
        return Err("tls.connect host cannot be empty".to_string());
    }
    if !(1..=65535).contains(&port) {
        return Err(format!("tls.connect invalid port {port}"));
    }
    if !ca_cert_path.is_empty() && !std::path::Path::new(ca_cert_path).exists() {
        return Err(format!("tls.connect CA cert `{ca_cert_path}` does not exist"));
    }
    if let Some(cc) = client_cert
        && !cc.is_empty()
        && !std::path::Path::new(cc).exists()
    {
        return Err(format!("tls.connect_mtls client cert `{cc}` does not exist"));
    }
    if let Some(ck) = client_key
        && !ck.is_empty()
        && !std::path::Path::new(ck).exists()
    {
        return Err(format!("tls.connect_mtls client key `{ck}` does not exist"));
    }

    let endpoint = format!("{host}:{port}");
    let addrs: Vec<_> = endpoint
        .to_socket_addrs()
        .map_err(|e| format!("tls.connect failed resolving `{endpoint}`: {e}"))?
        .collect();
    if let Some(sa) = addrs.first() {
        TcpStream::connect_timeout(sa, Duration::from_secs(3))
            .map_err(|e| format!("tls.connect TCP handshake to `{endpoint}` failed: {e}"))?;
    } else {
        return Err(format!("tls.connect found no address for `{endpoint}`"));
    }

    let mut cmd = Command::new("openssl");
    cmd.args(["s_client", "-connect", &endpoint, "-servername", host, "-quiet"]);
    if !ca_cert_path.is_empty() {
        cmd.args(["-CAfile", ca_cert_path, "-verify_return_error"]);
    }
    if let (Some(cc), Some(ck)) = (client_cert, client_key) {
        if !cc.is_empty() {
            cmd.args(["-cert", cc]);
        }
        if !ck.is_empty() {
            cmd.args(["-key", ck]);
        }
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("tls.connect failed to spawn `openssl s_client`: {e}"))?;

    // Briefly verify the TLS handshake process did not immediately fail.
    std::thread::sleep(Duration::from_millis(30));
    if let Ok(Some(status)) = child.try_wait() {
        let mut err_buf = String::new();
        if let Some(mut se) = child.stderr.take() {
            let _ = se.read_to_string(&mut err_buf);
        }
        return Err(format!(
            "tls.connect handshake failed (status {:?}): {}",
            status.code(),
            err_buf.trim()
        ));
    }

    let stdin = child.stdin.take();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "tls.connect failed capturing stdout".to_string())?;
    let id = NEXT_TLS_ID.fetch_add(1, AtomicOrdering::Relaxed);
    tls_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(
            id,
            Arc::new(Mutex::new(TlsConn {
                child,
                stdin,
                stdout,
            })),
        );
    Ok(id)
}

pub fn tls_connect(host: &str, port: i64, ca_cert_path: &str) -> Result<i64, String> {
    tls_spawn_client(host, port, ca_cert_path, None, None)
}

pub fn tls_connect_mtls(
    host: &str,
    port: i64,
    ca_cert: &str,
    client_cert: &str,
    client_key: &str,
) -> Result<i64, String> {
    tls_spawn_client(host, port, ca_cert, Some(client_cert), Some(client_key))
}

pub fn tls_read(conn_id: i64, max_bytes: i64) -> Result<Vec<u8>, String> {
    if max_bytes < 0 {
        return Err(format!("tls.read max_bytes must be >= 0, got {max_bytes}"));
    }
    if max_bytes == 0 {
        return Ok(Vec::new());
    }
    let conn = tls_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&conn_id)
        .cloned()
        .ok_or_else(|| format!("unknown tls connection {conn_id}"))?;
    let cap = (max_bytes as usize).min(16 * 1024 * 1024);
    let mut buf = vec![0u8; cap];
    let mut guard = conn.lock().unwrap_or_else(|p| p.into_inner());
    let n = guard
        .stdout
        .read(&mut buf)
        .map_err(|e| format!("tls.read failed: {e}"))?;
    buf.truncate(n);
    Ok(buf)
}

pub fn tls_write(conn_id: i64, data: &[u8]) -> Result<i64, String> {
    let conn = tls_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&conn_id)
        .cloned()
        .ok_or_else(|| format!("unknown tls connection {conn_id}"))?;
    let mut guard = conn.lock().unwrap_or_else(|p| p.into_inner());
    let Some(stdin) = guard.stdin.as_mut() else {
        return Err(format!("tls connection {conn_id} is closed"));
    };
    stdin
        .write_all(data)
        .map_err(|e| format!("tls.write failed: {e}"))?;
    stdin.flush().map_err(|e| format!("tls.write flush failed: {e}"))?;
    Ok(data.len() as i64)
}

pub fn tls_close(conn_id: i64) -> Result<(), String> {
    let conn = tls_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&conn_id)
        .ok_or_else(|| format!("unknown tls connection {conn_id}"))?;
    let mut guard = conn.lock().unwrap_or_else(|p| p.into_inner());
    guard.stdin.take();
    let _ = guard.child.kill();
    let _ = guard.child.wait();
    Ok(())
}

// ---------------------------------------------------------------------------
// Proto (Protobuf v3 Wire Format, gRPC Framing, RFC 6455 WebSocket Framing)
// ---------------------------------------------------------------------------

pub fn proto_encode_varint(n: i64) -> Vec<u8> {
    let mut v = n as u64;
    let mut out = Vec::with_capacity(10);
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            break;
        } else {
            out.push(byte | 0x80);
        }
    }
    out
}

pub fn proto_decode_varint(b: &[u8], offset: i64) -> Result<(i64, i64), String> {
    if offset < 0 || (offset as usize) >= b.len() {
        return Err(format!(
            "proto.decode_varint offset {offset} out of bounds for len {}",
            b.len()
        ));
    }
    let mut pos = offset as usize;
    let mut acc = 0u64;
    let mut shift = 0u32;
    while pos < b.len() {
        let byte = b[pos];
        pos += 1;
        if shift >= 64 {
            return Err("proto.decode_varint overflow (>10 bytes)".to_string());
        }
        acc |= ((byte & 0x7f) as u64) << shift;
        if (byte & 0x80) == 0 {
            return Ok((acc as i64, pos as i64));
        }
        shift += 7;
    }
    Err("proto.decode_varint truncated input".to_string())
}

pub fn proto_encode_field_varint(field_num: i64, val: i64) -> Vec<u8> {
    let tag = ((field_num as u64) << 3) as i64;
    let mut out = proto_encode_varint(tag);
    out.extend_from_slice(&proto_encode_varint(val));
    out
}

pub fn proto_encode_field_bytes(field_num: i64, data: &[u8]) -> Vec<u8> {
    let tag = (((field_num as u64) << 3) | 2) as i64;
    let mut out = proto_encode_varint(tag);
    out.extend_from_slice(&proto_encode_varint(data.len() as i64));
    out.extend_from_slice(data);
    out
}

pub fn proto_encode_field_string(field_num: i64, s: &str) -> Vec<u8> {
    proto_encode_field_bytes(field_num, s.as_bytes())
}

pub fn proto_decode_fields(b: &[u8]) -> Result<BTreeMap<String, Vec<Vec<u8>>>, String> {
    let mut out: BTreeMap<String, Vec<Vec<u8>>> = BTreeMap::new();
    let mut pos = 0usize;
    while pos < b.len() {
        let (tag_raw, after_tag) = proto_decode_varint(b, pos as i64)?;
        let tag = tag_raw as u64;
        let field_num = tag >> 3;
        let wire_type = tag & 0x07;
        if field_num == 0 {
            return Err("proto.decode_fields encountered field number 0".to_string());
        }
        pos = after_tag as usize;
        let val_bytes = match wire_type {
            0 => {
                let (_, after_val) = proto_decode_varint(b, pos as i64)?;
                let slice = b[pos..after_val as usize].to_vec();
                pos = after_val as usize;
                slice
            }
            1 => {
                if pos + 8 > b.len() {
                    return Err("proto.decode_fields truncated 64-bit field".to_string());
                }
                let slice = b[pos..pos + 8].to_vec();
                pos += 8;
                slice
            }
            2 => {
                let (len_raw, after_len) = proto_decode_varint(b, pos as i64)?;
                let len = usize::try_from(len_raw)
                    .map_err(|_| "proto.decode_fields negative length".to_string())?;
                pos = after_len as usize;
                if pos.checked_add(len).is_none_or(|end| end > b.len()) {
                    return Err("proto.decode_fields truncated length-delimited field".to_string());
                }
                let slice = b[pos..pos + len].to_vec();
                pos += len;
                slice
            }
            5 => {
                if pos + 4 > b.len() {
                    return Err("proto.decode_fields truncated 32-bit field".to_string());
                }
                let slice = b[pos..pos + 4].to_vec();
                pos += 4;
                slice
            }
            other => {
                return Err(format!("proto.decode_fields unsupported wire type {other}"));
            }
        };
        out.entry(field_num.to_string()).or_default().push(val_bytes);
    }
    Ok(out)
}

pub fn proto_grpc_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(0u8);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn proto_grpc_unframe(frame: &[u8]) -> Result<Vec<u8>, String> {
    if frame.len() < 5 {
        return Err("proto.grpc_unframe expected at least 5-byte header".to_string());
    }
    if frame[0] != 0 && frame[0] != 1 {
        return Err(format!("proto.grpc_unframe invalid compression flag {}", frame[0]));
    }
    let len = u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]) as usize;
    if frame.len() < 5 + len {
        return Err(format!(
            "proto.grpc_unframe truncated frame: expected {} bytes, got {}",
            5 + len,
            frame.len()
        ));
    }
    Ok(frame[5..5 + len].to_vec())
}

pub fn proto_ws_encode_frame(opcode: i64, payload: &[u8], masked: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | ((opcode as u8) & 0x0f));
    let mask_bit = if masked { 0x80u8 } else { 0x00u8 };
    let len = payload.len();
    if len <= 125 {
        out.push(mask_bit | (len as u8));
    } else if len <= 65535 {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }

    if masked {
        let mask_vec = crypto_random_bytes(4).unwrap_or_else(|_| vec![0x37, 0xfa, 0x21, 0x3d]);
        let mask = [mask_vec[0], mask_vec[1], mask_vec[2], mask_vec[3]];
        out.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            out.push(b ^ mask[i % 4]);
        }
    } else {
        out.extend_from_slice(payload);
    }
    out
}

pub fn proto_ws_decode_frame(frame: &[u8]) -> Result<BTreeMap<String, String>, String> {
    if frame.len() < 2 {
        return Err("proto.ws_decode_frame truncated header".to_string());
    }
    let fin = (frame[0] & 0x80) != 0;
    let opcode = frame[0] & 0x0f;
    let masked = (frame[1] & 0x80) != 0;
    let len7 = frame[1] & 0x7f;

    let mut pos = 2usize;
    let payload_len = if len7 <= 125 {
        len7 as usize
    } else if len7 == 126 {
        if pos + 2 > frame.len() {
            return Err("proto.ws_decode_frame truncated 16-bit length".to_string());
        }
        let l = u16::from_be_bytes([frame[pos], frame[pos + 1]]) as usize;
        pos += 2;
        l
    } else {
        if pos + 8 > frame.len() {
            return Err("proto.ws_decode_frame truncated 64-bit length".to_string());
        }
        let l64 = u64::from_be_bytes([
            frame[pos],
            frame[pos + 1],
            frame[pos + 2],
            frame[pos + 3],
            frame[pos + 4],
            frame[pos + 5],
            frame[pos + 6],
            frame[pos + 7],
        ]);
        pos += 8;
        usize::try_from(l64).map_err(|_| "proto.ws_decode_frame length overflow".to_string())?
    };

    let mask_key = if masked {
        if pos + 4 > frame.len() {
            return Err("proto.ws_decode_frame truncated mask key".to_string());
        }
        let m = [frame[pos], frame[pos + 1], frame[pos + 2], frame[pos + 3]];
        pos += 4;
        Some(m)
    } else {
        None
    };

    let end = pos
        .checked_add(payload_len)
        .ok_or_else(|| "proto.ws_decode_frame length overflow".to_string())?;
    if end > frame.len() {
        return Err(format!(
            "proto.ws_decode_frame truncated payload: expected {end} bytes, got {}",
            frame.len()
        ));
    }

    let mut payload = frame[pos..end].to_vec();
    if let Some(m) = mask_key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }

    let mut map = BTreeMap::new();
    map.insert(
        "fin".to_string(),
        if fin { "true" } else { "false" }.to_string(),
    );
    map.insert("opcode".to_string(), opcode.to_string());
    map.insert("payload_hex".to_string(), hex_lower(&payload));
    map.insert(
        "payload_text".to_string(),
        String::from_utf8_lossy(&payload).into_owned(),
    );
    map.insert("consumed".to_string(), end.to_string());
    Ok(map)
}

// ---------------------------------------------------------------------------
// Compress (LZ4 Block Codec + IEEE 802.3 CRC-32)
// ---------------------------------------------------------------------------

pub fn compress_crc32(data: &[u8]) -> i64 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    (!crc) as i64
}

fn lz4_write_len(out: &mut Vec<u8>, mut extra: usize) {
    while extra >= 255 {
        out.push(255);
        extra -= 255;
    }
    out.push(extra as u8);
}

fn lz4_emit_literals(out: &mut Vec<u8>, lits: &[u8]) {
    if lits.is_empty() {
        return;
    }
    let lit_len = lits.len();
    let token_lit = lit_len.min(15) as u8;
    out.push(token_lit << 4);
    if lit_len >= 15 {
        lz4_write_len(out, lit_len - 15);
    }
    out.extend_from_slice(lits);
}

pub fn compress_lz4_compress(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(data.len() + data.len() / 255 + 16);
    if data.len() < 12 {
        lz4_emit_literals(&mut out, data);
        return out;
    }

    const HASH_LOG: usize = 12;
    const HASH_SIZE: usize = 1 << HASH_LOG;
    let mut table = [u32::MAX; HASH_SIZE];
    let mut anchor = 0usize;
    let mut pos = 0usize;
    let limit = data.len() - 5; // last 5 bytes must be literals per LZ4 block spec

    while pos + 4 <= limit {
        let seq = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
        let h = ((seq.wrapping_mul(2_654_435_761)) >> (32 - HASH_LOG)) as usize;
        let cand = table[h];
        table[h] = pos as u32;

        if cand != u32::MAX {
            let cand_idx = cand as usize;
            let dist = pos - cand_idx;
            if dist > 0
                && dist <= 65535
                && data[cand_idx..cand_idx + 4] == data[pos..pos + 4]
            {
                let mut match_len = 4usize;
                while pos + match_len < limit && data[cand_idx + match_len] == data[pos + match_len]
                {
                    match_len += 1;
                }

                let lit_len = pos - anchor;
                let enc_match = match_len - 4;
                let token_lit = lit_len.min(15) as u8;
                let token_match = enc_match.min(15) as u8;
                out.push((token_lit << 4) | token_match);

                if lit_len >= 15 {
                    lz4_write_len(&mut out, lit_len - 15);
                }
                out.extend_from_slice(&data[anchor..pos]);
                out.extend_from_slice(&(dist as u16).to_le_bytes());
                if enc_match >= 15 {
                    lz4_write_len(&mut out, enc_match - 15);
                }

                pos += match_len;
                anchor = pos;
                continue;
            }
        }
        pos += 1;
    }

    lz4_emit_literals(&mut out, &data[anchor..]);
    out
}

pub fn compress_lz4_decompress(data: &[u8], max_size: i64) -> Result<Vec<u8>, String> {
    if max_size < 0 {
        return Err(format!(
            "compress.lz4_decompress max_size must be >= 0, got {max_size}"
        ));
    }
    let max_cap = max_size as usize;
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos < data.len() {
        let token = data[pos];
        pos += 1;

        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                let Some(&b) = data.get(pos) else {
                    return Err("compress.lz4_decompress truncated literal length".to_string());
                };
                pos += 1;
                lit_len = lit_len
                    .checked_add(b as usize)
                    .ok_or_else(|| "compress.lz4_decompress literal length overflow".to_string())?;
                if b != 255 {
                    break;
                }
            }
        }

        if pos.checked_add(lit_len).is_none_or(|end| end > data.len()) {
            return Err("compress.lz4_decompress truncated literals".to_string());
        }
        if out
            .len()
            .checked_add(lit_len)
            .is_none_or(|total| total > max_cap)
        {
            return Err(format!(
                "compress.lz4_decompress output exceeds max_size {max_cap}"
            ));
        }
        out.extend_from_slice(&data[pos..pos + lit_len]);
        pos += lit_len;

        if pos == data.len() {
            break;
        }
        if pos + 2 > data.len() {
            return Err("compress.lz4_decompress truncated match offset".to_string());
        }
        let offset = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        pos += 2;
        if offset == 0 || offset > out.len() {
            return Err(format!(
                "compress.lz4_decompress invalid match offset {offset}"
            ));
        }

        let mut match_len = (token & 0x0f) as usize + 4;
        if (token & 0x0f) == 15 {
            loop {
                let Some(&b) = data.get(pos) else {
                    return Err("compress.lz4_decompress truncated match length".to_string());
                };
                pos += 1;
                match_len = match_len
                    .checked_add(b as usize)
                    .ok_or_else(|| "compress.lz4_decompress match length overflow".to_string())?;
                if b != 255 {
                    break;
                }
            }
        }

        if out
            .len()
            .checked_add(match_len)
            .is_none_or(|total| total > max_cap)
        {
            return Err(format!(
                "compress.lz4_decompress output exceeds max_size {max_cap}"
            ));
        }
        for _ in 0..match_len {
            let b = out[out.len() - offset];
            out.push(b);
        }
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// Regex (Linear-Time Thompson NFA)
// ---------------------------------------------------------------------------

pub fn regex_is_match(pattern: &str, text: &str) -> Result<bool, String> {
    let nfa = Nfa::compile(pattern)?;
    Ok(nfa.is_match(text))
}

pub fn regex_find(pattern: &str, text: &str) -> Result<Option<String>, String> {
    let nfa = Nfa::compile(pattern)?;
    Ok(nfa.find(text))
}

pub fn regex_find_all(pattern: &str, text: &str) -> Result<Vec<String>, String> {
    let nfa = Nfa::compile(pattern)?;
    Ok(nfa.find_all(text))
}

pub fn regex_replace_all(pattern: &str, text: &str, replacement: &str) -> Result<String, String> {
    let nfa = Nfa::compile(pattern)?;
    Ok(nfa.replace_all(text, replacement))
}

// ---------------------------------------------------------------------------
// Time (UTC RFC 3339)
// ---------------------------------------------------------------------------

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn is_leap_year(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

pub fn time_format_rfc3339(epoch_ms: i64) -> String {
    let total_secs = epoch_ms.div_euclid(1000);
    let ms = epoch_ms.rem_euclid(1000);
    let days = total_secs.div_euclid(86_400);
    let sec_of_day = total_secs.rem_euclid(86_400);
    let hour = sec_of_day / 3600;
    let min = (sec_of_day % 3600) / 60;
    let sec = sec_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    if ms == 0 {
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
    } else {
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}Z")
    }
}

pub fn time_parse_rfc3339(s: &str) -> Result<i64, String> {
    let bytes = s.as_bytes();
    if bytes.len() < 20 {
        return Err(format!("invalid RFC 3339 timestamp `{s}`"));
    }
    let parse_digits = |slice: &[u8]| -> Result<i64, String> {
        let st = std::str::from_utf8(slice).map_err(|_| format!("invalid timestamp `{s}`"))?;
        if !st.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("invalid digits in timestamp `{s}`"));
        }
        st.parse::<i64>()
            .map_err(|_| format!("invalid number in timestamp `{s}`"))
    };

    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(format!("invalid RFC 3339 format `{s}`"));
    }

    let year = parse_digits(&bytes[0..4])?;
    let month = parse_digits(&bytes[5..7])? as u32;
    let day = parse_digits(&bytes[8..10])? as u32;
    let hour = parse_digits(&bytes[11..13])?;
    let min = parse_digits(&bytes[14..16])?;
    let sec = parse_digits(&bytes[17..19])?;

    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return Err(format!("invalid calendar date in `{s}`"));
    }
    if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=60).contains(&sec) {
        return Err(format!("invalid time-of-day in `{s}`"));
    }

    let mut pos = 19usize;
    let mut ms = 0i64;
    if pos < bytes.len() && bytes[pos] == b'.' {
        pos += 1;
        let frac_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos == frac_start {
            return Err(format!("empty fractional seconds in `{s}`"));
        }
        let frac = &bytes[frac_start..pos];
        let mut mul = 100i64;
        for &d in frac.iter().take(3) {
            ms += ((d - b'0') as i64) * mul;
            mul /= 10;
        }
    }

    if pos >= bytes.len() {
        return Err(format!("missing timezone designator in `{s}`"));
    }
    let tz_offset_secs = match bytes[pos] {
        b'Z' | b'z' => {
            if pos + 1 != bytes.len() {
                return Err(format!("trailing characters after Z in `{s}`"));
            }
            0i64
        }
        b'+' | b'-' => {
            let sign = if bytes[pos] == b'+' { 1i64 } else { -1i64 };
            let rest = &bytes[pos + 1..];
            if rest.len() != 5 || rest[2] != b':' {
                return Err(format!("invalid timezone offset in `{s}`"));
            }
            let oh = parse_digits(&rest[0..2])?;
            let om = parse_digits(&rest[3..5])?;
            if !(0..=23).contains(&oh) || !(0..=59).contains(&om) {
                return Err(format!("invalid timezone offset range in `{s}`"));
            }
            sign * (oh * 3600 + om * 60)
        }
        _ => return Err(format!("invalid timezone designator in `{s}`")),
    };

    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + min * 60 + sec - tz_offset_secs;
    Ok(secs * 1000 + ms)
}

pub fn time_add_ms(epoch_ms: i64, delta_ms: i64) -> i64 {
    epoch_ms.saturating_add(delta_ms)
}

pub fn time_diff_ms(a_ms: i64, b_ms: i64) -> i64 {
    a_ms.saturating_sub(b_ms)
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
