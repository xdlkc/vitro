pub const PRELUDE_HEADER: &str = r#"#![allow(
    unused_variables,
    dead_code,
    unused_mut,
    unused_parens,
    unused_imports,
    unused_assignments,
    unreachable_code,
    non_snake_case,
    non_camel_case_types
)]

use std::cmp::Ordering as CmpOrdering;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub trait VitroLen {
    fn __vt_len(&self) -> i64;
}

impl VitroLen for String {
    fn __vt_len(&self) -> i64 {
        self.len() as i64
    }
}

impl<T> VitroLen for Vec<T> {
    fn __vt_len(&self) -> i64 {
        self.len() as i64
    }
}

impl<K, V> VitroLen for BTreeMap<K, V> {
    fn __vt_len(&self) -> i64 {
        self.len() as i64
    }
}

pub trait VitroGet<Idx> {
    type Out;
    fn __vt_get(&self, idx: Idx) -> Self::Out;
}

impl<T: Clone> VitroGet<i64> for Vec<T> {
    type Out = Option<T>;
    fn __vt_get(&self, idx: i64) -> Option<T> {
        if idx < 0 {
            None
        } else {
            self.get(idx as usize).cloned()
        }
    }
}

impl<K: Ord, V: Clone> VitroGet<K> for BTreeMap<K, V> {
    type Out = Option<V>;
    fn __vt_get(&self, key: K) -> Option<V> {
        self.get(&key).cloned()
    }
}

pub trait VitroIndex<Idx> {
    type Out;
    fn __vt_index(&self, idx: Idx) -> Self::Out;
}

impl<T: Clone> VitroIndex<i64> for Vec<T> {
    type Out = T;
    fn __vt_index(&self, idx: i64) -> T {
        if idx < 0 {
            panic!("list index out of bounds: {}", idx);
        }
        self[idx as usize].clone()
    }
}

impl<K: Ord, V: Clone> VitroIndex<K> for BTreeMap<K, V> {
    type Out = Option<V>;
    fn __vt_index(&self, key: K) -> Option<V> {
        self.get(&key).cloned()
    }
}

pub trait VitroAdd<Rhs = Self> {
    type Out;
    fn __vt_add(self, rhs: Rhs) -> Self::Out;
}

impl VitroAdd<i64> for i64 {
    type Out = i64;
    fn __vt_add(self, rhs: i64) -> i64 {
        self + rhs
    }
}

impl VitroAdd<f64> for f64 {
    type Out = f64;
    fn __vt_add(self, rhs: f64) -> f64 {
        self + rhs
    }
}

impl VitroAdd<String> for String {
    type Out = String;
    fn __vt_add(self, rhs: String) -> String {
        let mut out = self;
        out.push_str(&rhs);
        out
    }
}

pub fn __vitro_assert(cond: bool, msg: String) {
    if !cond {
        panic!("{}", msg);
    }
}

pub fn __vitro_to_string<T: std::fmt::Display>(v: T) -> String {
    v.to_string()
}

pub fn __vitro_min(a: i64, b: i64) -> i64 {
    a.min(b)
}

pub fn __vitro_max(a: i64, b: i64) -> i64 {
    a.max(b)
}

pub fn __vitro_parse_int(s: String) -> Result<i64, String> {
    s.trim()
        .parse::<i64>()
        .map_err(|e| format!("invalid integer `{}`: {}", s, e))
}

pub fn __vt_list_push<T: Clone>(list: &[T], item: T) -> Vec<T> {
    let mut out = list.to_vec();
    out.push(item);
    out
}

pub fn __vt_list_map<T: Clone, U>(
    list: &[T],
    f: std::sync::Arc<dyn Fn(T) -> U + Send + Sync>,
) -> Vec<U> {
    list.iter().cloned().map(|item| f(item)).collect()
}

pub fn __vt_list_filter<T: Clone>(
    list: &[T],
    f: std::sync::Arc<dyn Fn(T) -> bool + Send + Sync>,
) -> Vec<T> {
    list.iter()
        .filter(|item| f((*item).clone()))
        .cloned()
        .collect()
}

pub fn __vt_list_fold<T: Clone, U>(
    list: &[T],
    init: U,
    f: std::sync::Arc<dyn Fn(U, T) -> U + Send + Sync>,
) -> U {
    list.iter().cloned().fold(init, |acc, item| f(acc, item))
}

static __VITRO_NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);
static __VITRO_NEXT_CHANNEL_ID: AtomicU64 = AtomicU64::new(1);
static __VITRO_NEXT_FUTURE_ID: AtomicU64 = AtomicU64::new(1);

struct __VitroFutureState<T> {
    result: Option<T>,
    listeners: Vec<Box<dyn FnOnce(&T) + Send>>,
}

pub struct VitroFuture<T> {
    id: u64,
    inner: Arc<(Mutex<__VitroFutureState<T>>, Condvar)>,
}

impl<T> Clone for VitroFuture<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> std::fmt::Debug for VitroFuture<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VitroFuture").field("id", &self.id).finish()
    }
}

