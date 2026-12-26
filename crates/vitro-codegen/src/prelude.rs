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
use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VitroList<T>(pub Arc<Vec<T>>);

impl<T> Default for VitroList<T> {
    fn default() -> Self {
        Self(Arc::new(Vec::new()))
    }
}

impl<T> std::ops::Deref for VitroList<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.0.as_slice()
    }
}

impl<T> VitroList<T> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn from_vec(v: Vec<T>) -> Self {
        Self(Arc::new(v))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn as_slice(&self) -> &[T] {
        self.0.as_slice()
    }
}

impl<T: Clone> VitroList<T> {
    pub fn __vt_push_owned(mut self, item: T) -> Self {
        Arc::make_mut(&mut self.0).push(item);
        self
    }
}

impl<T: Clone> IntoIterator for VitroList<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        match Arc::try_unwrap(self.0) {
            Ok(v) => v.into_iter(),
            Err(arc) => arc.as_ref().clone().into_iter(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VitroMap<K, V>(pub Arc<BTreeMap<K, V>>);

impl<K: Ord, V> Default for VitroMap<K, V> {
    fn default() -> Self {
        Self(Arc::new(BTreeMap::new()))
    }
}

impl<K, V> std::ops::Deref for VitroMap<K, V> {
    type Target = BTreeMap<K, V>;
    fn deref(&self) -> &BTreeMap<K, V> {
        &self.0
    }
}

impl<K: Ord, V> VitroMap<K, V> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn from_map(map: BTreeMap<K, V>) -> Self {
        Self(Arc::new(map))
    }
}

impl<K: Ord + Clone, V: Clone> VitroMap<K, V> {
    pub fn __vt_set_owned(mut self, key: K, val: V) -> Self {
        Arc::make_mut(&mut self.0).insert(key, val);
        self
    }
    pub fn __vt_remove_owned(mut self, key: K) -> Self {
        Arc::make_mut(&mut self.0).remove(&key);
        self
    }
}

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

impl<T> VitroLen for VitroList<T> {
    fn __vt_len(&self) -> i64 {
        self.0.len() as i64
    }
}

impl<K, V> VitroLen for BTreeMap<K, V> {
    fn __vt_len(&self) -> i64 {
        self.len() as i64
    }
}

impl<K, V> VitroLen for VitroMap<K, V> {
    fn __vt_len(&self) -> i64 {
        self.0.len() as i64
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

impl<T: Clone> VitroGet<i64> for VitroList<T> {
    type Out = Option<T>;
    fn __vt_get(&self, idx: i64) -> Option<T> {
        if idx < 0 {
            None
        } else {
            self.0.get(idx as usize).cloned()
        }
    }
}

impl<K: Ord, V: Clone> VitroGet<K> for BTreeMap<K, V> {
    type Out = Option<V>;
    fn __vt_get(&self, key: K) -> Option<V> {
        self.get(&key).cloned()
    }
}

impl<K: Ord, V: Clone> VitroGet<K> for VitroMap<K, V> {
    type Out = Option<V>;
    fn __vt_get(&self, key: K) -> Option<V> {
        self.0.get(&key).cloned()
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

impl<T: Clone> VitroIndex<i64> for VitroList<T> {
    type Out = T;
    fn __vt_index(&self, idx: i64) -> T {
        if idx < 0 {
            panic!("list index out of bounds: {}", idx);
        }
        self.0[idx as usize].clone()
    }
}

impl<K: Ord, V: Clone> VitroIndex<K> for BTreeMap<K, V> {
    type Out = Option<V>;
    fn __vt_index(&self, key: K) -> Option<V> {
        self.get(&key).cloned()
    }
}

impl<K: Ord, V: Clone> VitroIndex<K> for VitroMap<K, V> {
    type Out = Option<V>;
    fn __vt_index(&self, key: K) -> Option<V> {
        self.0.get(&key).cloned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct VitroBytes(pub Arc<Vec<u8>>);

fn __vt_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl VitroBytes {
    pub fn new() -> Self {
        Self(Arc::new(Vec::new()))
    }
    pub fn from_vec(v: Vec<u8>) -> Self {
        Self(Arc::new(v))
    }
    pub fn from_string(s: String) -> Self {
        Self(Arc::new(s.into_bytes()))
    }
    pub fn from_list(xs: VitroList<i64>) -> Self {
        Self(Arc::new(xs.0.iter().map(|&b| b as u8).collect()))
    }
    pub fn from_hex(hex: String) -> Result<Self, String> {
        let s = hex.trim();
        if s.len() % 2 != 0 {
            return Err(format!("invalid hex length: {}", s.len()));
        }
        let raw = s.as_bytes();
        let mut out = Vec::with_capacity(raw.len() / 2);
        for pair in raw.chunks_exact(2) {
            let hi = __vt_hex_nibble(pair[0]).ok_or_else(|| {
                format!(
                    "invalid hex byte `{}`",
                    String::from_utf8_lossy(pair)
                )
            })?;
            let lo = __vt_hex_nibble(pair[1]).ok_or_else(|| {
                format!(
                    "invalid hex byte `{}`",
                    String::from_utf8_lossy(pair)
                )
            })?;
            out.push((hi << 4) | lo);
        }
        Ok(Self(Arc::new(out)))
    }
    pub fn len(&self) -> i64 {
        self.0.len() as i64
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn get(&self, i: i64) -> Option<i64> {
        if i < 0 {
            None
        } else {
            self.0.get(i as usize).map(|&b| b as i64)
        }
    }
    pub fn slice(&self, start: i64, end: i64) -> Self {
        let len = self.0.len();
        let s = if start <= 0 { 0 } else { (start as usize).min(len) };
        let e = if end <= 0 { 0 } else { (end as usize).min(len) };
        if s >= e {
            Self::new()
        } else {
            Self::from_vec(self.0[s..e].to_vec())
        }
    }
    pub fn concat(&self, other: Self) -> Self {
        let mut out = self.clone();
        Arc::make_mut(&mut out.0).extend_from_slice(&other.0);
        out
    }
    pub fn push(&self, b: i64) -> Self {
        let mut out = self.clone();
        Arc::make_mut(&mut out.0).push(b as u8);
        out
    }
    pub fn to_string(&self) -> Result<String, String> {
        String::from_utf8(self.0.as_ref().clone()).map_err(|e| e.to_string())
    }
    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(self.0.len() * 2);
        for &b in self.0.iter() {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
        out
    }
    pub fn to_list(&self) -> VitroList<i64> {
        VitroList::from_vec(self.0.iter().map(|&b| b as i64).collect())
    }
    pub fn starts_with(&self, prefix: Self) -> bool {
        self.0.starts_with(&prefix.0)
    }
    pub fn find(&self, needle: Self) -> Option<i64> {
        if needle.0.is_empty() {
            return Some(0);
        }
        if needle.0.len() > self.0.len() {
            return None;
        }
        self.0
            .windows(needle.0.len())
            .position(|w| w == needle.0.as_slice())
            .map(|idx| idx as i64)
    }
}

impl VitroLen for VitroBytes {
    fn __vt_len(&self) -> i64 {
        self.0.len() as i64
    }
}

impl VitroGet<i64> for VitroBytes {
    type Out = Option<i64>;
    fn __vt_get(&self, idx: i64) -> Option<i64> {
        self.get(idx)
    }
}

impl VitroIndex<i64> for VitroBytes {
    type Out = i64;
    fn __vt_index(&self, idx: i64) -> i64 {
        if idx < 0 {
            panic!("bytes index out of bounds: {}", idx);
        }
        self.0[idx as usize] as i64
    }
}

static __VITRO_NEXT_BYTEBUF_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct VitroByteBuf {
    id: u64,
    inner: Arc<Mutex<Vec<u8>>>,
}

impl std::fmt::Debug for VitroByteBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.inner.lock().map(|g| g.len()).unwrap_or(0);
        f.debug_struct("VitroByteBuf")
            .field("id", &self.id)
            .field("len", &len)
            .finish()
    }
}

impl PartialEq for VitroByteBuf {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for VitroByteBuf {}

impl Default for VitroByteBuf {
    fn default() -> Self {
        Self::new()
    }
}

impl VitroByteBuf {
    pub fn new() -> Self {
        Self {
            id: __VITRO_NEXT_BYTEBUF_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn with_capacity(cap: i64) -> Self {
        let n = if cap <= 0 { 0 } else { (cap as usize).min(64 * 1024 * 1024) };
        Self {
            id: __VITRO_NEXT_BYTEBUF_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new(Mutex::new(Vec::with_capacity(n))),
        }
    }

    pub fn write_bytes(&self, b: VitroBytes) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.extend_from_slice(&b.0);
    }

    pub fn write_string(&self, s: String) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.extend_from_slice(s.as_bytes());
    }

    pub fn write_u8(&self, v: i64) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.push(v as u8);
    }

    pub fn write_u32_be(&self, v: i64) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.extend_from_slice(&(v as u32).to_be_bytes());
    }

    pub fn len(&self) -> i64 {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.len() as i64
    }

    pub fn is_empty(&self) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.is_empty()
    }

    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.clear();
    }

    pub fn freeze(&self) -> VitroBytes {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        VitroBytes::from_vec(guard.clone())
    }
}

impl VitroLen for VitroByteBuf {
    fn __vt_len(&self) -> i64 {
        self.len()
    }
}

pub trait VitroPush<T> {
    type Out;
    fn __vt_push(&self, item: T) -> Self::Out;
}

impl<T: Clone> VitroPush<T> for VitroList<T> {
    type Out = VitroList<T>;
    fn __vt_push(&self, item: T) -> VitroList<T> {
        self.clone().__vt_push_owned(item)
    }
}

impl VitroPush<i64> for VitroBytes {
    type Out = VitroBytes;
    fn __vt_push(&self, item: i64) -> VitroBytes {
        self.push(item)
    }
}

pub trait VitroStartsWith<P> {
    fn __vt_starts_with(&self, prefix: P) -> bool;
}

impl VitroStartsWith<String> for String {
    fn __vt_starts_with(&self, prefix: String) -> bool {
        self.starts_with(prefix.as_str())
    }
}

impl VitroStartsWith<VitroBytes> for VitroBytes {
    fn __vt_starts_with(&self, prefix: VitroBytes) -> bool {
        self.starts_with(prefix)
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

pub fn __vt_list_push<T: Clone>(list: &VitroList<T>, item: T) -> VitroList<T> {
    let mut out = list.0.as_ref().clone();
    out.push(item);
    VitroList::from_vec(out)
}

pub fn __vt_list_map<T: Clone, U>(
    list: &VitroList<T>,
    f: std::sync::Arc<dyn Fn(T) -> U + Send + Sync>,
) -> VitroList<U> {
    VitroList::from_vec(list.0.iter().cloned().map(|item| f(item)).collect())
}

pub fn __vt_list_filter<T: Clone>(
    list: &VitroList<T>,
    f: std::sync::Arc<dyn Fn(T) -> bool + Send + Sync>,
) -> VitroList<T> {
    VitroList::from_vec(
        list.0
            .iter()
            .filter(|item| f((*item).clone()))
            .cloned()
            .collect(),
    )
}

pub fn __vt_list_fold<T: Clone, U>(
    list: &VitroList<T>,
    init: U,
    f: std::sync::Arc<dyn Fn(U, T) -> U + Send + Sync>,
) -> U {
    list.0.iter().cloned().fold(init, |acc, item| f(acc, item))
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

pub fn __vt_sha256_bytes(input: &[u8]) -> [u8; 32] {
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
    let mut data = input.to_vec();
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
    let mut out = [0u8; 32];
    for (idx, word) in h.iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub struct __VitroWorkerPool {
    inner: Arc<(Mutex<VecDeque<Box<dyn FnOnce() + Send>>>, Condvar)>,
}

impl __VitroWorkerPool {
    pub fn global() -> &'static Self {
        static POOL: OnceLock<__VitroWorkerPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(2, 32);
            let inner = Arc::new((
                Mutex::new(VecDeque::<Box<dyn FnOnce() + Send>>::new()),
                Condvar::new(),
            ));
            for i in 0..workers {
                let shared = Arc::clone(&inner);
                let _ = std::thread::Builder::new()
                    .name(format!("vitro-pool-{i}"))
                    .spawn(move || {
                        let (lock, cv) = &*shared;
                        loop {
                            let task = {
                                let mut q = lock.lock().unwrap_or_else(|p| p.into_inner());
                                loop {
                                    if let Some(job) = q.pop_front() {
                                        break job;
                                    }
                                    q = cv.wait(q).unwrap_or_else(|p| p.into_inner());
                                }
                            };
                            let _ = catch_unwind(AssertUnwindSafe(task));
                        }
                    });
            }
            Self { inner }
        })
    }

    pub fn submit<F: FnOnce() + Send + 'static>(&self, job: F) {
        let (lock, cv) = &*self.inner;
        let mut q = lock.lock().unwrap_or_else(|p| p.into_inner());
        q.push_back(Box::new(job));
        cv.notify_one();
    }
}

#[cfg(unix)]
pub fn __vt_set_nonblocking_fd(fd: i32) -> Result<(), String> {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    const O_NONBLOCK_FLAG: i32 = 0x4;
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    )))]
    const O_NONBLOCK_FLAG: i32 = 0o4000;
    const F_GETFL_CMD: i32 = 3;
    const F_SETFL_CMD: i32 = 4;

    unsafe extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    unsafe {
        let flags = fcntl(fd, F_GETFL_CMD);
        if flags < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if (flags & O_NONBLOCK_FLAG) == 0 {
            let rc = fcntl(fd, F_SETFL_CMD, flags | O_NONBLOCK_FLAG);
            if rc < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
struct __VitroIoWaiter {
    fd: i32,
    write: bool,
    cb: Box<dyn FnOnce() + Send>,
}

#[cfg(unix)]
pub struct __VitroIoReactor {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    poller_fd: i32,
    #[cfg(target_os = "linux")]
    poller_fd: i32,
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "linux"
    )))]
    wake_write_fd: i32,
    waiters: Arc<Mutex<BTreeMap<u64, __VitroIoWaiter>>>,
    next_token: AtomicU64,
}

#[cfg(all(
    unix,
    any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    )
))]
impl __VitroIoReactor {
    pub fn global() -> &'static Self {
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct __VitroKevent {
            ident: usize,
            filter: i16,
            flags: u16,
            fflags: u32,
            data: isize,
            udata: *mut std::ffi::c_void,
        }
        #[repr(C)]
        struct __VitroTimespec {
            tv_sec: isize,
            tv_nsec: isize,
        }
        const EVFILT_READ: i16 = -1;
        const EVFILT_WRITE: i16 = -2;
        const EV_ADD: u16 = 0x1;
        const EV_ENABLE: u16 = 0x4;
        const EV_ONESHOT: u16 = 0x10;

        unsafe extern "C" {
            fn kqueue() -> i32;
            fn kevent(
                kq: i32,
                changelist: *const __VitroKevent,
                nchanges: i32,
                eventlist: *mut __VitroKevent,
                nevents: i32,
                timeout: *const __VitroTimespec,
            ) -> i32;
        }

        static REACTOR: OnceLock<__VitroIoReactor> = OnceLock::new();
        REACTOR.get_or_init(|| {
            let kq = unsafe { kqueue() };
            assert!(kq >= 0, "failed to create kqueue reactor: {}", std::io::Error::last_os_error());
            let waiters = Arc::new(Mutex::new(BTreeMap::<u64, __VitroIoWaiter>::new()));
            let waiters_bg = Arc::clone(&waiters);
            let _ = std::thread::Builder::new()
                .name("vitro-kqueue-reactor".to_string())
                .spawn(move || {
                    let mut events = [__VitroKevent {
                        ident: 0,
                        filter: EVFILT_READ,
                        flags: 0,
                        fflags: 0,
                        data: 0,
                        udata: std::ptr::null_mut(),
                    }; 64];
                    loop {
                        let n = unsafe {
                            kevent(
                                kq,
                                std::ptr::null(),
                                0,
                                events.as_mut_ptr(),
                                events.len() as i32,
                                std::ptr::null(),
                            )
                        };
                        if n < 0 {
                            let err = std::io::Error::last_os_error();
                            if err.kind() == ErrorKind::Interrupted {
                                continue;
                            }
                            std::thread::sleep(Duration::from_millis(1));
                            continue;
                        }
                        let mut ready_cbs = Vec::with_capacity(n as usize);
                        {
                            let mut guard = waiters_bg.lock().unwrap_or_else(|p| p.into_inner());
                            for ev in &events[..(n as usize)] {
                                let token = ev.udata as usize as u64;
                                if let Some(w) = guard.remove(&token) {
                                    ready_cbs.push(w.cb);
                                }
                            }
                        }
                        let pool = __VitroWorkerPool::global();
                        for cb in ready_cbs {
                            pool.submit(cb);
                        }
                    }
                });
            let _ = (EVFILT_WRITE, EV_ADD, EV_ENABLE, EV_ONESHOT);
            Self {
                poller_fd: kq,
                waiters,
                next_token: AtomicU64::new(1),
            }
        })
    }

    pub fn register<F: FnOnce() + Send + 'static>(&self, fd: i32, write: bool, cb: F) {
        #[repr(C)]
        struct __VitroKevent {
            ident: usize,
            filter: i16,
            flags: u16,
            fflags: u32,
            data: isize,
            udata: *mut std::ffi::c_void,
        }
        #[repr(C)]
        struct __VitroTimespec {
            tv_sec: isize,
            tv_nsec: isize,
        }
        const EVFILT_READ: i16 = -1;
        const EVFILT_WRITE: i16 = -2;
        const EV_ADD: u16 = 0x1;
        const EV_ENABLE: u16 = 0x4;
        const EV_ONESHOT: u16 = 0x10;

        unsafe extern "C" {
            fn kevent(
                kq: i32,
                changelist: *const __VitroKevent,
                nchanges: i32,
                eventlist: *mut __VitroKevent,
                nevents: i32,
                timeout: *const __VitroTimespec,
            ) -> i32;
        }

        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        {
            let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
            guard.insert(
                token,
                __VitroIoWaiter {
                    fd,
                    write,
                    cb: Box::new(cb),
                },
            );
        }
        let kev = __VitroKevent {
            ident: fd as usize,
            filter: if write { EVFILT_WRITE } else { EVFILT_READ },
            flags: EV_ADD | EV_ENABLE | EV_ONESHOT,
            fflags: 0,
            data: 0,
            udata: (token as usize) as *mut std::ffi::c_void,
        };
        let rc = unsafe { kevent(self.poller_fd, &kev, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if rc < 0 {
            let removed = {
                let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
                guard.remove(&token)
            };
            if let Some(w) = removed {
                __VitroWorkerPool::global().submit(w.cb);
            }
        }
    }

    pub fn cancel_fd(&self, fd: i32) {
        let canceled: Vec<Box<dyn FnOnce() + Send>> = {
            let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
            let keys: Vec<u64> = guard
                .iter()
                .filter_map(|(&k, w)| if w.fd == fd { Some(k) } else { None })
                .collect();
            keys.into_iter()
                .filter_map(|k| guard.remove(&k).map(|w| w.cb))
                .collect()
        };
        let pool = __VitroWorkerPool::global();
        for cb in canceled {
            pool.submit(cb);
        }
    }
}

#[cfg(target_os = "linux")]
impl __VitroIoReactor {
    pub fn global() -> &'static Self {
        #[cfg(target_arch = "x86_64")]
        #[repr(C, packed)]
        #[derive(Clone, Copy)]
        struct __VitroEpollEvent {
            events: u32,
            data: u64,
        }
        #[cfg(not(target_arch = "x86_64"))]
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct __VitroEpollEvent {
            events: u32,
            data: u64,
        }
        const EPOLL_CLOEXEC: i32 = 0x80000;
        const EPOLL_CTL_DEL: i32 = 2;

        unsafe extern "C" {
            fn epoll_create1(flags: i32) -> i32;
            fn epoll_ctl(epfd: i32, op: i32, fd: i32, event: *mut __VitroEpollEvent) -> i32;
            fn epoll_wait(
                epfd: i32,
                events: *mut __VitroEpollEvent,
                maxevents: i32,
                timeout: i32,
            ) -> i32;
        }

