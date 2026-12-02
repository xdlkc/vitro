use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vitro_syntax::*;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::json::json_escape;
use crate::report::CapabilityTraceEvent;
use crate::value::{Binding, ClosureValue, EnumVariantKind, LogEntry, Value, ValueKey};

const DEFAULT_MAX_STEPS: usize = 2_000_000;

#[derive(Debug, Clone)]
pub struct Program {
    pub file: String,
    pub module_name: String,
    pub type_aliases: HashMap<String, TypeAliasDecl>,
    pub structs: HashMap<String, StructDecl>,
    pub enums: HashMap<String, EnumDecl>,
    pub capabilities: HashMap<String, CapabilityDecl>,
    pub functions: HashMap<String, FnDecl>,
    pub tests: Vec<TestDecl>,
    pub module_mocks: HashMap<(String, String), FnDecl>,
}

impl Program {
    pub fn from_module(file: impl Into<String>, module: &Module) -> Self {
        let mut type_aliases = HashMap::new();
        let mut structs = HashMap::new();
        let mut enums = HashMap::new();
        let mut capabilities = HashMap::new();
        let mut functions = HashMap::new();
        let mut tests = Vec::new();
        let mut module_mocks = HashMap::new();

        for item in &module.items {
            match item {
                Item::TypeAlias(t) => {
                    type_aliases.insert(t.name.clone(), t.clone());
                }
                Item::Struct(s) => {
                    structs.insert(s.name.clone(), s.clone());
                }
                Item::Enum(e) => {
                    enums.insert(e.name.clone(), e.clone());
                }
                Item::Capability(c) => {
                    capabilities.insert(c.name.clone(), c.clone());
                }
                Item::Function(f) => {
                    functions.insert(f.name.clone(), f.clone());
                }
                Item::Test(t) => {
                    tests.push(t.clone());
                }
                Item::Mock(m) => {
                    for method in &m.methods {
                        module_mocks.insert((m.capability.clone(), method.name.clone()), method.clone());
                    }
                }
            }
        }

        Self {
            file: file.into(),
            module_name: module.path.join("::"),
            type_aliases,
            structs,
            enums,
            capabilities,
            functions,
            tests,
            module_mocks,
        }
    }
}

#[derive(Debug, Clone)]
pub enum HostMode {
    Live,
    Replay {
        events: Vec<CapabilityTraceEvent>,
        cursor: usize,
    },
}

enum Flow {
    None,
    Return(Box<Value>),
    Break,
    Continue,
}

pub struct Vm<'a> {
    pub program: &'a Program,
    pub mocks: HashMap<(String, String), FnDecl>,
    pub mode: HostMode,
    pub stdout: Vec<String>,
    pub logs: Vec<LogEntry>,
    pub trace: Vec<CapabilityTraceEvent>,
    pub steps: usize,
    pub max_steps: usize,
}

impl<'a> Vm<'a> {
    pub fn new_live(program: &'a Program) -> Self {
        Self {
            program,
            mocks: program.module_mocks.clone(),
            mode: HostMode::Live,
            stdout: Vec::new(),
            logs: Vec::new(),
            trace: Vec::new(),
            steps: 0,
            max_steps: DEFAULT_MAX_STEPS,
        }
    }

    pub fn new_replay(program: &'a Program, events: Vec<CapabilityTraceEvent>) -> Self {
        Self {
            program,
            mocks: program.module_mocks.clone(),
            mode: HostMode::Replay { events, cursor: 0 },
            stdout: Vec::new(),
            logs: Vec::new(),
            trace: Vec::new(),
            steps: 0,
            max_steps: DEFAULT_MAX_STEPS,
        }
    }

    pub fn verify_replay_consumed(&self) -> Result<usize, RuntimeError> {
        match &self.mode {
            HostMode::Live => Ok(self.trace.len()),
            HostMode::Replay { events, cursor } => {
                if *cursor != events.len() {
                    return Err(RuntimeError::new(
                        RuntimeErrorKind::TraceMismatch,
                        format!(
                            "trace had {} capability event(s), but replay only consumed {}",
                            events.len(),
                            cursor
                        ),
                    ));
                }
                Ok(*cursor)
            }
        }
    }

    fn tick(&mut self, span: Span) -> Result<(), RuntimeError> {
        self.steps += 1;
        if self.steps > self.max_steps {
            return Err(RuntimeError::with_span(
                RuntimeErrorKind::StepLimitExceeded,
                format!("VM step limit ({}) exceeded", self.max_steps),
                span,
            ));
        }
        Ok(())
    }

    pub fn run_test(&mut self, test: &TestDecl) -> Result<Value, RuntimeError> {
        let mut scopes = vec![BTreeMap::new()];
        let (val, flow) = self.eval_block(&test.body, &mut scopes)?;
        match flow {
            Flow::None => Ok(val),
            Flow::Return(v) => Ok(*v),
            Flow::Break | Flow::Continue => Err(RuntimeError::with_span(
                RuntimeErrorKind::ControlFlowError,
                "`break` or `continue` escaped test body",
                test.span,
            )),
        }
    }

    pub fn call_function(&mut self, name: &str, args: Vec<Value>) -> Result<Value, RuntimeError> {
        let func = self.program.functions.get(name).cloned().ok_or_else(|| {
            RuntimeError::new(
                RuntimeErrorKind::UndefinedSymbol,
                format!("undefined function `{name}`"),
            )
        })?;
        self.invoke_fn_decl(&func, args, None)
    }