impl<T> PartialEq for VitroFuture<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T> VitroFuture<T> {
    pub fn __pending() -> Self {
        Self {
            id: __VITRO_NEXT_FUTURE_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new((
                Mutex::new(__VitroFutureState {
                    result: None,
                    listeners: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn __ready(val: T) -> Self {
        Self {
            id: __VITRO_NEXT_FUTURE_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new((
                Mutex::new(__VitroFutureState {
                    result: Some(val),
                    listeners: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn is_ready(&self) -> bool {
        let (lock, _) = &*self.inner;
        let state = lock.lock().unwrap_or_else(|p| p.into_inner());
        state.result.is_some()
    }
}

impl<T: Clone + Send + 'static> VitroFuture<T> {
    pub fn __resolve(&self, val: T) {
        let (lock, cv) = &*self.inner;
        let listeners = {
            let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
            if state.result.is_some() {
                return;
            }
            let listeners = std::mem::take(&mut state.listeners);
            state.result = Some(val.clone());
            listeners
        };
        cv.notify_all();
        for cb in listeners {
            cb(&val);
        }
    }

    pub fn __spawn<F>(f: F) -> Self
    where
        F: FnOnce() -> T + Send + 'static,
    {
        let fut = Self::__pending();
        let fut_bg = fut.clone();
        std::thread::spawn(move || {
            let val = f();
            fut_bg.__resolve(val);
        });
        fut
    }

    pub fn __on_ready<F>(&self, cb: F)
    where
        F: FnOnce(&T) + Send + 'static,
    {
        let (lock, _) = &*self.inner;
        let ready = {
            let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(ref v) = state.result {
                Some(v.clone())
            } else {
                state.listeners.push(Box::new(cb));
                return;
            }
        };
        if let Some(v) = ready {
            cb(&v);
        }
    }
}

impl<T: Clone> VitroFuture<T> {
    pub fn __vt_await(&self) -> T {
        let (lock, cv) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(ref v) = state.result {
                return v.clone();
            }
            state = cv.wait(state).unwrap_or_else(|p| p.into_inner());
        }
    }
}

struct __VitroTimerEntry {
    deadline: Instant,
    seq: u64,
    cb: Box<dyn FnOnce() + Send>,
}

impl PartialEq for __VitroTimerEntry {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.seq == other.seq
    }
}

impl Eq for __VitroTimerEntry {}

impl PartialOrd for __VitroTimerEntry {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

impl Ord for __VitroTimerEntry {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        other
            .deadline
            .cmp(&self.deadline)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

struct __VitroTimerReactor {
    inner: Arc<(Mutex<BinaryHeap<__VitroTimerEntry>>, Condvar)>,
    next_seq: AtomicU64,
}

impl __VitroTimerReactor {
    fn global() -> &'static Self {
        static REACTOR: OnceLock<__VitroTimerReactor> = OnceLock::new();
        REACTOR.get_or_init(|| {
            let inner = Arc::new((Mutex::new(BinaryHeap::<__VitroTimerEntry>::new()), Condvar::new()));
            let bg = Arc::clone(&inner);
            std::thread::spawn(move || {
                let (lock, cv) = &*bg;
                loop {
                    let due = {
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
                                    let wait = top.deadline.saturating_duration_since(now);
                                    let (g, _) = cv
                                        .wait_timeout(heap, wait)
                                        .unwrap_or_else(|p| p.into_inner());
                                    heap = g;
                                }
                            } else {
                                heap = cv.wait(heap).unwrap_or_else(|p| p.into_inner());
                            }
                        }
                    };
                    for cb in due {
                        cb();
                    }
                }
            });
            Self {
                inner,
                next_seq: AtomicU64::new(1),
            }
        })
    }

    fn schedule_ms<F: FnOnce() + Send + 'static>(&self, ms: i64, cb: F) {
        if ms <= 0 {
            cb();
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(ms as u64);
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        let (lock, cv) = &*self.inner;
        let mut heap = lock.lock().unwrap_or_else(|p| p.into_inner());
        heap.push(__VitroTimerEntry {
            deadline,
            seq,
            cb: Box::new(cb),
        });
        cv.notify_one();
    }
}

pub fn __vitro_panic_payload_to_string(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("task panicked: {}", s)
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("task panicked: {}", s)
    } else {
        "task panicked".to_string()
    }
}

pub struct VitroTask<T> {
    id: u64,
    handle: Arc<Mutex<Option<JoinHandle<Result<T, String>>>>>,
}

impl<T> Clone for VitroTask<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            handle: Arc::clone(&self.handle),
        }
    }
}

impl<T> std::fmt::Debug for VitroTask<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VitroTask")
            .field("id", &self.id)
            .finish()
    }
}

impl<T> PartialEq for VitroTask<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T> VitroTask<T> {
    pub(crate) fn __from_handle(handle: JoinHandle<Result<T, String>>) -> Self {
        Self {
            id: __VITRO_NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed),
            handle: Arc::new(Mutex::new(Some(handle))),
        }
    }

    pub fn join(&self) -> Result<T, String> {
        let handle = {
            let mut guard = self
                .handle
                .lock()
                .map_err(|_| "task handle mutex poisoned".to_string())?;
            guard.take()
        };
        match handle {
            Some(h) => match h.join() {
                Ok(res) => res,
                Err(payload) => Err(__vitro_panic_payload_to_string(payload)),
            },
            None => Err("task already joined".to_string()),
        }
    }
}