        static REACTOR: OnceLock<__VitroIoReactor> = OnceLock::new();
        REACTOR.get_or_init(|| {
            let epfd = unsafe { epoll_create1(EPOLL_CLOEXEC) };
            assert!(epfd >= 0, "failed to create epoll reactor: {}", std::io::Error::last_os_error());
            let waiters = Arc::new(Mutex::new(BTreeMap::<u64, __VitroIoWaiter>::new()));
            let waiters_bg = Arc::clone(&waiters);
            let _ = std::thread::Builder::new()
                .name("vitro-epoll-reactor".to_string())
                .spawn(move || {
                    let mut events = [__VitroEpollEvent { events: 0, data: 0 }; 64];
                    loop {
                        let n = unsafe {
                            epoll_wait(epfd, events.as_mut_ptr(), events.len() as i32, -1)
                        };
                        if n < 0 {
                            let err = std::io::Error::last_os_error();
                            if err.kind() == ErrorKind::Interrupted {
                                continue;
                            }
                            std::thread::sleep(Duration::from_millis(1));
                            continue;
                        }
                        let mut ready_cbs = Vec::with_capacity(n as usize);
                        {
                            let mut guard = waiters_bg.lock().unwrap_or_else(|p| p.into_inner());
                            for ev in &events[..(n as usize)] {
                                let token = ev.data;
                                if let Some(w) = guard.remove(&token) {
                                    unsafe {
                                        let _ = epoll_ctl(epfd, EPOLL_CTL_DEL, w.fd, std::ptr::null_mut());
                                    }
                                    ready_cbs.push(w.cb);
                                }
                            }
                        }
                        let pool = __VitroWorkerPool::global();
                        for cb in ready_cbs {
                            pool.submit(cb);
                        }
                    }
                });
            Self {
                poller_fd: epfd,
                waiters,
                next_token: AtomicU64::new(1),
            }
        })
    }

    pub fn register<F: FnOnce() + Send + 'static>(&self, fd: i32, write: bool, cb: F) {
        #[cfg(target_arch = "x86_64")]
        #[repr(C, packed)]
        #[derive(Clone, Copy)]
        struct __VitroEpollEvent {
            events: u32,
            data: u64,
        }
        #[cfg(not(target_arch = "x86_64"))]
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct __VitroEpollEvent {
            events: u32,
            data: u64,
        }
        const EPOLL_CTL_ADD: i32 = 1;
        const EPOLL_CTL_MOD: i32 = 3;
        const EPOLLIN: u32 = 0x001;
        const EPOLLOUT: u32 = 0x004;
        const EPOLLERR: u32 = 0x008;
        const EPOLLHUP: u32 = 0x010;
        const EPOLLONESHOT: u32 = 0x4000_0000;

        unsafe extern "C" {
            fn epoll_ctl(epfd: i32, op: i32, fd: i32, event: *mut __VitroEpollEvent) -> i32;
        }

        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        {
            let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
            guard.insert(
                token,
                __VitroIoWaiter {
                    fd,
                    write,
                    cb: Box::new(cb),
                },
            );
        }
        let mut ev = __VitroEpollEvent {
            events: (if write { EPOLLOUT } else { EPOLLIN }) | EPOLLERR | EPOLLHUP | EPOLLONESHOT,
            data: token,
        };
        let mut rc = unsafe { epoll_ctl(self.poller_fd, EPOLL_CTL_ADD, fd, &mut ev) };
        if rc < 0 {
            rc = unsafe { epoll_ctl(self.poller_fd, EPOLL_CTL_MOD, fd, &mut ev) };
        }
        if rc < 0 {
            let removed = {
                let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
                guard.remove(&token)
            };
            if let Some(w) = removed {
                __VitroWorkerPool::global().submit(w.cb);
            }
        }
    }

    pub fn cancel_fd(&self, fd: i32) {
        let canceled: Vec<Box<dyn FnOnce() + Send>> = {
            let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
            let keys: Vec<u64> = guard
                .iter()
                .filter_map(|(&k, w)| if w.fd == fd { Some(k) } else { None })
                .collect();
            keys.into_iter()
                .filter_map(|k| guard.remove(&k).map(|w| w.cb))
                .collect()
        };
        let pool = __VitroWorkerPool::global();
        for cb in canceled {
            pool.submit(cb);
        }
    }
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "linux"
    ))
))]
impl __VitroIoReactor {
    pub fn global() -> &'static Self {
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct __VitroPollFd {
            fd: i32,
            events: i16,
            revents: i16,
        }
        const POLLIN: i16 = 0x0001;
        const POLLOUT: i16 = 0x0004;

        unsafe extern "C" {
            fn pipe(fds: *mut i32) -> i32;
            fn read(fd: i32, buf: *mut u8, count: usize) -> isize;
            fn poll(fds: *mut __VitroPollFd, nfds: usize, timeout: i32) -> i32;
        }

        static REACTOR: OnceLock<__VitroIoReactor> = OnceLock::new();
        REACTOR.get_or_init(|| {
            let mut fds = [0i32; 2];
            unsafe {
                assert_eq!(pipe(fds.as_mut_ptr()), 0);
            }
            let _ = __vt_set_nonblocking_fd(fds[0]);
            let _ = __vt_set_nonblocking_fd(fds[1]);
            let wake_r = fds[0];
            let wake_w = fds[1];
            let waiters = Arc::new(Mutex::new(BTreeMap::<u64, __VitroIoWaiter>::new()));
            let waiters_bg = Arc::clone(&waiters);
            let _ = std::thread::Builder::new()
                .name("vitro-poll-reactor".to_string())
                .spawn(move || {
                    loop {
                        let (mut pfds, tokens): (Vec<__VitroPollFd>, Vec<u64>) = {
                            let guard = waiters_bg.lock().unwrap_or_else(|p| p.into_inner());
                            let mut pfds = Vec::with_capacity(guard.len() + 1);
                            let mut tokens = Vec::with_capacity(guard.len());
                            pfds.push(__VitroPollFd {
                                fd: wake_r,
                                events: POLLIN,
                                revents: 0,
                            });
                            for (&tok, w) in guard.iter() {
                                pfds.push(__VitroPollFd {
                                    fd: w.fd,
                                    events: if w.write { POLLOUT } else { POLLIN },
                                    revents: 0,
                                });
                                tokens.push(tok);
                            }
                            (pfds, tokens)
                        };
                        let n = unsafe { poll(pfds.as_mut_ptr(), pfds.len(), 50) };
                        if n < 0 {
                            continue;
                        }
                        if (pfds[0].revents & POLLIN) != 0 {
                            let mut drain = [0u8; 64];
                            unsafe {
                                let _ = read(wake_r, drain.as_mut_ptr(), drain.len());
                            }
                        }
                        let mut ready_cbs = Vec::new();
                        {
                            let mut guard = waiters_bg.lock().unwrap_or_else(|p| p.into_inner());
                            for (idx, tok) in tokens.into_iter().enumerate() {
                                if pfds[idx + 1].revents != 0
                                    && let Some(w) = guard.remove(&tok)
                                {
                                    ready_cbs.push(w.cb);
                                }
                            }
                        }
                        let pool = __VitroWorkerPool::global();
                        for cb in ready_cbs {
                            pool.submit(cb);
                        }
                    }
                });
            Self {
                wake_write_fd: wake_w,
                waiters,
                next_token: AtomicU64::new(1),
            }
        })
    }

    pub fn register<F: FnOnce() + Send + 'static>(&self, fd: i32, write: bool, cb: F) {
        unsafe extern "C" {
            fn write(fd: i32, buf: *const u8, count: usize) -> isize;
        }
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        {
            let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
            guard.insert(
                token,
                __VitroIoWaiter {
                    fd,
                    write,
                    cb: Box::new(cb),
                },
            );
        }
        let byte = 1u8;
        unsafe {
            let _ = write(self.wake_write_fd, &byte as *const u8, 1);
        }
    }

    pub fn cancel_fd(&self, fd: i32) {
        let canceled: Vec<Box<dyn FnOnce() + Send>> = {
            let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
            let keys: Vec<u64> = guard
                .iter()
                .filter_map(|(&k, w)| if w.fd == fd { Some(k) } else { None })
                .collect();
            keys.into_iter()
                .filter_map(|k| guard.remove(&k).map(|w| w.cb))
                .collect()
        };
        let pool = __VitroWorkerPool::global();
        for cb in canceled {
            pool.submit(cb);
        }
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

    pub fn recv_timeout(&self, timeout_ms: i64) -> Option<T> {
        if timeout_ms <= 0 {
            return self.try_recv();
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        let (lock, cv) = &*self.inner;
        let mut state = lock.lock().ok()?;
        loop {
            if let Some(val) = state.queue.pop_front() {
                return Some(val);
            }
            if state.closed {
                return None;
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let rem = deadline.saturating_duration_since(now);
            let (next, _) = cv.wait_timeout(state, rem).ok()?;
            state = next;
        }
    }

    pub fn close(&self) {
        let (lock, cv) = &*self.inner;
        if let Ok(mut state) = lock.lock() {
            state.closed = true;
            cv.notify_all();
        }
    }
}

static __VITRO_NEXT_CANCEL_ID: AtomicU64 = AtomicU64::new(1);
static __VITRO_NEXT_ATOMIC_ID: AtomicU64 = AtomicU64::new(1);
static __VITRO_NEXT_RWCELL_ID: AtomicU64 = AtomicU64::new(1);

struct __VitroCancelNode {
    id: u64,
    cancelled: AtomicBool,
    children: Mutex<Vec<Weak<__VitroCancelNode>>>,
}

#[derive(Clone)]
pub struct VitroCancelToken {
    node: Arc<__VitroCancelNode>,
}

impl std::fmt::Debug for VitroCancelToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VitroCancelToken")
            .field("id", &self.node.id)
            .field("cancelled", &self.node.cancelled.load(Ordering::SeqCst))
            .finish()
    }
}

impl PartialEq for VitroCancelToken {
    fn eq(&self, other: &Self) -> bool {
        self.node.id == other.node.id
    }
}

impl Eq for VitroCancelToken {}

impl Default for VitroCancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl VitroCancelToken {
    pub fn new() -> Self {
        Self {
            node: Arc::new(__VitroCancelNode {
                id: __VITRO_NEXT_CANCEL_ID.fetch_add(1, Ordering::Relaxed),
                cancelled: AtomicBool::new(false),
                children: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn cancel(&self) {
        let mut stack = vec![Arc::clone(&self.node)];
        while let Some(cur) = stack.pop() {
            if !cur.cancelled.swap(true, Ordering::SeqCst) {
                let mut guard = cur.children.lock().unwrap_or_else(|p| p.into_inner());
                for w in guard.drain(..) {
                    if let Some(c) = w.upgrade() {
                        stack.push(c);
                    }
                }
            }
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.node.cancelled.load(Ordering::SeqCst)
    }

    pub fn child(&self) -> Self {
        let child_node = Arc::new(__VitroCancelNode {
            id: __VITRO_NEXT_CANCEL_ID.fetch_add(1, Ordering::Relaxed),
            cancelled: AtomicBool::new(false),
            children: Mutex::new(Vec::new()),
        });
        {
            let mut guard = self
                .node
                .children
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard.retain(|w| w.strong_count() > 0);
            guard.push(Arc::downgrade(&child_node));
            if self.node.cancelled.load(Ordering::SeqCst) {
                child_node.cancelled.store(true, Ordering::SeqCst);
            }
        }
        Self { node: child_node }
    }
}

struct __VitroAtomicIntInner {
    id: u64,
    val: AtomicI64,
}

#[derive(Clone)]
pub struct VitroAtomicInt {
    inner: Arc<__VitroAtomicIntInner>,
}

impl std::fmt::Debug for VitroAtomicInt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VitroAtomicInt")
            .field("id", &self.inner.id)
            .field("val", &self.inner.val.load(Ordering::SeqCst))
            .finish()
    }
}

impl PartialEq for VitroAtomicInt {
    fn eq(&self, other: &Self) -> bool {
        self.inner.id == other.inner.id
    }
}

impl Eq for VitroAtomicInt {}

impl VitroAtomicInt {
    pub fn new(val: i64) -> Self {
        Self {
            inner: Arc::new(__VitroAtomicIntInner {
                id: __VITRO_NEXT_ATOMIC_ID.fetch_add(1, Ordering::Relaxed),
                val: AtomicI64::new(val),
            }),
        }
    }

    pub fn load(&self) -> i64 {
        self.inner.val.load(Ordering::SeqCst)
    }

    pub fn store(&self, val: i64) {
        self.inner.val.store(val, Ordering::SeqCst);
    }

    pub fn fetch_add(&self, delta: i64) -> i64 {
        self.inner.val.fetch_add(delta, Ordering::SeqCst)
    }

    pub fn compare_exchange(&self, expected: i64, new_val: i64) -> bool {
        self.inner
            .val
            .compare_exchange(expected, new_val, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

struct __VitroRwCellInner<T> {
    id: u64,
    lock: RwLock<T>,
}

pub struct VitroRwCell<T> {
    inner: Arc<__VitroRwCellInner<T>>,
}

impl<T> Clone for VitroRwCell<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> std::fmt::Debug for VitroRwCell<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VitroRwCell")
            .field("id", &self.inner.id)
            .finish()
    }
}

impl<T> PartialEq for VitroRwCell<T> {
    fn eq(&self, other: &Self) -> bool {
        self.inner.id == other.inner.id
    }
}

impl<T> Eq for VitroRwCell<T> {}

impl<T> VitroRwCell<T> {
    pub fn new(val: T) -> Self {
        Self {
            inner: Arc::new(__VitroRwCellInner {
                id: __VITRO_NEXT_RWCELL_ID.fetch_add(1, Ordering::Relaxed),
                lock: RwLock::new(val),
            }),
        }
    }

    pub fn write(&self, val: T) {
        let mut guard = self.inner.lock.write().unwrap_or_else(|p| p.into_inner());
        *guard = val;
    }
}

impl<T: Clone> VitroRwCell<T> {
    pub fn read(&self) -> T {
        self.inner
            .lock
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn update(&self, f: Arc<dyn Fn(T) -> T + Send + Sync>) -> T {
        let mut guard = self.inner.lock.write().unwrap_or_else(|p| p.into_inner());
        let next = f(guard.clone());
        *guard = next.clone();
        next
    }
}

pub fn __vt_list_join(list: &VitroList<String>, sep: String) -> String {
    list.0.join(&sep)
}

pub fn __vt_map_set<K: Ord + Clone, V: Clone>(
    map: &VitroMap<K, V>,
    key: K,
    val: V,
) -> VitroMap<K, V> {
    let mut out = map.0.as_ref().clone();
    out.insert(key, val);
    VitroMap::from_map(out)
}

pub fn __vt_map_remove<K: Ord + Clone, V: Clone>(
    map: &VitroMap<K, V>,
    key: K,
) -> VitroMap<K, V> {
    let mut out = map.0.as_ref().clone();
    out.remove(&key);
    VitroMap::from_map(out)
}

pub fn __vt_json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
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
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

pub fn __vt_json_quote(s: &str) -> String {
    format!("\"{}\"", __vt_json_escape(s))
}

#[derive(Debug, Clone, PartialEq)]
pub enum __VtJsonVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<__VtJsonVal>),
    Object(BTreeMap<String, __VtJsonVal>),
}

impl __VtJsonVal {
    pub fn to_compact_string(&self) -> String {
        match self {
            __VtJsonVal::Null => "null".to_string(),
            __VtJsonVal::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            __VtJsonVal::Int(i) => i.to_string(),
            __VtJsonVal::Float(f) => {
                if f.is_finite() {
                    let s = f.to_string();
                    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                        format!("{s}.0")
                    } else {
                        s
                    }
                } else {
                    "null".to_string()
                }
            }
            __VtJsonVal::String(s) => __vt_json_quote(s),
            __VtJsonVal::Array(items) => {
                let parts: Vec<String> = items.iter().map(|v| v.to_compact_string()).collect();
                format!("[{}]", parts.join(","))
            }
            __VtJsonVal::Object(map) => {
                let parts: Vec<String> = map
                    .iter()
                    .map(|(k, v)| format!("{}:{}", __vt_json_quote(k), v.to_compact_string()))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
        }
    }

    pub fn to_pretty_string(&self, indent: usize) -> String {
        let ind = " ".repeat(indent);
        let child_ind = " ".repeat(indent + 2);
        match self {
            __VtJsonVal::Array(items) if !items.is_empty() => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|v| format!("{child_ind}{}", v.to_pretty_string(indent + 2)))
                    .collect();
                format!("[\n{}\n{ind}]", parts.join(",\n"))
            }
            __VtJsonVal::Array(_) => "[]".to_string(),
            __VtJsonVal::Object(map) if !map.is_empty() => {
                let parts: Vec<String> = map
                    .iter()
                    .map(|(k, v)| {
                        format!(
                            "{child_ind}{}: {}",
                            __vt_json_quote(k),
                            v.to_pretty_string(indent + 2)
                        )
                    })
                    .collect();
                format!("{{\n{}\n{ind}}}", parts.join(",\n"))
            }
            __VtJsonVal::Object(_) => "{}".to_string(),
            _ => self.to_compact_string(),
        }
    }

    pub fn to_field_string(&self) -> String {
        match self {
            __VtJsonVal::String(s) => s.clone(),
            __VtJsonVal::Int(i) => i.to_string(),
            __VtJsonVal::Float(f) => f.to_string(),
            __VtJsonVal::Bool(b) => b.to_string(),
            __VtJsonVal::Null => "null".to_string(),
            other => other.to_compact_string(),
        }
    }
}

pub struct __VtJsonParser<'a> {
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

    pub fn parse_root(input: &str) -> Result<__VtJsonVal, String> {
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

    fn parse_value(&mut self) -> Result<__VtJsonVal, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'n') => {
                if self.bytes[self.pos..].starts_with(b"null") {
                    self.pos += 4;
                    Ok(__VtJsonVal::Null)
                } else {
                    Err(format!("invalid literal at byte {}", self.pos))
                }
            }
            Some(b't') => {
                if self.bytes[self.pos..].starts_with(b"true") {
                    self.pos += 4;
                    Ok(__VtJsonVal::Bool(true))
                } else {
                    Err(format!("invalid boolean at byte {}", self.pos))
                }
            }
            Some(b'f') => {
                if self.bytes[self.pos..].starts_with(b"false") {
                    self.pos += 5;
                    Ok(__VtJsonVal::Bool(false))
                } else {
                    Err(format!("invalid boolean at byte {}", self.pos))
                }
            }
            Some(b'"') => self.parse_string().map(__VtJsonVal::String),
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
                // Quotes and escapes are ASCII, so an entire literal run is valid
                // to decode at once. Rechecking the suffix per character is quadratic.
                let start = self.pos;
                while let Some(b) = self.peek()
                    && !matches!(b, b'"' | b'\\' | 0..=0x1f)
                {
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err(format!("unescaped control byte at {}", self.pos));
                }
                let literal = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| "invalid UTF-8 in JSON".to_string())?;
                out.push_str(literal);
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
        let hex_str = std::str::from_utf8(slice).map_err(|_| "invalid \\u escape".to_string())?;
        u32::from_str_radix(hex_str, 16).map_err(|_| "invalid hex in \\u escape".to_string())
    }

    fn parse_number(&mut self) -> Result<__VtJsonVal, String> {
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
                    if matches!(b, b'e' | b'E') && matches!(self.peek(), Some(b'+') | Some(b'-')) {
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
                .map_err(|_| format!("invalid JSON float `{num_str}`"))?;
            Ok(__VtJsonVal::Float(f))
        } else {
            let i: i64 = num_str
                .parse()
                .map_err(|_| format!("invalid JSON int `{num_str}`"))?;
            Ok(__VtJsonVal::Int(i))
        }
    }

    fn parse_array(&mut self) -> Result<__VtJsonVal, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(__VtJsonVal::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(__VtJsonVal::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' in JSON array at {}", self.pos)),
            }
        }
    }

    fn parse_object_inner(&mut self) -> Result<__VtJsonVal, String> {
        self.pos += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(__VtJsonVal::Object(map));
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
                    return Ok(__VtJsonVal::Object(map));
                }
                _ => return Err(format!("expected ',' or '}}' in JSON object at {}", self.pos)),
            }
        }
    }
}

pub trait VitroJsonEncode {
    fn __vt_to_json_val(&self) -> __VtJsonVal;
}

pub trait VitroJsonDecode: Sized {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String>;
}

impl VitroJsonEncode for i64 {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        __VtJsonVal::Int(*self)
    }
}
impl VitroJsonDecode for i64 {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        match v {
            __VtJsonVal::Int(i) => Ok(*i),
            _ => Err(format!("expected Int, got {}", v.to_compact_string())),
        }
    }
}
impl VitroJsonEncode for f64 {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        __VtJsonVal::Float(*self)
    }
}
impl VitroJsonDecode for f64 {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        match v {
            __VtJsonVal::Float(f) => Ok(*f),
            __VtJsonVal::Int(i) => Ok(*i as f64),
            _ => Err(format!("expected Float, got {}", v.to_compact_string())),
        }
    }
}
impl VitroJsonEncode for bool {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        __VtJsonVal::Bool(*self)
    }
}
impl VitroJsonDecode for bool {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        match v {
            __VtJsonVal::Bool(b) => Ok(*b),
            _ => Err(format!("expected Bool, got {}", v.to_compact_string())),
        }
    }
}
impl VitroJsonEncode for String {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        __VtJsonVal::String(self.clone())
    }
}
impl VitroJsonDecode for String {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        match v {
            __VtJsonVal::String(s) => Ok(s.clone()),
            _ => Err(format!("expected String, got {}", v.to_compact_string())),
        }
    }
}
impl VitroJsonEncode for () {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        __VtJsonVal::Null
    }
}
impl VitroJsonDecode for () {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        match v {
            __VtJsonVal::Null => Ok(()),
            _ => Err(format!("expected null, got {}", v.to_compact_string())),
        }
    }
}
impl<T: VitroJsonEncode> VitroJsonEncode for Option<T> {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        match self {
            Some(v) => v.__vt_to_json_val(),
            None => __VtJsonVal::Null,
        }
    }
}
impl<T: VitroJsonDecode> VitroJsonDecode for Option<T> {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        match v {
            __VtJsonVal::Null => Ok(None),
            other => Ok(Some(T::__vt_from_json_val(other)?)),
        }
    }
}
impl<T: VitroJsonEncode> VitroJsonEncode for Vec<T> {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        __VtJsonVal::Array(self.iter().map(T::__vt_to_json_val).collect())
    }
}
impl<T: VitroJsonDecode> VitroJsonDecode for Vec<T> {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        let __VtJsonVal::Array(items) = v else {
            return Err(format!("expected JSON array, got {}", v.to_compact_string()));
        };
        items.iter().map(T::__vt_from_json_val).collect()
    }
}
impl<T: VitroJsonEncode> VitroJsonEncode for VitroList<T> {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        __VtJsonVal::Array(self.0.iter().map(T::__vt_to_json_val).collect())
    }
}
impl<T: VitroJsonDecode> VitroJsonDecode for VitroList<T> {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        let __VtJsonVal::Array(items) = v else {
            return Err(format!("expected JSON array, got {}", v.to_compact_string()));
        };
        let vec_items: Result<Vec<T>, String> = items.iter().map(T::__vt_from_json_val).collect();
        Ok(VitroList::from_vec(vec_items?))
    }
}
impl<V: VitroJsonEncode> VitroJsonEncode for BTreeMap<String, V> {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        let mut map = BTreeMap::new();
        for (k, v) in self {
            map.insert(k.clone(), v.__vt_to_json_val());
        }
        __VtJsonVal::Object(map)
    }
}
impl<V: VitroJsonDecode> VitroJsonDecode for BTreeMap<String, V> {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        let __VtJsonVal::Object(obj) = v else {
            return Err(format!("expected JSON object, got {}", v.to_compact_string()));
        };
        let mut map = BTreeMap::new();
        for (k, fv) in obj {
            map.insert(k.clone(), V::__vt_from_json_val(fv)?);
        }
        Ok(map)
    }
}
impl<V: VitroJsonEncode> VitroJsonEncode for VitroMap<String, V> {
    fn __vt_to_json_val(&self) -> __VtJsonVal {
        let mut map = BTreeMap::new();
        for (k, v) in self.0.iter() {
            map.insert(k.clone(), v.__vt_to_json_val());
        }
        __VtJsonVal::Object(map)
    }
}
impl<V: VitroJsonDecode> VitroJsonDecode for VitroMap<String, V> {
    fn __vt_from_json_val(v: &__VtJsonVal) -> Result<Self, String> {
        let __VtJsonVal::Object(obj) = v else {
            return Err(format!("expected JSON object, got {}", v.to_compact_string()));
        };
        let mut map = BTreeMap::new();
        for (k, fv) in obj {
            map.insert(k.clone(), V::__vt_from_json_val(fv)?);
        }
        Ok(VitroMap::from_map(map))
    }
}

