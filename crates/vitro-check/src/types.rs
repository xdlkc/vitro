#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int,
    Float,
    Bool,
    String,
    Bytes,
    ByteBuf,
    CancelToken,
    AtomicInt,
    Unit,
    Named(String),
    Applied(String, Vec<Ty>),
    TypeVar(String),
    AssocProj {
        base: String,
        assoc: String,
    },
    DynTrait(String),
    Option(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Task(Box<Ty>),
    Channel(Box<Ty>),
    Future(Box<Ty>),
    RwCell(Box<Ty>),
    Fn(Vec<Ty>, Box<Ty>),
    Range,
    Unknown,
}

impl Ty {
    pub fn display(&self) -> String {
        match self {
            Ty::Int => "Int".into(),
            Ty::Float => "Float".into(),
            Ty::Bool => "Bool".into(),
            Ty::String => "String".into(),
            Ty::Bytes => "Bytes".into(),
            Ty::ByteBuf => "ByteBuf".into(),
            Ty::CancelToken => "CancelToken".into(),
            Ty::AtomicInt => "AtomicInt".into(),
            Ty::Unit => "Unit".into(),
            Ty::Named(name) => name.clone(),
            Ty::Applied(name, args) => {
                let inner: Vec<String> = args.iter().map(Ty::display).collect();
                format!("{name}<{}>", inner.join(", "))
            }
            Ty::TypeVar(name) => name.clone(),
            Ty::AssocProj { base, assoc } => format!("{base}::{assoc}"),
            Ty::DynTrait(name) => format!("dyn {name}"),
            Ty::Option(inner) => format!("Option<{}>", inner.display()),
            Ty::Result(ok, err) => format!("Result<{}, {}>", ok.display(), err.display()),
            Ty::List(item) => format!("List<{}>", item.display()),
            Ty::Map(k, v) => format!("Map<{}, {}>", k.display(), v.display()),
            Ty::Task(inner) => format!("Task<{}>", inner.display()),
            Ty::Channel(inner) => format!("Channel<{}>", inner.display()),
            Ty::Future(inner) => format!("Future<{}>", inner.display()),
            Ty::RwCell(inner) => format!("RwCell<{}>", inner.display()),
            Ty::Fn(params, ret) => {
                let inner: Vec<String> = params.iter().map(Ty::display).collect();
                format!("Fn({}) -> {}", inner.join(", "), ret.display())
            }
            Ty::Range => "Range".into(),
            Ty::Unknown => "<unknown>".into(),
        }
    }

    pub fn is_compatible(&self, other: &Ty) -> bool {
        match (self, other) {
            (Ty::Unknown, _) | (_, Ty::Unknown) => true,
            (Ty::Int, Ty::Int)
            | (Ty::Float, Ty::Float)
            | (Ty::Bool, Ty::Bool)
            | (Ty::String, Ty::String)
            | (Ty::Bytes, Ty::Bytes)
            | (Ty::ByteBuf, Ty::ByteBuf)
            | (Ty::CancelToken, Ty::CancelToken)
            | (Ty::AtomicInt, Ty::AtomicInt)
            | (Ty::Unit, Ty::Unit) => true,
            (Ty::Named(a), Ty::Named(b)) => a == b,
            (Ty::Applied(a, args1), Ty::Applied(b, args2)) => {
                a == b
                    && args1.len() == args2.len()
                    && args1
                        .iter()
                        .zip(args2.iter())
                        .all(|(x, y)| x.is_compatible(y))
            }
            (Ty::TypeVar(a), Ty::TypeVar(b)) => a == b,
            (
                Ty::AssocProj {
                    base: b1,
                    assoc: a1,
                },
                Ty::AssocProj {
                    base: b2,
                    assoc: a2,
                },
            ) => b1 == b2 && a1 == a2,
            (Ty::DynTrait(a), Ty::DynTrait(b)) => a == b,
            (Ty::Option(a), Ty::Option(b)) => a.is_compatible(b),
            (Ty::Result(ok1, err1), Ty::Result(ok2, err2)) => {
                ok1.is_compatible(ok2) && err1.is_compatible(err2)
            }
            (Ty::List(a), Ty::List(b)) => a.is_compatible(b),
            (Ty::Map(k1, v1), Ty::Map(k2, v2)) => k1.is_compatible(k2) && v1.is_compatible(v2),
            (Ty::Task(a), Ty::Task(b)) => a.is_compatible(b),
            (Ty::Channel(a), Ty::Channel(b)) => a.is_compatible(b),
            (Ty::Future(a), Ty::Future(b)) => a.is_compatible(b),
            (Ty::RwCell(a), Ty::RwCell(b)) => a.is_compatible(b),
            (Ty::Fn(p1, r1), Ty::Fn(p2, r2)) => {
                p1.len() == p2.len()
                    && p1.iter().zip(p2.iter()).all(|(a, b)| a.is_compatible(b))
                    && r1.is_compatible(r2)
            }
            (Ty::Range, Ty::Range) => true,
            _ => false,
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::Int | Ty::Float | Ty::Unknown)
    }
}