struct VitroChannelState<T> {
    queue: VecDeque<T>,
    closed: bool,
}

pub struct VitroChannel<T> {
    id: u64,
    inner: Arc<(Mutex<VitroChannelState<T>>, Condvar)>,
}

impl<T> Clone for VitroChannel<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> std::fmt::Debug for VitroChannel<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VitroChannel")
            .field("id", &self.id)
            .finish()
    }
}

impl<T> PartialEq for VitroChannel<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T> Default for VitroChannel<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> VitroChannel<T> {
    pub fn new() -> Self {
        Self {
            id: __VITRO_NEXT_CHANNEL_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new((
                Mutex::new(VitroChannelState {
                    queue: VecDeque::new(),
                    closed: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn send(&self, val: T) -> Result<(), String> {
        let (lock, cv) = &*self.inner;
        let mut state = lock
            .lock()
            .map_err(|_| "channel mutex poisoned".to_string())?;
        if state.closed {
            return Err("cannot send on closed channel".to_string());
        }
        state.queue.push_back(val);
        cv.notify_one();
        Ok(())
    }

    pub fn recv(&self) -> Option<T> {
        let (lock, cv) = &*self.inner;
        let mut state = lock.lock().ok()?;
        loop {
            if let Some(val) = state.queue.pop_front() {
                return Some(val);
            }
            if state.closed {
                return None;
            }
            state = cv.wait(state).ok()?;
        }
    }

    pub fn try_recv(&self) -> Option<T> {
        let (lock, _) = &*self.inner;
        let mut state = lock.lock().ok()?;
        state.queue.pop_front()
    }

    pub fn close(&self) {
        let (lock, cv) = &*self.inner;
        if let Ok(mut state) = lock.lock() {
            state.closed = true;
            cv.notify_all();
        }
    }
}

pub fn __vt_list_join(list: &[String], sep: String) -> String {
    list.join(&sep)
}

pub fn __vt_map_set<K: Ord + Clone, V: Clone>(
    map: &BTreeMap<K, V>,
    key: K,
    val: V,
) -> BTreeMap<K, V> {
    let mut out = map.clone();
    out.insert(key, val);
    out
}

pub fn __vt_map_remove<K: Ord + Clone, V: Clone>(
    map: &BTreeMap<K, V>,
    key: K,
) -> BTreeMap<K, V> {
    let mut out = map.clone();
    out.remove(&key);
    out
}
"#;

pub fn builtin_capability_methods(cap: &str) -> Option<&'static [&'static str]> {
    match cap {
        "io" => Some(&["println"]),
        "sys_clock" => Some(&["now_ms"]),
        "fs" => Some(&["read_text", "write_text", "exists"]),
        "log" => Some(&["info", "warn"]),
        "json" => Some(&[
            "stringify_str",
            "stringify_int",
            "pair",
            "object",
            "parse_object",
            "get_str",
            "get_int",
        ]),
        "http" => Some(&["get", "respond_once", "serve"]),
        "env" => Some(&["args", "get"]),
        "hash" => Some(&["sha256"]),
        "task" => Some(&["sleep_ms", "spawn", "parallel_map"]),
        "async_io" => Some(&[
            "sleep_ms",
            "yield_now",
            "read_text",
            "write_text",
            "http_get",
            "http_serve",
            "join_all",
            "race",
            "block_on",
        ]),
        _ => None,
    }
}

pub const BUILTIN_CAP_IO_BODY: &str = r#"    pub fn println(msg: String) {
        println!("{}", msg);
    }"#;

pub const BUILTIN_CAP_SYS_CLOCK_BODY: &str = r#"    pub fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }"#;

pub const BUILTIN_CAP_FS_BODY: &str = r#"    pub fn read_text(path: String) -> Result<String, String> {
        std::fs::read_to_string(&path).map_err(|e| e.to_string())
    }
    pub fn write_text(path: String, content: String) -> Result<(), String> {
        std::fs::write(&path, content.as_bytes()).map_err(|e| e.to_string())
    }
    pub fn exists(path: String) -> bool {
        std::path::Path::new(&path).exists()
    }"#;

pub const BUILTIN_CAP_LOG_BODY: &str = r#"    pub fn info(event: String, detail: String) {
        eprintln!("[INFO] {}: {}", event, detail);
    }
    pub fn warn(event: String, detail: String) {
        eprintln!("[WARN] {}: {}", event, detail);
    }"#;

pub const BUILTIN_CAP_JSON_BODY: &str = r#"    pub fn stringify_str(s: String) -> String {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\x08' => out.push_str("\\b"),
                '\x0c' => out.push_str("\\f"),
                c if (c as u32) < 0x20 => {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
    pub fn stringify_int(n: i64) -> String {
        n.to_string()
    }
    pub fn pair(k: String, v: String) -> String {
        format!("{}:{}", stringify_str(k), v)
    }
    pub fn object(pairs: Vec<String>) -> String {
        format!("{{{}}}", pairs.join(","))
    }

    enum __VtJsonValue {
        Null,
        Bool(bool),
        Int(i64),
        Float(f64),
        String(String),
        Array(Vec<__VtJsonValue>),
        Object(BTreeMap<String, __VtJsonValue>),
    }

    impl __VtJsonValue {
        fn to_compact_string(&self) -> String {
            match self {
                __VtJsonValue::Null => "null".to_string(),
                __VtJsonValue::Bool(b) => {
                    if *b {
                        "true".to_string()
                    } else {
                        "false".to_string()
                    }
                }
                __VtJsonValue::Int(i) => i.to_string(),
                __VtJsonValue::Float(f) => {
                    if f.is_finite() {
                        let s = f.to_string();
                        if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                            format!("{}.0", s)
                        } else {
                            s
                        }
                    } else {
                        "null".to_string()
                    }
                }
                __VtJsonValue::String(s) => stringify_str(s.clone()),
                __VtJsonValue::Array(items) => {
                    let parts: Vec<String> = items.iter().map(|v| v.to_compact_string()).collect();
                    format!("[{}]", parts.join(","))
                }
                __VtJsonValue::Object(map) => {
                    let parts: Vec<String> = map
                        .iter()
                        .map(|(k, v)| format!("{}:{}", stringify_str(k.clone()), v.to_compact_string()))
                        .collect();
                    format!("{{{}}}", parts.join(","))
                }
            }
        }

        fn to_field_string(&self) -> String {
            match self {
                __VtJsonValue::String(s) => s.clone(),
                other => other.to_compact_string(),
            }
        }
    }

    struct __VtJsonParser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> __VtJsonParser<'a> {
        fn skip_ws(&mut self) {
            while let Some(&b) = self.bytes.get(self.pos) {
                if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }

        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.pos).copied()
        }