pub fn __vt_http_request_raw(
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
        let mut cmd = std::process::Command::new("curl");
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
            cmd.stdin(std::process::Stdio::piped());
        } else {
            cmd.stdin(std::process::Stdio::null());
        }
        cmd.args(["-w", "\n__VITRO_HTTP_STATUS__:%{http_code}", "--", url]);
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());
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
            let status = stdout[pos + marker.len()..]
                .trim()
                .parse::<u16>()
                .unwrap_or(200);
            return Ok((status, resp_body));
        }
        return Ok((200, stdout.into_owned()));
    }

    Err(format!(
        "unsupported URL scheme (expected http:// or https://): `{url}`"
    ))
}
"#;

pub fn builtin_capability_methods(cap: &str) -> Option<&'static [&'static str]> {
    match cap {
        "io" => Some(&["println"]),
        "sys_clock" => Some(&["now_ms"]),
        "fs" => Some(&[
            "read_text",
            "write_text",
            "exists",
            "read_bytes",
            "read_range",
            "write_bytes",
            "append_bytes",
            "sync",
        ]),
        "log" => Some(&["info", "warn"]),
        "json" => Some(&[
            "stringify_str",
            "stringify_int",
            "pair",
            "object",
            "parse_object",
            "get_str",
            "get_int",
            "get_bool",
            "get_float",
            "get_path",
            "parse_list",
            "encode",
            "encode_pretty",
            "decode",
        ]),
        "http" => Some(&["get", "post", "request", "respond_once", "serve"]),
        "env" => Some(&["args", "get"]),
        "hash" => Some(&["sha256"]),
        "task" => Some(&["sleep_ms", "spawn", "parallel_map"]),
        "async_io" => Some(&[
            "sleep_ms",
            "yield_now",
            "read_text",
            "write_text",
            "http_get",
            "http_post",
            "http_request",
            "http_serve",
            "join_all",
            "race",
            "block_on",
            "with_timeout",
            "select_index",
        ]),
        "sqlite" => Some(&["exec", "exec_params", "query", "query_params"]),
        "pg" => Some(&["exec", "exec_params", "query", "query_params"]),
        "bits" => Some(&[
            "and",
            "or",
            "xor",
            "not",
            "shl",
            "shr",
            "u32_be",
            "put_u32_be",
        ]),
        "tcp" => Some(&[
            "listen",
            "local_addr",
            "accept",
            "connect",
            "read",
            "write",
            "close",
            "listen_unix",
            "connect_unix",
            "accept_async",
            "read_async",
            "write_async",
        ]),
        "sys" => Some(&["pid", "install_signal_trap", "signal_triggered"]),
        "ffi" => Some(&["call_c", "call_c_bytes", "exec_plugin"]),
        "crypto" => Some(&[
            "hmac_sha256",
            "hmac_sha256_hex",
            "constant_time_eq",
            "base64_encode",
            "base64_decode",
            "base64url_encode",
            "base64url_decode",
            "jwt_sign_hs256",
            "jwt_verify_hs256",
            "aead_encrypt",
            "aead_decrypt",
            "random_bytes",
        ]),
        "tls" => Some(&["connect", "connect_mtls", "read", "write", "close"]),
        "proto" => Some(&[
            "encode_varint",
            "decode_varint",
            "encode_field_varint",
            "encode_field_bytes",
            "encode_field_string",
            "decode_fields",
            "grpc_frame",
            "grpc_unframe",
            "ws_encode_frame",
            "ws_decode_frame",
        ]),
        "compress" => Some(&["lz4_compress", "lz4_decompress", "crc32"]),
        "regex" => Some(&["is_match", "find", "find_all", "replace_all"]),
        "time" => Some(&["format_rfc3339", "parse_rfc3339", "add_ms", "diff_ms"]),
        "otel" => Some(&[
            "span_start",
            "span_end",
            "metric_inc",
            "metric_gauge",
            "export_json",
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
    }
    pub fn read_bytes(path: String) -> Result<VitroBytes, String> {
        std::fs::read(&path)
            .map(VitroBytes::from_vec)
            .map_err(|e| e.to_string())
    }
    pub fn read_range(path: String, offset: i64, len: i64) -> Result<VitroBytes, String> {
        use std::io::Seek as _;
        if offset < 0 {
            return Err(format!("negative offset: {}", offset));
        }
        if len < 0 {
            return Err(format!("negative len: {}", len));
        }
        let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        file.seek(std::io::SeekFrom::Start(offset as u64))
            .map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        file.take(len as u64)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        Ok(VitroBytes::from_vec(buf))
    }
    pub fn write_bytes(path: String, data: VitroBytes) -> Result<(), String> {
        std::fs::write(&path, data.0.as_slice()).map_err(|e| e.to_string())
    }
    pub fn append_bytes(path: String, data: VitroBytes) -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        file.write_all(data.0.as_slice())
            .map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        file.sync_data().map_err(|e| e.to_string())
    }
    pub fn sync(path: String) -> Result<(), String> {
        let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())
    }"#;

pub const BUILTIN_CAP_LOG_BODY: &str = r#"    pub fn info(event: String, detail: String) {
        eprintln!("[INFO] {}: {}", event, detail);
    }
    pub fn warn(event: String, detail: String) {
        eprintln!("[WARN] {}: {}", event, detail);
    }"#;

pub const BUILTIN_CAP_JSON_BODY: &str = r#"    pub fn stringify_str(s: String) -> String {
        super::__vt_json_quote(&s)
    }
    pub fn stringify_int(n: i64) -> String {
        n.to_string()
    }
    pub fn pair(k: String, v: String) -> String {
        format!("{}:{}", super::__vt_json_quote(&k), v)
    }
    pub fn object(pairs: VitroList<String>) -> String {
        format!("{{{}}}", pairs.0.join(","))
    }
    pub fn parse_object(raw: String) -> Result<VitroMap<String, String>, String> {
        match super::__VtJsonParser::parse_root(&raw)? {
            super::__VtJsonVal::Object(map) => Ok(VitroMap::from_map(
                map.into_iter()
                    .map(|(k, v)| (k, v.to_field_string()))
                    .collect(),
            )),
            _ => Err("expected JSON object".to_string()),
        }
    }
    pub fn get_str(raw: String, key: String) -> Option<String> {
        match super::__VtJsonParser::parse_root(&raw).ok()? {
            super::__VtJsonVal::Object(mut map) => match map.remove(&key)? {
                super::__VtJsonVal::String(s) => Some(s),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn get_int(raw: String, key: String) -> Option<i64> {
        match super::__VtJsonParser::parse_root(&raw).ok()? {
            super::__VtJsonVal::Object(map) => match map.get(&key)? {
                super::__VtJsonVal::Int(n) => Some(*n),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn get_bool(raw: String, key: String) -> Option<bool> {
        match super::__VtJsonParser::parse_root(&raw).ok()? {
            super::__VtJsonVal::Object(map) => match map.get(&key)? {
                super::__VtJsonVal::Bool(b) => Some(*b),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn get_float(raw: String, key: String) -> Option<f64> {
        match super::__VtJsonParser::parse_root(&raw).ok()? {
            super::__VtJsonVal::Object(map) => match map.get(&key)? {
                super::__VtJsonVal::Float(f) => Some(*f),
                super::__VtJsonVal::Int(i) => Some(*i as f64),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn get_path(raw: String, path: String) -> Option<String> {
        let mut cur = super::__VtJsonParser::parse_root(&raw).ok()?;
        for seg in path.split('.').filter(|s| !s.is_empty()) {
            cur = match cur {
                super::__VtJsonVal::Object(mut obj) => obj.remove(seg)?,
                super::__VtJsonVal::Array(mut arr) => {
                    let idx: usize = seg.parse().ok()?;
                    if idx < arr.len() {
                        arr.swap_remove(idx)
                    } else {
                        return None;
                    }
                }
                _ => return None,
            };
        }
        Some(cur.to_field_string())
    }
    pub fn parse_list(raw: String) -> Result<VitroList<String>, String> {
        match super::__VtJsonParser::parse_root(&raw)? {
            super::__VtJsonVal::Array(arr) => Ok(VitroList::from_vec(
                arr.into_iter().map(|v| v.to_field_string()).collect(),
            )),
            _ => Err("expected JSON array".to_string()),
        }
    }
    pub fn encode<T: super::VitroJsonEncode>(val: T) -> String {
        val.__vt_to_json_val().to_compact_string()
    }
    pub fn encode_pretty<T: super::VitroJsonEncode>(val: T) -> String {
        val.__vt_to_json_val().to_pretty_string(0)
    }
    pub fn decode<T: super::VitroJsonDecode>(raw: String) -> Result<T, String> {
        let val = super::__VtJsonParser::parse_root(&raw)?;
        T::__vt_from_json_val(&val)
    }"#;

pub const BUILTIN_CAP_HTTP_BODY: &str = r#"    pub fn get(url: String) -> Result<String, String> {
        super::__vt_http_request_raw("GET", &url, &BTreeMap::new(), "", false).map(|(_, b)| b)
    }
    pub fn post(url: String, body: String, content_type: String) -> Result<String, String> {
        let mut headers = BTreeMap::new();
        if !content_type.is_empty() {
            headers.insert("Content-Type".to_string(), content_type);
        }
        super::__vt_http_request_raw("POST", &url, &headers, &body, false).map(|(_, b)| b)
    }
    pub fn request(
        method: String,
        url: String,
        headers: VitroMap<String, String>,
        body: String,
    ) -> Result<VitroMap<String, String>, String> {
        let (status, resp_body) =
            super::__vt_http_request_raw(&method, &url, &headers.0, &body, false)?;
        let mut out = BTreeMap::new();
        out.insert("status".to_string(), status.to_string());
        out.insert("body".to_string(), resp_body);
        Ok(VitroMap::from_map(out))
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

pub const BUILTIN_CAP_ENV_BODY: &str = r#"    pub fn args() -> VitroList<String> {
        VitroList::from_vec(std::env::args().collect())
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
        items: VitroList<T>,
        f: std::sync::Arc<dyn Fn(T) -> R + Send + Sync>,
    ) -> VitroList<R> {
        let len = items.len();
        if len == 0 {
            return VitroList::new();
        }
        if len == 1 {
            return VitroList::from_vec(vec![f(items[0].clone())]);
        }
        let max_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);
        let worker_count = len.min(max_threads);
        if worker_count <= 1 {
            return VitroList::from_vec(items.0.iter().cloned().map(|item| f(item)).collect());
        }
        let next_idx = AtomicUsize::new(0);
        let items_ref = &items.0;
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
        VitroList::from_vec(
            slots
                .into_iter()
                .map(|slot| slot.expect("parallel_map slot populated"))
                .collect(),
        )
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
            super::__vt_http_request_raw("GET", &url, &BTreeMap::new(), "", true).map(|(_, b)| b)
        })
    }

    pub fn http_post(
        url: String,
        body: String,
        content_type: String,
    ) -> VitroFuture<Result<String, String>> {
        VitroFuture::__spawn(move || {
            let mut headers = BTreeMap::new();
            if !content_type.is_empty() {
                headers.insert("Content-Type".to_string(), content_type);
            }
            super::__vt_http_request_raw("POST", &url, &headers, &body, true).map(|(_, b)| b)
        })
    }

    pub fn http_request(
        method: String,
        url: String,
        headers: VitroMap<String, String>,
        body: String,
    ) -> VitroFuture<Result<VitroMap<String, String>, String>> {
        VitroFuture::__spawn(move || {
            let (status, resp_body) =
                super::__vt_http_request_raw(&method, &url, &headers.0, &body, true)?;
            let mut out = BTreeMap::new();
            out.insert("status".to_string(), status.to_string());
            out.insert("body".to_string(), resp_body);
            Ok(VitroMap::from_map(out))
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

    pub fn join_all<T: Clone + Send + Sync + 'static>(
        futures: VitroList<VitroFuture<T>>,
    ) -> VitroFuture<VitroList<T>> {
        if futures.is_empty() {
            return VitroFuture::__ready(VitroList::new());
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
                    out_c.__resolve(VitroList::from_vec(vals));
                }
            });
        }
        out
    }

    pub fn race<T: Clone + Send + 'static>(
        futures: VitroList<VitroFuture<T>>,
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
    }

    pub fn with_timeout<T: Clone + Send + 'static>(
        fut: VitroFuture<T>,
        timeout_ms: i64,
    ) -> VitroFuture<Result<T, String>> {
        if timeout_ms <= 0 {
            if fut.is_ready() {
                return VitroFuture::__ready(Ok(fut.__vt_await()));
            }
            return VitroFuture::__ready(Err(format!("async operation timed out after {}ms", timeout_ms)));
        }
        let out = VitroFuture::__pending();
        let claimed = Arc::new(AtomicBool::new(false));
        let out_ok = out.clone();
        let claimed_ok = Arc::clone(&claimed);
        fut.__on_ready(move |val| {
            if !claimed_ok.swap(true, Ordering::AcqRel) {
                out_ok.__resolve(Ok(val.clone()));
            }
        });
        if !out.is_ready() {
            let out_to = out.clone();
            let claimed_to = Arc::clone(&claimed);
            __VitroTimerReactor::global().schedule_ms(timeout_ms, move || {
                if !claimed_to.swap(true, Ordering::AcqRel) {
                    out_to.__resolve(Err(format!("async operation timed out after {}ms", timeout_ms)));
                }
            });
        }
        out
    }

    pub fn select_index<T: Clone + Send + 'static>(
        futs: VitroList<VitroFuture<T>>,
    ) -> VitroFuture<i64> {
        if futs.is_empty() {
            return VitroFuture::__ready(-1);
        }
        let out = VitroFuture::__pending();
        let claimed = Arc::new(AtomicBool::new(false));
        for (idx, f) in futs.into_iter().enumerate() {
            let claimed_c = Arc::clone(&claimed);
            let out_c = out.clone();
            f.__on_ready(move |_| {
                if !claimed_c.swap(true, Ordering::AcqRel) {
                    out_c.__resolve(idx as i64);
                }
            });
            if out.is_ready() {
                break;
            }
        }
        out
    }"#;

pub const BUILTIN_CAP_SQLITE_BODY: &str = r#"    fn __bind_params(sql: &str, params: &[String]) -> Result<String, String> {
        let mut out = String::with_capacity(sql.len() + params.len() * 8);
        let mut chars = sql.chars().peekable();
        let mut in_sq = false;
        let mut idx = 0usize;
        while let Some(ch) = chars.next() {
            if in_sq {
                out.push(ch);
                if ch == '\'' {
                    if chars.peek() == Some(&'\'') {
                        out.push(chars.next().unwrap());
                    } else {
                        in_sq = false;
                    }
                }
            } else if ch == '\'' {
                in_sq = true;
                out.push(ch);
            } else if ch == '?' {
                let Some(val) = params.get(idx) else {
                    return Err(format!("SQL parameter count mismatch (provided {})", params.len()));
                };
                idx += 1;
                out.push('\'');
                for c in val.chars() {
                    if c == '\'' {
                        out.push_str("''");
                    } else {
                        out.push(c);
                    }
                }
                out.push('\'');
            } else {
                out.push(ch);
            }
        }
        if idx != params.len() {
            return Err(format!("SQL parameter count mismatch (found {idx}, provided {})", params.len()));
        }
        Ok(out)
    }
    fn __run_cli(db_path: &str, script: &str, json_mode: bool) -> Result<String, String> {
        let mut cmd = std::process::Command::new("sqlite3");
        if json_mode {
            cmd.arg("-json");
        }
        cmd.args(["-bail", "-cmd", ".timeout 5000", db_path])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("failed to spawn `sqlite3`: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(script.as_bytes()).map_err(|e| e.to_string())?;
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() { format!("sqlite3 failed: {:?}", out.status.code()) } else { err });
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
    pub fn exec(db_path: String, sql: String) -> Result<i64, String> {
        let trimmed = sql.trim_end().trim_end_matches(';');
        let stdout = __run_cli(&db_path, &format!("{trimmed};\nSELECT changes();\n"), false)?;
        let last = stdout.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("0").trim();
        Ok(last.parse::<i64>().unwrap_or(0))
    }
    pub fn exec_params(db_path: String, sql: String, params: VitroList<String>) -> Result<i64, String> {
        let bound = __bind_params(&sql, &params.0)?;
        exec(db_path, bound)
    }
    pub fn query(db_path: String, sql: String) -> Result<VitroList<VitroMap<String, String>>, String> {
        let trimmed = sql.trim_end().trim_end_matches(';');
        let stdout = __run_cli(&db_path, &format!("{trimmed};\n"), true)?;
        let t = stdout.trim();
        if t.is_empty() {
            return Ok(VitroList::new());
        }
        let super::__VtJsonVal::Array(rows) = super::__VtJsonParser::parse_root(t)? else {
            return Err("expected JSON array from sqlite3 -json".to_string());
        };
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let super::__VtJsonVal::Object(obj) = row else {
                return Err("expected JSON object row from sqlite3 -json".to_string());
            };
            let mut m = BTreeMap::new();
            for (k, v) in obj {
                m.insert(k, v.to_field_string());
            }
            out.push(VitroMap::from_map(m));
        }
        Ok(VitroList::from_vec(out))
    }
    pub fn query_params(db_path: String, sql: String, params: VitroList<String>) -> Result<VitroList<VitroMap<String, String>>, String> {
        let bound = __bind_params(&sql, &params.0)?;
        query(db_path, bound)
    }"#;

pub const BUILTIN_CAP_PG_BODY: &str = r#"    fn __md5_digest(input: &[u8]) -> [u8; 16] {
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
        let (mut a0, mut b0, mut c0, mut d0) = (0x67452301_u32, 0xefcdab89_u32, 0x98badcfe_u32, 0x10325476_u32);
        let bits = (input.len() as u64).wrapping_mul(8);
        let mut msg = input.to_vec();
        msg.push(0x80);
        while (msg.len() % 64) != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&bits.to_le_bytes());
        let (chunks, _) = msg.as_chunks::<64>();
        for chunk in chunks {
            let mut m = [0u32; 16];
            for i in 0..16 {
                m[i] = u32::from_le_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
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
                b = b.wrapping_add(a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]).rotate_left(S[i]));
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
    fn __pg_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = std::fmt::Write::write_fmt(&mut s, format_args!("{:02x}", b));
        }
        s
    }
    fn __pg_write(stream: &mut TcpStream, tag: Option<u8>, body: &[u8]) -> Result<(), String> {
        let mut pkt = Vec::with_capacity(body.len() + 5);
        if let Some(t) = tag {
            pkt.push(t);
        }
        pkt.extend_from_slice(&((body.len() + 4) as i32).to_be_bytes());
        pkt.extend_from_slice(body);
        stream.write_all(&pkt).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())
    }
    fn __pg_read(stream: &mut TcpStream) -> Result<(u8, Vec<u8>), String> {
        let mut hdr = [0u8; 5];
        stream.read_exact(&mut hdr).map_err(|e| e.to_string())?;
        let len = i32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]);
        if len < 4 {
            return Err(format!("invalid PostgreSQL length {}", len));
        }
        let mut body = vec![0u8; (len - 4) as usize];
        if !body.is_empty() {
            stream.read_exact(&mut body).map_err(|e| e.to_string())?;
        }
        Ok((hdr[0], body))
    }
    fn __pg_err(body: &[u8]) -> String {
        let mut idx = 0usize;
        while idx < body.len() {
            let code = body[idx];
            idx += 1;
            if code == 0 {
                break;
            }
            let end = body[idx..].iter().position(|&b| b == 0).map(|p| idx + p).unwrap_or(body.len());
            if code == b'M' {
                return format!("PostgreSQL error: {}", String::from_utf8_lossy(&body[idx..end]));
            }
            idx = (end + 1).min(body.len());
        }
        "PostgreSQL server error".to_string()
    }
    fn __pg_convert_placeholders(sql: &str) -> String {
        let mut out = String::with_capacity(sql.len() + 8);
        let mut chars = sql.chars().peekable();
        let mut in_sq = false;
        let mut idx = 1usize;
        while let Some(ch) = chars.next() {
            if in_sq {
                out.push(ch);
                if ch == '\'' {
                    if chars.peek() == Some(&'\'') {
                        out.push(chars.next().unwrap());
                    } else {
                        in_sq = false;
                    }
                }
            } else if ch == '\'' {
                in_sq = true;
                out.push(ch);
            } else if ch == '?' {
                let _ = std::fmt::Write::write_fmt(&mut out, format_args!("${}", idx));
                idx += 1;
            } else {
                out.push(ch);
            }
        }
        out
    }
    fn __pg_run(conn_url: &str, sql: &str, params: Option<&[String]>) -> Result<(Vec<BTreeMap<String, String>>, i64), String> {
        let rest = conn_url
            .strip_prefix("postgres://")
            .or_else(|| conn_url.strip_prefix("postgresql://"))
            .ok_or_else(|| format!("invalid PostgreSQL URL: `{}`", conn_url))?;
        let (without_q, _) = rest.split_once('?').unwrap_or((rest, ""));
        let (auth_host, db_part) = without_q.split_once('/').unwrap_or((without_q, "postgres"));
        let db = if db_part.is_empty() { "postgres" } else { db_part };
        let (auth, hp) = match auth_host.rsplit_once('@') {
            Some((a, h)) => (Some(a), h),
            None => (None, auth_host),
        };
        let (user, pass) = match auth {
            Some(a) => a.split_once(':').unwrap_or((a, "")),
            None => ("postgres", ""),
        };
        let (host, port) = match hp.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "invalid port".to_string())?),
            None => (hp, 5432),
        };
        let addr = format!("{}:{}", host, port)
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .next()
            .ok_or_else(|| "no PostgreSQL address resolved".to_string())?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let mut startup = Vec::new();
        startup.extend_from_slice(&196608_i32.to_be_bytes());
        startup.extend_from_slice(b"user\0");
        startup.extend_from_slice(user.as_bytes());
        startup.push(0);
        startup.extend_from_slice(b"database\0");
        startup.extend_from_slice(db.as_bytes());
        startup.push(0);
        startup.push(0);
        __pg_write(&mut stream, None, &startup)?;
        loop {
            let (tag, body) = __pg_read(&mut stream)?;
            match tag {
                b'R' => {
                    let code = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
                    match code {
                        0 => {}
                        3 => {
                            let mut p = pass.as_bytes().to_vec();
                            p.push(0);
                            __pg_write(&mut stream, Some(b'p'), &p)?;
                        }
                        5 => {
                            let mut inner = Vec::with_capacity(pass.len() + user.len());
                            inner.extend_from_slice(pass.as_bytes());
                            inner.extend_from_slice(user.as_bytes());
                            let ih = __pg_hex(&__md5_digest(&inner));
                            let mut outer = ih.into_bytes();
                            outer.extend_from_slice(&body[4..8]);
                            let hashed = format!("md5{}", __pg_hex(&__md5_digest(&outer)));
                            let mut p = hashed.into_bytes();
                            p.push(0);
                            __pg_write(&mut stream, Some(b'p'), &p)?;
                        }
                        other => return Err(format!("unsupported PG auth {}", other)),
                    }
                }
                b'Z' => break,
                b'E' => return Err(__pg_err(&body)),
                _ => {}
            }
        }
        if let Some(pvals) = params {
            let conv = __pg_convert_placeholders(sql);
            let mut pb = vec![0];
            pb.extend_from_slice(conv.as_bytes());
            pb.push(0);
            pb.extend_from_slice(&0_i16.to_be_bytes());
            __pg_write(&mut stream, Some(b'P'), &pb)?;
            let mut bb = vec![0, 0];
            bb.extend_from_slice(&0_i16.to_be_bytes());
            bb.extend_from_slice(&(pvals.len() as i16).to_be_bytes());
            for pv in pvals {
                bb.extend_from_slice(&(pv.len() as i32).to_be_bytes());
                bb.extend_from_slice(pv.as_bytes());
            }
            bb.extend_from_slice(&0_i16.to_be_bytes());
            __pg_write(&mut stream, Some(b'B'), &bb)?;
            __pg_write(&mut stream, Some(b'D'), &[b'P', 0])?;
            let mut eb = vec![0];
            eb.extend_from_slice(&0_i32.to_be_bytes());
            __pg_write(&mut stream, Some(b'E'), &eb)?;
            __pg_write(&mut stream, Some(b'S'), &[])?;
        } else {
            let mut qb = sql.as_bytes().to_vec();
            qb.push(0);
            __pg_write(&mut stream, Some(b'Q'), &qb)?;
        }
        let mut cols: Vec<String> = Vec::new();
        let mut rows: Vec<BTreeMap<String, String>> = Vec::new();
        let mut affected: i64 = 0;
        let mut err: Option<String> = None;
        loop {
            let (tag, body) = __pg_read(&mut stream)?;
            match tag {
                b'T' => {
                    cols.clear();
                    let n = i16::from_be_bytes([body[0], body[1]]) as usize;
                    let mut idx = 2usize;
                    for _ in 0..n {
                        let end = body[idx..].iter().position(|&b| b == 0).map(|p| idx + p).unwrap_or(body.len());
                        cols.push(String::from_utf8_lossy(&body[idx..end]).into_owned());
                        idx = (end + 19).min(body.len());
                    }
                }
                b'D' => {
                    let n = i16::from_be_bytes([body[0], body[1]]) as usize;
                    let mut idx = 2usize;
                    let mut row = BTreeMap::new();
                    for ci in 0..n {
                        let len = i32::from_be_bytes([body[idx], body[idx + 1], body[idx + 2], body[idx + 3]]);
                        idx += 4;
                        let cname = cols.get(ci).cloned().unwrap_or_else(|| format!("col_{ci}"));
                        if len < 0 {
                            row.insert(cname, "null".to_string());
                        } else {
                            let end = (idx + len as usize).min(body.len());
                            row.insert(cname, String::from_utf8_lossy(&body[idx..end]).into_owned());
                            idx = end;
                        }
                    }
                    rows.push(row);
                }
                b'C' => {
                    let t = String::from_utf8_lossy(body.strip_suffix(&[0]).unwrap_or(&body)).into_owned();
                    if let Some(last) = t.split_whitespace().last() && let Ok(v) = last.parse::<i64>() {
                        affected = v;
                    }
                }
                b'E' => if err.is_none() { err = Some(__pg_err(&body)); },
                b'Z' => break,
                _ => {}
            }
        }
        let _ = __pg_write(&mut stream, Some(b'X'), &[]);
        if let Some(e) = err { return Err(e); }
        Ok((rows, affected))
    }
    pub fn exec(conn_url: String, sql: String) -> Result<i64, String> {
        Ok(__pg_run(&conn_url, &sql, None)?.1)
    }
    pub fn exec_params(conn_url: String, sql: String, params: VitroList<String>) -> Result<i64, String> {
        Ok(__pg_run(&conn_url, &sql, Some(&params.0))?.1)
    }
    pub fn query(conn_url: String, sql: String) -> Result<VitroList<VitroMap<String, String>>, String> {
        let rows = __pg_run(&conn_url, &sql, None)?
            .0
            .into_iter()
            .map(VitroMap::from_map)
            .collect();
        Ok(VitroList::from_vec(rows))
    }
    pub fn query_params(conn_url: String, sql: String, params: VitroList<String>) -> Result<VitroList<VitroMap<String, String>>, String> {
        let rows = __pg_run(&conn_url, &sql, Some(&params.0))?
            .0
            .into_iter()
            .map(VitroMap::from_map)
            .collect();
        Ok(VitroList::from_vec(rows))
    }"#;

