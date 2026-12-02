use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use vitro_syntax::Expr;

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
            Value::List(items) => {
                let mut keys = Vec::with_capacity(items.len());
                for item in items {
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
            ValueKey::List(items) => Value::List(items.iter().map(ValueKey::to_value).collect()),
            ValueKey::Tuple(items) => Value::List(items.iter().map(ValueKey::to_value).collect()),
        }
    }
}

impl fmt::Display for ValueKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_value())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Unit,
    List(Vec<Value>),
    Map(BTreeMap<ValueKey, Value>),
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
}

impl Value {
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
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub level: String,
    pub event: String,
    pub detail: String,
}