    pub fn invoke_fn_decl(
        &mut self,
        func: &FnDecl,
        args: Vec<Value>,
        call_span: Option<Span>,
    ) -> Result<Value, RuntimeError> {
        if args.len() != func.params.len() {
            return Err(RuntimeError {
                kind: RuntimeErrorKind::TypeError,
                message: format!(
                    "function `{}` expects {} argument(s), found {}",
                    func.name,
                    func.params.len(),
                    args.len()
                ),
                span: call_span.or(Some(func.span)),
            });
        }

        let mut param_scope = BTreeMap::new();
        for (param, val) in func.params.iter().zip(args) {
            self.check_type_refinement(&param.ty, &val, call_span.or(Some(param.span)))?;
            param_scope.insert(
                param.name.clone(),
                Binding {
                    value: val,
                    mutable: false,
                },
            );
        }

        let mut scopes = vec![param_scope];

        for req in &func.requires {
            let cond = self.eval_expr_value(req, &mut scopes)?;
            match cond {
                Value::Bool(true) => {}
                Value::Bool(false) => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::ContractViolation,
                        format!("`requires` precondition failed in `{}`", func.name),
                        req.span,
                    ));
                }
                other => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "`requires` precondition in `{}` must evaluate to Bool, found {}",
                            func.name,
                            other.type_name()
                        ),
                        req.span,
                    ));
                }
            }
        }

        let (tail_val, flow) = self.eval_block(&func.body, &mut scopes)?;
        let ret_val = match flow {
            Flow::None => tail_val,
            Flow::Return(v) => *v,
            Flow::Break | Flow::Continue => {
                return Err(RuntimeError::with_span(
                    RuntimeErrorKind::ControlFlowError,
                    format!("`break` or `continue` escaped function `{}`", func.name),
                    func.span,
                ));
            }
        };

        if let Some(ret_ty) = &func.return_type {
            self.check_type_refinement(ret_ty, &ret_val, Some(func.span))?;
        }

        self.check_ensures(&func.name, &func.ensures, &ret_val, &mut scopes)?;

        Ok(ret_val)
    }

    pub fn check_requires_only(
        &mut self,
        func: &FnDecl,
        args: &[Value],
    ) -> Result<bool, RuntimeError> {
        if args.len() != func.params.len() {
            return Ok(false);
        }
        let mut param_scope = BTreeMap::new();
        for (param, val) in func.params.iter().zip(args.iter()) {
            if self
                .check_type_refinement(&param.ty, val, Some(param.span))
                .is_err()
            {
                return Ok(false);
            }
            param_scope.insert(
                param.name.clone(),
                Binding {
                    value: val.clone(),
                    mutable: false,
                },
            );
        }
        let mut scopes = vec![param_scope];
        for req in &func.requires {
            match self.eval_expr_value(req, &mut scopes)? {
                Value::Bool(true) => {}
                Value::Bool(false) => return Ok(false),
                other => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "`requires` must evaluate to Bool, found {}",
                            other.type_name()
                        ),
                        req.span,
                    ));
                }
            }
        }
        Ok(true)
    }

    fn check_ensures(
        &mut self,
        fn_name: &str,
        ensures: &[Expr],
        ret_val: &Value,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<(), RuntimeError> {
        for ens in ensures {
            let ok = match &ens.kind {
                ExprKind::Closure { params, body } => {
                    if params.len() != 1 {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!(
                                "`ensures` closure in `{fn_name}` expects 1 parameter, found {}",
                                params.len()
                            ),
                            ens.span,
                        ));
                    }
                    let mut ensure_scope = BTreeMap::new();
                    ensure_scope.insert(
                        params[0].clone(),
                        Binding {
                            value: ret_val.clone(),
                            mutable: false,
                        },
                    );
                    scopes.push(ensure_scope);
                    let res = self.eval_expr_value(body, scopes);
                    scopes.pop();
                    res?
                }
                _ => self.eval_expr_value(ens, scopes)?,
            };

            match ok {
                Value::Bool(true) => {}
                Value::Bool(false) => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::ContractViolation,
                        format!(
                            "`ensures` postcondition failed in `{fn_name}` for return value {ret_val}"
                        ),
                        ens.span,
                    ));
                }
                other => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "`ensures` postcondition in `{fn_name}` must evaluate to Bool, found {}",
                            other.type_name()
                        ),
                        ens.span,
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn check_type_refinement(
        &mut self,
        ty_expr: &TypeExpr,
        val: &Value,
        span: Option<Span>,
    ) -> Result<(), RuntimeError> {
        if let Some(alias) = self.program.type_aliases.get(&ty_expr.name).cloned() {
            self.check_type_refinement(&alias.base, val, span)?;
            if let Some(constraint) = &alias.constraint {
                self.check_constraint(&alias.name, constraint, val, span)?;
            }
            return Ok(());
        }

        match ty_expr.name.as_str() {
            "Option" if ty_expr.args.len() == 1 => {
                if let Value::Option(Some(inner)) = val {
                    self.check_type_refinement(&ty_expr.args[0], inner, span)?;
                }
            }
            "Result" if ty_expr.args.len() == 2 => match val {
                Value::Result(Ok(inner)) => {
                    self.check_type_refinement(&ty_expr.args[0], inner, span)?;
                }
                Value::Result(Err(inner)) => {
                    self.check_type_refinement(&ty_expr.args[1], inner, span)?;
                }
                _ => {}
            },
            "List" if ty_expr.args.len() == 1 => {
                if let Value::List(items) = val {
                    for item in items {
                        self.check_type_refinement(&ty_expr.args[0], item, span)?;
                    }
                }
            }
            "Map" if ty_expr.args.len() == 2 => {
                if let Value::Map(entries) = val {
                    for (k, v) in entries {
                        self.check_type_refinement(&ty_expr.args[0], &k.to_value(), span)?;
                        self.check_type_refinement(&ty_expr.args[1], v, span)?;
                    }
                }
            }
            other => {
                if let Some(st) = self.program.structs.get(other).cloned()
                    && let Value::Struct { fields, .. } = val
                {
                    for f in &st.fields {
                        if let Some(fv) = fields.get(&f.name) {
                            self.check_type_refinement(&f.ty, fv, span)?;
                        }
                    }
                } else if let Some(en) = self.program.enums.get(other).cloned()
                    && let Value::EnumVariant { variant, kind, .. } = val
                    && let Some(vdecl) = en.variants.iter().find(|v| v.name == *variant)
                {
                    match (&vdecl.kind, kind) {
                        (VariantKind::Tuple(tys), EnumVariantKind::Tuple(vals)) => {
                            for (t, v) in tys.iter().zip(vals.iter()) {
                                self.check_type_refinement(t, v, span)?;
                            }
                        }
                        (VariantKind::Struct(f_decls), EnumVariantKind::Struct(f_vals)) => {
                            for f in f_decls {
                                if let Some(fv) = f_vals.get(&f.name) {
                                    self.check_type_refinement(&f.ty, fv, span)?;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    fn check_constraint(
        &mut self,
        alias_name: &str,
        constraint: &Expr,
        val: &Value,
        span: Option<Span>,
    ) -> Result<(), RuntimeError> {
        let mut scope = BTreeMap::new();
        scope.insert(
            "value".to_string(),
            Binding {
                value: val.clone(),
                mutable: false,
            },
        );
        scope.insert(
            "it".to_string(),
            Binding {
                value: val.clone(),
                mutable: false,
            },
        );
        scope.insert(
            "self".to_string(),
            Binding {
                value: val.clone(),
                mutable: false,
            },
        );
        match val {
            Value::String(s) => {
                scope.insert(
                    "len".to_string(),
                    Binding {
                        value: Value::Int(s.len() as i64),
                        mutable: false,
                    },
                );
            }
            Value::List(items) => {
                scope.insert(
                    "len".to_string(),
                    Binding {
                        value: Value::Int(items.len() as i64),
                        mutable: false,
                    },
                );
            }
            Value::Map(m) => {
                scope.insert(
                    "len".to_string(),
                    Binding {
                        value: Value::Int(m.len() as i64),
                        mutable: false,
                    },
                );
            }
            _ => {}
        }
        let mut scopes = vec![scope];

        if let ExprKind::Range {
            start,
            end,
            inclusive,
        } = &constraint.kind
        {
            let Value::Int(n) = val else {
                return Err(RuntimeError {
                    kind: RuntimeErrorKind::RefinementViolation,
                    message: format!(
                        "range refinement `{alias_name}` expected Int, found {}",
                        val.type_name()
                    ),
                    span: span.or(Some(constraint.span)),
                });
            };
            if let Some(s_expr) = start {
                let s_val = self.eval_expr_value(s_expr, &mut scopes)?;
                let Value::Int(lo) = s_val else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        "range refinement lower bound must be Int",
                        s_expr.span,
                    ));
                };
                if *n < lo {
                    return Err(RuntimeError {
                        kind: RuntimeErrorKind::RefinementViolation,
                        message: format!(
                            "value {n} violates refinement `{alias_name}` (expected >= {lo})"
                        ),
                        span: span.or(Some(constraint.span)),
                    });
                }
            }
            if let Some(e_expr) = end {
                let e_val = self.eval_expr_value(e_expr, &mut scopes)?;
                let Value::Int(hi) = e_val else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        "range refinement upper bound must be Int",
                        e_expr.span,
                    ));
                };
                let ok = if *inclusive { *n <= hi } else { *n < hi };
                if !ok {
                    let cmp = if *inclusive { "<=" } else { "<" };
                    return Err(RuntimeError {
                        kind: RuntimeErrorKind::RefinementViolation,
                        message: format!(
                            "value {n} violates refinement `{alias_name}` (expected {cmp} {hi})"
                        ),
                        span: span.or(Some(constraint.span)),
                    });
                }
            }
            return Ok(());
        }

        let passed = match self.eval_expr_value(constraint, &mut scopes)? {
            Value::Bool(b) => b,
            other => {
                return Err(RuntimeError::with_span(
                    RuntimeErrorKind::TypeError,
                    format!(
                        "refinement constraint on `{alias_name}` must evaluate to Bool, found {}",
                        other.type_name()
                    ),
                    constraint.span,
                ));
            }
        };

        if !passed {
            return Err(RuntimeError {
                kind: RuntimeErrorKind::RefinementViolation,
                message: format!("value {val} violates refinement type `{alias_name}`"),
                span: span.or(Some(constraint.span)),
            });
        }
        Ok(())
    }

    fn eval_block(
        &mut self,
        block: &Block,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<(Value, Flow), RuntimeError> {
        scopes.push(BTreeMap::new());
        let res = self.eval_block_inner(block, scopes);
        scopes.pop();
        res
    }

    fn eval_block_inner(
        &mut self,
        block: &Block,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<(Value, Flow), RuntimeError> {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let {
                    mutable,
                    name,
                    ty,
                    value,
                    span,
                } => {
                    let (val, flow) = self.eval_expr(value, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    if let Some(ann) = ty {
                        self.check_type_refinement(ann, &val, Some(*span))?;
                    }
                    if let Some(top) = scopes.last_mut() {
                        top.insert(
                            name.clone(),
                            Binding {
                                value: val,
                                mutable: *mutable,
                            },
                        );
                    }
                }
                Stmt::Assign {
                    target,
                    value,
                    span,
                } => {
                    let (val, flow) = self.eval_expr(value, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    let mut assigned = false;
                    for scope in scopes.iter_mut().rev() {
                        if let Some(binding) = scope.get_mut(target) {
                            if !binding.mutable {
                                return Err(RuntimeError::with_span(
                                    RuntimeErrorKind::TypeError,
                                    format!("cannot assign to immutable variable `{target}`"),
                                    *span,
                                ));
                            }
                            binding.value = val;
                            assigned = true;
                            break;
                        }
                    }
                    if !assigned {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::UndefinedSymbol,
                            format!("undefined variable `{target}`"),
                            *span,
                        ));
                    }
                }
                Stmt::Return { value, .. } => {
                    if let Some(expr) = value {
                        let (val, flow) = self.eval_expr(expr, scopes)?;
                        match flow {
                            Flow::None => return Ok((Value::Unit, Flow::Return(Box::new(val)))),
                            other => return Ok((Value::Unit, other)),
                        }
                    } else {
                        return Ok((Value::Unit, Flow::Return(Box::new(Value::Unit))));
                    }
                }
                Stmt::Mock(mock) => {
                    for method in &mock.methods {
                        self.mocks
                            .insert((mock.capability.clone(), method.name.clone()), method.clone());
                    }
                }
                Stmt::Expr { expr, .. } => {
                    let (_, flow) = self.eval_expr(expr, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                }
            }
        }

        if let Some(tail) = &block.tail {
            self.eval_expr(tail, scopes)
        } else {
            Ok((Value::Unit, Flow::None))
        }
    }

    fn eval_expr_value(
        &mut self,
        expr: &Expr,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<Value, RuntimeError> {
        let (val, flow) = self.eval_expr(expr, scopes)?;
        match flow {
            Flow::None => Ok(val),
            Flow::Return(v) => Ok(*v),
            Flow::Break | Flow::Continue => Err(RuntimeError::with_span(
                RuntimeErrorKind::ControlFlowError,
                "unexpected `break` or `continue`",
                expr.span,
            )),
        }
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<(Value, Flow), RuntimeError> {
        self.tick(expr.span)?;
        match &expr.kind {
            ExprKind::Int(i) => Ok((Value::Int(*i), Flow::None)),
            ExprKind::Float(f) => Ok((Value::Float(*f), Flow::None)),
            ExprKind::String(s) => Ok((Value::String(s.clone()), Flow::None)),
            ExprKind::Bool(b) => Ok((Value::Bool(*b), Flow::None)),
            ExprKind::Unit => Ok((Value::Unit, Flow::None)),
            ExprKind::Ident(name) => {
                if name == "None" {
                    return Ok((Value::Option(None), Flow::None));
                }
                for scope in scopes.iter().rev() {
                    if let Some(b) = scope.get(name) {
                        return Ok((b.value.clone(), Flow::None));
                    }
                }
                Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("undefined identifier `{name}`"),
                    expr.span,
                ))
            }
            ExprKind::Path(segments) => {
                if segments.len() == 2 {
                    if segments[0] == "Option" && segments[1] == "None" {
                        return Ok((Value::Option(None), Flow::None));
                    }
                    let enum_name = &segments[0];
                    let variant = &segments[1];
                    if let Some(en) = self.program.enums.get(enum_name)
                        && let Some(v) = en.variants.iter().find(|v| &v.name == variant)
                        && matches!(v.kind, VariantKind::Unit)
                    {
                        return Ok((
                            Value::EnumVariant {
                                enum_name: enum_name.clone(),
                                variant: variant.clone(),
                                kind: EnumVariantKind::Unit,
                            },
                            Flow::None,
                        ));
                    }
                }
                Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("undefined path `{}`", segments.join("::")),
                    expr.span,
                ))
            }
            ExprKind::Binary { op, left, right } => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    let (lhs, flow) = self.eval_expr(left, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    let Value::Bool(lb) = lhs else {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!("logical operator requires Bool, found {}", lhs.type_name()),
                            left.span,
                        ));
                    };
                    if matches!(op, BinOp::And) && !lb {
                        return Ok((Value::Bool(false), Flow::None));
                    }
                    if matches!(op, BinOp::Or) && lb {
                        return Ok((Value::Bool(true), Flow::None));
                    }
                    let (rhs, flow) = self.eval_expr(right, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    let Value::Bool(rb) = rhs else {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!("logical operator requires Bool, found {}", rhs.type_name()),
                            right.span,
                        ));
                    };
                    return Ok((Value::Bool(rb), Flow::None));
                }

                let (lhs, flow) = self.eval_expr(left, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let (rhs, flow) = self.eval_expr(right, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let res = eval_binary_op(*op, lhs, rhs, expr.span)?;
                Ok((res, Flow::None))
            }
            ExprKind::Unary { op, expr: inner } => {
                let (val, flow) = self.eval_expr(inner, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let res = match (op, val) {
                    (UnaryOp::Neg, Value::Int(i)) => Value::Int(i.checked_neg().ok_or_else(|| {
                        RuntimeError::with_span(
                            RuntimeErrorKind::ArithmeticOverflow,
                            "integer negation overflow",
                            expr.span,
                        )
                    })?),
                    (UnaryOp::Neg, Value::Float(f)) => Value::Float(-f),
                    (UnaryOp::Not, Value::Bool(b)) => Value::Bool(!b),
                    (_, other) => {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!("invalid unary operand of type {}", other.type_name()),
                            expr.span,
                        ));
                    }
                };
                Ok((res, Flow::None))
            }
            ExprKind::Call { callee, args } => {
                let mut eval_args = Vec::with_capacity(args.len());
                for arg in args {
                    let (v, flow) = self.eval_expr(arg, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    eval_args.push(v);
                }
                let val = self.eval_call(callee, eval_args, expr.span, scopes)?;
                Ok((val, Flow::None))
            }
            ExprKind::MethodCall {
                receiver,
                method,
                args,
            } => {
                let mut eval_args = Vec::with_capacity(args.len());
                for arg in args {
                    let (v, flow) = self.eval_expr(arg, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    eval_args.push(v);
                }

                if let ExprKind::Ident(cap_name) = &receiver.kind
                    && lookup_binding(scopes, cap_name).is_none()
                {
                    let val = self.call_capability(cap_name, method, eval_args, expr.span)?;
                    return Ok((val, Flow::None));
                }

                let (recv_val, flow) = self.eval_expr(receiver, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let val = eval_builtin_method(recv_val, method, eval_args, expr.span)?;
                Ok((val, Flow::None))
            }
            ExprKind::Field { object, field } => {
                let (obj, flow) = self.eval_expr(object, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                match obj {
                    Value::Struct { name, fields } => {
                        let v = fields.get(field).cloned().ok_or_else(|| {
                            RuntimeError::with_span(
                                RuntimeErrorKind::UndefinedSymbol,
                                format!("struct `{name}` has no field `{field}`"),
                                expr.span,
                            )
                        })?;
                        Ok((v, Flow::None))
                    }
                    other => Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("cannot access field `{field}` on {}", other.type_name()),
                        expr.span,
                    )),
                }
            }
            ExprKind::Index { target, index } => {
                let (tgt, flow) = self.eval_expr(target, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let (idx, flow) = self.eval_expr(index, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                match (tgt, idx) {
                    (Value::List(items), Value::Int(i)) => {
                        if i < 0 || (i as usize) >= items.len() {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::IndexOutOfBounds,
                                format!(
                                    "list index {i} out of bounds for length {}",
                                    items.len()
                                ),
                                expr.span,
                            ));
                        }
                        Ok((items[i as usize].clone(), Flow::None))
                    }
                    (Value::Map(map), key_val) => {
                        let key = ValueKey::from_value(&key_val).ok_or_else(|| {
                            RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("value of type {} cannot be a Map key", key_val.type_name()),
                                index.span,
                            )
                        })?;
                        let opt = map.get(&key).cloned().map(Box::new);
                        Ok((Value::Option(opt), Flow::None))
                    }
                    (other, _) => Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("cannot index into {}", other.type_name()),
                        expr.span,
                    )),
                }
            }
            ExprKind::StructLit { path, fields } => {
                let mut field_map = BTreeMap::new();
                for f in fields {
                    let (v, flow) = self.eval_expr(&f.value, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    field_map.insert(f.name.clone(), v);
                }
                if path.len() == 1 {
                    Ok((
                        Value::Struct {
                            name: path[0].clone(),
                            fields: field_map,
                        },
                        Flow::None,
                    ))
                } else if path.len() == 2 {
                    Ok((
                        Value::EnumVariant {
                            enum_name: path[0].clone(),
                            variant: path[1].clone(),
                            kind: EnumVariantKind::Struct(field_map),
                        },
                        Flow::None,
                    ))
                } else {
                    Err(RuntimeError::with_span(
                        RuntimeErrorKind::UndefinedSymbol,
                        format!("invalid struct/variant path `{}`", path.join("::")),
                        expr.span,
                    ))
                }
            }
            ExprKind::ListLit(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let (v, flow) = self.eval_expr(item, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    out.push(v);
                }
                Ok((Value::List(out), Flow::None))
            }
            ExprKind::Try(inner) => {
                let (val, flow) = self.eval_expr(inner, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                match val {
                    Value::Result(Ok(ok)) => Ok((*ok, Flow::None)),
                    Value::Result(Err(err)) => {
                        Ok((Value::Unit, Flow::Return(Box::new(Value::Result(Err(err))))))
                    }
                    Value::Option(Some(v)) => Ok((*v, Flow::None)),
                    Value::Option(None) => {
                        Ok((Value::Unit, Flow::Return(Box::new(Value::Option(None)))))
                    }
                    other => Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("`?` requires Result or Option, found {}", other.type_name()),
                        expr.span,
                    )),
                }
            }
            ExprKind::Closure { params, body } => Ok((
                Value::Closure(ClosureValue {
                    params: params.clone(),
                    body: (**body).clone(),
                    env: scopes.clone(),
                }),
                Flow::None,
            )),
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let (cond_val, flow) = self.eval_expr(cond, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let Value::Bool(b) = cond_val else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("`if` condition must be Bool, found {}", cond_val.type_name()),
                        cond.span,
                    ));
                };
                if b {
                    self.eval_block(then_branch, scopes)
                } else if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(blk) => self.eval_block(blk, scopes),
                        ElseBranch::If(elif) => self.eval_expr(elif, scopes),
                    }
                } else {
                    Ok((Value::Unit, Flow::None))
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                let (scrut_val, flow) = self.eval_expr(scrutinee, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                for arm in arms {
                    let mut bindings = BTreeMap::new();
                    if match_pattern(&arm.pattern, &scrut_val, &mut bindings) {
                        scopes.push(bindings);
                        let res = self.eval_expr(&arm.body, scopes);
                        scopes.pop();
                        return res;
                    }
                }
                Err(RuntimeError::with_span(
                    RuntimeErrorKind::ControlFlowError,
                    format!("non-exhaustive match for value {scrut_val}"),
                    expr.span,
                ))
            }
            ExprKind::While { cond, body } => {
                loop {
                    self.tick(expr.span)?;
                    let (cond_val, flow) = self.eval_expr(cond, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    let Value::Bool(b) = cond_val else {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!(
                                "`while` condition must be Bool, found {}",
                                cond_val.type_name()
                            ),
                            cond.span,
                        ));
                    };
                    if !b {
                        break;
                    }
                    let (_, body_flow) = self.eval_block(body, scopes)?;
                    match body_flow {
                        Flow::None | Flow::Continue => continue,
                        Flow::Break => break,
                        Flow::Return(v) => return Ok((Value::Unit, Flow::Return(v))),
                    }
                }
                Ok((Value::Unit, Flow::None))
            }
            ExprKind::For { var, iter, body } => {
                let (iter_val, flow) = self.eval_expr(iter, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                match iter_val {
                    Value::List(items) => {
                        for item in items {
                            self.tick(expr.span)?;
                            let mut loop_scope = BTreeMap::new();
                            loop_scope.insert(
                                var.clone(),
                                Binding {
                                    value: item,
                                    mutable: false,
                                },
                            );
                            scopes.push(loop_scope);
                            let res = self.eval_block(body, scopes);
                            scopes.pop();
                            let (_, body_flow) = res?;
                            match body_flow {
                                Flow::None | Flow::Continue => continue,
                                Flow::Break => break,
                                Flow::Return(v) => return Ok((Value::Unit, Flow::Return(v))),
                            }
                        }
                        Ok((Value::Unit, Flow::None))
                    }
                    Value::Range {
                        start,
                        end,
                        inclusive,
                    } => {
                        let mut cur = start.unwrap_or(0);
                        loop {
                            if let Some(e) = end {
                                let in_bounds = if inclusive { cur <= e } else { cur < e };
                                if !in_bounds {
                                    break;
                                }
                            }
                            self.tick(expr.span)?;
                            let mut loop_scope = BTreeMap::new();
                            loop_scope.insert(
                                var.clone(),
                                Binding {
                                    value: Value::Int(cur),
                                    mutable: false,
                                },
                            );
                            scopes.push(loop_scope);
                            let res = self.eval_block(body, scopes);
                            scopes.pop();
                            let (_, body_flow) = res?;
                            match body_flow {
                                Flow::None | Flow::Continue => {}
                                Flow::Break => break,
                                Flow::Return(v) => return Ok((Value::Unit, Flow::Return(v))),
                            }
                            cur = cur.checked_add(1).ok_or_else(|| {
                                RuntimeError::with_span(
                                    RuntimeErrorKind::ArithmeticOverflow,
                                    "range iteration overflow",
                                    expr.span,
                                )
                            })?;
                        }
                        Ok((Value::Unit, Flow::None))
                    }
                    other => Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("`for` requires List or Range, found {}", other.type_name()),
                        iter.span,
                    )),
                }
            }
            ExprKind::Break => Ok((Value::Unit, Flow::Break)),
            ExprKind::Continue => Ok((Value::Unit, Flow::Continue)),
            ExprKind::Block(blk) => self.eval_block(blk, scopes),
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let s = if let Some(se) = start {
                    let (v, flow) = self.eval_expr(se, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    let Value::Int(i) = v else {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!("range start must be Int, found {}", v.type_name()),
                            se.span,
                        ));
                    };
                    Some(i)
                } else {
                    None
                };
                let e = if let Some(ee) = end {
                    let (v, flow) = self.eval_expr(ee, scopes)?;
                    if !matches!(flow, Flow::None) {
                        return Ok((Value::Unit, flow));
                    }
                    let Value::Int(i) = v else {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!("range end must be Int, found {}", v.type_name()),
                            ee.span,
                        ));
                    };
                    Some(i)
                } else {
                    None
                };
                Ok((
                    Value::Range {
                        start: s,
                        end: e,
                        inclusive: *inclusive,
                    },
                    Flow::None,
                ))
            }
        }
    }

    fn eval_call(
        &mut self,
        callee: &Expr,
        args: Vec<Value>,
        call_span: Span,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<Value, RuntimeError> {
        match &callee.kind {
            ExprKind::Ident(name) => {
                if let Some(binding) = lookup_binding(scopes, name)
                    && let Value::Closure(closure) = binding.value.clone()
                {
                    return self.invoke_closure(closure, args, call_span);
                }

                match name.as_str() {
                    "Ok" => {
                        expect_arity("Ok", 1, args.len(), call_span)?;
                        return Ok(Value::Result(Ok(Box::new(args.into_iter().next().unwrap()))));
                    }
                    "Err" => {
                        expect_arity("Err", 1, args.len(), call_span)?;
                        return Ok(Value::Result(Err(Box::new(args.into_iter().next().unwrap()))));
                    }
                    "Some" => {
                        expect_arity("Some", 1, args.len(), call_span)?;
                        return Ok(Value::Option(Some(Box::new(args.into_iter().next().unwrap()))));
                    }
                    "assert" => {
                        expect_arity("assert", 2, args.len(), call_span)?;
                        let mut it = args.into_iter();
                        let cond = it.next().unwrap();
                        let msg = it.next().unwrap();
                        let Value::Bool(b) = cond else {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("`assert` expects Bool condition, found {}", cond.type_name()),
                                call_span,
                            ));
                        };
                        let Value::String(msg_str) = msg else {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("`assert` expects String message, found {}", msg.type_name()),
                                call_span,
                            ));
                        };
                        if !b {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::AssertionFailed,
                                format!("assertion failed: {msg_str}"),
                                call_span,
                            ));
                        }
                        return Ok(Value::Unit);
                    }
                    "to_string" => {
                        expect_arity("to_string", 1, args.len(), call_span)?;
                        let val = args.into_iter().next().unwrap();
                        return Ok(Value::String(val.to_vitro_string()));
                    }
                    "min" => {
                        expect_arity("min", 2, args.len(), call_span)?;
                        let (a, b) = expect_two_ints("min", &args, call_span)?;
                        return Ok(Value::Int(a.min(b)));
                    }
                    "max" => {
                        expect_arity("max", 2, args.len(), call_span)?;
                        let (a, b) = expect_two_ints("max", &args, call_span)?;
                        return Ok(Value::Int(a.max(b)));
                    }
                    _ => {}
                }

                if let Some(func) = self.program.functions.get(name).cloned() {
                    return self.invoke_fn_decl(&func, args, Some(call_span));
                }

                Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("undefined function `{name}`"),
                    callee.span,
                ))
            }
            ExprKind::Path(segments) => {
                if segments.len() == 2 {
                    match (segments[0].as_str(), segments[1].as_str()) {
                        ("Map", "new") => {
                            expect_arity("Map::new", 0, args.len(), call_span)?;
                            return Ok(Value::Map(BTreeMap::new()));
                        }
                        ("Option", "Some") => {
                            expect_arity("Option::Some", 1, args.len(), call_span)?;
                            return Ok(Value::Option(Some(Box::new(
                                args.into_iter().next().unwrap(),
                            ))));
                        }
                        ("Result", "Ok") => {
                            expect_arity("Result::Ok", 1, args.len(), call_span)?;
                            return Ok(Value::Result(Ok(Box::new(
                                args.into_iter().next().unwrap(),
                            ))));
                        }
                        ("Result", "Err") => {
                            expect_arity("Result::Err", 1, args.len(), call_span)?;
                            return Ok(Value::Result(Err(Box::new(
                                args.into_iter().next().unwrap(),
                            ))));
                        }
                        (enum_name, variant_name) => {
                            if let Some(en) = self.program.enums.get(enum_name)
                                && let Some(v) = en.variants.iter().find(|v| v.name == variant_name)
                            {
                                match &v.kind {
                                    VariantKind::Tuple(tys) => {
                                        expect_arity(
                                            &format!("{enum_name}::{variant_name}"),
                                            tys.len(),
                                            args.len(),
                                            call_span,
                                        )?;
                                        return Ok(Value::EnumVariant {
                                            enum_name: enum_name.to_string(),
                                            variant: variant_name.to_string(),
                                            kind: EnumVariantKind::Tuple(args),
                                        });
                                    }
                                    VariantKind::Unit | VariantKind::Struct(_) => {
                                        return Err(RuntimeError::with_span(
                                            RuntimeErrorKind::TypeError,
                                            format!(
                                                "`{enum_name}::{variant_name}` is not a tuple variant"
                                            ),
                                            call_span,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("undefined constructor `{}`", segments.join("::")),
                    callee.span,
                ))
            }
            _ => {
                let (callee_val, flow) = self.eval_expr(callee, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok(Value::Unit);
                }
                match callee_val {
                    Value::Closure(closure) => self.invoke_closure(closure, args, call_span),
                    other => Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("cannot call value of type {}", other.type_name()),
                        call_span,
                    )),
                }
            }
        }
    }

    fn invoke_closure(
        &mut self,
        closure: ClosureValue,
        args: Vec<Value>,
        call_span: Span,
    ) -> Result<Value, RuntimeError> {
        expect_arity("<closure>", closure.params.len(), args.len(), call_span)?;
        let mut scopes = closure.env;
        let mut arg_scope = BTreeMap::new();
        for (p, v) in closure.params.into_iter().zip(args) {
            arg_scope.insert(
                p,
                Binding {
                    value: v,
                    mutable: false,
                },
            );
        }
        scopes.push(arg_scope);
        let (val, flow) = self.eval_expr(&closure.body, &mut scopes)?;
        match flow {
            Flow::None => Ok(val),
            Flow::Return(v) => Ok(*v),
            Flow::Break | Flow::Continue => Err(RuntimeError::with_span(
                RuntimeErrorKind::ControlFlowError,
                "`break` or `continue` escaped closure",
                call_span,
            )),
        }
    }

    fn call_capability(
        &mut self,
        cap: &str,
        method: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        // In Replay mode, NEVER execute real I/O or mock bodies; use ONLY recorded capability responses.
        if let HostMode::Replay { events, cursor } = &mut self.mode {
            let Some(ev) = events.get(*cursor).cloned() else {
                return Err(RuntimeError::with_span(
                    RuntimeErrorKind::TraceMismatch,
                    format!(
                        "replay reached unexpected capability call `{cap}.{method}` beyond {} recorded event(s)",
                        events.len()
                    ),
                    span,
                ));
            };
            if ev.capability != cap || ev.method != method {
                return Err(RuntimeError::with_span(
                    RuntimeErrorKind::TraceMismatch,
                    format!(
                        "replay event #{} expected `{}.{}`, but execution called `{cap}.{method}`",
                        *cursor, ev.capability, ev.method
                    ),
                    span,
                ));
            }
            if ev.args != args {
                return Err(RuntimeError::with_span(
                    RuntimeErrorKind::TraceMismatch,
                    format!(
                        "replay event #{} `{cap}.{method}` argument mismatch: recorded {:?}, got {:?}",
                        *cursor, ev.args, args
                    ),
                    span,
                ));
            }
            *cursor += 1;

            if cap == "io"
                && method == "println"
                && let Some(Value::String(msg)) = args.first()
            {
                self.stdout.push(msg.clone());
            } else if cap == "log"
                && (method == "info" || method == "warn")
                && let (Some(Value::String(event)), Some(Value::String(detail))) =
                    (args.first(), args.get(1))
            {
                self.logs.push(LogEntry {
                    level: method.to_string(),
                    event: event.clone(),
                    detail: detail.clone(),
                });
            }

            self.trace.push(ev.clone());
            return Ok(ev.result);
        }

        let seq = self.trace.len();
        let result = if let Some(mock_fn) = self.mocks.get(&(cap.to_string(), method.to_string())).cloned() {
            self.invoke_fn_decl(&mock_fn, args.clone(), Some(span))?
        } else {
            self.exec_builtin_capability(cap, method, &args, span)?
        };

        self.trace.push(CapabilityTraceEvent {
            seq,
            capability: cap.to_string(),
            method: method.to_string(),
            args,
            result: result.clone(),
        });
        Ok(result)
    }

    fn exec_builtin_capability(
        &mut self,
        cap: &str,
        method: &str,
        args: &[Value],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match (cap, method) {
            ("io", "println") => {
                expect_arity("io.println", 1, args.len(), span)?;
                let msg = expect_str(&args[0], "io.println", span)?;
                self.stdout.push(msg.to_string());
                Ok(Value::Unit)
            }
            ("sys_clock", "now_ms") => {
                expect_arity("sys_clock.now_ms", 0, args.len(), span)?;
                let ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                Ok(Value::Int(ms))
            }
            ("fs", "read_text") => {
                expect_arity("fs.read_text", 1, args.len(), span)?;
                let path = expect_str(&args[0], "fs.read_text", span)?;
                let res = match std::fs::read_to_string(path) {
                    Ok(content) => Ok(Box::new(Value::String(content))),
                    Err(err) => Err(Box::new(Value::String(err.to_string()))),
                };
                Ok(Value::Result(res))
            }
            ("fs", "write_text") => {
                expect_arity("fs.write_text", 2, args.len(), span)?;
                let path = expect_str(&args[0], "fs.write_text", span)?;
                let content = expect_str(&args[1], "fs.write_text", span)?;
                let res = match std::fs::write(path, content) {
                    Ok(()) => Ok(Box::new(Value::Unit)),
                    Err(err) => Err(Box::new(Value::String(err.to_string()))),
                };
                Ok(Value::Result(res))
            }
            ("fs", "exists") => {
                expect_arity("fs.exists", 1, args.len(), span)?;
                let path = expect_str(&args[0], "fs.exists", span)?;
                Ok(Value::Bool(Path::new(path).exists()))
            }
            ("log", "info") | ("log", "warn") => {
                expect_arity(&format!("log.{method}"), 2, args.len(), span)?;
                let event = expect_str(&args[0], &format!("log.{method}"), span)?.to_string();
                let detail = expect_str(&args[1], &format!("log.{method}"), span)?.to_string();
                self.logs.push(LogEntry {
                    level: method.to_string(),
                    event,
                    detail,
                });
                Ok(Value::Unit)
            }
            ("json", "stringify_str") => {
                expect_arity("json.stringify_str", 1, args.len(), span)?;
                let s = expect_str(&args[0], "json.stringify_str", span)?;
                Ok(Value::String(format!("\"{}\"", json_escape(s))))
            }
            ("json", "stringify_int") => {
                expect_arity("json.stringify_int", 1, args.len(), span)?;
                let Value::Int(n) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("json.stringify_int expects Int, found {}", args[0].type_name()),
                        span,
                    ));
                };
                Ok(Value::String(n.to_string()))
            }
            ("json", "pair") => {
                expect_arity("json.pair", 2, args.len(), span)?;
                let k = expect_str(&args[0], "json.pair", span)?;
                let v = expect_str(&args[1], "json.pair", span)?;
                Ok(Value::String(format!("\"{}\":{}", json_escape(k), v)))
            }
            ("json", "object") => {
                expect_arity("json.object", 1, args.len(), span)?;
                let Value::List(pairs) = &args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("json.object expects List<String>, found {}", args[0].type_name()),
                        span,
                    ));
                };
                let mut parts = Vec::with_capacity(pairs.len());
                for p in pairs {
                    parts.push(expect_str(p, "json.object", span)?.to_string());
                }
                Ok(Value::String(format!("{{{}}}", parts.join(","))))
            }
            ("http", "get") => {
                expect_arity("http.get", 1, args.len(), span)?;
                let url = expect_str(&args[0], "http.get", span)?;
                let res = match http_get_sync(url) {
                    Ok(body) => Ok(Box::new(Value::String(body))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("http", "respond_once") => {
                expect_arity("http.respond_once", 3, args.len(), span)?;
                let Value::Int(port) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("http.respond_once expects Int port, found {}", args[0].type_name()),
                        span,
                    ));
                };
                let Value::Int(status) = args[1] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "http.respond_once expects Int status, found {}",
                            args[1].type_name()
                        ),
                        span,
                    ));
                };
                let body = expect_str(&args[2], "http.respond_once", span)?;
                let res = match http_respond_once_sync(port, status, body) {
                    Ok(req_line) => Ok(Box::new(Value::String(req_line))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            _ => Err(RuntimeError::with_span(
                RuntimeErrorKind::UnmockedCapability,
                format!("no mock or runtime handler registered for `{cap}.{method}`"),
                span,
            )),
        }
    }
}