pub const BUILTIN_CAP_BITS_BODY: &str = r#"    pub fn and(a: i64, b: i64) -> i64 {
        a & b
    }
    pub fn or(a: i64, b: i64) -> i64 {
        a | b
    }
    pub fn xor(a: i64, b: i64) -> i64 {
        a ^ b
    }
    pub fn not(a: i64) -> i64 {
        !a
    }
    pub fn shl(a: i64, n: i64) -> i64 {
        if !(0..64).contains(&n) {
            0
        } else {
            ((a as u64) << (n as u32)) as i64
        }
    }
    pub fn shr(a: i64, n: i64) -> i64 {
        if !(0..64).contains(&n) {
            0
        } else {
            ((a as u64) >> (n as u32)) as i64
        }
    }
    pub fn u32_be(b: VitroBytes, offset: i64) -> Result<i64, String> {
        if offset < 0 {
            return Err(format!("negative offset: {}", offset));
        }
        let off = offset as usize;
        let end = off.checked_add(4).ok_or_else(|| "offset overflow".to_string())?;
        if end > b.0.len() {
            return Err(format!("u32_be out of bounds: offset {} len {}", off, b.0.len()));
        }
        Ok(u32::from_be_bytes([b.0[off], b.0[off + 1], b.0[off + 2], b.0[off + 3]]) as i64)
    }
    pub fn put_u32_be(n: i64) -> VitroBytes {
        VitroBytes::from_vec((n as u32).to_be_bytes().to_vec())
    }"#;

pub const BUILTIN_CAP_TCP_BODY: &str = r#"    static __TCP_NEXT_ID: AtomicI64 = AtomicI64::new(1);

    enum __TcpHandle {
        TcpListener(Arc<TcpListener>),
        TcpStream {
            reader: Arc<Mutex<TcpStream>>,
            writer: Arc<Mutex<TcpStream>>,
        },
        #[cfg(unix)]
        UnixListener(Arc<std::os::unix::net::UnixListener>),
        #[cfg(unix)]
        UnixStream {
            reader: Arc<Mutex<std::os::unix::net::UnixStream>>,
            writer: Arc<Mutex<std::os::unix::net::UnixStream>>,
        },
    }

    fn __tcp_table() -> &'static Mutex<BTreeMap<i64, __TcpHandle>> {
        static TABLE: OnceLock<Mutex<BTreeMap<i64, __TcpHandle>>> = OnceLock::new();
        TABLE.get_or_init(|| Mutex::new(BTreeMap::new()))
    }

    fn __tcp_insert(handle: __TcpHandle) -> i64 {
        let id = __TCP_NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let mut guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
        guard.insert(id, handle);
        id
    }

    fn __tcp_insert_stream(stream: TcpStream) -> Result<i64, String> {
        let _ = stream.set_nonblocking(false);
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        Ok(__tcp_insert(__TcpHandle::TcpStream {
            reader: Arc::new(Mutex::new(stream)),
            writer: Arc::new(Mutex::new(writer)),
        }))
    }

    #[cfg(unix)]
    fn __unix_insert_stream(stream: std::os::unix::net::UnixStream) -> Result<i64, String> {
        let _ = stream.set_nonblocking(false);
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        Ok(__tcp_insert(__TcpHandle::UnixStream {
            reader: Arc::new(Mutex::new(stream)),
            writer: Arc::new(Mutex::new(writer)),
        }))
    }

    pub fn listen(addr: String) -> Result<i64, String> {
        let listener = TcpListener::bind(&addr).map_err(|e| e.to_string())?;
        Ok(__tcp_insert(__TcpHandle::TcpListener(Arc::new(listener))))
    }

    pub fn local_addr(listener_id: i64) -> Result<String, String> {
        let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
        let handle = guard
            .get(&listener_id)
            .ok_or_else(|| format!("unknown tcp handle: {}", listener_id))?;
        match handle {
            __TcpHandle::TcpListener(l) => l.local_addr().map(|a| a.to_string()).map_err(|e| e.to_string()),
            __TcpHandle::TcpStream { reader, .. } => {
                let s = reader.lock().unwrap_or_else(|p| p.into_inner());
                s.local_addr().map(|a| a.to_string()).map_err(|e| e.to_string())
            }
            #[cfg(unix)]
            __TcpHandle::UnixListener(l) => l
                .local_addr()
                .map(|a| {
                    a.as_pathname()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .map_err(|e| e.to_string()),
            #[cfg(unix)]
            __TcpHandle::UnixStream { reader, .. } => {
                let s = reader.lock().unwrap_or_else(|p| p.into_inner());
                s.local_addr()
                    .map(|a| {
                        a.as_pathname()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    })
                    .map_err(|e| e.to_string())
            }
        }
    }

    pub fn accept(listener_id: i64, timeout_ms: i64) -> Result<i64, String> {
        enum ListenerKind {
            Tcp(Arc<TcpListener>),
            #[cfg(unix)]
            Unix(Arc<std::os::unix::net::UnixListener>),
        }
        let listener = {
            let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            let handle = guard
                .get(&listener_id)
                .ok_or_else(|| format!("unknown tcp listener: {}", listener_id))?;
            match handle {
                __TcpHandle::TcpListener(l) => ListenerKind::Tcp(Arc::clone(l)),
                #[cfg(unix)]
                __TcpHandle::UnixListener(l) => ListenerKind::Unix(Arc::clone(l)),
                _ => return Err(format!("handle {} is not a listener", listener_id)),
            }
        };

        match listener {
            ListenerKind::Tcp(l) => {
                if timeout_ms < 0 {
                    l.set_nonblocking(false).map_err(|e| e.to_string())?;
                    let (stream, _) = l.accept().map_err(|e| e.to_string())?;
                    return __tcp_insert_stream(stream);
                }
                l.set_nonblocking(true).map_err(|e| e.to_string())?;
                let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
                loop {
                    match l.accept() {
                        Ok((stream, _)) => return __tcp_insert_stream(stream),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            let now = Instant::now();
                            if now >= deadline {
                                return Err(format!("accept timed out after {}ms", timeout_ms));
                            }
                            let sleep_for = deadline.saturating_duration_since(now).min(Duration::from_millis(2));
                            std::thread::sleep(sleep_for);
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                }
            }
            #[cfg(unix)]
            ListenerKind::Unix(l) => {
                if timeout_ms < 0 {
                    l.set_nonblocking(false).map_err(|e| e.to_string())?;
                    let (stream, _) = l.accept().map_err(|e| e.to_string())?;
                    return __unix_insert_stream(stream);
                }
                l.set_nonblocking(true).map_err(|e| e.to_string())?;
                let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
                loop {
                    match l.accept() {
                        Ok((stream, _)) => return __unix_insert_stream(stream),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            let now = Instant::now();
                            if now >= deadline {
                                return Err(format!("accept timed out after {}ms", timeout_ms));
                            }
                            let sleep_for = deadline.saturating_duration_since(now).min(Duration::from_millis(2));
                            std::thread::sleep(sleep_for);
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                }
            }
        }
    }

    pub fn connect(addr: String, timeout_ms: i64) -> Result<i64, String> {
        let sock_addr = addr
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .next()
            .ok_or_else(|| format!("could not resolve address `{}`", addr))?;
        let stream = if timeout_ms > 0 {
            TcpStream::connect_timeout(&sock_addr, Duration::from_millis(timeout_ms as u64))
                .map_err(|e| e.to_string())?
        } else {
            TcpStream::connect(sock_addr).map_err(|e| e.to_string())?
        };
        __tcp_insert_stream(stream)
    }

    pub fn read(conn_id: i64, max_bytes: i64) -> Result<VitroBytes, String> {
        if max_bytes < 0 {
            return Err(format!("negative max_bytes: {}", max_bytes));
        }
        if max_bytes == 0 {
            return Ok(VitroBytes::new());
        }
        enum StreamReader {
            Tcp(Arc<Mutex<TcpStream>>),
            #[cfg(unix)]
            Unix(Arc<Mutex<std::os::unix::net::UnixStream>>),
        }
        let reader = {
            let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            let handle = guard
                .get(&conn_id)
                .ok_or_else(|| format!("unknown tcp connection: {}", conn_id))?;
            match handle {
                __TcpHandle::TcpStream { reader, .. } => StreamReader::Tcp(Arc::clone(reader)),
                #[cfg(unix)]
                __TcpHandle::UnixStream { reader, .. } => StreamReader::Unix(Arc::clone(reader)),
                _ => return Err(format!("handle {} is not a stream", conn_id)),
            }
        };
        let cap = (max_bytes as usize).min(16 * 1024 * 1024);
        let mut buf = vec![0u8; cap];
        match reader {
            StreamReader::Tcp(r) => {
                let mut stream = r.lock().unwrap_or_else(|p| p.into_inner());
                let _ = stream.set_nonblocking(false);
                loop {
                    match stream.read(&mut buf) {
                        Ok(n) => {
                            buf.truncate(n);
                            return Ok(VitroBytes::from_vec(buf));
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e.to_string()),
                    }
                }
            }
            #[cfg(unix)]
            StreamReader::Unix(r) => {
                let mut stream = r.lock().unwrap_or_else(|p| p.into_inner());
                let _ = stream.set_nonblocking(false);
                loop {
                    match stream.read(&mut buf) {
                        Ok(n) => {
                            buf.truncate(n);
                            return Ok(VitroBytes::from_vec(buf));
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e.to_string()),
                    }
                }
            }
        }
    }

    pub fn write(conn_id: i64, data: VitroBytes) -> Result<i64, String> {
        enum StreamWriter {
            Tcp(Arc<Mutex<TcpStream>>),
            #[cfg(unix)]
            Unix(Arc<Mutex<std::os::unix::net::UnixStream>>),
        }
        let writer = {
            let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            let handle = guard
                .get(&conn_id)
                .ok_or_else(|| format!("unknown tcp connection: {}", conn_id))?;
            match handle {
                __TcpHandle::TcpStream { writer, .. } => StreamWriter::Tcp(Arc::clone(writer)),
                #[cfg(unix)]
                __TcpHandle::UnixStream { writer, .. } => StreamWriter::Unix(Arc::clone(writer)),
                _ => return Err(format!("handle {} is not a stream", conn_id)),
            }
        };
        match writer {
            StreamWriter::Tcp(w) => {
                let mut stream = w.lock().unwrap_or_else(|p| p.into_inner());
                let _ = stream.set_nonblocking(false);
                stream.write_all(data.0.as_slice()).map_err(|e| e.to_string())?;
                stream.flush().map_err(|e| e.to_string())?;
                Ok(data.0.len() as i64)
            }
            #[cfg(unix)]
            StreamWriter::Unix(w) => {
                let mut stream = w.lock().unwrap_or_else(|p| p.into_inner());
                let _ = stream.set_nonblocking(false);
                stream.write_all(data.0.as_slice()).map_err(|e| e.to_string())?;
                stream.flush().map_err(|e| e.to_string())?;
                Ok(data.0.len() as i64)
            }
        }
    }

    pub fn close(handle_id: i64) -> Result<(), String> {
        let removed = {
            let mut guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            guard.remove(&handle_id)
        };
        match removed {
            Some(__TcpHandle::TcpListener(l)) => {
                #[cfg(unix)]
                {
                    use std::os::unix::io::AsRawFd;
                    __VitroIoReactor::global().cancel_fd(l.as_raw_fd());
                }
                #[cfg(not(unix))]
                let _ = l;
                Ok(())
            }
            Some(__TcpHandle::TcpStream { reader, writer }) => {
                #[cfg(unix)]
                {
                    use std::os::unix::io::AsRawFd;
                    if let Ok(s) = reader.lock() {
                        __VitroIoReactor::global().cancel_fd(s.as_raw_fd());
                    }
                    if let Ok(s) = writer.lock() {
                        __VitroIoReactor::global().cancel_fd(s.as_raw_fd());
                    }
                }
                #[cfg(not(unix))]
                let _ = reader;
                if let Ok(s) = writer.lock() {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
                Ok(())
            }
            #[cfg(unix)]
            Some(__TcpHandle::UnixListener(l)) => {
                use std::os::unix::io::AsRawFd;
                __VitroIoReactor::global().cancel_fd(l.as_raw_fd());
                Ok(())
            }
            #[cfg(unix)]
            Some(__TcpHandle::UnixStream { reader, writer }) => {
                use std::os::unix::io::AsRawFd;
                if let Ok(s) = reader.lock() {
                    __VitroIoReactor::global().cancel_fd(s.as_raw_fd());
                }
                if let Ok(s) = writer.lock() {
                    __VitroIoReactor::global().cancel_fd(s.as_raw_fd());
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
                Ok(())
            }
            None => Err(format!("unknown tcp handle: {}", handle_id)),
        }
    }

    pub fn listen_unix(path: String) -> Result<i64, String> {
        #[cfg(unix)]
        {
            let listener = std::os::unix::net::UnixListener::bind(&path).map_err(|e| e.to_string())?;
            Ok(__tcp_insert(__TcpHandle::UnixListener(Arc::new(listener))))
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Err("unix domain sockets are only supported on unix platforms".to_string())
        }
    }

    pub fn connect_unix(path: String, timeout_ms: i64) -> Result<i64, String> {
        let _ = timeout_ms;
        #[cfg(unix)]
        {
            let stream = std::os::unix::net::UnixStream::connect(&path).map_err(|e| e.to_string())?;
            __unix_insert_stream(stream)
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Err("unix domain sockets are only supported on unix platforms".to_string())
        }
    }

    fn __try_accept_nonblocking(listener_id: i64) -> Result<Option<(i64, i32)>, String> {
        enum ListenerKind {
            Tcp(Arc<TcpListener>),
            #[cfg(unix)]
            Unix(Arc<std::os::unix::net::UnixListener>),
        }
        let listener = {
            let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            let handle = guard
                .get(&listener_id)
                .ok_or_else(|| format!("unknown tcp listener: {}", listener_id))?;
            match handle {
                __TcpHandle::TcpListener(l) => ListenerKind::Tcp(Arc::clone(l)),
                #[cfg(unix)]
                __TcpHandle::UnixListener(l) => ListenerKind::Unix(Arc::clone(l)),
                _ => return Err(format!("handle {} is not a listener", listener_id)),
            }
        };
        match listener {
            ListenerKind::Tcp(l) => {
                l.set_nonblocking(true).map_err(|e| e.to_string())?;
                #[cfg(unix)]
                let fd = {
                    use std::os::unix::io::AsRawFd;
                    let raw = l.as_raw_fd();
                    __vt_set_nonblocking_fd(raw)?;
                    raw
                };
                #[cfg(not(unix))]
                let fd = -1;
                match l.accept() {
                    Ok((stream, _)) => __tcp_insert_stream(stream).map(|cid| Some((cid, fd))),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
                    Err(e) => Err(e.to_string()),
                }
            }
            #[cfg(unix)]
            ListenerKind::Unix(l) => {
                use std::os::unix::io::AsRawFd;
                l.set_nonblocking(true).map_err(|e| e.to_string())?;
                let fd = l.as_raw_fd();
                __vt_set_nonblocking_fd(fd)?;
                match l.accept() {
                    Ok((stream, _)) => __unix_insert_stream(stream).map(|cid| Some((cid, fd))),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
                    Err(e) => Err(e.to_string()),
                }
            }
        }
    }

    fn __drive_accept_async(listener_id: i64, fut: VitroFuture<Result<i64, String>>) {
        enum ListenerKind {
            Tcp(Arc<TcpListener>),
            #[cfg(unix)]
            Unix(Arc<std::os::unix::net::UnixListener>),
        }
        let listener = {
            let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            match guard.get(&listener_id) {
                Some(__TcpHandle::TcpListener(l)) => ListenerKind::Tcp(Arc::clone(l)),
                #[cfg(unix)]
                Some(__TcpHandle::UnixListener(l)) => ListenerKind::Unix(Arc::clone(l)),
                Some(_) => {
                    fut.__resolve(Err(format!("handle {} is not a listener", listener_id)));
                    return;
                }
                None => {
                    fut.__resolve(Err(format!("unknown tcp listener: {}", listener_id)));
                    return;
                }
            }
        };
        match listener {
            ListenerKind::Tcp(l) => {
                if let Err(e) = l.set_nonblocking(true) {
                    fut.__resolve(Err(e.to_string()));
                    return;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::io::AsRawFd;
                    let fd = l.as_raw_fd();
                    if let Err(e) = __vt_set_nonblocking_fd(fd) {
                        fut.__resolve(Err(e));
                        return;
                    }
                    match l.accept() {
                        Ok((stream, _)) => fut.__resolve(__tcp_insert_stream(stream)),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            let fut_next = fut.clone();
                            __VitroIoReactor::global().register(fd, false, move || {
                                __drive_accept_async(listener_id, fut_next);
                            });
                        }
                        Err(e) => fut.__resolve(Err(e.to_string())),
                    }
                }
                #[cfg(not(unix))]
                {
                    __VitroWorkerPool::global().submit(move || loop {
                        match l.accept() {
                            Ok((stream, _)) => {
                                fut.__resolve(__tcp_insert_stream(stream));
                                break;
                            }
                            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(1));
                            }
                            Err(e) => {
                                fut.__resolve(Err(e.to_string()));
                                break;
                            }
                        }
                    });
                }
            }
            #[cfg(unix)]
            ListenerKind::Unix(l) => {
                use std::os::unix::io::AsRawFd;
                if let Err(e) = l.set_nonblocking(true) {
                    fut.__resolve(Err(e.to_string()));
                    return;
                }
                let fd = l.as_raw_fd();
                if let Err(e) = __vt_set_nonblocking_fd(fd) {
                    fut.__resolve(Err(e));
                    return;
                }
                match l.accept() {
                    Ok((stream, _)) => fut.__resolve(__unix_insert_stream(stream)),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        let fut_next = fut.clone();
                        __VitroIoReactor::global().register(fd, false, move || {
                            __drive_accept_async(listener_id, fut_next);
                        });
                    }
                    Err(e) => fut.__resolve(Err(e.to_string())),
                }
            }
        }
    }

    pub fn accept_async(listener_id: i64) -> VitroFuture<Result<i64, String>> {
        let _ = __try_accept_nonblocking;
        let fut = VitroFuture::__pending();
        __drive_accept_async(listener_id, fut.clone());
        fut
    }

    fn __drive_read_async(conn_id: i64, cap: usize, fut: VitroFuture<Result<VitroBytes, String>>) {
        enum StreamReader {
            Tcp(Arc<Mutex<TcpStream>>),
            #[cfg(unix)]
            Unix(Arc<Mutex<std::os::unix::net::UnixStream>>),
        }
        let reader = {
            let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            match guard.get(&conn_id) {
                Some(__TcpHandle::TcpStream { reader, .. }) => StreamReader::Tcp(Arc::clone(reader)),
                #[cfg(unix)]
                Some(__TcpHandle::UnixStream { reader, .. }) => {
                    StreamReader::Unix(Arc::clone(reader))
                }
                Some(_) => {
                    fut.__resolve(Err(format!("handle {} is not a stream", conn_id)));
                    return;
                }
                None => {
                    fut.__resolve(Err(format!("unknown tcp connection: {}", conn_id)));
                    return;
                }
            }
        };
        let mut buf = vec![0u8; cap];
        match reader {
            StreamReader::Tcp(r) => {
                let mut stream = r.lock().unwrap_or_else(|p| p.into_inner());
                if let Err(e) = stream.set_nonblocking(true) {
                    fut.__resolve(Err(e.to_string()));
                    return;
                }
                #[cfg(unix)]
                let fd = {
                    use std::os::unix::io::AsRawFd;
                    let raw = stream.as_raw_fd();
                    if let Err(e) = __vt_set_nonblocking_fd(raw) {
                        fut.__resolve(Err(e));
                        return;
                    }
                    raw
                };
                loop {
                    match stream.read(&mut buf) {
                        Ok(n) => {
                            buf.truncate(n);
                            fut.__resolve(Ok(VitroBytes::from_vec(buf)));
                            return;
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            drop(stream);
                            #[cfg(unix)]
                            {
                                let fut_next = fut.clone();
                                __VitroIoReactor::global().register(fd, false, move || {
                                    __drive_read_async(conn_id, cap, fut_next);
                                });
                            }
                            #[cfg(not(unix))]
                            {
                                __VitroWorkerPool::global().submit(move || {
                                    std::thread::sleep(Duration::from_millis(1));
                                    __drive_read_async(conn_id, cap, fut);
                                });
                            }
                            return;
                        }
                        Err(e) => {
                            fut.__resolve(Err(e.to_string()));
                            return;
                        }
                    }
                }
            }
            #[cfg(unix)]
            StreamReader::Unix(r) => {
                use std::os::unix::io::AsRawFd;
                let mut stream = r.lock().unwrap_or_else(|p| p.into_inner());
                if let Err(e) = stream.set_nonblocking(true) {
                    fut.__resolve(Err(e.to_string()));
                    return;
                }
                let fd = stream.as_raw_fd();
                if let Err(e) = __vt_set_nonblocking_fd(fd) {
                    fut.__resolve(Err(e));
                    return;
                }
                loop {
                    match stream.read(&mut buf) {
                        Ok(n) => {
                            buf.truncate(n);
                            fut.__resolve(Ok(VitroBytes::from_vec(buf)));
                            return;
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            drop(stream);
                            let fut_next = fut.clone();
                            __VitroIoReactor::global().register(fd, false, move || {
                                __drive_read_async(conn_id, cap, fut_next);
                            });
                            return;
                        }
                        Err(e) => {
                            fut.__resolve(Err(e.to_string()));
                            return;
                        }
                    }
                }
            }
        }
    }

    pub fn read_async(conn_id: i64, max_bytes: i64) -> VitroFuture<Result<VitroBytes, String>> {
        if max_bytes < 0 {
            return VitroFuture::__ready(Err(format!("negative max_bytes: {}", max_bytes)));
        }
        if max_bytes == 0 {
            return VitroFuture::__ready(Ok(VitroBytes::new()));
        }
        let cap = (max_bytes as usize).min(16 * 1024 * 1024);
        let fut = VitroFuture::__pending();
        __drive_read_async(conn_id, cap, fut.clone());
        fut
    }

    fn __drive_write_async(
        conn_id: i64,
        data: VitroBytes,
        mut written: usize,
        fut: VitroFuture<Result<i64, String>>,
    ) {
        enum StreamWriter {
            Tcp(Arc<Mutex<TcpStream>>),
            #[cfg(unix)]
            Unix(Arc<Mutex<std::os::unix::net::UnixStream>>),
        }
        let writer = {
            let guard = __tcp_table().lock().unwrap_or_else(|p| p.into_inner());
            match guard.get(&conn_id) {
                Some(__TcpHandle::TcpStream { writer, .. }) => StreamWriter::Tcp(Arc::clone(writer)),
                #[cfg(unix)]
                Some(__TcpHandle::UnixStream { writer, .. }) => {
                    StreamWriter::Unix(Arc::clone(writer))
                }
                Some(_) => {
                    fut.__resolve(Err(format!("handle {} is not a stream", conn_id)));
                    return;
                }
                None => {
                    fut.__resolve(Err(format!("unknown tcp connection: {}", conn_id)));
                    return;
                }
            }
        };
        let total = data.0.len();
        match writer {
            StreamWriter::Tcp(w) => {
                let mut stream = w.lock().unwrap_or_else(|p| p.into_inner());
                if let Err(e) = stream.set_nonblocking(true) {
                    fut.__resolve(Err(e.to_string()));
                    return;
                }
                #[cfg(unix)]
                let fd = {
                    use std::os::unix::io::AsRawFd;
                    let raw = stream.as_raw_fd();
                    if let Err(e) = __vt_set_nonblocking_fd(raw) {
                        fut.__resolve(Err(e));
                        return;
                    }
                    raw
                };
                while written < total {
                    match stream.write(&data.0[written..]) {
                        Ok(0) => {
                            fut.__resolve(Err("unexpected EOF writing tcp stream".to_string()));
                            return;
                        }
                        Ok(n) => written += n,
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            drop(stream);
                            #[cfg(unix)]
                            {
                                let fut_next = fut.clone();
                                __VitroIoReactor::global().register(fd, true, move || {
                                    __drive_write_async(conn_id, data, written, fut_next);
                                });
                            }
                            #[cfg(not(unix))]
                            {
                                __VitroWorkerPool::global().submit(move || {
                                    std::thread::sleep(Duration::from_millis(1));
                                    __drive_write_async(conn_id, data, written, fut);
                                });
                            }
                            return;
                        }
                        Err(e) => {
                            fut.__resolve(Err(e.to_string()));
                            return;
                        }
                    }
                }
                let _ = stream.flush();
                fut.__resolve(Ok(total as i64));
            }
            #[cfg(unix)]
            StreamWriter::Unix(w) => {
                use std::os::unix::io::AsRawFd;
                let mut stream = w.lock().unwrap_or_else(|p| p.into_inner());
                if let Err(e) = stream.set_nonblocking(true) {
                    fut.__resolve(Err(e.to_string()));
                    return;
                }
                let fd = stream.as_raw_fd();
                if let Err(e) = __vt_set_nonblocking_fd(fd) {
                    fut.__resolve(Err(e));
                    return;
                }
                while written < total {
                    match stream.write(&data.0[written..]) {
                        Ok(0) => {
                            fut.__resolve(Err("unexpected EOF writing unix stream".to_string()));
                            return;
                        }
                        Ok(n) => written += n,
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            drop(stream);
                            let fut_next = fut.clone();
                            __VitroIoReactor::global().register(fd, true, move || {
                                __drive_write_async(conn_id, data, written, fut_next);
                            });
                            return;
                        }
                        Err(e) => {
                            fut.__resolve(Err(e.to_string()));
                            return;
                        }
                    }
                }
                let _ = stream.flush();
                fut.__resolve(Ok(total as i64));
            }
        }
    }

    pub fn write_async(conn_id: i64, data: VitroBytes) -> VitroFuture<Result<i64, String>> {
        if data.0.is_empty() {
            return VitroFuture::__ready(Ok(0));
        }
        let fut = VitroFuture::__pending();
        __drive_write_async(conn_id, data, 0, fut.clone());
        fut
    }"#;