        fn parse_root(input: &str) -> Result<__VtJsonValue, String> {
            let mut p = __VtJsonParser {
                bytes: input.as_bytes(),
                pos: 0,
            };
            p.skip_ws();
            let val = p.parse_value()?;
            p.skip_ws();
            if p.pos < p.bytes.len() {
                return Err(format!("unexpected trailing content at byte {}", p.pos));
            }
            Ok(val)
        }

        fn parse_value(&mut self) -> Result<__VtJsonValue, String> {
            self.skip_ws();
            match self.peek() {
                Some(b'n') => {
                    if self.bytes[self.pos..].starts_with(b"null") {
                        self.pos += 4;
                        Ok(__VtJsonValue::Null)
                    } else {
                        Err(format!("invalid literal at byte {}", self.pos))
                    }
                }
                Some(b't') => {
                    if self.bytes[self.pos..].starts_with(b"true") {
                        self.pos += 4;
                        Ok(__VtJsonValue::Bool(true))
                    } else {
                        Err(format!("invalid boolean at byte {}", self.pos))
                    }
                }
                Some(b'f') => {
                    if self.bytes[self.pos..].starts_with(b"false") {
                        self.pos += 5;
                        Ok(__VtJsonValue::Bool(false))
                    } else {
                        Err(format!("invalid boolean at byte {}", self.pos))
                    }
                }
                Some(b'"') => self.parse_string().map(__VtJsonValue::String),
                Some(b'[') => self.parse_array(),
                Some(b'{') => self.parse_object_inner(),
                Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
                Some(other) => Err(format!(
                    "unexpected JSON byte '{}' at {}",
                    other as char, self.pos
                )),
                None => Err("unexpected end of JSON input".to_string()),
            }
        }