fn lookup_binding<'a>(
    scopes: &'a [BTreeMap<String, Binding>],
    name: &str,
) -> Option<&'a Binding> {
    for scope in scopes.iter().rev() {
        if let Some(b) = scope.get(name) {
            return Some(b);
        }
    }
    None
}

fn expect_arity(name: &str, expected: usize, actual: usize, span: Span) -> Result<(), RuntimeError> {
    if expected != actual {
        return Err(RuntimeError::with_span(
            RuntimeErrorKind::TypeError,
            format!("`{name}` expects {expected} argument(s), found {actual}"),
            span,
        ));
    }
    Ok(())
}

fn expect_two_ints(name: &str, args: &[Value], span: Span) -> Result<(i64, i64), RuntimeError> {
    match (&args[0], &args[1]) {
        (Value::Int(a), Value::Int(b)) => Ok((*a, *b)),
        _ => Err(RuntimeError::with_span(
            RuntimeErrorKind::TypeError,
            format!("`{name}` expects two Int arguments"),
            span,
        )),
    }
}

fn expect_str<'a>(val: &'a Value, ctx: &str, span: Span) -> Result<&'a str, RuntimeError> {
    match val {
        Value::String(s) => Ok(s.as_str()),
        other => Err(RuntimeError::with_span(
            RuntimeErrorKind::TypeError,
            format!("`{ctx}` expected String, found {}", other.type_name()),
            span,
        )),
    }
}