pub const BUILTIN_CAP_SYS_BODY: &str = r#"    static __SIG_INT: AtomicBool = AtomicBool::new(false);
    static __SIG_TERM: AtomicBool = AtomicBool::new(false);
    static __SIG_HUP: AtomicBool = AtomicBool::new(false);
    static __SIG_USR1: AtomicBool = AtomicBool::new(false);
    static __SIG_USR2: AtomicBool = AtomicBool::new(false);

    #[cfg(unix)]
    fn __signal_slot(name: &str) -> Option<(i32, &'static AtomicBool)> {
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd"
        ))]
        const SIGUSR1_NUM: i32 = 30;
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd"
        ))]
        const SIGUSR2_NUM: i32 = 31;
        #[cfg(not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd"
        )))]
        const SIGUSR1_NUM: i32 = 10;
        #[cfg(not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd"
        )))]
        const SIGUSR2_NUM: i32 = 12;

        match name.trim().to_ascii_uppercase().as_str() {
            "SIGINT" | "INT" => Some((2, &__SIG_INT)),
            "SIGTERM" | "TERM" => Some((15, &__SIG_TERM)),
            "SIGHUP" | "HUP" => Some((1, &__SIG_HUP)),
            "SIGUSR1" | "USR1" => Some((SIGUSR1_NUM, &__SIG_USR1)),
            "SIGUSR2" | "USR2" => Some((SIGUSR2_NUM, &__SIG_USR2)),
            _ => None,
        }
    }

    #[cfg(unix)]
    extern "C" fn __vt_sig_handler(sig: i32) {
        if sig == 2 {
            __SIG_INT.store(true, Ordering::SeqCst);
        } else if sig == 15 {
            __SIG_TERM.store(true, Ordering::SeqCst);
        } else if sig == 1 {
            __SIG_HUP.store(true, Ordering::SeqCst);
        } else if let Some((u1, f1)) = __signal_slot("SIGUSR1")
            && sig == u1
        {
            f1.store(true, Ordering::SeqCst);
        } else if let Some((u2, f2)) = __signal_slot("SIGUSR2")
            && sig == u2
        {
            f2.store(true, Ordering::SeqCst);
        }
    }

    #[cfg(unix)]
    unsafe extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }

    pub fn pid() -> i64 {
        std::process::id() as i64
    }

    pub fn install_signal_trap(name: String) -> Result<(), String> {
        #[cfg(unix)]
        {
            let (sig_num, flag) = __signal_slot(&name)
                .ok_or_else(|| format!("unsupported signal `{}`", name))?;
            flag.store(false, Ordering::SeqCst);
            let handler = __vt_sig_handler as *const () as usize;
            let prev = unsafe { signal(sig_num, handler) };
            if prev == usize::MAX {
                return Err(format!("failed to install signal trap for `{}`", name));
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let _ = name;
            Err("signal trapping is only supported on unix platforms".to_string())
        }
    }

    pub fn signal_triggered(name: String) -> bool {
        #[cfg(unix)]
        {
            if let Some((_, flag)) = __signal_slot(&name) {
                flag.load(Ordering::SeqCst)
            } else {
                false
            }
        }
        #[cfg(not(unix))]
        {
            let _ = name;
            false
        }
    }"#;

pub const BUILTIN_CAP_FFI_BODY: &str = r#"    #[cfg(unix)]
    unsafe extern "C" {
        fn dlopen(filename: *const std::ffi::c_char, flags: i32) -> *mut std::ffi::c_void;
        fn dlsym(
            handle: *mut std::ffi::c_void,
            symbol: *const std::ffi::c_char,
        ) -> *mut std::ffi::c_void;
        fn dlclose(handle: *mut std::ffi::c_void) -> i32;
        fn dlerror() -> *const std::ffi::c_char;
    }

    #[cfg(unix)]
    unsafe fn __last_dlerror() -> String {
        let err = unsafe { dlerror() };
        if err.is_null() {
            "unknown dynamic linker error".to_string()
        } else {
            unsafe { std::ffi::CStr::from_ptr(err) }
                .to_string_lossy()
                .into_owned()
        }
    }

    pub fn call_c(lib_path: String, symbol: String, args: VitroList<i64>) -> Result<i64, String> {
        if args.0.len() > 4 {
            return Err(format!(
                "ffi.call_c supports 0..4 i64 arguments, got {}",
                args.0.len()
            ));
        }
        #[cfg(unix)]
        {
            #[cfg(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd"
            ))]
            const RTLD_FLAGS: i32 = 0x2 | 0x4;
            #[cfg(not(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd"
            )))]
            const RTLD_FLAGS: i32 = 0x2;

            let c_lib = if lib_path.is_empty() {
                None
            } else {
                Some(std::ffi::CString::new(lib_path.as_str()).map_err(|e| e.to_string())?)
            };
            let c_sym = std::ffi::CString::new(symbol.as_str()).map_err(|e| e.to_string())?;

            unsafe {
                let _ = dlerror();
                let lib_ptr = c_lib
                    .as_ref()
                    .map(|c| c.as_ptr())
                    .unwrap_or(std::ptr::null());
                let handle = dlopen(lib_ptr, RTLD_FLAGS);
                if handle.is_null() {
                    return Err(format!("dlopen(`{}`): {}", lib_path, __last_dlerror()));
                }
                let _ = dlerror();
                let sym = dlsym(handle, c_sym.as_ptr());
                if sym.is_null() {
                    let err = __last_dlerror();
                    let _ = dlclose(handle);
                    return Err(format!("dlsym(`{}`): {}", symbol, err));
                }
                let res = match args.0.as_slice() {
                    [] => {
                        let f: extern "C" fn() -> i64 = std::mem::transmute(sym);
                        f()
                    }
                    [a0] => {
                        let f: extern "C" fn(i64) -> i64 = std::mem::transmute(sym);
                        f(*a0)
                    }
                    [a0, a1] => {
                        let f: extern "C" fn(i64, i64) -> i64 = std::mem::transmute(sym);
                        f(*a0, *a1)
                    }
                    [a0, a1, a2] => {
                        let f: extern "C" fn(i64, i64, i64) -> i64 = std::mem::transmute(sym);
                        f(*a0, *a1, *a2)
                    }
                    [a0, a1, a2, a3] => {
                        let f: extern "C" fn(i64, i64, i64, i64) -> i64 = std::mem::transmute(sym);
                        f(*a0, *a1, *a2, *a3)
                    }
                    _ => unreachable!(),
                };
                let _ = dlclose(handle);
                Ok(res)
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (lib_path, symbol, args);
            Err("ffi.call_c is only supported on unix platforms".to_string())
        }
    }

    pub fn call_c_bytes(
        lib_path: String,
        symbol: String,
        input: VitroBytes,
        out_cap: i64,
    ) -> Result<VitroBytes, String> {
        if out_cap < 0 {
            return Err(format!("negative out_cap: {}", out_cap));
        }
        let cap = (out_cap as usize).min(64 * 1024 * 1024);
        #[cfg(unix)]
        {
            #[cfg(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd"
            ))]
            const RTLD_FLAGS: i32 = 0x2 | 0x4;
            #[cfg(not(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd"
            )))]
            const RTLD_FLAGS: i32 = 0x2;

            let c_lib = if lib_path.is_empty() {
                None
            } else {
                Some(std::ffi::CString::new(lib_path.as_str()).map_err(|e| e.to_string())?)
            };
            let c_sym = std::ffi::CString::new(symbol.as_str()).map_err(|e| e.to_string())?;

            unsafe {
                let _ = dlerror();
                let lib_ptr = c_lib
                    .as_ref()
                    .map(|c| c.as_ptr())
                    .unwrap_or(std::ptr::null());
                let handle = dlopen(lib_ptr, RTLD_FLAGS);
                if handle.is_null() {
                    return Err(format!("dlopen(`{}`): {}", lib_path, __last_dlerror()));
                }
                let _ = dlerror();
                let sym = dlsym(handle, c_sym.as_ptr());
                if sym.is_null() {
                    let err = __last_dlerror();
                    let _ = dlclose(handle);
                    return Err(format!("dlsym(`{}`): {}", symbol, err));
                }
                let f: extern "C" fn(*const u8, usize, *mut u8, usize) -> isize =
                    std::mem::transmute(sym);
                let mut out_buf = vec![0u8; cap];
                let out_ptr = if cap == 0 {
                    std::ptr::null_mut()
                } else {
                    out_buf.as_mut_ptr()
                };
                let in_ptr = if input.0.is_empty() {
                    std::ptr::null()
                } else {
                    input.0.as_ptr()
                };
                let n = f(in_ptr, input.0.len(), out_ptr, cap);
                let _ = dlclose(handle);
                if n < 0 {
                    return Err(format!("ffi symbol `{}` returned error code {}", symbol, n));
                }
                let written = n as usize;
                if written > cap {
                    return Err(format!(
                        "ffi symbol `{}` wrote {} bytes exceeding out_cap {}",
                        symbol, written, cap
                    ));
                }
                out_buf.truncate(written);
                Ok(VitroBytes::from_vec(out_buf))
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (lib_path, symbol, input, cap);
            Err("ffi.call_c_bytes is only supported on unix platforms".to_string())
        }
    }

    pub fn exec_plugin(
        binary: String,
        stdin_bytes: VitroBytes,
        timeout_ms: i64,
    ) -> Result<VitroBytes, String> {
        let mut child = std::process::Command::new(&binary)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to spawn plugin `{}`: {}", binary, e))?;

        if let Some(mut stdin) = child.stdin.take() {
            let input = stdin_bytes.0;
            std::thread::spawn(move || {
                let _ = stdin.write_all(input.as_slice());
            });
        }

        let stdout_handle = child.stdout.take().map(|mut out| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = out.read_to_end(&mut buf);
                buf
            })
        });
        let stderr_handle = child.stderr.take().map(|mut err| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = err.read_to_end(&mut buf);
                buf
            })
        });

        let status = if timeout_ms > 0 {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
            loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st,
                    Ok(None) => {
                        let now = Instant::now();
                        if now >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            if let Some(h) = stdout_handle {
                                let _ = h.join();
                            }
                            if let Some(h) = stderr_handle {
                                let _ = h.join();
                            }
                            return Err(format!(
                                "plugin `{}` timed out after {}ms",
                                binary, timeout_ms
                            ));
                        }
                        let sleep_for = deadline
                            .saturating_duration_since(now)
                            .min(Duration::from_millis(5));
                        std::thread::sleep(sleep_for);
                    }
                    Err(e) => return Err(format!("plugin `{}` wait error: {}", binary, e)),
                }
            }
        } else {
            child
                .wait()
                .map_err(|e| format!("plugin `{}` wait error: {}", binary, e))?
        };

        let stdout = stdout_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        let stderr = stderr_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();

        if !status.success() {
            let msg = String::from_utf8_lossy(&stderr).trim().to_string();
            return Err(format!("plugin `{}` failed ({}): {}", binary, status, msg));
        }

        Ok(VitroBytes::from_vec(stdout))
    }"#;