        fn parse_string(&mut self) -> Result<String, String> {
            if self.peek() != Some(b'"') {
                return Err(format!("expected '\"' at byte {}", self.pos));
            }
            self.pos += 1;
            let mut out = String::new();
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b == b'"' {
                    self.pos += 1;
                    return Ok(out);
                }
                if b == b'\\' {
                    self.pos += 1;
                    let esc = *self
                        .bytes
                        .get(self.pos)
                        .ok_or_else(|| "unterminated escape".to_string())?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'b' => out.push('\x08'),
                        b'f' => out.push('\x0c'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u") {
                                    self.pos += 2;
                                    let low = self.parse_hex4()?;
                                    if (0xDC00..=0xDFFF).contains(&low) {
                                        let combined =
                                            0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00));
                                        if let Some(ch) = char::from_u32(combined) {
                                            out.push(ch);
                                            continue;
                                        }
                                    }
                                }
                                return Err("invalid UTF-16 surrogate in JSON string".to_string());
                            }
                            let ch = char::from_u32(code)
                                .ok_or_else(|| "invalid unicode scalar in JSON string".to_string())?;
                            out.push(ch);
                        }
                        other => return Err(format!("invalid escape '\\{}'", other as char)),
                    }
                } else {
                    let s = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|_| "invalid UTF-8 in JSON".to_string())?;
                    let ch = s
                        .chars()
                        .next()
                        .ok_or_else(|| "unterminated string".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
            Err("unterminated JSON string".to_string())
        }

        fn parse_hex4(&mut self) -> Result<u32, String> {
            let slice = self
                .bytes
                .get(self.pos..self.pos + 4)
                .ok_or_else(|| "truncated \\u escape".to_string())?;
            self.pos += 4;
            let hex_str =
                std::str::from_utf8(slice).map_err(|_| "invalid \\u escape".to_string())?;
            u32::from_str_radix(hex_str, 16)
                .map_err(|_| "invalid hex in \\u escape".to_string())
        }

        fn parse_number(&mut self) -> Result<__VtJsonValue, String> {
            let start = self.pos;
            if self.peek() == Some(b'-') {
                self.pos += 1;
            }
            let mut is_float = false;
            while let Some(b) = self.peek() {
                match b {
                    b'0'..=b'9' => self.pos += 1,
                    b'.' | b'e' | b'E' => {
                        is_float = true;
                        self.pos += 1;
                        if matches!(b, b'e' | b'E') && matches!(self.peek(), Some(b'+') | Some(b'-'))
                        {
                            self.pos += 1;
                        }
                    }
                    _ => break,
                }
            }
            let num_str = std::str::from_utf8(&self.bytes[start..self.pos])
                .map_err(|_| "invalid JSON number".to_string())?;
            if is_float {
                let f: f64 = num_str
                    .parse()
                    .map_err(|_| format!("invalid JSON float `{}`", num_str))?;
                Ok(__VtJsonValue::Float(f))
            } else {
                let i: i64 = num_str
                    .parse()
                    .map_err(|_| format!("invalid JSON int `{}`", num_str))?;
                Ok(__VtJsonValue::Int(i))
            }
        }

        fn parse_array(&mut self) -> Result<__VtJsonValue, String> {
            self.pos += 1;
            let mut items = Vec::new();
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(__VtJsonValue::Array(items));
            }
            loop {
                items.push(self.parse_value()?);
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(__VtJsonValue::Array(items));
                    }
                    _ => return Err(format!("expected ',' or ']' in JSON array at {}", self.pos)),
                }
            }
        }

        fn parse_object_inner(&mut self) -> Result<__VtJsonValue, String> {
            self.pos += 1;
            let mut map = BTreeMap::new();
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(__VtJsonValue::Object(map));
            }
            loop {
                self.skip_ws();
                let key = self.parse_string()?;
                self.skip_ws();
                if self.peek() != Some(b':') {
                    return Err(format!("expected ':' in JSON object at {}", self.pos));
                }
                self.pos += 1;
                let val = self.parse_value()?;
                map.insert(key, val);
                self.skip_ws();
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(__VtJsonValue::Object(map));
                    }
                    _ => return Err(format!("expected ',' or '}}' in JSON object at {}", self.pos)),
                }
            }
        }
    }

    pub fn parse_object(raw: String) -> Result<BTreeMap<String, String>, String> {
        match __VtJsonParser::parse_root(&raw)? {
            __VtJsonValue::Object(map) => Ok(map
                .into_iter()
                .map(|(k, v)| (k, v.to_field_string()))
                .collect()),
            _ => Err("expected JSON object".to_string()),
        }
    }

    pub fn get_str(raw: String, key: String) -> Option<String> {
        match __VtJsonParser::parse_root(&raw).ok()? {
            __VtJsonValue::Object(mut map) => match map.remove(&key)? {
                __VtJsonValue::String(s) => Some(s),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn get_int(raw: String, key: String) -> Option<i64> {
        match __VtJsonParser::parse_root(&raw).ok()? {
            __VtJsonValue::Object(map) => match map.get(&key)? {
                __VtJsonValue::Int(n) => Some(*n),
                _ => None,
            },
            _ => None,
        }
    }"#;

pub const BUILTIN_CAP_HTTP_BODY: &str = r#"    pub fn get(url: String) -> Result<String, String> {
        let rest = url
            .strip_prefix("http://")
            .ok_or_else(|| "only http:// URLs are supported".to_string())?;
        let (authority, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        if authority.is_empty() {
            return Err("missing host in URL".to_string());
        }
        let addr = if authority.contains(':') {
            authority.to_string()
        } else {
            format!("{}:80", authority)
        };
        let mut stream = TcpStream::connect(&addr).map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            path, authority
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&raw);
        if let Some(pos) = text.find("\r\n\r\n") {
            Ok(text[pos + 4..].to_string())
        } else if let Some(pos) = text.find("\n\n") {
            Ok(text[pos + 2..].to_string())
        } else {
            Ok(text.into_owned())
        }
    }
    pub fn respond_once(port: i64, status: i64, body: String) -> Result<String, String> {
        if !(1..=65535).contains(&port) {
            return Err(format!("invalid port: {}", port));
        }
        let listener =
            TcpListener::bind(format!("127.0.0.1:{}", port)).map_err(|e| e.to_string())?;
        let (mut stream, _) = listener.accept().map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut buf = [0u8; 4096];
        let mut req = Vec::new();
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    req.extend_from_slice(&buf[..n]);
                    if req.windows(4).any(|w| w == b"\r\n\r\n")
                        || req.windows(2).any(|w| w == b"\n\n")
                        || req.len() >= 65536
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let reason = match status {
            200 => "OK",
            201 => "Created",
            204 => "No Content",
            400 => "Bad Request",
            404 => "Not Found",
            500 => "Internal Server Error",
            _ => "OK",
        };
        let resp = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            status,
            reason,
            body.len(),
            body
        );
        stream
            .write_all(resp.as_bytes())
            .map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        let req_text = String::from_utf8_lossy(&req);
        let first_line = req_text.lines().next().unwrap_or("").trim().to_string();
        Ok(first_line)
    }
    fn handle_connection(
        mut stream: TcpStream,
        handler: &(dyn Fn(String, String) -> String + Send + Sync),
    ) -> Result<(), String> {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut buf = [0u8; 4096];
        let mut req = Vec::new();
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    req.extend_from_slice(&buf[..n]);
                    if req.windows(4).any(|w| w == b"\r\n\r\n")
                        || req.windows(2).any(|w| w == b"\n\n")
                        || req.len() >= 65536
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let req_text = String::from_utf8_lossy(&req);
        let first_line = req_text.lines().next().unwrap_or("").trim();
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_string();
        let path = parts.next().unwrap_or("/").to_string();
        let body = handler(method, path);
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(resp.as_bytes())
            .map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn serve(
        port: i64,
        max_requests: i64,
        handler: std::sync::Arc<dyn Fn(String, String) -> String + Send + Sync>,
    ) -> Result<i64, String> {
        if !(1..=65535).contains(&port) {
            return Err(format!("invalid port: {}", port));
        }
        if max_requests < 0 {
            return Err(format!("invalid max_requests: {}", max_requests));
        }
        let listener =
            TcpListener::bind(format!("127.0.0.1:{}", port)).map_err(|e| e.to_string())?;
        if max_requests == 0 {
            return Ok(0);
        }
        let handler_ref = &*handler;
        let results: Vec<Result<(), String>> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(max_requests as usize);
            for _ in 0..max_requests {
                match listener.accept() {
                    Ok((stream, _)) => {
                        handles.push(s.spawn(move || handle_connection(stream, handler_ref)));
                    }
                    Err(e) => {
                        for h in handles {
                            let _ = h.join();
                        }
                        return Err(e.to_string());
                    }
                }
            }
            let mut out = Vec::with_capacity(handles.len());
            for h in handles {
                match h.join() {
                    Ok(res) => out.push(res),
                    Err(payload) => out.push(Err(__vitro_panic_payload_to_string(payload))),
                }
            }
            Ok(out)
        })?;
        let mut handled: i64 = 0;
        for res in results {
            res?;
            handled += 1;
        }
        Ok(handled)
    }"#;