fn eval_binary_op(op: BinOp, lhs: Value, rhs: Value, span: Span) -> Result<Value, RuntimeError> {
    match op {
        BinOp::Add => match (lhs, rhs) {
            (Value::Int(a), Value::Int(b)) => a.checked_add(b).map(Value::Int).ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::ArithmeticOverflow,
                    "integer addition overflow",
                    span,
                )
            }),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a + b)),
            (Value::String(a), Value::String(b)) => Ok(Value::String(format!("{a}{b}"))),
            (l, r) => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot add {} and {}", l.type_name(), r.type_name()),
                span,
            )),
        },
        BinOp::Sub => match (lhs, rhs) {
            (Value::Int(a), Value::Int(b)) => a.checked_sub(b).map(Value::Int).ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::ArithmeticOverflow,
                    "integer subtraction overflow",
                    span,
                )
            }),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a - b)),
            (l, r) => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot subtract {} and {}", l.type_name(), r.type_name()),
                span,
            )),
        },
        BinOp::Mul => match (lhs, rhs) {
            (Value::Int(a), Value::Int(b)) => a.checked_mul(b).map(Value::Int).ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::ArithmeticOverflow,
                    "integer multiplication overflow",
                    span,
                )
            }),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a * b)),
            (l, r) => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot multiply {} and {}", l.type_name(), r.type_name()),
                span,
            )),
        },
        BinOp::Div => match (lhs, rhs) {
            (Value::Int(_), Value::Int(0)) => Err(RuntimeError::with_span(
                RuntimeErrorKind::DivisionByZero,
                "integer division by zero",
                span,
            )),
            (Value::Int(a), Value::Int(b)) => a.checked_div(b).map(Value::Int).ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::ArithmeticOverflow,
                    "integer division overflow",
                    span,
                )
            }),
            (Value::Float(_), Value::Float(0.0)) => Err(RuntimeError::with_span(
                RuntimeErrorKind::DivisionByZero,
                "float division by zero",
                span,
            )),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a / b)),
            (l, r) => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot divide {} and {}", l.type_name(), r.type_name()),
                span,
            )),
        },
        BinOp::Rem => match (lhs, rhs) {
            (Value::Int(_), Value::Int(0)) => Err(RuntimeError::with_span(
                RuntimeErrorKind::DivisionByZero,
                "integer remainder by zero",
                span,
            )),
            (Value::Int(a), Value::Int(b)) => a.checked_rem(b).map(Value::Int).ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::ArithmeticOverflow,
                    "integer remainder overflow",
                    span,
                )
            }),
            (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a % b)),
            (l, r) => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot compute remainder of {} and {}", l.type_name(), r.type_name()),
                span,
            )),
        },
        BinOp::Eq => Ok(Value::Bool(lhs == rhs)),
        BinOp::NotEq => Ok(Value::Bool(lhs != rhs)),
        BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
            let ord = lhs.partial_cmp_numeric(&rhs).ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::TypeError,
                    format!("cannot order {} and {}", lhs.type_name(), rhs.type_name()),
                    span,
                )
            })?;
            let b = match op {
                BinOp::Lt => ord.is_lt(),
                BinOp::LtEq => ord.is_le(),
                BinOp::Gt => ord.is_gt(),
                BinOp::GtEq => ord.is_ge(),
                _ => unreachable!(),
            };
            Ok(Value::Bool(b))
        }
        BinOp::And | BinOp::Or => unreachable!("handled with short-circuiting"),
    }
}