pub const BUILTIN_CAP_CRYPTO_BODY: &str = r#"    pub fn hmac_sha256(key: VitroBytes, data: VitroBytes) -> VitroBytes {
        let mut block_key = [0u8; 64];
        if key.0.len() > 64 {
            let digest = super::__vt_sha256_bytes(&key.0);
            block_key[..32].copy_from_slice(&digest);
        } else {
            block_key[..key.0.len()].copy_from_slice(&key.0);
        }
        let mut ipad = Vec::with_capacity(64 + data.0.len());
        let mut opad = Vec::with_capacity(64 + 32);
        for b in block_key {
            ipad.push(b ^ 0x36);
            opad.push(b ^ 0x5c);
        }
        ipad.extend_from_slice(&data.0);
        let inner = super::__vt_sha256_bytes(&ipad);
        opad.extend_from_slice(&inner);
        VitroBytes::from_vec(super::__vt_sha256_bytes(&opad).to_vec())
    }

    pub fn hmac_sha256_hex(key: VitroBytes, data: VitroBytes) -> String {
        hmac_sha256(key, data).to_hex()
    }

    pub fn constant_time_eq(a: VitroBytes, b: VitroBytes) -> bool {
        if a.0.len() != b.0.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in a.0.iter().zip(b.0.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

    fn __b64_encode_impl(data: &[u8], url: bool) -> String {
        let table: &[u8; 64] = if url {
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
        } else {
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        };
        let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
        let mut i = 0usize;
        while i < data.len() {
            let b0 = data[i] as u32;
            let b1 = if i + 1 < data.len() { data[i + 1] as u32 } else { 0 };
            let b2 = if i + 2 < data.len() { data[i + 2] as u32 } else { 0 };
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(table[((triple >> 18) & 0x3f) as usize] as char);
            out.push(table[((triple >> 12) & 0x3f) as usize] as char);
            if i + 1 < data.len() {
                out.push(table[((triple >> 6) & 0x3f) as usize] as char);
            } else if !url {
                out.push('=');
            }
            if i + 2 < data.len() {
                out.push(table[(triple & 0x3f) as usize] as char);
            } else if !url {
                out.push('=');
            }
            i += 3;
        }
        out
    }

    fn __b64_decode_impl(s: &str, url: bool) -> Result<Vec<u8>, String> {
        let bytes = s.trim().as_bytes();
        if bytes.is_empty() {
            return Ok(Vec::new());
        }
        let mut vals = Vec::with_capacity(bytes.len());
        let mut pad = 0usize;
        for (idx, &b) in bytes.iter().enumerate() {
            if b == b'=' {
                pad += 1;
                if idx + pad > bytes.len() && bytes[idx..].iter().any(|&c| c != b'=') {
                    return Err("invalid base64 padding".to_string());
                }
                continue;
            }
            if pad > 0 {
                return Err("unexpected character after base64 padding".to_string());
            }
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' if !url => 62,
                b'/' if !url => 63,
                b'-' if url => 62,
                b'_' if url => 63,
                _ => return Err(format!("invalid base64 byte `{}`", b as char)),
            };
            vals.push(v);
        }
        if pad > 2 || vals.len() % 4 == 1 {
            return Err("invalid base64 length".to_string());
        }
        let mut out = Vec::with_capacity((vals.len() * 3) / 4);
        let mut i = 0usize;
        while i + 3 < vals.len() {
            let n = ((vals[i] as u32) << 18)
                | ((vals[i + 1] as u32) << 12)
                | ((vals[i + 2] as u32) << 6)
                | (vals[i + 3] as u32);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
            out.push((n & 0xff) as u8);
            i += 4;
        }
        let rem = vals.len() - i;
        if rem == 2 {
            let n = ((vals[i] as u32) << 18) | ((vals[i + 1] as u32) << 12);
            out.push(((n >> 16) & 0xff) as u8);
        } else if rem == 3 {
            let n = ((vals[i] as u32) << 18)
                | ((vals[i + 1] as u32) << 12)
                | ((vals[i + 2] as u32) << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        }
        Ok(out)
    }

    pub fn base64_encode(data: VitroBytes) -> String {
        __b64_encode_impl(&data.0, false)
    }

    pub fn base64_decode(s: String) -> Result<VitroBytes, String> {
        __b64_decode_impl(&s, false).map(VitroBytes::from_vec)
    }

    pub fn base64url_encode(data: VitroBytes) -> String {
        __b64_encode_impl(&data.0, true)
    }

    pub fn base64url_decode(s: String) -> Result<VitroBytes, String> {
        __b64_decode_impl(&s, true).map(VitroBytes::from_vec)
    }

    pub fn jwt_sign_hs256(payload_json: String, secret: String) -> Result<String, String> {
        let _ = super::__VtJsonParser::parse_root(&payload_json)?;
        let header_b64 = __b64_encode_impl(b"{\"alg\":\"HS256\",\"typ\":\"JWT\"}", true);
        let payload_b64 = __b64_encode_impl(payload_json.as_bytes(), true);
        let signing_input = format!("{}.{}", header_b64, payload_b64);
        let sig = hmac_sha256(
            VitroBytes::from_string(secret),
            VitroBytes::from_string(signing_input.clone()),
        );
        let sig_b64 = __b64_encode_impl(&sig.0, true);
        Ok(format!("{}.{}", signing_input, sig_b64))
    }

    pub fn jwt_verify_hs256(token: String, secret: String) -> Result<String, String> {
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() != 3 {
            return Err("invalid JWT format (expected 3 segments)".to_string());
        }
        let header_bytes = __b64_decode_impl(parts[0], true)?;
        let header_str =
            String::from_utf8(header_bytes).map_err(|e| format!("invalid JWT header UTF-8: {e}"))?;
        let header_val = super::__VtJsonParser::parse_root(&header_str)?;
        let super::__VtJsonVal::Object(obj) = header_val else {
            return Err("JWT header must be a JSON object".to_string());
        };
        let alg_ok = matches!(obj.get("alg"), Some(super::__VtJsonVal::String(s)) if s == "HS256");
        if !alg_ok {
            return Err("unsupported or missing JWT alg (expected HS256)".to_string());
        }
        let sig_bytes = __b64_decode_impl(parts[2], true)?;
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        let expected = hmac_sha256(
            VitroBytes::from_string(secret),
            VitroBytes::from_string(signing_input),
        );
        if !constant_time_eq(VitroBytes::from_vec(sig_bytes), expected) {
            return Err("invalid JWT signature".to_string());
        }
        let payload_bytes = __b64_decode_impl(parts[1], true)?;
        String::from_utf8(payload_bytes).map_err(|e| format!("invalid JWT payload UTF-8: {e}"))
    }

    #[inline]
    fn __quarter_round(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        s[a] = s[a].wrapping_add(s[b]);
        s[d] ^= s[a];
        s[d] = s[d].rotate_left(16);
        s[c] = s[c].wrapping_add(s[d]);
        s[b] ^= s[c];
        s[b] = s[b].rotate_left(12);
        s[a] = s[a].wrapping_add(s[b]);
        s[d] ^= s[a];
        s[d] = s[d].rotate_left(8);
        s[c] = s[c].wrapping_add(s[d]);
        s[b] ^= s[c];
        s[b] = s[b].rotate_left(7);
    }

    fn __chacha20_block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
        let mut init = [0u32; 16];
        init[0] = 0x6170_7865;
        init[1] = 0x3320_646e;
        init[2] = 0x7962_2d32;
        init[3] = 0x6b20_6574;
        for i in 0..8 {
            init[4 + i] = u32::from_le_bytes([
                key[i * 4],
                key[i * 4 + 1],
                key[i * 4 + 2],
                key[i * 4 + 3],
            ]);
        }
        init[12] = counter;
        for i in 0..3 {
            init[13 + i] = u32::from_le_bytes([
                nonce[i * 4],
                nonce[i * 4 + 1],
                nonce[i * 4 + 2],
                nonce[i * 4 + 3],
            ]);
        }
        let mut state = init;
        for _ in 0..10 {
            __quarter_round(&mut state, 0, 4, 8, 12);
            __quarter_round(&mut state, 1, 5, 9, 13);
            __quarter_round(&mut state, 2, 6, 10, 14);
            __quarter_round(&mut state, 3, 7, 11, 15);
            __quarter_round(&mut state, 0, 5, 10, 15);
            __quarter_round(&mut state, 1, 6, 11, 12);
            __quarter_round(&mut state, 2, 7, 8, 13);
            __quarter_round(&mut state, 3, 4, 9, 14);
        }
        let mut out = [0u8; 64];
        for i in 0..16 {
            let word = state[i].wrapping_add(init[i]);
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    fn __chacha20_xor(key: &[u8; 32], start_counter: u32, nonce: &[u8; 12], input: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; input.len()];
        let mut counter = start_counter;
        let mut offset = 0usize;
        while offset < input.len() {
            let block = __chacha20_block(key, counter, nonce);
            let take = (input.len() - offset).min(64);
            for j in 0..take {
                out[offset + j] = input[offset + j] ^ block[j];
            }
            offset += take;
            counter = counter.wrapping_add(1);
        }
        out
    }

    fn __poly1305_mac(otk: &[u8; 32], aad: &[u8], ct: &[u8]) -> [u8; 16] {
        let mut r_bytes = [0u8; 16];
        r_bytes.copy_from_slice(&otk[..16]);
        r_bytes[3] &= 15;
        r_bytes[7] &= 15;
        r_bytes[11] &= 15;
        r_bytes[15] &= 15;
        r_bytes[4] &= 252;
        r_bytes[8] &= 252;
        r_bytes[12] &= 252;

        let t0 = u32::from_le_bytes([r_bytes[0], r_bytes[1], r_bytes[2], r_bytes[3]]) as u64;
        let t1 = u32::from_le_bytes([r_bytes[4], r_bytes[5], r_bytes[6], r_bytes[7]]) as u64;
        let t2 = u32::from_le_bytes([r_bytes[8], r_bytes[9], r_bytes[10], r_bytes[11]]) as u64;
        let t3 = u32::from_le_bytes([r_bytes[12], r_bytes[13], r_bytes[14], r_bytes[15]]) as u64;

        let r0 = t0 & 0x03ff_ffff;
        let r1 = ((t0 >> 26) | (t1 << 6)) & 0x03ff_ffff;
        let r2 = ((t1 >> 20) | (t2 << 12)) & 0x03ff_ffff;
        let r3 = ((t2 >> 14) | (t3 << 18)) & 0x03ff_ffff;
        let r4 = t3 >> 8;

        let s1 = r1 * 5;
        let s2 = r2 * 5;
        let s3 = r3 * 5;
        let s4 = r4 * 5;

        let mut mac_input = Vec::with_capacity(aad.len() + ct.len() + 48);
        mac_input.extend_from_slice(aad);
        let aad_pad = (16 - (aad.len() % 16)) % 16;
        mac_input.extend(std::iter::repeat_n(0u8, aad_pad));
        mac_input.extend_from_slice(ct);
        let ct_pad = (16 - (ct.len() % 16)) % 16;
        mac_input.extend(std::iter::repeat_n(0u8, ct_pad));
        mac_input.extend_from_slice(&(aad.len() as u64).to_le_bytes());
        mac_input.extend_from_slice(&(ct.len() as u64).to_le_bytes());

        let mut h0 = 0u64;
        let mut h1 = 0u64;
        let mut h2 = 0u64;
        let mut h3 = 0u64;
        let mut h4 = 0u64;

        for chunk in mac_input.chunks(16) {
            let mut blk = [0u8; 17];
            blk[..chunk.len()].copy_from_slice(chunk);
            blk[chunk.len()] = 1;
            let b0 = u32::from_le_bytes([blk[0], blk[1], blk[2], blk[3]]) as u64;
            let b1 = u32::from_le_bytes([blk[4], blk[5], blk[6], blk[7]]) as u64;
            let b2 = u32::from_le_bytes([blk[8], blk[9], blk[10], blk[11]]) as u64;
            let b3 = u32::from_le_bytes([blk[12], blk[13], blk[14], blk[15]]) as u64;
            let hibit = (blk[16] as u64) << 24;

            h0 += b0 & 0x03ff_ffff;
            h1 += ((b0 >> 26) | (b1 << 6)) & 0x03ff_ffff;
            h2 += ((b1 >> 20) | (b2 << 12)) & 0x03ff_ffff;
            h3 += ((b2 >> 14) | (b3 << 18)) & 0x03ff_ffff;
            h4 += (b3 >> 8) | hibit;

            let d0 = (h0 as u128) * (r0 as u128)
                + (h1 as u128) * (s4 as u128)
                + (h2 as u128) * (s3 as u128)
                + (h3 as u128) * (s2 as u128)
                + (h4 as u128) * (s1 as u128);
            let mut d1 = (h0 as u128) * (r1 as u128)
                + (h1 as u128) * (r0 as u128)
                + (h2 as u128) * (s4 as u128)
                + (h3 as u128) * (s3 as u128)
                + (h4 as u128) * (s2 as u128);
            let mut d2 = (h0 as u128) * (r2 as u128)
                + (h1 as u128) * (r1 as u128)
                + (h2 as u128) * (r0 as u128)
                + (h3 as u128) * (s4 as u128)
                + (h4 as u128) * (s3 as u128);
            let mut d3 = (h0 as u128) * (r3 as u128)
                + (h1 as u128) * (r2 as u128)
                + (h2 as u128) * (r1 as u128)
                + (h3 as u128) * (r0 as u128)
                + (h4 as u128) * (s4 as u128);
            let mut d4 = (h0 as u128) * (r4 as u128)
                + (h1 as u128) * (r3 as u128)
                + (h2 as u128) * (r2 as u128)
                + (h3 as u128) * (r1 as u128)
                + (h4 as u128) * (r0 as u128);

            let mut c = (d0 >> 26) as u64;
            h0 = (d0 as u64) & 0x03ff_ffff;
            d1 += c as u128;
            c = (d1 >> 26) as u64;
            h1 = (d1 as u64) & 0x03ff_ffff;
            d2 += c as u128;
            c = (d2 >> 26) as u64;
            h2 = (d2 as u64) & 0x03ff_ffff;
            d3 += c as u128;
            c = (d3 >> 26) as u64;
            h3 = (d3 as u64) & 0x03ff_ffff;
            d4 += c as u128;
            c = (d4 >> 26) as u64;
            h4 = (d4 as u64) & 0x03ff_ffff;
            h0 += c * 5;
            c = h0 >> 26;
            h0 &= 0x03ff_ffff;
            h1 += c;
        }

        let mut c = h1 >> 26;
        h1 &= 0x03ff_ffff;
        h2 += c;
        c = h2 >> 26;
        h2 &= 0x03ff_ffff;
        h3 += c;
        c = h3 >> 26;
        h3 &= 0x03ff_ffff;
        h4 += c;
        c = h4 >> 26;
        h4 &= 0x03ff_ffff;
        h0 += c * 5;
        c = h0 >> 26;
        h0 &= 0x03ff_ffff;
        h1 += c;

        let mut g0 = h0 + 5;
        c = g0 >> 26;
        g0 &= 0x03ff_ffff;
        let mut g1 = h1 + c;
        c = g1 >> 26;
        g1 &= 0x03ff_ffff;
        let mut g2 = h2 + c;
        c = g2 >> 26;
        g2 &= 0x03ff_ffff;
        let mut g3 = h3 + c;
        c = g3 >> 26;
        g3 &= 0x03ff_ffff;
        let g4 = (h4 + c).wrapping_sub(1 << 26);

        let mask = (g4 >> 63).wrapping_sub(1);
        h0 = (h0 & !mask) | (g0 & mask);
        h1 = (h1 & !mask) | (g1 & mask);
        h2 = (h2 & !mask) | (g2 & mask);
        h3 = (h3 & !mask) | (g3 & mask);
        h4 = (h4 & !mask) | (g4 & mask);

        let f0 = ((h0) | (h1 << 26)) as u32;
        let f1 = ((h1 >> 6) | (h2 << 20)) as u32;
        let f2 = ((h2 >> 12) | (h3 << 14)) as u32;
        let f3 = ((h3 >> 18) | (h4 << 8)) as u32;

        let mut mac_lo = [0u8; 16];
        mac_lo[0..4].copy_from_slice(&f0.to_le_bytes());
        mac_lo[4..8].copy_from_slice(&f1.to_le_bytes());
        mac_lo[8..12].copy_from_slice(&f2.to_le_bytes());
        mac_lo[12..16].copy_from_slice(&f3.to_le_bytes());

        let h_val = u128::from_le_bytes(mac_lo);
        let s_val = u128::from_le_bytes([
            otk[16], otk[17], otk[18], otk[19], otk[20], otk[21], otk[22], otk[23], otk[24],
            otk[25], otk[26], otk[27], otk[28], otk[29], otk[30], otk[31],
        ]);
        h_val.wrapping_add(s_val).to_le_bytes()
    }

    pub fn aead_encrypt(
        key32: VitroBytes,
        nonce12: VitroBytes,
        aad: VitroBytes,
        plaintext: VitroBytes,
    ) -> Result<VitroBytes, String> {
        let key: [u8; 32] = key32
            .0
            .as_slice()
            .try_into()
            .map_err(|_| format!("aead_encrypt expects 32-byte key, got {}", key32.0.len()))?;
        let nonce: [u8; 12] = nonce12
            .0
            .as_slice()
            .try_into()
            .map_err(|_| format!("aead_encrypt expects 12-byte nonce, got {}", nonce12.0.len()))?;
        let blk0 = __chacha20_block(&key, 0, &nonce);
        let mut otk = [0u8; 32];
        otk.copy_from_slice(&blk0[..32]);
        let mut ct = __chacha20_xor(&key, 1, &nonce, &plaintext.0);
        let tag = __poly1305_mac(&otk, &aad.0, &ct);
        ct.extend_from_slice(&tag);
        Ok(VitroBytes::from_vec(ct))
    }

    pub fn aead_decrypt(
        key32: VitroBytes,
        nonce12: VitroBytes,
        aad: VitroBytes,
        ciphertext: VitroBytes,
    ) -> Result<VitroBytes, String> {
        let key: [u8; 32] = key32
            .0
            .as_slice()
            .try_into()
            .map_err(|_| format!("aead_decrypt expects 32-byte key, got {}", key32.0.len()))?;
        let nonce: [u8; 12] = nonce12
            .0
            .as_slice()
            .try_into()
            .map_err(|_| format!("aead_decrypt expects 12-byte nonce, got {}", nonce12.0.len()))?;
        if ciphertext.0.len() < 16 {
            return Err("aead_decrypt ciphertext shorter than 16-byte Poly1305 tag".to_string());
        }
        let split = ciphertext.0.len() - 16;
        let ct = &ciphertext.0[..split];
        let tag = &ciphertext.0[split..];
        let blk0 = __chacha20_block(&key, 0, &nonce);
        let mut otk = [0u8; 32];
        otk.copy_from_slice(&blk0[..32]);
        let expected_tag = __poly1305_mac(&otk, &aad.0, ct);
        let mut diff = 0u8;
        for (&a, &b) in tag.iter().zip(expected_tag.iter()) {
            diff |= a ^ b;
        }
        if diff != 0 {
            return Err("AEAD tag verification failed".to_string());
        }
        let pt = __chacha20_xor(&key, 1, &nonce, ct);
        Ok(VitroBytes::from_vec(pt))
    }

    pub fn random_bytes(len: i64) -> Result<VitroBytes, String> {
        if len < 0 {
            return Err(format!("negative random_bytes length: {}", len));
        }
        if len == 0 {
            return Ok(VitroBytes::new());
        }
        let cap = (len as usize).min(16 * 1024 * 1024);
        #[cfg(unix)]
        {
            let mut f = std::fs::File::open("/dev/urandom")
                .map_err(|e| format!("failed to open /dev/urandom: {e}"))?;
            let mut buf = vec![0u8; cap];
            f.read_exact(&mut buf)
                .map_err(|e| format!("failed reading /dev/urandom: {e}"))?;
            Ok(VitroBytes::from_vec(buf))
        }
        #[cfg(not(unix))]
        {
            let _ = cap;
            Err("crypto.random_bytes requires /dev/urandom on unix platforms".to_string())
        }
    }"#;

pub const BUILTIN_CAP_TLS_BODY: &str = r#"    static __TLS_NEXT_ID: AtomicI64 = AtomicI64::new(1);

    struct __TlsConn {
        child: std::process::Child,
        stdin: Arc<Mutex<std::process::ChildStdin>>,
        stdout: Arc<Mutex<std::process::ChildStdout>>,
        temp_files: Vec<std::path::PathBuf>,
    }

    fn __tls_table() -> &'static Mutex<BTreeMap<i64, __TlsConn>> {
        static TABLE: OnceLock<Mutex<BTreeMap<i64, __TlsConn>>> = OnceLock::new();
        TABLE.get_or_init(|| Mutex::new(BTreeMap::new()))
    }

    fn __materialize_pem_or_path(val: &str, prefix: &str, temps: &mut Vec<std::path::PathBuf>) -> Result<String, String> {
        if val.contains("-----BEGIN ") {
            let seq = __TLS_NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("vitro_tls_{prefix}_{}_{}.pem", std::process::id(), seq));
            std::fs::write(&p, val.as_bytes()).map_err(|e| e.to_string())?;
            temps.push(p.clone());
            Ok(p.to_string_lossy().into_owned())
        } else {
            Ok(val.to_string())
        }
    }

    fn __spawn_tls_client(
        host: &str,
        port: i64,
        ca_cert: &str,
        client_cert: Option<&str>,
        client_key: Option<&str>,
    ) -> Result<i64, String> {
        if !(1..=65535).contains(&port) {
            return Err(format!("invalid TLS port: {}", port));
        }
        let mut temps = Vec::new();
        let mut cmd = std::process::Command::new("openssl");
        cmd.args([
            "s_client",
            "-quiet",
            "-connect",
            &format!("{}:{}", host, port),
            "-servername",
            host,
        ]);
        if !ca_cert.is_empty() {
            let ca_path = __materialize_pem_or_path(ca_cert, "ca", &mut temps)?;
            cmd.args(["-CAfile", &ca_path, "-verify_return_error"]);
        }
        if let (Some(cert), Some(key)) = (client_cert, client_key) {
            if !cert.is_empty() && !key.is_empty() {
                let cert_path = __materialize_pem_or_path(cert, "cert", &mut temps)?;
                let key_path = __materialize_pem_or_path(key, "key", &mut temps)?;
                cmd.args(["-cert", &cert_path, "-key", &key_path]);
            }
        }
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                for p in temps {
                    let _ = std::fs::remove_file(p);
                }
                return Err(format!("failed to start TLS client (`openssl s_client`): {e}"));
            }
        };
        std::thread::sleep(Duration::from_millis(30));
        if let Ok(Some(st)) = child.try_wait() {
            let mut err_buf = String::new();
            if let Some(mut se) = child.stderr.take() {
                let _ = se.read_to_string(&mut err_buf);
            }
            for p in temps {
                let _ = std::fs::remove_file(p);
            }
            return Err(format!("TLS handshake failed ({}): {}", st, err_buf.trim()));
        }
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "missing TLS stdin pipe".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "missing TLS stdout pipe".to_string())?;
        let id = __TLS_NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let mut guard = __tls_table().lock().unwrap_or_else(|p| p.into_inner());
        guard.insert(
            id,
            __TlsConn {
                child,
                stdin: Arc::new(Mutex::new(stdin)),
                stdout: Arc::new(Mutex::new(stdout)),
                temp_files: temps,
            },
        );
        Ok(id)
    }

    pub fn connect(host: String, port: i64, ca_cert_path: String) -> Result<i64, String> {
        __spawn_tls_client(&host, port, &ca_cert_path, None, None)
    }

    pub fn connect_mtls(
        host: String,
        port: i64,
        ca_cert: String,
        client_cert: String,
        client_key: String,
    ) -> Result<i64, String> {
        __spawn_tls_client(&host, port, &ca_cert, Some(&client_cert), Some(&client_key))
    }

    pub fn read(conn_id: i64, max_bytes: i64) -> Result<VitroBytes, String> {
        if max_bytes < 0 {
            return Err(format!("negative max_bytes: {}", max_bytes));
        }
        if max_bytes == 0 {
            return Ok(VitroBytes::new());
        }
        let stdout = {
            let guard = __tls_table().lock().unwrap_or_else(|p| p.into_inner());
            let conn = guard
                .get(&conn_id)
                .ok_or_else(|| format!("unknown tls connection: {}", conn_id))?;
            Arc::clone(&conn.stdout)
        };
        let cap = (max_bytes as usize).min(16 * 1024 * 1024);
        let mut buf = vec![0u8; cap];
        let mut out = stdout.lock().unwrap_or_else(|p| p.into_inner());
        let n = out.read(&mut buf).map_err(|e| e.to_string())?;
        buf.truncate(n);
        Ok(VitroBytes::from_vec(buf))
    }

    pub fn write(conn_id: i64, data: VitroBytes) -> Result<i64, String> {
        let stdin = {
            let guard = __tls_table().lock().unwrap_or_else(|p| p.into_inner());
            let conn = guard
                .get(&conn_id)
                .ok_or_else(|| format!("unknown tls connection: {}", conn_id))?;
            Arc::clone(&conn.stdin)
        };
        let mut inp = stdin.lock().unwrap_or_else(|p| p.into_inner());
        inp.write_all(&data.0).map_err(|e| e.to_string())?;
        inp.flush().map_err(|e| e.to_string())?;
        Ok(data.0.len() as i64)
    }

    pub fn close(conn_id: i64) -> Result<(), String> {
        let removed = {
            let mut guard = __tls_table().lock().unwrap_or_else(|p| p.into_inner());
            guard.remove(&conn_id)
        };
        match removed {
            Some(mut conn) => {
                let _ = conn.child.kill();
                let _ = conn.child.wait();
                for p in conn.temp_files {
                    let _ = std::fs::remove_file(p);
                }
                Ok(())
            }
            None => Err(format!("unknown tls connection: {}", conn_id)),
        }
    }"#;