pub const BUILTIN_CAP_ENV_BODY: &str = r#"    pub fn args() -> Vec<String> {
        std::env::args().collect()
    }
    pub fn get(key: String) -> Option<String> {
        std::env::var(&key).ok()
    }"#;

pub const BUILTIN_CAP_HASH_BODY: &str = r#"    pub fn sha256(input: String) -> String {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
            0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
            0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
            0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
            0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
            0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
            0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
        ];
        let mut h: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
            0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
        ];
        let mut data = input.as_bytes().to_vec();
        let bit_len = (data.len() as u64) * 8;
        data.push(0x80);
        while data.len() % 64 != 56 {
            data.push(0);
        }
        data.extend_from_slice(&bit_len.to_be_bytes());
        for chunk in data.chunks_exact(64) {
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
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);
                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }
            h[0] = h[0].wrapping_add(a);
            h[1] = h[1].wrapping_add(b);
            h[2] = h[2].wrapping_add(c);
            h[3] = h[3].wrapping_add(d);
            h[4] = h[4].wrapping_add(e);
            h[5] = h[5].wrapping_add(f);
            h[6] = h[6].wrapping_add(g);
            h[7] = h[7].wrapping_add(hh);
        }
        format!(
            "{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}",
            h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]
        )
    }"#;

pub const BUILTIN_CAP_TASK_BODY: &str = r#"    pub fn sleep_ms(ms: i64) {
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms as u64));
        }
    }
    pub fn spawn<T: Send + 'static>(
        f: std::sync::Arc<dyn Fn() -> T + Send + Sync>,
    ) -> VitroTask<T> {
        let handle = std::thread::spawn(move || {
            match catch_unwind(AssertUnwindSafe(|| f())) {
                Ok(val) => Ok(val),
                Err(payload) => Err(__vitro_panic_payload_to_string(payload)),
            }
        });
        VitroTask::__from_handle(handle)
    }
    pub fn parallel_map<T: Clone + Send + Sync + 'static, R: Send + 'static>(
        items: Vec<T>,
        f: std::sync::Arc<dyn Fn(T) -> R + Send + Sync>,
    ) -> Vec<R> {
        let len = items.len();
        if len == 0 {
            return Vec::new();
        }
        if len == 1 {
            return vec![f(items.into_iter().next().unwrap())];
        }
        let max_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);
        let worker_count = len.min(max_threads);
        if worker_count <= 1 {
            return items.into_iter().map(|item| f(item)).collect();
        }
        let next_idx = AtomicUsize::new(0);
        let items_ref = &items;
        let f_ref = &f;
        let worker_chunks: Vec<Vec<(usize, R)>> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                handles.push(s.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        if idx >= len {
                            break;
                        }
                        let res = f_ref(items_ref[idx].clone());
                        local.push((idx, res));
                    }
                    local
                }));
            }
            let mut all = Vec::with_capacity(worker_count);
            for h in handles {
                match h.join() {
                    Ok(chunk) => all.push(chunk),
                    Err(payload) => std::panic::resume_unwind(payload),
                }
            }
            all
        });
        let mut slots: Vec<Option<R>> = (0..len).map(|_| None).collect();
        for chunk in worker_chunks {
            for (idx, val) in chunk {
                slots[idx] = Some(val);
            }
        }
        slots
            .into_iter()
            .map(|slot| slot.expect("parallel_map slot populated"))
            .collect()
    }"#;