fn eval_builtin_method(
    recv: Value,
    method: &str,
    args: Vec<Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    match recv {
        Value::String(s) => match method {
            "len" => {
                expect_arity("String.len", 0, args.len(), span)?;
                Ok(Value::Int(s.len() as i64))
            }
            "contains" => {
                expect_arity("String.contains", 1, args.len(), span)?;
                let sub = expect_str(&args[0], "String.contains", span)?;
                Ok(Value::Bool(s.contains(sub)))
            }
            "starts_with" => {
                expect_arity("String.starts_with", 1, args.len(), span)?;
                let prefix = expect_str(&args[0], "String.starts_with", span)?;
                Ok(Value::Bool(s.starts_with(prefix)))
            }
            "trim" => {
                expect_arity("String.trim", 0, args.len(), span)?;
                Ok(Value::String(s.trim().to_string()))
            }
            "to_upper" => {
                expect_arity("String.to_upper", 0, args.len(), span)?;
                Ok(Value::String(s.to_uppercase()))
            }
            "to_lower" => {
                expect_arity("String.to_lower", 0, args.len(), span)?;
                Ok(Value::String(s.to_lowercase()))
            }
            _ => Err(RuntimeError::with_span(
                RuntimeErrorKind::UndefinedSymbol,
                format!("String has no method `{method}`"),
                span,
            )),
        },
        Value::List(mut items) => match method {
            "len" => {
                expect_arity("List.len", 0, args.len(), span)?;
                Ok(Value::Int(items.len() as i64))
            }
            "is_empty" => {
                expect_arity("List.is_empty", 0, args.len(), span)?;
                Ok(Value::Bool(items.is_empty()))
            }
            "get" => {
                expect_arity("List.get", 1, args.len(), span)?;
                let Value::Int(idx) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("List.get expects Int, found {}", args[0].type_name()),
                        span,
                    ));
                };
                if idx >= 0 && (idx as usize) < items.len() {
                    Ok(Value::Option(Some(Box::new(items[idx as usize].clone()))))
                } else {
                    Ok(Value::Option(None))
                }
            }
            "push" => {
                expect_arity("List.push", 1, args.len(), span)?;
                items.push(args.into_iter().next().unwrap());
                Ok(Value::List(items))
            }
            _ => Err(RuntimeError::with_span(
                RuntimeErrorKind::UndefinedSymbol,
                format!("List has no method `{method}`"),
                span,
            )),
        },
        Value::Map(mut map) => match method {
            "get" => {
                expect_arity("Map.get", 1, args.len(), span)?;
                let key = ValueKey::from_value(&args[0]).ok_or_else(|| {
                    RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("invalid Map key type {}", args[0].type_name()),
                        span,
                    )
                })?;
                Ok(Value::Option(map.get(&key).cloned().map(Box::new)))
            }
            "set" => {
                expect_arity("Map.set", 2, args.len(), span)?;
                let mut it = args.into_iter();
                let k_val = it.next().unwrap();
                let v_val = it.next().unwrap();
                let key = ValueKey::from_value(&k_val).ok_or_else(|| {
                    RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("invalid Map key type {}", k_val.type_name()),
                        span,
                    )
                })?;
                map.insert(key, v_val);
                Ok(Value::Map(map))
            }
            "remove" => {
                expect_arity("Map.remove", 1, args.len(), span)?;
                let key = ValueKey::from_value(&args[0]).ok_or_else(|| {
                    RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("invalid Map key type {}", args[0].type_name()),
                        span,
                    )
                })?;
                map.remove(&key);
                Ok(Value::Map(map))
            }
            "contains_key" => {
                expect_arity("Map.contains_key", 1, args.len(), span)?;
                let key = ValueKey::from_value(&args[0]).ok_or_else(|| {
                    RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("invalid Map key type {}", args[0].type_name()),
                        span,
                    )
                })?;
                Ok(Value::Bool(map.contains_key(&key)))
            }
            "len" => {
                expect_arity("Map.len", 0, args.len(), span)?;
                Ok(Value::Int(map.len() as i64))
            }
            _ => Err(RuntimeError::with_span(
                RuntimeErrorKind::UndefinedSymbol,
                format!("Map has no method `{method}`"),
                span,
            )),
        },
        other => Err(RuntimeError::with_span(
            RuntimeErrorKind::UndefinedSymbol,
            format!("type {} has no method `{method}`", other.type_name()),
            span,
        )),
    }
}