pub const BUILTIN_CAP_PROTO_BODY: &str = r#"    fn __encode_varint_u64(mut n: u64, out: &mut Vec<u8>) {
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                break;
            } else {
                out.push(byte | 0x80);
            }
        }
    }

    fn __decode_varint_slice(bytes: &[u8], offset: usize) -> Result<(u64, usize), String> {
        if offset >= bytes.len() {
            return Err(format!("varint offset {} out of bounds (len {})", offset, bytes.len()));
        }
        let mut pos = offset;
        let mut val: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            let b = *bytes
                .get(pos)
                .ok_or_else(|| "truncated protobuf varint".to_string())?;
            pos += 1;
            if shift >= 64 || (shift == 63 && (b & 0x7e) != 0) {
                return Err("protobuf varint overflow".to_string());
            }
            val |= ((b & 0x7f) as u64) << shift;
            if (b & 0x80) == 0 {
                return Ok((val, pos));
            }
            shift += 7;
        }
    }

    pub fn encode_varint(n: i64) -> VitroBytes {
        let mut out = Vec::new();
        __encode_varint_u64(n as u64, &mut out);
        VitroBytes::from_vec(out)
    }

    pub fn decode_varint(b: VitroBytes, offset: i64) -> Result<VitroList<i64>, String> {
        if offset < 0 {
            return Err(format!("negative varint offset: {}", offset));
        }
        let (val, next_offset) = __decode_varint_slice(&b.0, offset as usize)?;
        Ok(VitroList::from_vec(vec![val as i64, next_offset as i64]))
    }

    pub fn encode_field_varint(field_num: i64, val: i64) -> VitroBytes {
        let tag = ((field_num as u64) << 3) | 0;
        let mut out = Vec::new();
        __encode_varint_u64(tag, &mut out);
        __encode_varint_u64(val as u64, &mut out);
        VitroBytes::from_vec(out)
    }

    pub fn encode_field_bytes(field_num: i64, data: VitroBytes) -> VitroBytes {
        let tag = ((field_num as u64) << 3) | 2;
        let mut out = Vec::with_capacity(10 + data.0.len());
        __encode_varint_u64(tag, &mut out);
        __encode_varint_u64(data.0.len() as u64, &mut out);
        out.extend_from_slice(&data.0);
        VitroBytes::from_vec(out)
    }

    pub fn encode_field_string(field_num: i64, s: String) -> VitroBytes {
        encode_field_bytes(field_num, VitroBytes::from_string(s))
    }

    pub fn decode_fields(b: VitroBytes) -> Result<VitroMap<String, VitroList<VitroBytes>>, String> {
        let bytes = b.0.as_slice();
        let mut pos = 0usize;
        let mut map: BTreeMap<String, Vec<VitroBytes>> = BTreeMap::new();
        while pos < bytes.len() {
            let (tag, next) = __decode_varint_slice(bytes, pos)?;
            pos = next;
            let field_num = tag >> 3;
            if field_num == 0 {
                return Err("protobuf field number 0 is invalid".to_string());
            }
            let wire_type = tag & 0x07;
            let val_bytes = match wire_type {
                0 => {
                    let start = pos;
                    let (_, end) = __decode_varint_slice(bytes, pos)?;
                    pos = end;
                    VitroBytes::from_vec(bytes[start..end].to_vec())
                }
                1 => {
                    if pos + 8 > bytes.len() {
                        return Err("truncated 64-bit protobuf field".to_string());
                    }
                    let slice = bytes[pos..pos + 8].to_vec();
                    pos += 8;
                    VitroBytes::from_vec(slice)
                }
                2 => {
                    let (len_u64, after_len) = __decode_varint_slice(bytes, pos)?;
                    let len = len_u64 as usize;
                    if after_len.checked_add(len).is_none_or(|end| end > bytes.len()) {
                        return Err("truncated length-delimited protobuf field".to_string());
                    }
                    let slice = bytes[after_len..after_len + len].to_vec();
                    pos = after_len + len;
                    VitroBytes::from_vec(slice)
                }
                5 => {
                    if pos + 4 > bytes.len() {
                        return Err("truncated 32-bit protobuf field".to_string());
                    }
                    let slice = bytes[pos..pos + 4].to_vec();
                    pos += 4;
                    VitroBytes::from_vec(slice)
                }
                other => return Err(format!("unsupported protobuf wire type {}", other)),
            };
            map.entry(field_num.to_string()).or_default().push(val_bytes);
        }
        let wrapped = map
            .into_iter()
            .map(|(k, v)| (k, VitroList::from_vec(v)))
            .collect();
        Ok(VitroMap::from_map(wrapped))
    }

    pub fn grpc_frame(payload: VitroBytes) -> VitroBytes {
        let mut out = Vec::with_capacity(5 + payload.0.len());
        out.push(0u8);
        out.extend_from_slice(&(payload.0.len() as u32).to_be_bytes());
        out.extend_from_slice(&payload.0);
        VitroBytes::from_vec(out)
    }

    pub fn grpc_unframe(frame: VitroBytes) -> Result<VitroBytes, String> {
        let raw = frame.0.as_slice();
        if raw.len() < 5 {
            return Err(format!("gRPC frame too short ({} bytes)", raw.len()));
        }
        let compressed = raw[0];
        if compressed != 0 {
            return Err(format!("unsupported gRPC compression flag: {}", compressed));
        }
        let len = u32::from_be_bytes([raw[1], raw[2], raw[3], raw[4]]) as usize;
        if raw.len() < 5 + len {
            return Err(format!(
                "truncated gRPC frame: expected {} payload bytes, got {}",
                len,
                raw.len() - 5
            ));
        }
        Ok(VitroBytes::from_vec(raw[5..5 + len].to_vec()))
    }

    pub fn ws_encode_frame(opcode: i64, payload: VitroBytes, masked: bool) -> VitroBytes {
        let len = payload.0.len();
        let mut out = Vec::with_capacity(14 + len);
        out.push(0x80 | ((opcode as u8) & 0x0f));
        let mask_bit = if masked { 0x80 } else { 0x00 };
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
            let mask_key = [0x37u8, 0xfau8, 0x21u8, 0x3du8];
            out.extend_from_slice(&mask_key);
            for (idx, &b) in payload.0.iter().enumerate() {
                out.push(b ^ mask_key[idx & 3]);
            }
        } else {
            out.extend_from_slice(&payload.0);
        }
        VitroBytes::from_vec(out)
    }

    pub fn ws_decode_frame(frame: VitroBytes) -> Result<VitroMap<String, String>, String> {
        let raw = frame.0.as_slice();
        if raw.len() < 2 {
            return Err("WebSocket frame too short".to_string());
        }
        let fin = (raw[0] & 0x80) != 0;
        let opcode = raw[0] & 0x0f;
        let masked = (raw[1] & 0x80) != 0;
        let len7 = raw[1] & 0x7f;
        let mut pos = 2usize;
        let payload_len = match len7 {
            0..=125 => len7 as usize,
            126 => {
                if raw.len() < pos + 2 {
                    return Err("truncated WebSocket 16-bit length".to_string());
                }
                let n = u16::from_be_bytes([raw[pos], raw[pos + 1]]) as usize;
                pos += 2;
                n
            }
            _ => {
                if raw.len() < pos + 8 {
                    return Err("truncated WebSocket 64-bit length".to_string());
                }
                let n = u64::from_be_bytes([
                    raw[pos],
                    raw[pos + 1],
                    raw[pos + 2],
                    raw[pos + 3],
                    raw[pos + 4],
                    raw[pos + 5],
                    raw[pos + 6],
                    raw[pos + 7],
                ]);
                pos += 8;
                n as usize
            }
        };
        let mask_key = if masked {
            if raw.len() < pos + 4 {
                return Err("truncated WebSocket mask key".to_string());
            }
            let k = [raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]];
            pos += 4;
            Some(k)
        } else {
            None
        };
        if raw.len().checked_sub(pos).is_none_or(|rem| rem < payload_len) {
            return Err("truncated WebSocket payload".to_string());
        }
        let mut payload = raw[pos..pos + payload_len].to_vec();
        if let Some(k) = mask_key {
            for (idx, b) in payload.iter_mut().enumerate() {
                *b ^= k[idx & 3];
            }
        }
        let consumed = pos + payload_len;
        let payload_hex = VitroBytes::from_vec(payload.clone()).to_hex();
        let payload_text = String::from_utf8_lossy(&payload).into_owned();
        let mut out = BTreeMap::new();
        out.insert("fin".to_string(), if fin { "true" } else { "false" }.to_string());
        out.insert("opcode".to_string(), opcode.to_string());
        out.insert("payload_hex".to_string(), payload_hex);
        out.insert("payload_text".to_string(), payload_text);
        out.insert("consumed".to_string(), consumed.to_string());
        Ok(VitroMap::from_map(out))
    }"#;

pub const BUILTIN_CAP_COMPRESS_BODY: &str = r#"    fn __lz4_write_len(extra: usize, out: &mut Vec<u8>) {
        let mut rem = extra;
        while rem >= 255 {
            out.push(255);
            rem -= 255;
        }
        out.push(rem as u8);
    }

    pub fn lz4_compress(data: VitroBytes) -> VitroBytes {
        let src = data.0.as_slice();
        if src.is_empty() {
            return VitroBytes::new();
        }
        let mut out = Vec::with_capacity(src.len() + src.len() / 255 + 16);
        let mut table = [usize::MAX; 4096];
        let mut anchor = 0usize;
        let mut pos = 0usize;
        let limit = src.len().saturating_sub(12);
        let mf_limit = src.len().saturating_sub(5);

        while pos < limit {
            let seq = u32::from_le_bytes([src[pos], src[pos + 1], src[pos + 2], src[pos + 3]]);
            let hash = ((seq.wrapping_mul(2654435761)) >> 20) as usize & 0xfff;
            let cand = table[hash];
            table[hash] = pos;

            if cand != usize::MAX
                && pos > cand
                && pos - cand <= 65535
                && src[cand..cand + 4] == src[pos..pos + 4]
            {
                let mut mlen = 4usize;
                while pos + mlen < mf_limit && src[cand + mlen] == src[pos + mlen] {
                    mlen += 1;
                }
                let lit_len = pos - anchor;
                let tok_idx = out.len();
                out.push(0);
                let lit_nib = lit_len.min(15) as u8;
                if lit_len >= 15 {
                    __lz4_write_len(lit_len - 15, &mut out);
                }
                out.extend_from_slice(&src[anchor..pos]);

                let offset = (pos - cand) as u16;
                out.extend_from_slice(&offset.to_le_bytes());

                let enc_mlen = mlen - 4;
                let mat_nib = enc_mlen.min(15) as u8;
                out[tok_idx] = (lit_nib << 4) | mat_nib;
                if enc_mlen >= 15 {
                    __lz4_write_len(enc_mlen - 15, &mut out);
                }

                pos += mlen;
                anchor = pos;
            } else {
                pos += 1;
            }
        }

        let last_lit = src.len() - anchor;
        let tok_lit = last_lit.min(15) as u8;
        out.push(tok_lit << 4);
        if last_lit >= 15 {
            __lz4_write_len(last_lit - 15, &mut out);
        }
        out.extend_from_slice(&src[anchor..]);
        VitroBytes::from_vec(out)
    }

    pub fn lz4_decompress(data: VitroBytes, max_size: i64) -> Result<VitroBytes, String> {
        if max_size < 0 {
            return Err(format!("negative max_size: {}", max_size));
        }
        let max_out = max_size as usize;
        let src = data.0.as_slice();
        if src.is_empty() {
            return Ok(VitroBytes::new());
        }
        let mut out = Vec::with_capacity(src.len().min(max_out));
        let mut pos = 0usize;
        while pos < src.len() {
            let token = src[pos];
            pos += 1;
            let mut lit_len = (token >> 4) as usize;
            if lit_len == 15 {
                loop {
                    let b = *src
                        .get(pos)
                        .ok_or_else(|| "truncated LZ4 literal length".to_string())?;
                    pos += 1;
                    lit_len = lit_len
                        .checked_add(b as usize)
                        .ok_or_else(|| "LZ4 literal length overflow".to_string())?;
                    if b != 255 {
                        break;
                    }
                }
            }
            if pos.checked_add(lit_len).is_none_or(|end| end > src.len()) {
                return Err("truncated LZ4 literals".to_string());
            }
            if out.len().checked_add(lit_len).is_none_or(|n| n > max_out) {
                return Err(format!("LZ4 output exceeds max_size {}", max_size));
            }
            out.extend_from_slice(&src[pos..pos + lit_len]);
            pos += lit_len;

            if pos == src.len() {
                break;
            }
            if pos + 2 > src.len() {
                return Err("truncated LZ4 match offset".to_string());
            }
            let offset = u16::from_le_bytes([src[pos], src[pos + 1]]) as usize;
            pos += 2;
            if offset == 0 || offset > out.len() {
                return Err(format!("invalid LZ4 match offset {}", offset));
            }
            let mut match_len = ((token & 0x0f) as usize) + 4;
            if (token & 0x0f) == 15 {
                loop {
                    let b = *src
                        .get(pos)
                        .ok_or_else(|| "truncated LZ4 match length".to_string())?;
                    pos += 1;
                    match_len = match_len
                        .checked_add(b as usize)
                        .ok_or_else(|| "LZ4 match length overflow".to_string())?;
                    if b != 255 {
                        break;
                    }
                }
            }
            if out.len().checked_add(match_len).is_none_or(|n| n > max_out) {
                return Err(format!("LZ4 output exceeds max_size {}", max_size));
            }
            for _ in 0..match_len {
                let b = out[out.len() - offset];
                out.push(b);
            }
        }
        Ok(VitroBytes::from_vec(out))
    }

    pub fn crc32(data: VitroBytes) -> i64 {
        let mut crc = 0xffff_ffffu32;
        for &b in data.0.iter() {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320u32 & mask);
            }
        }
        (!crc) as i64
    }"#;

