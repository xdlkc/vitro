use std::cmp::Ordering;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Condvar, Mutex, RwLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use vitro_syntax::Expr;

use crate::error::RuntimeError;

static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_CHANNEL_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_FUTURE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_CANCEL_TOKEN_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_ATOMIC_INT_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_RWCELL_ID: AtomicU64 = AtomicU64::new(1);

pub type FutureWaiter = Box<dyn FnOnce(&Result<Value, RuntimeError>) + Send>;

pub struct FutureState {
    pub result: Option<Result<Value, RuntimeError>>,
    pub listeners: Vec<FutureWaiter>,
}

#[derive(Clone)]
pub struct FutureHandle {
    pub id: u64,
    pub inner: Arc<(Mutex<FutureState>, Condvar)>,
}

impl FutureHandle {
    pub fn new_pending() -> Self {
        Self {
            id: NEXT_FUTURE_ID.fetch_add(1, AtomicOrdering::Relaxed),
            inner: Arc::new((
                Mutex::new(FutureState {
                    result: None,
                    listeners: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn ready(val: Value) -> Self {
        Self {
            id: NEXT_FUTURE_ID.fetch_add(1, AtomicOrdering::Relaxed),
            inner: Arc::new((
                Mutex::new(FutureState {
                    result: Some(Ok(val)),
                    listeners: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn resolve(&self, res: Result<Value, RuntimeError>) {
        let (lock, cvar) = &*self.inner;
        let listeners = {
            let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
            if state.result.is_some() {
                return;
            }
            state.result = Some(res.clone());
            std::mem::take(&mut state.listeners)
        };
        cvar.notify_all();
        for cb in listeners {
            cb(&res);
        }
    }

    pub fn is_ready(&self) -> bool {
        let (lock, _) = &*self.inner;
        let state = lock.lock().unwrap_or_else(|p| p.into_inner());
        state.result.is_some()
    }

    pub fn await_val(&self) -> Result<Value, RuntimeError> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(res) = &state.result {
                return res.clone();
            }
            state = cvar.wait(state).unwrap_or_else(|p| p.into_inner());
        }
    }

    pub fn on_ready<F>(&self, cb: F)
    where
        F: FnOnce(&Result<Value, RuntimeError>) + Send + 'static,
    {
        let (lock, _) = &*self.inner;
        let ready_res = {
            let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(res) = &state.result {
                Some(res.clone())
            } else {
                state.listeners.push(Box::new(cb));
                return;
            }
        };
        if let Some(res) = ready_res {
            cb(&res);
        }
    }
}

impl PartialEq for FutureHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for FutureHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FutureHandle")
            .field("id", &self.id)
            .finish()
    }
}

pub type TaskJoinState = Arc<Mutex<Option<JoinHandle<Result<Value, String>>>>>;

#[derive(Clone)]
pub struct TaskHandle {
    pub id: u64,
    pub state: TaskJoinState,
}

impl TaskHandle {
    pub fn new(handle: JoinHandle<Result<Value, String>>) -> Self {
        Self {
            id: NEXT_TASK_ID.fetch_add(1, AtomicOrdering::Relaxed),
            state: Arc::new(Mutex::new(Some(handle))),
        }
    }

    pub fn join(&self) -> Result<Value, String> {
        let handle = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        match handle {
            Some(jh) => match jh.join() {
                Ok(res) => res,
                Err(_) => Err("task panicked".to_string()),
            },
            None => Err("task already joined".to_string()),
        }
    }
}

impl PartialEq for TaskHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for TaskHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskHandle").field("id", &self.id).finish()
    }
}

#[derive(Debug, Clone)]
pub struct ChannelState {
    pub queue: VecDeque<Value>,
    pub closed: bool,
}

#[derive(Clone)]
pub struct ChannelHandle {
    pub id: u64,
    pub inner: Arc<(Mutex<ChannelState>, Condvar)>,
}

impl ChannelHandle {
    pub fn new() -> Self {
        Self {
            id: NEXT_CHANNEL_ID.fetch_add(1, AtomicOrdering::Relaxed),
            inner: Arc::new((
                Mutex::new(ChannelState {
                    queue: VecDeque::new(),
                    closed: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn send(&self, val: Value) -> Result<(), String> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.closed {
            return Err("channel closed".to_string());
        }
        state.queue.push_back(val);
        cvar.notify_one();
        Ok(())
    }

    pub fn recv(&self) -> Option<Value> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some(val) = state.queue.pop_front() {
                return Some(val);
            }
            if state.closed {
                return None;
            }
            state = cvar
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    pub fn try_recv(&self) -> Option<Value> {
        let (lock, _) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.queue.pop_front()
    }

    pub fn recv_timeout(&self, timeout_ms: i64) -> Option<Value> {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(val) = state.queue.pop_front() {
            return Some(val);
        }
        if state.closed || timeout_ms <= 0 {
            return None;
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        loop {
            let now = Instant::now();
            if now >= deadline {
                return state.queue.pop_front();
            }
            let rem = deadline.saturating_duration_since(now);
            let (guard, timeout_res) = cvar
                .wait_timeout(state, rem)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
            if let Some(val) = state.queue.pop_front() {
                return Some(val);
            }
            if state.closed || timeout_res.timed_out() {
                return None;
            }
        }
    }

    pub fn close(&self) {
        let (lock, cvar) = &*self.inner;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.closed = true;
        cvar.notify_all();
    }
}

impl Default for ChannelHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for ChannelHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for ChannelHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChannelHandle")
            .field("id", &self.id)
            .finish()
    }
}

struct CancelTokenNode {
    cancelled: AtomicBool,
    children: Mutex<Vec<Weak<CancelTokenNode>>>,
}

#[derive(Clone)]
pub struct CancelTokenHandle {
    pub id: u64,
    inner: Arc<CancelTokenNode>,
}

impl CancelTokenHandle {
    pub fn new() -> Self {
        Self {
            id: NEXT_CANCEL_TOKEN_ID.fetch_add(1, AtomicOrdering::Relaxed),
            inner: Arc::new(CancelTokenNode {
                cancelled: AtomicBool::new(false),
                children: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(AtomicOrdering::Acquire)
    }

    pub fn cancel(&self) {
        let mut stack = vec![Arc::clone(&self.inner)];
        while let Some(node) = stack.pop() {
            let live_children = {
                let mut guard = node
                    .children
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                node.cancelled.store(true, AtomicOrdering::Release);
                let mut live = Vec::with_capacity(guard.len());
                guard.retain(|w| {
                    if let Some(child) = w.upgrade() {
                        live.push(child);
                        true
                    } else {
                        false
                    }
                });
                live
            };
            stack.extend(live_children);
        }
    }

    pub fn child(&self) -> Self {
        let child_node = Arc::new(CancelTokenNode {
            cancelled: AtomicBool::new(false),
            children: Mutex::new(Vec::new()),
        });
        {
            let mut guard = self
                .inner
                .children
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if self.inner.cancelled.load(AtomicOrdering::Acquire) {
                child_node.cancelled.store(true, AtomicOrdering::Release);
            } else {
                guard.retain(|w| w.strong_count() > 0);
                guard.push(Arc::downgrade(&child_node));
            }
        }
        Self {
            id: NEXT_CANCEL_TOKEN_ID.fetch_add(1, AtomicOrdering::Relaxed),
            inner: child_node,
        }
    }
}

impl Default for CancelTokenHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for CancelTokenHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for CancelTokenHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancelTokenHandle")
            .field("id", &self.id)
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

#[derive(Clone)]
pub struct AtomicIntHandle {
    pub id: u64,
    pub inner: Arc<AtomicI64>,
}

impl AtomicIntHandle {
    pub fn new(val: i64) -> Self {
        Self {
            id: NEXT_ATOMIC_INT_ID.fetch_add(1, AtomicOrdering::Relaxed),
            inner: Arc::new(AtomicI64::new(val)),
        }
    }

    pub fn load(&self) -> i64 {
        self.inner.load(AtomicOrdering::SeqCst)
    }

    pub fn store(&self, val: i64) {
        self.inner.store(val, AtomicOrdering::SeqCst);
    }

    pub fn fetch_add(&self, delta: i64) -> i64 {
        self.inner.fetch_add(delta, AtomicOrdering::SeqCst)
    }

    pub fn compare_exchange(&self, expected: i64, new_val: i64) -> bool {
        self.inner
            .compare_exchange(
                expected,
                new_val,
                AtomicOrdering::SeqCst,
                AtomicOrdering::SeqCst,
            )
            .is_ok()
    }
}

impl PartialEq for AtomicIntHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for AtomicIntHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AtomicIntHandle")
            .field("id", &self.id)
            .field("value", &self.load())
            .finish()
    }
}

#[derive(Clone)]
pub struct RwCellHandle {
    pub id: u64,
    pub inner: Arc<RwLock<Value>>,
}

impl RwCellHandle {
    pub fn new(val: Value) -> Self {
        Self {
            id: NEXT_RWCELL_ID.fetch_add(1, AtomicOrdering::Relaxed),
            inner: Arc::new(RwLock::new(val)),
        }
    }

    pub fn read(&self) -> Value {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn write(&self, val: Value) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = val;
    }
}

impl PartialEq for RwCellHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for RwCellHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RwCellHandle")
            .field("id", &self.id)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EnumVariantKind {
    Unit,
    Tuple(Vec<Value>),
    Struct(BTreeMap<String, Value>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClosureValue {
    pub params: Vec<String>,
    pub body: Expr,
    pub env: Vec<BTreeMap<String, Binding>>,
    pub module_idx: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub value: Value,
    pub mutable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ValueKey {
    Unit,
    Bool(bool),
    Int(i64),
    FloatBits(u64),
    String(String),
    Bytes(Vec<u8>),
    List(Vec<ValueKey>),
    Tuple(Vec<ValueKey>),
}

impl ValueKey {
    pub fn from_value(val: &Value) -> Option<Self> {
        match val {
            Value::Unit => Some(ValueKey::Unit),
            Value::Bool(b) => Some(ValueKey::Bool(*b)),
            Value::Int(i) => Some(ValueKey::Int(*i)),
            Value::Float(f) => Some(ValueKey::FloatBits(if *f == 0.0 {
                0.0_f64.to_bits()
            } else {
                f.to_bits()
            })),
            Value::String(s) => Some(ValueKey::String(s.clone())),
            Value::Bytes(b) => Some(ValueKey::Bytes(b.as_ref().clone())),
            Value::List(items) => {
                let mut keys = Vec::with_capacity(items.len());
                for item in items.iter() {
                    keys.push(Self::from_value(item)?);
                }
                Some(ValueKey::List(keys))
            }
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            ValueKey::Unit => Value::Unit,
            ValueKey::Bool(b) => Value::Bool(*b),
            ValueKey::Int(i) => Value::Int(*i),
            ValueKey::FloatBits(bits) => Value::Float(f64::from_bits(*bits)),
            ValueKey::String(s) => Value::String(s.clone()),
            ValueKey::Bytes(b) => Value::Bytes(Arc::new(b.clone())),
            ValueKey::List(items) => {
                Value::list(items.iter().map(ValueKey::to_value).collect())
            }
            ValueKey::Tuple(items) => {
                Value::list(items.iter().map(ValueKey::to_value).collect())
            }
        }
    }
}

impl fmt::Display for ValueKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_value())
    }
}

#[derive(Debug, Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Unit,
    List(Arc<Vec<Value>>),
    Map(Arc<BTreeMap<ValueKey, Value>>),
    Struct {
        name: String,
        fields: BTreeMap<String, Value>,
    },
    EnumVariant {
        enum_name: String,
        variant: String,
        kind: EnumVariantKind,
    },
    Option(Option<Box<Value>>),
    Result(Result<Box<Value>, Box<Value>>),
    Range {
        start: Option<i64>,
        end: Option<i64>,
        inclusive: bool,
    },
    Closure(ClosureValue),
    Function {
        module_idx: usize,
        name: String,
    },
    Task(TaskHandle),
    Channel(ChannelHandle),
    Future(FutureHandle),
    Bytes(Arc<Vec<u8>>),
    ByteBuf(Arc<Mutex<Vec<u8>>>),
    CancelToken(CancelTokenHandle),
    AtomicInt(AtomicIntHandle),
    RwCell(RwCellHandle),
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Unit, Value::Unit) => true,
            (Value::List(a), Value::List(b)) => a == b,
            (Value::Map(a), Value::Map(b)) => a == b,
            (
                Value::Struct {
                    name: na,
                    fields: fa,
                },
                Value::Struct {
                    name: nb,
                    fields: fb,
                },
            ) => na == nb && fa == fb,
            (
                Value::EnumVariant {
                    enum_name: ea,
                    variant: va,
                    kind: ka,
                },
                Value::EnumVariant {
                    enum_name: eb,
                    variant: vb,
                    kind: kb,
                },
            ) => ea == eb && va == vb && ka == kb,
            (Value::Option(a), Value::Option(b)) => a == b,
            (Value::Result(a), Value::Result(b)) => a == b,
            (
                Value::Range {
                    start: sa,
                    end: ea,
                    inclusive: ia,
                },
                Value::Range {
                    start: sb,
                    end: eb,
                    inclusive: ib,
                },
            ) => sa == sb && ea == eb && ia == ib,
            (Value::Closure(a), Value::Closure(b)) => a == b,
            (
                Value::Function {
                    module_idx: ma,
                    name: na,
                },
                Value::Function {
                    module_idx: mb,
                    name: nb,
                },
            ) => ma == mb && na == nb,
            (Value::Task(a), Value::Task(b)) => a == b,
            (Value::Channel(a), Value::Channel(b)) => a == b,
            (Value::Future(a), Value::Future(b)) => a == b,
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::ByteBuf(a), Value::ByteBuf(b)) => {
                if Arc::ptr_eq(a, b) {
                    true
                } else if (Arc::as_ptr(a) as usize) < (Arc::as_ptr(b) as usize) {
                    let ga = a.lock().unwrap_or_else(|p| p.into_inner());
                    let gb = b.lock().unwrap_or_else(|p| p.into_inner());
                    *ga == *gb
                } else {
                    let gb = b.lock().unwrap_or_else(|p| p.into_inner());
                    let ga = a.lock().unwrap_or_else(|p| p.into_inner());
                    *ga == *gb
                }
            }
            (Value::CancelToken(a), Value::CancelToken(b)) => a == b,
            (Value::AtomicInt(a), Value::AtomicInt(b)) => a == b,
            (Value::RwCell(a), Value::RwCell(b)) => a == b,
            _ => false,
        }
    }
}

impl Value {
    pub fn list(items: Vec<Value>) -> Self {
        Value::List(Arc::new(items))
    }

    pub fn map(entries: BTreeMap<ValueKey, Value>) -> Self {
        Value::Map(Arc::new(entries))
    }

    pub fn bytes(data: Vec<u8>) -> Self {
        Value::Bytes(Arc::new(data))
    }

    pub fn byte_buf(data: Vec<u8>) -> Self {
        Value::ByteBuf(Arc::new(Mutex::new(data)))
    }

    pub fn impl_type_name(&self) -> Option<&str> {
        match self {
            Value::Int(_) => Some("Int"),
            Value::Float(_) => Some("Float"),
            Value::Bool(_) => Some("Bool"),
            Value::String(_) => Some("String"),
            Value::Unit => Some("Unit"),
            Value::List(_) => Some("List"),
            Value::Map(_) => Some("Map"),
            Value::Option(_) => Some("Option"),
            Value::Result(_) => Some("Result"),
            Value::Task(_) => Some("Task"),
            Value::Channel(_) => Some("Channel"),
            Value::Future(_) => Some("Future"),
            Value::Bytes(_) => Some("Bytes"),
            Value::ByteBuf(_) => Some("ByteBuf"),
            Value::CancelToken(_) => Some("CancelToken"),
            Value::AtomicInt(_) => Some("AtomicInt"),
            Value::RwCell(_) => Some("RwCell"),
            Value::Struct { name, .. } => Some(name.as_str()),
            Value::EnumVariant { enum_name, .. } => Some(enum_name.as_str()),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "Int",
            Value::Float(_) => "Float",
            Value::Bool(_) => "Bool",
            Value::String(_) => "String",
            Value::Unit => "Unit",
            Value::List(_) => "List",
            Value::Map(_) => "Map",
            Value::Struct { .. } => "Struct",
            Value::EnumVariant { .. } => "Enum",
            Value::Option(_) => "Option",
            Value::Result(_) => "Result",
            Value::Range { .. } => "Range",
            Value::Closure(_) => "Closure",
            Value::Function { .. } => "Function",
            Value::Task(_) => "Task",
            Value::Channel(_) => "Channel",
            Value::Future(_) => "Future",
            Value::Bytes(_) => "Bytes",
            Value::ByteBuf(_) => "ByteBuf",
            Value::CancelToken(_) => "CancelToken",
            Value::AtomicInt(_) => "AtomicInt",
            Value::RwCell(_) => "RwCell",
        }
    }

    pub fn to_vitro_string(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Float(fl) => fl.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::String(s) => s.clone(),
            Value::Unit => "()".to_string(),
            _ => self.to_string(),
        }
    }

    pub fn partial_cmp_numeric(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
            (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(fl) => {
                if fl.fract() == 0.0 && fl.is_finite() {
                    write!(f, "{fl:.1}")
                } else {
                    write!(f, "{fl}")
                }
            }
            Value::Bool(b) => write!(f, "{b}"),
            Value::String(s) => write!(f, "{s:?}"),
            Value::Unit => write!(f, "()"),
            Value::List(items) => {
                write!(f, "[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, "]")
            }
            Value::Map(map) => {
                write!(f, "Map{{")?;
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}: {v}", k.to_value())?;
                }
                write!(f, "}}")
            }
            Value::Struct { name, fields } => {
                write!(f, "{name} {{ ")?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: {v}")?;
                }
                write!(f, " }}")
            }
            Value::EnumVariant {
                enum_name,
                variant,
                kind,
            } => match kind {
                EnumVariantKind::Unit => write!(f, "{enum_name}::{variant}"),
                EnumVariantKind::Tuple(args) => {
                    write!(f, "{enum_name}::{variant}(")?;
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{arg}")?;
                    }
                    write!(f, ")")
                }
                EnumVariantKind::Struct(fields) => {
                    write!(f, "{enum_name}::{variant} {{ ")?;
                    for (i, (k, v)) in fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{k}: {v}")?;
                    }
                    write!(f, " }}")
                }
            },
            Value::Option(Some(v)) => write!(f, "Some({v})"),
            Value::Option(None) => write!(f, "None"),
            Value::Result(Ok(v)) => write!(f, "Ok({v})"),
            Value::Result(Err(e)) => write!(f, "Err({e})"),
            Value::Range {
                start,
                end,
                inclusive,
            } => {
                if let Some(s) = start {
                    write!(f, "{s}")?;
                }
                write!(f, "{}", if *inclusive { "..=" } else { ".." })?;
                if let Some(e) = end {
                    write!(f, "{e}")?;
                }
                Ok(())
            }
            Value::Closure(c) => write!(f, "|{}| <closure>", c.params.join(", ")),
            Value::Function { name, .. } => write!(f, "<fn {name}>"),
            Value::Task(t) => write!(f, "<task #{}>", t.id),
            Value::Channel(c) => write!(f, "<channel #{}>", c.id),
            Value::Future(fut) => write!(f, "<future #{}>", fut.id),
            Value::Bytes(bytes) => {
                if bytes.len() <= 32 {
                    write!(f, "Bytes(")?;
                    for b in bytes.iter() {
                        write!(f, "{b:02x}")?;
                    }
                    write!(f, ")")
                } else {
                    write!(f, "<bytes len={}>", bytes.len())
                }
            }
            Value::ByteBuf(buf) => {
                let guard = buf.lock().unwrap_or_else(|p| p.into_inner());
                write!(f, "<bytebuf len={}>", guard.len())
            }
            Value::CancelToken(tok) => write!(f, "<cancel_token #{}>", tok.id),
            Value::AtomicInt(a) => write!(f, "<atomic_int #{} val={}>", a.id, a.load()),
            Value::RwCell(c) => write!(f, "<rwcell #{}>", c.id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub level: String,
    pub event: String,
    pub detail: String,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Value>();
};
