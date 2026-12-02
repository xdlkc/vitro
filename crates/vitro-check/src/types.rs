#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int,
    Float,
    Bool,
    String,
    Unit,
    Named(String),
    Option(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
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
            Ty::Unit => "Unit".into(),
            Ty::Named(name) => name.clone(),
            Ty::Option(inner) => format!("Option<{}>", inner.display()),
            Ty::Result(ok, err) => format!("Result<{}, {}>", ok.display(), err.display()),
            Ty::List(item) => format!("List<{}>", item.display()),
            Ty::Map(k, v) => format!("Map<{}, {}>", k.display(), v.display()),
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
            | (Ty::Unit, Ty::Unit) => true,
            (Ty::Named(a), Ty::Named(b)) => a == b,
            (Ty::Option(a), Ty::Option(b)) => a.is_compatible(b),
            (Ty::Result(ok1, err1), Ty::Result(ok2, err2)) => {
                ok1.is_compatible(ok2) && err1.is_compatible(err2)
            }
            (Ty::List(a), Ty::List(b)) => a.is_compatible(b),
            (Ty::Map(k1, v1), Ty::Map(k2, v2)) => k1.is_compatible(k2) && v1.is_compatible(v2),
            (Ty::Range, Ty::Range) => true,
            _ => false,
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::Int | Ty::Float | Ty::Unknown)
    }
}