pub const BUILTIN_CAP_REGEX_BODY: &str = r#"    #[derive(Clone)]
    enum __ReClassItem {
        Range(char, char),
        Digit,
        NonDigit,
        Word,
        NonWord,
        Space,
        NonSpace,
    }

    #[derive(Clone)]
    enum __ReMatcher {
        Literal(char),
        AnyNonNewline,
        Digit,
        NonDigit,
        Word,
        NonWord,
        Space,
        NonSpace,
        Class {
            negated: bool,
            items: Vec<__ReClassItem>,
        },
    }

    impl __ReMatcher {
        fn matches(&self, ch: char) -> bool {
            match self {
                Self::Literal(c) => ch == *c,
                Self::AnyNonNewline => ch != '\n',
                Self::Digit => ch.is_ascii_digit(),
                Self::NonDigit => !ch.is_ascii_digit(),
                Self::Word => ch.is_ascii_alphanumeric() || ch == '_',
                Self::NonWord => !(ch.is_ascii_alphanumeric() || ch == '_'),
                Self::Space => matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'),
                Self::NonSpace => !matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'),
                Self::Class { negated, items } => {
                    let hit = items.iter().any(|it| match it {
                        __ReClassItem::Range(a, b) => ch >= *a && ch <= *b,
                        __ReClassItem::Digit => ch.is_ascii_digit(),
                        __ReClassItem::NonDigit => !ch.is_ascii_digit(),
                        __ReClassItem::Word => ch.is_ascii_alphanumeric() || ch == '_',
                        __ReClassItem::NonWord => !(ch.is_ascii_alphanumeric() || ch == '_'),
                        __ReClassItem::Space => {
                            matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c')
                        }
                        __ReClassItem::NonSpace => {
                            !matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c')
                        }
                    });
                    if *negated { !hit } else { hit }
                }
            }
        }
    }

    enum __ReAst {
        Empty,
        Atom(__ReMatcher),
        AnchorStart,
        AnchorEnd,
        Concat(Vec<__ReAst>),
        Alt(Vec<__ReAst>),
        Repeat {
            node: Box<__ReAst>,
            min: usize,
            max: Option<usize>,
        },
    }

    struct __ReParser {
        chars: Vec<char>,
        pos: usize,
    }

    impl __ReParser {
        fn peek(&self) -> Option<char> {
            self.chars.get(self.pos).copied()
        }

        fn next(&mut self) -> Option<char> {
            let c = self.peek()?;
            self.pos += 1;
            Some(c)
        }

        fn parse(pattern: &str) -> Result<__ReAst, String> {
            let mut p = Self {
                chars: pattern.chars().collect(),
                pos: 0,
            };
            let ast = p.parse_alt()?;
            if p.pos < p.chars.len() {
                return Err(format!(
                    "unexpected regex character `{}` at {}",
                    p.chars[p.pos], p.pos
                ));
            }
            Ok(ast)
        }

        fn parse_alt(&mut self) -> Result<__ReAst, String> {
            let mut branches = vec![self.parse_concat()?];
            while self.peek() == Some('|') {
                self.pos += 1;
                branches.push(self.parse_concat()?);
            }
            if branches.len() == 1 {
                Ok(branches.pop().unwrap())
            } else {
                Ok(__ReAst::Alt(branches))
            }
        }

        fn parse_concat(&mut self) -> Result<__ReAst, String> {
            let mut seq = Vec::new();
            while let Some(c) = self.peek() {
                if c == '|' || c == ')' {
                    break;
                }
                let atom = self.parse_atom()?;
                let repeated = self.parse_quantifier(atom)?;
                seq.push(repeated);
            }
            if seq.is_empty() {
                Ok(__ReAst::Empty)
            } else if seq.len() == 1 {
                Ok(seq.pop().unwrap())
            } else {
                Ok(__ReAst::Concat(seq))
            }
        }

        fn parse_atom(&mut self) -> Result<__ReAst, String> {
            let Some(c) = self.next() else {
                return Err("unexpected end of regex".to_string());
            };
            match c {
                '*' | '+' | '?' => Err(format!("nothing to repeat before `{c}`")),
                '^' => Ok(__ReAst::AnchorStart),
                '$' => Ok(__ReAst::AnchorEnd),
                '.' => Ok(__ReAst::Atom(__ReMatcher::AnyNonNewline)),
                '(' => {
                    if self.chars.get(self.pos..self.pos + 2) == Some(&['?', ':']) {
                        self.pos += 2;
                    }
                    let inner = self.parse_alt()?;
                    if self.next() != Some(')') {
                        return Err("unclosed regex group `(`".to_string());
                    }
                    Ok(inner)
                }
                '[' => self.parse_class(),
                '\\' => self.parse_escape(),
                other => Ok(__ReAst::Atom(__ReMatcher::Literal(other))),
            }
        }

        fn parse_escape_char(esc: char) -> __ReMatcher {
            match esc {
                'd' => __ReMatcher::Digit,
                'D' => __ReMatcher::NonDigit,
                'w' => __ReMatcher::Word,
                'W' => __ReMatcher::NonWord,
                's' => __ReMatcher::Space,
                'S' => __ReMatcher::NonSpace,
                'n' => __ReMatcher::Literal('\n'),
                'r' => __ReMatcher::Literal('\r'),
                't' => __ReMatcher::Literal('\t'),
                other => __ReMatcher::Literal(other),
            }
        }

        fn parse_escape(&mut self) -> Result<__ReAst, String> {
            let esc = self
                .next()
                .ok_or_else(|| "trailing `\\` in regex".to_string())?;
            Ok(__ReAst::Atom(Self::parse_escape_char(esc)))
        }

        fn parse_class(&mut self) -> Result<__ReAst, String> {
            let negated = if self.peek() == Some('^') {
                self.pos += 1;
                true
            } else {
                false
            };
            let mut items = Vec::new();
            let mut first = true;
            loop {
                let Some(c) = self.next() else {
                    return Err("unclosed character class `[`".to_string());
                };
                if c == ']' && !first {
                    break;
                }
                first = false;
                if c == '\\' {
                    let esc = self
                        .next()
                        .ok_or_else(|| "trailing `\\` in character class".to_string())?;
                    match esc {
                        'd' => items.push(__ReClassItem::Digit),
                        'D' => items.push(__ReClassItem::NonDigit),
                        'w' => items.push(__ReClassItem::Word),
                        'W' => items.push(__ReClassItem::NonWord),
                        's' => items.push(__ReClassItem::Space),
                        'S' => items.push(__ReClassItem::NonSpace),
                        'n' => items.push(__ReClassItem::Range('\n', '\n')),
                        'r' => items.push(__ReClassItem::Range('\r', '\r')),
                        't' => items.push(__ReClassItem::Range('\t', '\t')),
                        other => items.push(__ReClassItem::Range(other, other)),
                    }
                    continue;
                }
                if self.peek() == Some('-')
                    && let Some(&next_ch) = self.chars.get(self.pos + 1)
                    && next_ch != ']'
                {
                    self.pos += 2;
                    let end_ch = if next_ch == '\\' {
                        let esc = self
                            .next()
                            .ok_or_else(|| "trailing `\\` in character range".to_string())?;
                        match esc {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            other => other,
                        }
                    } else {
                        next_ch
                    };
                    if c > end_ch {
                        return Err(format!("invalid character range `{}-{}`", c, end_ch));
                    }
                    items.push(__ReClassItem::Range(c, end_ch));
                } else {
                    items.push(__ReClassItem::Range(c, c));
                }
            }
            Ok(__ReAst::Atom(__ReMatcher::Class { negated, items }))
        }

        fn parse_quantifier(&mut self, mut node: __ReAst) -> Result<__ReAst, String> {
            loop {
                match self.peek() {
                    Some('*') => {
                        self.pos += 1;
                        node = __ReAst::Repeat {
                            node: Box::new(node),
                            min: 0,
                            max: None,
                        };
                    }
                    Some('+') => {
                        self.pos += 1;
                        node = __ReAst::Repeat {
                            node: Box::new(node),
                            min: 1,
                            max: None,
                        };
                    }
                    Some('?') => {
                        self.pos += 1;
                        node = __ReAst::Repeat {
                            node: Box::new(node),
                            min: 0,
                            max: Some(1),
                        };
                    }
                    _ => break,
                }
                if matches!(self.peek(), Some('*') | Some('+') | Some('?')) {
                    return Err("multiple consecutive regex quantifiers".to_string());
                }
            }
            Ok(node)
        }
    }

    enum __NfaState {
        Match(__ReMatcher, usize),
        Split(usize, usize),
        Jump(usize),
        AnchorStart(usize),
        AnchorEnd(usize),
        Accept,
    }

    struct __Nfa {
        states: Vec<__NfaState>,
        start: usize,
    }

    impl __Nfa {
        fn push(&mut self, st: __NfaState) -> usize {
            let id = self.states.len();
            self.states.push(st);
            id
        }

        fn compile(ast: &__ReAst) -> Result<Self, String> {
            let mut nfa = Self {
                states: Vec::new(),
                start: 0,
            };
            let accept = nfa.push(__NfaState::Accept);
            let start = nfa.emit(ast, accept)?;
            nfa.start = start;
            if nfa.states.len() > 20000 {
                return Err("compiled regex NFA exceeds maximum size".to_string());
            }
            Ok(nfa)
        }

        fn emit(&mut self, ast: &__ReAst, next: usize) -> Result<usize, String> {
            match ast {
                __ReAst::Empty => Ok(next),
                __ReAst::Atom(m) => Ok(self.push(__NfaState::Match(m.clone(), next))),
                __ReAst::AnchorStart => Ok(self.push(__NfaState::AnchorStart(next))),
                __ReAst::AnchorEnd => Ok(self.push(__NfaState::AnchorEnd(next))),
                __ReAst::Concat(items) => {
                    let mut cur = next;
                    for item in items.iter().rev() {
                        cur = self.emit(item, cur)?;
                    }
                    Ok(cur)
                }
                __ReAst::Alt(branches) => {
                    let mut cur = self.emit(branches.last().unwrap(), next)?;
                    for br in branches[..branches.len() - 1].iter().rev() {
                        let left = self.emit(br, next)?;
                        cur = self.push(__NfaState::Split(left, cur));
                    }
                    Ok(cur)
                }
                __ReAst::Repeat { node, min, max } => {
                    let tail = match max {
                        None => {
                            let placeholder = self.push(__NfaState::Jump(next));
                            let body = self.emit(node, placeholder)?;
                            self.states[placeholder] = __NfaState::Split(body, next);
                            placeholder
                        }
                        Some(m_max) => {
                            let opt_count = m_max.saturating_sub(*min);
                            let mut cur = next;
                            for _ in 0..opt_count {
                                let body = self.emit(node, cur)?;
                                cur = self.push(__NfaState::Split(body, cur));
                            }
                            cur
                        }
                    };
                    let mut cur = tail;
                    for _ in 0..*min {
                        cur = self.emit(node, cur)?;
                    }
                    Ok(cur)
                }
            }
        }

        fn add_state(
            &self,
            sid: usize,
            pos: usize,
            len: usize,
            list: &mut Vec<usize>,
            seen: &mut [usize],
            epoch: usize,
        ) {
            if seen[sid] == epoch {
                return;
            }
            seen[sid] = epoch;
            match &self.states[sid] {
                __NfaState::Split(a, b) => {
                    self.add_state(*a, pos, len, list, seen, epoch);
                    self.add_state(*b, pos, len, list, seen, epoch);
                }
                __NfaState::Jump(t) => {
                    self.add_state(*t, pos, len, list, seen, epoch);
                }
                __NfaState::AnchorStart(t) => {
                    if pos == 0 {
                        self.add_state(*t, pos, len, list, seen, epoch);
                    }
                }
                __NfaState::AnchorEnd(t) => {
                    if pos == len {
                        self.add_state(*t, pos, len, list, seen, epoch);
                    }
                }
                __NfaState::Match(_, _) | __NfaState::Accept => {
                    list.push(sid);
                }
            }
        }

        fn longest_match_from(&self, chars: &[char], start: usize) -> Option<usize> {
            let n_states = self.states.len();
            let mut seen = vec![0usize; n_states];
            let mut epoch = 1usize;
            let mut cur = Vec::new();
            let mut next = Vec::new();
            self.add_state(self.start, start, chars.len(), &mut cur, &mut seen, epoch);
            let mut best_end: Option<usize> = None;
            if cur
                .iter()
                .any(|&s| matches!(self.states[s], __NfaState::Accept))
            {
                best_end = Some(start);
            }
            for idx in start..chars.len() {
                if cur.is_empty() {
                    break;
                }
                let ch = chars[idx];
                epoch += 1;
                next.clear();
                for &sid in &cur {
                    if let __NfaState::Match(ref m, target) = self.states[sid]
                        && m.matches(ch)
                    {
                        self.add_state(target, idx + 1, chars.len(), &mut next, &mut seen, epoch);
                    }
                }
                std::mem::swap(&mut cur, &mut next);
                if cur
                    .iter()
                    .any(|&s| matches!(self.states[s], __NfaState::Accept))
                {
                    best_end = Some(idx + 1);
                }
            }
            best_end
        }

        fn is_match_any(&self, chars: &[char]) -> bool {
            let n_states = self.states.len();
            let mut seen = vec![0usize; n_states];
            let mut epoch = 1usize;
            let mut cur = Vec::new();
            let mut next = Vec::new();
            self.add_state(self.start, 0, chars.len(), &mut cur, &mut seen, epoch);
            if cur
                .iter()
                .any(|&s| matches!(self.states[s], __NfaState::Accept))
            {
                return true;
            }
            for idx in 0..chars.len() {
                let ch = chars[idx];
                epoch += 1;
                next.clear();
                for &sid in &cur {
                    if let __NfaState::Match(ref m, target) = self.states[sid]
                        && m.matches(ch)
                    {
                        self.add_state(target, idx + 1, chars.len(), &mut next, &mut seen, epoch);
                    }
                }
                self.add_state(self.start, idx + 1, chars.len(), &mut next, &mut seen, epoch);
                std::mem::swap(&mut cur, &mut next);
                if cur
                    .iter()
                    .any(|&s| matches!(self.states[s], __NfaState::Accept))
                {
                    return true;
                }
            }
            false
        }
    }

    pub fn is_match(pattern: String, text: String) -> Result<bool, String> {
        let ast = __ReParser::parse(&pattern)?;
        let nfa = __Nfa::compile(&ast)?;
        let chars: Vec<char> = text.chars().collect();
        Ok(nfa.is_match_any(&chars))
    }

    pub fn find(pattern: String, text: String) -> Result<Option<String>, String> {
        let ast = __ReParser::parse(&pattern)?;
        let nfa = __Nfa::compile(&ast)?;
        let chars: Vec<char> = text.chars().collect();
        if !nfa.is_match_any(&chars) {
            return Ok(None);
        }
        for start in 0..=chars.len() {
            if let Some(end) = nfa.longest_match_from(&chars, start) {
                let s: String = chars[start..end].iter().collect();
                return Ok(Some(s));
            }
        }
        Ok(None)
    }

    pub fn find_all(pattern: String, text: String) -> Result<VitroList<String>, String> {
        let ast = __ReParser::parse(&pattern)?;
        let nfa = __Nfa::compile(&ast)?;
        let chars: Vec<char> = text.chars().collect();
        if !nfa.is_match_any(&chars) {
            return Ok(VitroList::new());
        }
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos <= chars.len() {
            if let Some(end) = nfa.longest_match_from(&chars, pos) {
                out.push(chars[pos..end].iter().collect());
                pos = if end > pos { end } else { pos + 1 };
            } else {
                pos += 1;
            }
        }
        Ok(VitroList::from_vec(out))
    }

    pub fn replace_all(pattern: String, text: String, replacement: String) -> Result<String, String> {
        let ast = __ReParser::parse(&pattern)?;
        let nfa = __Nfa::compile(&ast)?;
        let chars: Vec<char> = text.chars().collect();
        if !nfa.is_match_any(&chars) {
            return Ok(text);
        }
        let mut out = String::with_capacity(text.len());
        let mut pos = 0usize;
        while pos <= chars.len() {
            if let Some(end) = nfa.longest_match_from(&chars, pos) {
                out.push_str(&replacement);
                if end > pos {
                    pos = end;
                } else {
                    if let Some(&ch) = chars.get(pos) {
                        out.push(ch);
                    }
                    pos += 1;
                }
            } else {
                if let Some(&ch) = chars.get(pos) {
                    out.push(ch);
                }
                pos += 1;
            }
        }
        Ok(out)
    }"#;

pub const BUILTIN_CAP_TIME_BODY: &str = r#"    fn __civil_from_days(z: i64) -> (i64, u32, u32) {
        let z = z + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = (yoe as i64) + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + if m <= 2 { 1 } else { 0 };
        (year, m as u32, d as u32)
    }

    fn __days_from_civil(y: i64, m: i64, d: i64) -> i64 {
        let y = y - if m <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u64;
        let m_adj = (if m > 2 { m - 3 } else { m + 9 }) as u64;
        let doy = (153 * m_adj + 2) / 5 + (d as u64) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + (doe as i64) - 719_468
    }

    fn __is_leap_year(y: i64) -> bool {
        (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
    }

    fn __days_in_month(y: i64, m: u32) -> u32 {
        match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => if __is_leap_year(y) { 29 } else { 28 },
            _ => 0,
        }
    }

    pub fn format_rfc3339(epoch_ms: i64) -> String {
        let secs_total = epoch_ms.div_euclid(1000);
        let millis = epoch_ms.rem_euclid(1000);
        let days = secs_total.div_euclid(86_400);
        let day_secs = secs_total.rem_euclid(86_400);
        let hour = day_secs / 3600;
        let min = (day_secs % 3600) / 60;
        let sec = day_secs % 60;
        let (year, month, day) = __civil_from_days(days);
        if millis == 0 {
            format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
        } else {
            format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{millis:03}Z")
        }
    }

    pub fn parse_rfc3339(s: String) -> Result<i64, String> {
        let raw = s.trim();
        let bytes = raw.as_bytes();
        if bytes.len() < 20 {
            return Err(format!("invalid RFC 3339 timestamp `{}`", s));
        }
        let year: i64 = raw.get(0..4).and_then(|x| x.parse().ok()).ok_or_else(|| format!("invalid year in `{s}`"))?;
        if bytes.get(4) != Some(&b'-') {
            return Err(format!("invalid RFC 3339 separator in `{s}`"));
        }
        let month: u32 = raw.get(5..7).and_then(|x| x.parse().ok()).ok_or_else(|| format!("invalid month in `{s}`"))?;
        if bytes.get(7) != Some(&b'-') {
            return Err(format!("invalid RFC 3339 separator in `{s}`"));
        }
        let day: u32 = raw.get(8..10).and_then(|x| x.parse().ok()).ok_or_else(|| format!("invalid day in `{s}`"))?;
        if !matches!(bytes.get(10), Some(b'T') | Some(b't')) {
            return Err(format!("missing 'T' in `{s}`"));
        }
        let hour: i64 = raw.get(11..13).and_then(|x| x.parse().ok()).ok_or_else(|| format!("invalid hour in `{s}`"))?;
        if bytes.get(13) != Some(&b':') {
            return Err(format!("invalid RFC 3339 separator in `{s}`"));
        }
        let min: i64 = raw.get(14..16).and_then(|x| x.parse().ok()).ok_or_else(|| format!("invalid minute in `{s}`"))?;
        if bytes.get(16) != Some(&b':') {
            return Err(format!("invalid RFC 3339 separator in `{s}`"));
        }
        let sec: i64 = raw.get(17..19).and_then(|x| x.parse().ok()).ok_or_else(|| format!("invalid second in `{s}`"))?;

        if !(1..=12).contains(&month) || day == 0 || day > __days_in_month(year, month) {
            return Err(format!("invalid calendar date in `{s}`"));
        }
        if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=59).contains(&sec) {
            return Err(format!("invalid time-of-day in `{s}`"));
        }

        let mut pos = 19usize;
        let mut millis = 0i64;
        if bytes.get(pos) == Some(&b'.') {
            pos += 1;
            let frac_start = pos;
            while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                pos += 1;
            }
            if pos == frac_start {
                return Err(format!("empty fractional seconds in `{s}`"));
            }
            let frac = &raw[frac_start..pos];
            let mut digits = [0i64; 3];
            for (i, b) in frac.bytes().take(3).enumerate() {
                digits[i] = (b - b'0') as i64;
            }
            millis = digits[0] * 100 + digits[1] * 10 + digits[2];
        }

        let tz_str = raw.get(pos..).ok_or_else(|| format!("missing timezone in `{s}`"))?;
        let offset_secs: i64 = if tz_str == "Z" || tz_str == "z" {
            0
        } else if (tz_str.starts_with('+') || tz_str.starts_with('-')) && tz_str.len() == 6 && &tz_str[3..4] == ":" {
            let sign = if tz_str.starts_with('-') { -1i64 } else { 1i64 };
            let oh: i64 = tz_str[1..3].parse().map_err(|_| format!("invalid tz hour in `{s}`"))?;
            let om: i64 = tz_str[4..6].parse().map_err(|_| format!("invalid tz minute in `{s}`"))?;
            if !(0..=23).contains(&oh) || !(0..=59).contains(&om) {
                return Err(format!("invalid tz offset in `{s}`"));
            }
            sign * (oh * 3600 + om * 60)
        } else {
            return Err(format!("invalid timezone `{tz_str}` in `{s}`"));
        };

        let days = __days_from_civil(year, month as i64, day as i64);
        let utc_secs = days * 86_400 + hour * 3600 + min * 60 + sec - offset_secs;
        Ok(utc_secs * 1000 + millis)
    }

    pub fn add_ms(epoch_ms: i64, delta_ms: i64) -> i64 {
        epoch_ms.saturating_add(delta_ms)
    }

    pub fn diff_ms(a_ms: i64, b_ms: i64) -> i64 {
        a_ms.saturating_sub(b_ms)
    }"#;

pub const BUILTIN_CAP_OTEL_BODY: &str = r#"    struct __OtelSpan {
        id: i64,
        name: String,
        attrs: BTreeMap<String, String>,
        start_ms: i64,
        end_ms: Option<i64>,
        status: String,
    }

    struct __OtelState {
        next_span_id: i64,
        spans: Vec<__OtelSpan>,
        counters: BTreeMap<(String, BTreeMap<String, String>), i64>,
        gauges: BTreeMap<(String, BTreeMap<String, String>), f64>,
    }

    fn __otel_state() -> &'static Mutex<__OtelState> {
        static STATE: OnceLock<Mutex<__OtelState>> = OnceLock::new();
        STATE.get_or_init(|| {
            Mutex::new(__OtelState {
                next_span_id: 1,
                spans: Vec::new(),
                counters: BTreeMap::new(),
                gauges: BTreeMap::new(),
            })
        })
    }

    fn __now_epoch_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    pub fn span_start(name: String, attrs: VitroMap<String, String>) -> i64 {
        let mut guard = __otel_state().lock().unwrap_or_else(|p| p.into_inner());
        let id = guard.next_span_id;
        guard.next_span_id += 1;
        guard.spans.push(__OtelSpan {
            id,
            name,
            attrs: attrs.0.as_ref().clone(),
            start_ms: __now_epoch_ms(),
            end_ms: None,
            status: "IN_PROGRESS".to_string(),
        });
        id
    }

    pub fn span_end(span_id: i64, status: String) {
        let mut guard = __otel_state().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(sp) = guard.spans.iter_mut().find(|s| s.id == span_id) {
            sp.end_ms = Some(__now_epoch_ms());
            sp.status = status;
        }
    }

    pub fn metric_inc(name: String, delta: i64, labels: VitroMap<String, String>) {
        let mut guard = __otel_state().lock().unwrap_or_else(|p| p.into_inner());
        let key = (name, labels.0.as_ref().clone());
        let entry = guard.counters.entry(key).or_insert(0);
        *entry += delta;
    }

    pub fn metric_gauge(name: String, value: f64, labels: VitroMap<String, String>) {
        let mut guard = __otel_state().lock().unwrap_or_else(|p| p.into_inner());
        let key = (name, labels.0.as_ref().clone());
        guard.gauges.insert(key, value);
    }

    pub fn export_json() -> String {
        let guard = __otel_state().lock().unwrap_or_else(|p| p.into_inner());
        let spans_val = super::__VtJsonVal::Array(
            guard
                .spans
                .iter()
                .map(|sp| {
                    let mut m = BTreeMap::new();
                    m.insert("id".to_string(), super::__VtJsonVal::Int(sp.id));
                    m.insert("name".to_string(), super::__VtJsonVal::String(sp.name.clone()));
                    let attrs_map = sp
                        .attrs
                        .iter()
                        .map(|(k, v)| (k.clone(), super::__VtJsonVal::String(v.clone())))
                        .collect();
                    m.insert("attrs".to_string(), super::__VtJsonVal::Object(attrs_map));
                    m.insert("start_ms".to_string(), super::__VtJsonVal::Int(sp.start_ms));
                    m.insert(
                        "end_ms".to_string(),
                        match sp.end_ms {
                            Some(e) => super::__VtJsonVal::Int(e),
                            None => super::__VtJsonVal::Null,
                        },
                    );
                    m.insert("status".to_string(), super::__VtJsonVal::String(sp.status.clone()));
                    super::__VtJsonVal::Object(m)
                })
                .collect(),
        );
        let counters_val = super::__VtJsonVal::Array(
            guard
                .counters
                .iter()
                .map(|((name, labels), val)| {
                    let mut m = BTreeMap::new();
                    m.insert("name".to_string(), super::__VtJsonVal::String(name.clone()));
                    let lmap = labels
                        .iter()
                        .map(|(k, v)| (k.clone(), super::__VtJsonVal::String(v.clone())))
                        .collect();
                    m.insert("labels".to_string(), super::__VtJsonVal::Object(lmap));
                    m.insert("value".to_string(), super::__VtJsonVal::Int(*val));
                    super::__VtJsonVal::Object(m)
                })
                .collect(),
        );
        let gauges_val = super::__VtJsonVal::Array(
            guard
                .gauges
                .iter()
                .map(|((name, labels), val)| {
                    let mut m = BTreeMap::new();
                    m.insert("name".to_string(), super::__VtJsonVal::String(name.clone()));
                    let lmap = labels
                        .iter()
                        .map(|(k, v)| (k.clone(), super::__VtJsonVal::String(v.clone())))
                        .collect();
                    m.insert("labels".to_string(), super::__VtJsonVal::Object(lmap));
                    m.insert("value".to_string(), super::__VtJsonVal::Float(*val));
                    super::__VtJsonVal::Object(m)
                })
                .collect(),
        );
        let mut root = BTreeMap::new();
        root.insert("spans".to_string(), spans_val);
        root.insert("counters".to_string(), counters_val);
        root.insert("gauges".to_string(), gauges_val);
        super::__VtJsonVal::Object(root).to_compact_string()
    }"#;