pub const BUILTIN_CAP_ASYNC_IO_BODY: &str = r#"    pub fn sleep_ms(ms: i64) -> VitroFuture<()> {
        if ms <= 0 {
            return VitroFuture::__ready(());
        }
        let fut = VitroFuture::__pending();
        let fut_bg = fut.clone();
        __VitroTimerReactor::global().schedule_ms(ms, move || {
            fut_bg.__resolve(());
        });
        fut
    }

    pub fn yield_now() -> VitroFuture<()> {
        std::thread::yield_now();
        VitroFuture::__ready(())
    }

    pub fn read_text(path: String) -> VitroFuture<Result<String, String>> {
        VitroFuture::__spawn(move || std::fs::read_to_string(&path).map_err(|e| e.to_string()))
    }

    pub fn write_text(path: String, content: String) -> VitroFuture<Result<(), String>> {
        VitroFuture::__spawn(move || {
            std::fs::write(&path, content.as_bytes()).map_err(|e| e.to_string())
        })
    }

    pub fn http_get(url: String) -> VitroFuture<Result<String, String>> {
        VitroFuture::__spawn(move || {
            let rest = url
                .strip_prefix("http://")
                .ok_or_else(|| "only http:// URLs are supported".to_string())?;
            let (authority, path) = match rest.find('/') {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, "/"),
            };
            if authority.is_empty() {
                return Err("missing host in URL".to_string());
            }
            let addr = if authority.contains(':') {
                authority.to_string()
            } else {
                format!("{}:80", authority)
            };
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match TcpStream::connect(&addr) {
                    Ok(s) => break s,
                    Err(e)
                        if Instant::now() < deadline
                            && e.kind() == ErrorKind::ConnectionRefused =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => return Err(e.to_string()),
                }
            };
            stream.set_nonblocking(true).map_err(|e| e.to_string())?;
            let req = format!(
                "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                path, authority
            );
            let req_bytes = req.as_bytes();
            let mut written = 0usize;
            while written < req_bytes.len() {
                match stream.write(&req_bytes[written..]) {
                    Ok(0) => return Err("unexpected EOF writing HTTP request".to_string()),
                    Ok(n) => written += n,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return Err("timed out writing HTTP request".to_string());
                        }
                        std::thread::sleep(Duration::from_micros(250));
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => raw.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            return Err("timed out reading HTTP response".to_string());
                        }
                        std::thread::sleep(Duration::from_micros(250));
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            let text = String::from_utf8_lossy(&raw);
            if let Some(pos) = text.find("\r\n\r\n") {
                Ok(text[pos + 4..].to_string())
            } else if let Some(pos) = text.find("\n\n") {
                Ok(text[pos + 2..].to_string())
            } else {
                Ok(text.into_owned())
            }
        })
    }

    enum __VtAsyncConn {
        Reading {
            stream: TcpStream,
            buf: Vec<u8>,
        },
        Handling {
            stream: TcpStream,
            rx: mpsc::Receiver<Result<String, String>>,
        },
        Writing {
            stream: TcpStream,
            resp: Vec<u8>,
            written: usize,
        },
    }

    pub fn http_serve(
        port: i64,
        max_requests: i64,
        handler: std::sync::Arc<dyn Fn(String, String) -> String + Send + Sync>,
    ) -> VitroFuture<Result<i64, String>> {
        if !(1..=65535).contains(&port) {
            return VitroFuture::__ready(Err(format!("invalid port: {}", port)));
        }
        if max_requests < 0 {
            return VitroFuture::__ready(Err(format!("invalid max_requests: {}", max_requests)));
        }
        let listener = match TcpListener::bind(format!("127.0.0.1:{}", port)) {
            Ok(l) => l,
            Err(e) => return VitroFuture::__ready(Err(e.to_string())),
        };
        if let Err(e) = listener.set_nonblocking(true) {
            return VitroFuture::__ready(Err(e.to_string()));
        }
        if max_requests == 0 {
            return VitroFuture::__ready(Ok(0));
        }

        VitroFuture::__spawn(move || {
            let max_req = max_requests as usize;
            let mut accepted = 0usize;
            let mut served = 0i64;
            let mut first_err: Option<String> = None;
            let mut conns: Vec<__VtAsyncConn> = Vec::new();
            let mut tmp = [0u8; 2048];

            while accepted < max_req || !conns.is_empty() {
                let mut progressed = false;
                while accepted < max_req {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            progressed = true;
                            if let Err(e) = stream.set_nonblocking(true) {
                                if first_err.is_none() {
                                    first_err = Some(e.to_string());
                                }
                                accepted += 1;
                                continue;
                            }
                            conns.push(__VtAsyncConn::Reading {
                                stream,
                                buf: Vec::new(),
                            });
                            accepted += 1;
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(e.to_string());
                            }
                            accepted = max_req;
                            break;
                        }
                    }
                }

                let mut next_conns = Vec::with_capacity(conns.len());
                for conn in conns {
                    match conn {
                        __VtAsyncConn::Reading { mut stream, mut buf } => {
                            let mut done = false;
                            let mut failed = false;
                            loop {
                                match stream.read(&mut tmp) {
                                    Ok(0) => {
                                        done = true;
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
                                            done = true;
                                            break;
                                        }
                                    }
                                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                                    Err(e) => {
                                        if first_err.is_none() {
                                            first_err = Some(e.to_string());
                                        }
                                        failed = true;
                                        break;
                                    }
                                }
                            }
                            if failed {
                                continue;
                            }
                            if done {
                                let req_text = String::from_utf8_lossy(&buf);
                                let first_line = req_text.lines().next().unwrap_or("").trim();
                                let mut parts = first_line.split_whitespace();
                                let method = parts.next().unwrap_or("GET").to_string();
                                let path = parts.next().unwrap_or("/").to_string();
                                let h = Arc::clone(&handler);
                                let (tx, rx) = mpsc::channel();
                                std::thread::spawn(move || {
                                    let res = catch_unwind(AssertUnwindSafe(|| h(method, path)))
                                        .map_err(__vitro_panic_payload_to_string);
                                    let _ = tx.send(res);
                                });
                                next_conns.push(__VtAsyncConn::Handling { stream, rx });
                            } else {
                                next_conns.push(__VtAsyncConn::Reading { stream, buf });
                            }
                        }
                        __VtAsyncConn::Handling { stream, rx } => match rx.try_recv() {
                            Ok(Ok(body)) => {
                                progressed = true;
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                )
                                .into_bytes();
                                next_conns.push(__VtAsyncConn::Writing {
                                    stream,
                                    resp,
                                    written: 0,
                                });
                            }
                            Ok(Err(e)) => {
                                progressed = true;
                                if first_err.is_none() {
                                    first_err = Some(e);
                                }
                            }
                            Err(mpsc::TryRecvError::Empty) => {
                                next_conns.push(__VtAsyncConn::Handling { stream, rx });
                            }
                            Err(mpsc::TryRecvError::Disconnected) => {
                                progressed = true;
                                if first_err.is_none() {
                                    first_err = Some("http_serve handler disconnected".to_string());
                                }
                            }
                        },
                        __VtAsyncConn::Writing {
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
                                        if first_err.is_none() {
                                            first_err = Some(e.to_string());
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
                                next_conns.push(__VtAsyncConn::Writing {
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

            if let Some(err) = first_err {
                Err(err)
            } else {
                Ok(served)
            }
        })
    }

    pub fn join_all<T: Clone + Send + 'static>(
        futures: Vec<VitroFuture<T>>,
    ) -> VitroFuture<Vec<T>> {
        if futures.is_empty() {
            return VitroFuture::__ready(Vec::new());
        }
        let out = VitroFuture::__pending();
        let count = futures.len();
        let state = Arc::new(Mutex::new((count, (0..count).map(|_| None).collect::<Vec<Option<T>>>())));
        for (idx, f) in futures.into_iter().enumerate() {
            let state_c = Arc::clone(&state);
            let out_c = out.clone();
            f.__on_ready(move |val| {
                let done = {
                    let mut guard = state_c.lock().unwrap_or_else(|p| p.into_inner());
                    guard.1[idx] = Some(val.clone());
                    guard.0 -= 1;
                    if guard.0 == 0 {
                        Some(std::mem::take(&mut guard.1))
                    } else {
                        None
                    }
                };
                if let Some(slots) = done {
                    let vals: Vec<T> = slots.into_iter().map(|s| s.unwrap()).collect();
                    out_c.__resolve(vals);
                }
            });
        }
        out
    }

    pub fn race<T: Clone + Send + 'static>(
        futures: Vec<VitroFuture<T>>,
    ) -> VitroFuture<Result<T, String>> {
        if futures.is_empty() {
            return VitroFuture::__ready(Err("async_io.race called with empty list".to_string()));
        }
        let out = VitroFuture::__pending();
        let claimed = Arc::new(AtomicBool::new(false));
        for f in futures {
            let claimed_c = Arc::clone(&claimed);
            let out_c = out.clone();
            f.__on_ready(move |val| {
                if !claimed_c.swap(true, Ordering::AcqRel) {
                    out_c.__resolve(Ok(val.clone()));
                }
            });
        }
        out
    }

    pub fn block_on<T: Clone + Send + 'static>(future: VitroFuture<T>) -> T {
        future.__vt_await()
    }"#;