fn match_pattern(
    pattern: &Pattern,
    val: &Value,
    bindings: &mut BTreeMap<String, Binding>,
) -> bool {
    match &pattern.kind {
        PatternKind::Wildcard => true,
        PatternKind::Ident(name) => {
            if name == "None" {
                return matches!(val, Value::Option(None));
            }
            bindings.insert(
                name.clone(),
                Binding {
                    value: val.clone(),
                    mutable: false,
                },
            );
            true
        }
        PatternKind::Int(i) => matches!(val, Value::Int(v) if v == i),
        PatternKind::Bool(b) => matches!(val, Value::Bool(v) if v == b),
        PatternKind::String(s) => matches!(val, Value::String(v) if v == s),
        PatternKind::Variant { path, args } => {
            let short = path.last().map(String::as_str).unwrap_or("");
            if path.len() == 1 || (path.len() == 2 && matches!(path[0].as_str(), "Result" | "Option"))
            {
                match (short, val) {
                    ("Ok", Value::Result(Ok(inner))) if args.len() == 1 => {
                        return match_pattern(&args[0], inner, bindings);
                    }
                    ("Err", Value::Result(Err(inner))) if args.len() == 1 => {
                        return match_pattern(&args[0], inner, bindings);
                    }
                    ("Some", Value::Option(Some(inner))) if args.len() == 1 => {
                        return match_pattern(&args[0], inner, bindings);
                    }
                    ("None", Value::Option(None)) if args.is_empty() => {
                        return true;
                    }
                    ("Ok" | "Err" | "Some" | "None", _) => return false,
                    _ => {}
                }
            }
            if path.len() == 2
                && let Value::EnumVariant {
                    enum_name,
                    variant,
                    kind,
                } = val
                && enum_name == &path[0]
                && variant == &path[1]
            {
                match kind {
                    EnumVariantKind::Unit => args.is_empty(),
                    EnumVariantKind::Tuple(vals) => {
                        vals.len() == args.len()
                            && args
                                .iter()
                                .zip(vals.iter())
                                .all(|(p, v)| match_pattern(p, v, bindings))
                    }
                    EnumVariantKind::Struct(_) => false,
                }
            } else {
                false
            }
        }
        PatternKind::StructVariant {
            path,
            fields,
            has_rest: _,
        } => {
            if path.len() == 2
                && let Value::EnumVariant {
                    enum_name,
                    variant,
                    kind: EnumVariantKind::Struct(field_vals),
                } = val
                && enum_name == &path[0]
                && variant == &path[1]
            {
                for fp in fields {
                    let Some(fv) = field_vals.get(&fp.name) else {
                        return false;
                    };
                    if let Some(sub) = &fp.pattern {
                        if !match_pattern(sub, fv, bindings) {
                            return false;
                        }
                    } else {
                        bindings.insert(
                            fp.name.clone(),
                            Binding {
                                value: fv.clone(),
                                mutable: false,
                            },
                        );
                    }
                }
                true
            } else {
                false
            }
        }
    }
}

fn http_get_sync(url: &str) -> Result<String, String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("unsupported URL scheme (expected http://): `{url}`"))?;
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
    let addr: SocketAddr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("failed to resolve `{addr_str}`: {e}"))?
        .next()
        .ok_or_else(|| format!("no socket address found for `{addr_str}`"))?;

    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("TCP connect failed for `{addr}`: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("failed writing HTTP request: {e}"))?;
    let _ = stream.flush();

    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed reading HTTP response: {e}"))?;
    let raw = String::from_utf8_lossy(&buf);
    if let Some(idx) = raw.find("\r\n\r\n") {
        Ok(raw[idx + 4..].to_string())
    } else if let Some(idx) = raw.find("\n\n") {
        Ok(raw[idx + 2..].to_string())
    } else {
        Err("malformed HTTP response (missing header separator)".to_string())
    }
}

fn http_respond_once_sync(port: i64, status: i64, body: &str) -> Result<String, String> {
    if !(1..=65535).contains(&port) {
        return Err(format!("invalid port {port} (must be 1..=65535)"));
    }
    let listener = TcpListener::bind(("127.0.0.1", port as u16))
        .map_err(|e| format!("failed to bind 127.0.0.1:{port}: {e}"))?;
    let (mut stream, _) = listener
        .accept()
        .map_err(|e| format!("accept failed on port {port}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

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
    let first_line = req_text.lines().next().unwrap_or("").trim().to_string();

    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    };

    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(resp.as_bytes())
        .map_err(|e| format!("failed writing HTTP response: {e}"))?;
    let _ = stream.flush();
    Ok(first_line)
}
