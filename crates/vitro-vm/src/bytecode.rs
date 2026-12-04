use std::collections::BTreeMap;
use std::sync::Arc;

use vitro_syntax::ast::ElseBranch;
use vitro_syntax::{
    BinOp, Block, Expr, ExprKind, FnDecl, MockDecl, Span, Stmt, TypeExpr, UnaryOp,
};

use crate::debug::debug_vars_from_slots;
use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::value::{Binding, ClosureValue, Value, ValueKey};
use crate::vm::{Flow, Vm, eval_binary_op};

#[derive(Debug, Clone)]
pub enum ConstVal {
    Int(i64),
    Float(f64),
    String(String),
    Bool(bool),
    Unit,
    NoneVal,
}

impl ConstVal {
    fn to_value(&self) -> Value {
        match self {
            ConstVal::Int(i) => Value::Int(*i),
            ConstVal::Float(f) => Value::Float(*f),
            ConstVal::String(s) => Value::String(s.clone()),
            ConstVal::Bool(b) => Value::Bool(*b),
            ConstVal::Unit => Value::Unit,
            ConstVal::NoneVal => Value::Option(None),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Op {
    Const(u32),
    LoadLocal(u16),
    LoadGlobalIdent(String),
    StoreLocal(u16),
    InitLocal(u16),
    InitLocalRefined(u16, TypeExpr),
    Pop,
    Dup,
    Bin(BinOp),
    Neg,
    Not,
    Jump(u32),
    JumpIfFalse(u32),
    JumpIfTrue(u32),
    Return,
    Try,
    Await,
    MakeList(u32),
    MakeRange {
        has_start: bool,
        has_end: bool,
        inclusive: bool,
    },
    Field(String),
    Index,
    ListPushLocal(u16),
    MapSetLocal(u16),
    MapRemoveLocal(u16),
    IterInit(u32),
    IterNext {
        var_slot: u16,
        cleanup_ip: u32,
    },
    IterPop,
    CallLocal {
        slot: u16,
        argc: u16,
    },
    CallBuiltinOrFn {
        name: String,
        argc: u16,
    },
    CallPath {
        segments: Vec<String>,
        argc: u16,
    },
    CallCapIdent {
        target: String,
        method: String,
        type_args: Vec<TypeExpr>,
        argc: u16,
    },
    CallMethod {
        method: String,
        argc: u16,
    },
    CallIndirect(u16),
    MakeClosure {
        params: Vec<String>,
        body: Box<Expr>,
        live_scopes: Vec<Vec<u16>>,
    },
    InstallMock(MockDecl),
    EvalAstExpr {
        expr: Box<Expr>,
        live_scopes: Vec<Vec<u16>>,
        break_ip: Option<u32>,
        continue_ip: Option<u32>,
    },
}

#[derive(Debug, Clone)]
pub struct CompiledFn {
    pub name: String,
    pub span: Span,
    pub has_self: bool,
    pub param_slots: Vec<u16>,
    pub num_locals: usize,
    pub slot_names: Vec<String>,
    pub slot_mutable: Vec<bool>,
    pub consts: Vec<ConstVal>,
    pub code: Vec<Op>,
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone)]
enum LoopKind {
    While {
        continue_ip: u32,
        break_jumps: Vec<usize>,
        ast_break_patches: Vec<usize>,
    },
    For {
        continue_ip: u32,
        break_jumps: Vec<usize>,
        continue_jumps: Vec<usize>,
        ast_break_patches: Vec<usize>,
        ast_continue_patches: Vec<usize>,
    },
}

struct Compiler {
    slot_names: Vec<String>,
    slot_mutable: Vec<bool>,
    scopes: Vec<Vec<(String, u16)>>,
    consts: Vec<ConstVal>,
    code: Vec<Op>,
    spans: Vec<Span>,
    loops: Vec<LoopKind>,
}

impl Compiler {
    fn new() -> Self {
        Self {
            slot_names: Vec::new(),
            slot_mutable: Vec::new(),
            scopes: vec![Vec::new()],
            consts: Vec::new(),
            code: Vec::new(),
            spans: Vec::new(),
            loops: Vec::new(),
        }
    }

    fn alloc_slot(&mut self, name: String, mutable: bool) -> u16 {
        let idx = self.slot_names.len() as u16;
        self.slot_names.push(name.clone());
        self.slot_mutable.push(mutable);
        if let Some(top) = self.scopes.last_mut() {
            top.push((name, idx));
        }
        idx
    }

    fn push_scope(&mut self) {
        self.scopes.push(Vec::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn lookup_local(&self, name: &str) -> Option<u16> {
        for scope in self.scopes.iter().rev() {
            for (n, idx) in scope.iter().rev() {
                if n == name {
                    return Some(*idx);
                }
            }
        }
        None
    }

    fn live_scopes(&self) -> Vec<Vec<u16>> {
        self.scopes
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.iter().map(|(_, idx)| *idx).collect())
            .collect()
    }

    fn add_const(&mut self, c: ConstVal) -> u32 {
        let idx = self.consts.len() as u32;
        self.consts.push(c);
        idx
    }

    fn emit(&mut self, op: Op, span: Span) -> usize {
        let idx = self.code.len();
        self.code.push(op);
        self.spans.push(span);
        idx
    }

    fn cur_ip(&self) -> u32 {
        self.code.len() as u32
    }

    fn patch_jump(&mut self, op_idx: usize, target_ip: u32) {
        match &mut self.code[op_idx] {
            Op::Jump(t)
            | Op::JumpIfFalse(t)
            | Op::JumpIfTrue(t)
            | Op::IterInit(t) => *t = target_ip,
            Op::IterNext { cleanup_ip, .. } => *cleanup_ip = target_ip,
            _ => unreachable!("attempted to patch non-jump opcode"),
        }
    }

    fn compile_block(&mut self, block: &Block) {
        self.push_scope();
        for stmt in &block.stmts {
            self.compile_stmt(stmt);
        }
        if let Some(tail) = &block.tail {
            self.compile_expr(tail);
        } else {
            let c = self.add_const(ConstVal::Unit);
            self.emit(Op::Const(c), block.span);
        }
        self.pop_scope();
    }

    fn compile_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                ty,
                value,
                span,
            } => {
                self.compile_expr(value);
                let slot = self.alloc_slot(name.clone(), *mutable);
                if let Some(ty_expr) = ty {
                    self.emit(Op::InitLocalRefined(slot, ty_expr.clone()), *span);
                } else {
                    self.emit(Op::InitLocal(slot), *span);
                }
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                if let Some(slot) = self.lookup_local(target)
                    && let ExprKind::MethodCall {
                        receiver,
                        method,
                        type_args,
                        args,
                    } = &value.kind
                    && type_args.is_empty()
                    && let ExprKind::Ident(recv_name) = &receiver.kind
                    && recv_name == target
                {
                    if method == "push" && args.len() == 1 {
                        self.compile_expr(&args[0]);
                        self.emit(Op::ListPushLocal(slot), *span);
                        return;
                    }
                    if method == "set" && args.len() == 2 {
                        self.compile_expr(&args[0]);
                        self.compile_expr(&args[1]);
                        self.emit(Op::MapSetLocal(slot), *span);
                        return;
                    }
                    if method == "remove" && args.len() == 1 {
                        self.compile_expr(&args[0]);
                        self.emit(Op::MapRemoveLocal(slot), *span);
                        return;
                    }
                }
                self.compile_expr(value);
                if let Some(slot) = self.lookup_local(target) {
                    self.emit(Op::StoreLocal(slot), *span);
                } else {
                    // Preserve exact undefined variable diagnostic via AST fallback.
                    self.emit(Op::Pop, *span);
                    self.compile_ast_fallback(
                        &Expr {
                            kind: ExprKind::Block(Block {
                                stmts: vec![stmt.clone()],
                                tail: None,
                                span: *span,
                            }),
                            span: *span,
                        },
                        *span,
                    );
                    self.emit(Op::Pop, *span);
                }
            }
            Stmt::Return { value, span } => {
                if let Some(expr) = value {
                    self.compile_expr(expr);
                } else {
                    let c = self.add_const(ConstVal::Unit);
                    self.emit(Op::Const(c), *span);
                }
                self.emit(Op::Return, *span);
            }
            Stmt::Mock(mock) => {
                self.emit(Op::InstallMock(mock.clone()), mock.span);
            }
            Stmt::Expr { expr, span, .. } => {
                self.compile_expr(expr);
                self.emit(Op::Pop, *span);
            }
        }
    }

    fn compile_ast_fallback(&mut self, expr: &Expr, span: Span) {
        let live_scopes = self.live_scopes();
        let continue_ip = self.loops.last().map(|l| match l {
            LoopKind::While { continue_ip, .. } | LoopKind::For { continue_ip, .. } => *continue_ip,
        });
        let idx = self.emit(
            Op::EvalAstExpr {
                expr: Box::new(expr.clone()),
                live_scopes,
                break_ip: None,
                continue_ip,
            },
            span,
        );
        if let Some(loop_ctx) = self.loops.last_mut() {
            match loop_ctx {
                LoopKind::While {
                    ast_break_patches, ..
                } => ast_break_patches.push(idx),
                LoopKind::For {
                    ast_break_patches,
                    ast_continue_patches,
                    ..
                } => {
                    ast_break_patches.push(idx);
                    ast_continue_patches.push(idx);
                }
            }
        }
    }

    fn compile_expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Int(i) => {
                let c = self.add_const(ConstVal::Int(*i));
                self.emit(Op::Const(c), expr.span);
            }
            ExprKind::Float(f) => {
                let c = self.add_const(ConstVal::Float(*f));
                self.emit(Op::Const(c), expr.span);
            }
            ExprKind::String(s) => {
                let c = self.add_const(ConstVal::String(s.clone()));
                self.emit(Op::Const(c), expr.span);
            }
            ExprKind::Bool(b) => {
                let c = self.add_const(ConstVal::Bool(*b));
                self.emit(Op::Const(c), expr.span);
            }
            ExprKind::Unit => {
                let c = self.add_const(ConstVal::Unit);
                self.emit(Op::Const(c), expr.span);
            }
            ExprKind::Ident(name) => {
                if name == "None" {
                    let c = self.add_const(ConstVal::NoneVal);
                    self.emit(Op::Const(c), expr.span);
                } else if let Some(slot) = self.lookup_local(name) {
                    self.emit(Op::LoadLocal(slot), expr.span);
                } else {
                    self.emit(Op::LoadGlobalIdent(name.clone()), expr.span);
                }
            }
            ExprKind::Binary { op, left, right } => match op {
                BinOp::And => {
                    self.compile_expr(left);
                    self.emit(Op::Dup, expr.span);
                    let jfalse = self.emit(Op::JumpIfFalse(0), expr.span);
                    self.emit(Op::Pop, expr.span);
                    self.compile_expr(right);
                    let end_ip = self.cur_ip();
                    self.patch_jump(jfalse, end_ip);
                }
                BinOp::Or => {
                    self.compile_expr(left);
                    self.emit(Op::Dup, expr.span);
                    let jtrue = self.emit(Op::JumpIfTrue(0), expr.span);
                    self.emit(Op::Pop, expr.span);
                    self.compile_expr(right);
                    let end_ip = self.cur_ip();
                    self.patch_jump(jtrue, end_ip);
                }
                other => {
                    self.compile_expr(left);
                    self.compile_expr(right);
                    self.emit(Op::Bin(*other), expr.span);
                }
            },
            ExprKind::Unary { op, expr: inner } => {
                self.compile_expr(inner);
                match op {
                    UnaryOp::Neg => {
                        self.emit(Op::Neg, expr.span);
                    }
                    UnaryOp::Not => {
                        self.emit(Op::Not, expr.span);
                    }
                }
            }
            ExprKind::Field { object, field } => {
                self.compile_expr(object);
                self.emit(Op::Field(field.clone()), expr.span);
            }
            ExprKind::Index { target, index } => {
                self.compile_expr(target);
                self.compile_expr(index);
                self.emit(Op::Index, expr.span);
            }
            ExprKind::ListLit(items) => {
                for item in items {
                    self.compile_expr(item);
                }
                self.emit(Op::MakeList(items.len() as u32), expr.span);
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                if let Some(s) = start {
                    self.compile_expr(s);
                }
                if let Some(e) = end {
                    self.compile_expr(e);
                }
                self.emit(
                    Op::MakeRange {
                        has_start: start.is_some(),
                        has_end: end.is_some(),
                        inclusive: *inclusive,
                    },
                    expr.span,
                );
            }
            ExprKind::Try(inner) => {
                self.compile_expr(inner);
                self.emit(Op::Try, expr.span);
            }
            ExprKind::Await(inner) => {
                self.compile_expr(inner);
                self.emit(Op::Await, expr.span);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.compile_expr(cond);
                let jfalse = self.emit(Op::JumpIfFalse(0), expr.span);
                self.compile_block(then_branch);
                if let Some(else_br) = else_branch {
                    let jend = self.emit(Op::Jump(0), expr.span);
                    let else_ip = self.cur_ip();
                    self.patch_jump(jfalse, else_ip);
                    match else_br {
                        ElseBranch::Block(blk) => self.compile_block(blk),
                        ElseBranch::If(if_expr) => self.compile_expr(if_expr),
                    }
                    let end_ip = self.cur_ip();
                    self.patch_jump(jend, end_ip);
                } else {
                    let jend = self.emit(Op::Jump(0), expr.span);
                    let else_ip = self.cur_ip();
                    self.patch_jump(jfalse, else_ip);
                    let c = self.add_const(ConstVal::Unit);
                    self.emit(Op::Const(c), expr.span);
                    let end_ip = self.cur_ip();
                    self.patch_jump(jend, end_ip);
                }
            }
            ExprKind::While { cond, body } => {
                let cond_ip = self.cur_ip();
                self.compile_expr(cond);
                let jfalse = self.emit(Op::JumpIfFalse(0), expr.span);
                self.loops.push(LoopKind::While {
                    continue_ip: cond_ip,
                    break_jumps: Vec::new(),
                    ast_break_patches: Vec::new(),
                });
                self.compile_block(body);
                self.emit(Op::Pop, body.span);
                self.emit(Op::Jump(cond_ip), expr.span);
                let after_ip = self.cur_ip();
                self.patch_jump(jfalse, after_ip);
                if let Some(LoopKind::While {
                    break_jumps,
                    ast_break_patches,
                    ..
                }) = self.loops.pop()
                {
                    for idx in break_jumps {
                        self.patch_jump(idx, after_ip);
                    }
                    for idx in ast_break_patches {
                        if let Op::EvalAstExpr { break_ip, .. } = &mut self.code[idx] {
                            *break_ip = Some(after_ip);
                        }
                    }
                }
                let c = self.add_const(ConstVal::Unit);
                self.emit(Op::Const(c), expr.span);
            }
            ExprKind::For { var, iter, body } => {
                self.compile_expr(iter);
                let init_jump = self.emit(Op::IterInit(0), expr.span);
                let loop_head = self.cur_ip();
                self.push_scope();
                let var_slot = self.alloc_slot(var.clone(), false);
                let next_jump = self.emit(
                    Op::IterNext {
                        var_slot,
                        cleanup_ip: 0,
                    },
                    expr.span,
                );
                self.loops.push(LoopKind::For {
                    continue_ip: loop_head,
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                    ast_break_patches: Vec::new(),
                    ast_continue_patches: Vec::new(),
                });
                self.compile_block(body);
                self.emit(Op::Pop, body.span);
                self.emit(Op::Jump(loop_head), expr.span);
                self.pop_scope();

                let cleanup_ip = self.cur_ip();
                self.emit(Op::IterPop, expr.span);
                let after_ip = self.cur_ip();

                self.patch_jump(init_jump, after_ip);
                self.patch_jump(next_jump, cleanup_ip);
                if let Some(LoopKind::For {
                    continue_ip,
                    break_jumps,
                    continue_jumps,
                    ast_break_patches,
                    ast_continue_patches,
                }) = self.loops.pop()
                {
                    for idx in break_jumps {
                        self.patch_jump(idx, cleanup_ip);
                    }
                    for idx in continue_jumps {
                        self.patch_jump(idx, continue_ip);
                    }
                    for idx in ast_break_patches {
                        if let Op::EvalAstExpr { break_ip, .. } = &mut self.code[idx] {
                            *break_ip = Some(cleanup_ip);
                        }
                    }
                    for idx in ast_continue_patches {
                        if let Op::EvalAstExpr {
                            continue_ip: cip, ..
                        } = &mut self.code[idx]
                        {
                            *cip = Some(continue_ip);
                        }
                    }
                }
                let c = self.add_const(ConstVal::Unit);
                self.emit(Op::Const(c), expr.span);
            }
            ExprKind::Break => {
                if !self.loops.is_empty() {
                    let jump_idx = self.emit(Op::Jump(0), expr.span);
                    if let Some(loop_ctx) = self.loops.last_mut() {
                        match loop_ctx {
                            LoopKind::While { break_jumps, .. }
                            | LoopKind::For { break_jumps, .. } => break_jumps.push(jump_idx),
                        }
                    }
                    let c = self.add_const(ConstVal::Unit);
                    self.emit(Op::Const(c), expr.span);
                } else {
                    self.compile_ast_fallback(expr, expr.span);
                }
            }
            ExprKind::Continue => {
                if !self.loops.is_empty() {
                    let target = match self.loops.last().unwrap() {
                        LoopKind::While { continue_ip, .. } | LoopKind::For { continue_ip, .. } => {
                            *continue_ip
                        }
                    };
                    self.emit(Op::Jump(target), expr.span);
                    let c = self.add_const(ConstVal::Unit);
                    self.emit(Op::Const(c), expr.span);
                } else {
                    self.compile_ast_fallback(expr, expr.span);
                }
            }
            ExprKind::Block(block) => {
                self.compile_block(block);
            }
            ExprKind::Call { callee, args } => {
                for arg in args {
                    self.compile_expr(arg);
                }
                let argc = args.len() as u16;
                match &callee.kind {
                    ExprKind::Ident(name) => {
                        if let Some(slot) = self.lookup_local(name) {
                            self.emit(Op::CallLocal { slot, argc }, expr.span);
                        } else {
                            self.emit(
                                Op::CallBuiltinOrFn {
                                    name: name.clone(),
                                    argc,
                                },
                                expr.span,
                            );
                        }
                    }
                    ExprKind::Path(segments) => {
                        self.emit(
                            Op::CallPath {
                                segments: segments.clone(),
                                argc,
                            },
                            expr.span,
                        );
                    }
                    _ => {
                        self.compile_expr(callee);
                        self.emit(Op::CallIndirect(argc), expr.span);
                    }
                }
            }
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
                args,
            } => {
                if let ExprKind::Ident(cap_name) = &receiver.kind
                    && cap_name != "None"
                    && self.lookup_local(cap_name).is_none()
                {
                    for arg in args {
                        self.compile_expr(arg);
                    }
                    self.emit(
                        Op::CallCapIdent {
                            target: cap_name.clone(),
                            method: method.clone(),
                            type_args: type_args.clone(),
                            argc: args.len() as u16,
                        },
                        expr.span,
                    );
                } else {
                    self.compile_expr(receiver);
                    for arg in args {
                        self.compile_expr(arg);
                    }
                    self.emit(
                        Op::CallMethod {
                            method: method.clone(),
                            argc: args.len() as u16,
                        },
                        expr.span,
                    );
                }
            }
            ExprKind::Closure { params, body } => {
                let live_scopes = self.live_scopes();
                self.emit(
                    Op::MakeClosure {
                        params: params.iter().map(|p| p.name.clone()).collect(),
                        body: body.clone(),
                        live_scopes,
                    },
                    expr.span,
                );
            }
            ExprKind::Path(_) | ExprKind::Match { .. } | ExprKind::StructLit { .. } => {
                self.compile_ast_fallback(expr, expr.span);
            }
        }
    }
}

pub fn compile_fn_decl(func: &FnDecl, has_self: bool) -> CompiledFn {
    let mut c = Compiler::new();
    if has_self {
        c.alloc_slot("self".to_string(), false);
    }
    let mut param_slots = Vec::with_capacity(func.params.len());
    for param in &func.params {
        param_slots.push(c.alloc_slot(param.name.clone(), false));
    }
    c.compile_block(&func.body);
    c.emit(Op::Return, func.span);
    CompiledFn {
        name: func.name.clone(),
        span: func.span,
        has_self,
        param_slots,
        num_locals: c.slot_names.len(),
        slot_names: c.slot_names,
        slot_mutable: c.slot_mutable,
        consts: c.consts,
        code: c.code,
        spans: c.spans,
    }
}

enum IterState {
    Range {
        cur: i64,
        end: i64,
        inclusive: bool,
    },
    List {
        items: Arc<Vec<Value>>,
        idx: usize,
    },
}

pub(crate) fn exec_compiled_fn(
    vm: &mut Vm,
    mod_idx: usize,
    compiled: &CompiledFn,
    self_val: Option<Value>,
    args: Vec<Value>,
) -> Result<Value, RuntimeError> {
    let mut locals = vec![Value::Unit; compiled.num_locals];
    let debug_enabled = vm.debugger.is_some();
    let mut slot_initialized = if debug_enabled {
        vec![false; compiled.num_locals]
    } else {
        Vec::new()
    };
    if compiled.has_self
        && let Some(sv) = self_val
    {
        locals[0] = sv;
        if debug_enabled {
            slot_initialized[0] = true;
        }
    }
    for (slot, val) in compiled.param_slots.iter().zip(args) {
        locals[*slot as usize] = val;
        if debug_enabled {
            slot_initialized[*slot as usize] = true;
        }
    }

    let mut stack: Vec<Value> = Vec::with_capacity(16);
    let mut iter_stack: Vec<IterState> = Vec::with_capacity(4);
    let mut ip: usize = 0;
    let mut last_debug_line: usize = 0;

    while ip < compiled.code.len() {
        let span = compiled.spans[ip];
        vm.steps += 1;
        if vm.steps > vm.max_steps {
            return Err(RuntimeError::with_span(
                RuntimeErrorKind::StepLimitExceeded,
                format!("VM step limit ({}) exceeded", vm.max_steps),
                span,
            ));
        }

        if debug_enabled
            && span.line > 0
            && span.line != last_debug_line
            && !matches!(
                &compiled.code[ip],
                Op::Return | Op::Jump(_) | Op::Pop | Op::IterPop
            )
            && !(ip + 2 == compiled.code.len()
                && matches!(&compiled.code[ip], Op::Const(cidx) if matches!(compiled.consts[*cidx as usize], ConstVal::Unit)))
        {
            last_debug_line = span.line;
            let vars = debug_vars_from_slots(&compiled.slot_names, &locals, &slot_initialized);
            vm.debug_checkpoint_locals(span, vars)?;
        }

        match &compiled.code[ip] {
            Op::Const(idx) => {
                stack.push(compiled.consts[*idx as usize].to_value());
                ip += 1;
            }
            Op::LoadLocal(slot) => {
                stack.push(locals[*slot as usize].clone());
                ip += 1;
            }
            Op::LoadGlobalIdent(name) => {
                let val = vm.eval_global_ident(name, span)?;
                stack.push(val);
                ip += 1;
            }
            Op::StoreLocal(slot) => {
                let slot_idx = *slot as usize;
                if !compiled.slot_mutable[slot_idx] {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "cannot assign to immutable variable `{}`",
                            compiled.slot_names[slot_idx]
                        ),
                        span,
                    ));
                }
                locals[slot_idx] = stack.pop().unwrap();
                ip += 1;
            }
            Op::InitLocal(slot) => {
                locals[*slot as usize] = stack.pop().unwrap();
                if debug_enabled {
                    slot_initialized[*slot as usize] = true;
                }
                ip += 1;
            }
            Op::InitLocalRefined(slot, ty_expr) => {
                let val = stack.pop().unwrap();
                let empty_subst = std::collections::HashMap::new();
                vm.check_type_refinement_in_module(ty_expr, &val, Some(span), mod_idx, &empty_subst)?;
                locals[*slot as usize] = val;
                if debug_enabled {
                    slot_initialized[*slot as usize] = true;
                }
                ip += 1;
            }
            Op::Pop => {
                stack.pop();
                ip += 1;
            }
            Op::Dup => {
                let top = stack.last().unwrap().clone();
                stack.push(top);
                ip += 1;
            }
            Op::Bin(op) => {
                let rhs = stack.pop().unwrap();
                let lhs = stack.pop().unwrap();
                let res = eval_binary_op(*op, lhs, rhs, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::Neg => {
                let val = stack.pop().unwrap();
                let res = eval_unary_op_bc(UnaryOp::Neg, val, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::Not => {
                let val = stack.pop().unwrap();
                let res = eval_unary_op_bc(UnaryOp::Not, val, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::Jump(target) => {
                ip = *target as usize;
            }
            Op::JumpIfFalse(target) => match stack.pop().unwrap() {
                Value::Bool(false) => ip = *target as usize,
                Value::Bool(true) => ip += 1,
                other => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("condition must be Bool, found {}", other.type_name()),
                        span,
                    ));
                }
            },
            Op::JumpIfTrue(target) => match stack.pop().unwrap() {
                Value::Bool(true) => ip = *target as usize,
                Value::Bool(false) => ip += 1,
                other => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("logical operator requires Bool, found {}", other.type_name()),
                        span,
                    ));
                }
            },
            Op::Return => {
                return Ok(stack.pop().unwrap_or(Value::Unit));
            }
            Op::Try => match stack.pop().unwrap() {
                Value::Result(Ok(v)) | Value::Option(Some(v)) => {
                    stack.push(*v);
                    ip += 1;
                }
                Value::Result(Err(err)) => return Ok(Value::Result(Err(err))),
                Value::Option(None) => return Ok(Value::Option(None)),
                other => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("`?` requires Result or Option, found {}", other.type_name()),
                        span,
                    ));
                }
            },
            Op::Await => match stack.pop().unwrap() {
                Value::Future(fut) => {
                    stack.push(fut.await_val()?);
                    ip += 1;
                }
                other => {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("`.await` requires Future, found {}", other.type_name()),
                        span,
                    ));
                }
            },
            Op::MakeList(count) => {
                let n = *count as usize;
                let start = stack.len() - n;
                let items: Vec<Value> = stack.drain(start..).collect();
                stack.push(Value::list(items));
                ip += 1;
            }
            Op::MakeRange {
                has_start,
                has_end,
                inclusive,
            } => {
                let end = if *has_end {
                    match stack.pop().unwrap() {
                        Value::Int(n) => Some(n),
                        other => {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("range end must be Int, found {}", other.type_name()),
                                span,
                            ));
                        }
                    }
                } else {
                    None
                };
                let start = if *has_start {
                    match stack.pop().unwrap() {
                        Value::Int(n) => Some(n),
                        other => {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("range start must be Int, found {}", other.type_name()),
                                span,
                            ));
                        }
                    }
                } else {
                    None
                };
                stack.push(Value::Range {
                    start,
                    end,
                    inclusive: *inclusive,
                });
                ip += 1;
            }
            Op::Field(field) => {
                let obj = stack.pop().unwrap();
                let res = vm.eval_field_access(obj, field, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::Index => {
                let index = stack.pop().unwrap();
                let target = stack.pop().unwrap();
                let res = vm.eval_index_access(target, index, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::ListPushLocal(slot) => {
                let slot_idx = *slot as usize;
                let arg = stack.pop().unwrap();
                if !compiled.slot_mutable[slot_idx] {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "cannot assign to immutable variable `{}`",
                            compiled.slot_names[slot_idx]
                        ),
                        span,
                    ));
                }
                let prev = std::mem::replace(&mut locals[slot_idx], Value::Unit);
                match prev {
                    Value::List(mut list) => {
                        Arc::make_mut(&mut list).push(arg);
                        locals[slot_idx] = Value::List(list);
                    }
                    Value::Bytes(mut bytes) => match arg {
                        Value::Int(b) => {
                            Arc::make_mut(&mut bytes).push((b & 0xff) as u8);
                            locals[slot_idx] = Value::Bytes(bytes);
                        }
                        other => {
                            locals[slot_idx] = Value::Bytes(bytes);
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("Bytes.push expects Int, found {}", other.type_name()),
                                span,
                            ));
                        }
                    },
                    other => match vm.eval_method_or_builtin_pub(other.clone(), "push", vec![arg], span) {
                        Ok(new_val) => locals[slot_idx] = new_val,
                        Err(err) => {
                            locals[slot_idx] = other;
                            return Err(err);
                        }
                    },
                }
                ip += 1;
            }
            Op::MapSetLocal(slot) => {
                let slot_idx = *slot as usize;
                let v_val = stack.pop().unwrap();
                let k_val = stack.pop().unwrap();
                if !compiled.slot_mutable[slot_idx] {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "cannot assign to immutable variable `{}`",
                            compiled.slot_names[slot_idx]
                        ),
                        span,
                    ));
                }
                let prev = std::mem::replace(&mut locals[slot_idx], Value::Unit);
                match prev {
                    Value::Map(mut map) => {
                        let Some(key) = ValueKey::from_value(&k_val) else {
                            let kt = k_val.type_name().to_string();
                            locals[slot_idx] = Value::Map(map);
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("invalid Map key type {kt}"),
                                span,
                            ));
                        };
                        Arc::make_mut(&mut map).insert(key, v_val);
                        locals[slot_idx] = Value::Map(map);
                    }
                    other => match vm.eval_method_or_builtin_pub(
                        other.clone(),
                        "set",
                        vec![k_val, v_val],
                        span,
                    ) {
                        Ok(new_val) => locals[slot_idx] = new_val,
                        Err(err) => {
                            locals[slot_idx] = other;
                            return Err(err);
                        }
                    },
                }
                ip += 1;
            }
            Op::MapRemoveLocal(slot) => {
                let slot_idx = *slot as usize;
                let k_val = stack.pop().unwrap();
                if !compiled.slot_mutable[slot_idx] {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "cannot assign to immutable variable `{}`",
                            compiled.slot_names[slot_idx]
                        ),
                        span,
                    ));
                }
                let prev = std::mem::replace(&mut locals[slot_idx], Value::Unit);
                match prev {
                    Value::Map(mut map) => {
                        let Some(key) = ValueKey::from_value(&k_val) else {
                            let kt = k_val.type_name().to_string();
                            locals[slot_idx] = Value::Map(map);
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!("invalid Map key type {kt}"),
                                span,
                            ));
                        };
                        Arc::make_mut(&mut map).remove(&key);
                        locals[slot_idx] = Value::Map(map);
                    }
                    other => {
                        match vm.eval_method_or_builtin_pub(other.clone(), "remove", vec![k_val], span)
                        {
                            Ok(new_val) => locals[slot_idx] = new_val,
                            Err(err) => {
                                locals[slot_idx] = other;
                                return Err(err);
                            }
                        }
                    }
                }
                ip += 1;
            }
            Op::IterInit(after_ip) => {
                let iter_val = stack.pop().unwrap();
                match iter_val {
                    Value::List(items) => {
                        if items.is_empty() {
                            ip = *after_ip as usize;
                        } else {
                            iter_stack.push(IterState::List { items, idx: 0 });
                            ip += 1;
                        }
                    }
                    Value::Range {
                        start: Some(lo),
                        end: Some(hi),
                        inclusive,
                    } => {
                        let empty = if inclusive { lo > hi } else { lo >= hi };
                        if empty {
                            ip = *after_ip as usize;
                        } else {
                            iter_stack.push(IterState::Range {
                                cur: lo,
                                end: hi,
                                inclusive,
                            });
                            ip += 1;
                        }
                    }
                    Value::Range { .. } => {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            "`for` range requires explicit start and end",
                            span,
                        ));
                    }
                    other => {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!("`for` requires List or Range, found {}", other.type_name()),
                            span,
                        ));
                    }
                }
            }
            Op::IterNext {
                var_slot,
                cleanup_ip,
            } => {
                let next_val = match iter_stack.last_mut().expect("active iter") {
                    IterState::Range {
                        cur,
                        end,
                        inclusive,
                    } => {
                        let has = if *inclusive { *cur <= *end } else { *cur < *end };
                        if has {
                            let v = *cur;
                            *cur += 1;
                            Some(Value::Int(v))
                        } else {
                            None
                        }
                    }
                    IterState::List { items, idx } => {
                        if *idx < items.len() {
                            let v = items[*idx].clone();
                            *idx += 1;
                            Some(v)
                        } else {
                            None
                        }
                    }
                };
                if let Some(v) = next_val {
                    locals[*var_slot as usize] = v;
                    if debug_enabled {
                        slot_initialized[*var_slot as usize] = true;
                    }
                    ip += 1;
                } else {
                    ip = *cleanup_ip as usize;
                }
            }
            Op::IterPop => {
                iter_stack.pop();
                ip += 1;
            }
            Op::CallLocal { slot, argc } => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                let callee = locals[*slot as usize].clone();
                if debug_enabled {
                    let vars =
                        debug_vars_from_slots(&compiled.slot_names, &locals, &slot_initialized);
                    vm.update_top_debug_frame(span, vars);
                }
                let res = vm.invoke_callable_pub(callee, args, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::CallBuiltinOrFn { name, argc } => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                if debug_enabled {
                    let vars =
                        debug_vars_from_slots(&compiled.slot_names, &locals, &slot_initialized);
                    vm.update_top_debug_frame(span, vars);
                }
                let res = vm.eval_call_named_or_builtin(name, args, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::CallPath { segments, argc } => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                if debug_enabled {
                    let vars =
                        debug_vars_from_slots(&compiled.slot_names, &locals, &slot_initialized);
                    vm.update_top_debug_frame(span, vars);
                }
                let res = vm.eval_call_path(segments, args, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::CallCapIdent {
                target,
                method,
                type_args,
                argc,
            } => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                if debug_enabled {
                    let vars =
                        debug_vars_from_slots(&compiled.slot_names, &locals, &slot_initialized);
                    vm.update_top_debug_frame(span, vars);
                }
                if let Some(res) = vm.try_eval_cap_ident_call(target, method, type_args, &args, span)? {
                    stack.push(res);
                } else {
                    let recv = vm.eval_global_ident(target, span)?;
                    let res = vm.eval_method_or_builtin_pub(recv, method, args, span)?;
                    stack.push(res);
                }
                ip += 1;
            }
            Op::CallMethod { method, argc } => {
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                let recv = stack.pop().unwrap();
                if debug_enabled {
                    let vars =
                        debug_vars_from_slots(&compiled.slot_names, &locals, &slot_initialized);
                    vm.update_top_debug_frame(span, vars);
                }
                let res = vm.eval_method_or_builtin_pub(recv, method, args, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::CallIndirect(argc) => {
                let callee = stack.pop().unwrap();
                let n = *argc as usize;
                let start = stack.len() - n;
                let args: Vec<Value> = stack.drain(start..).collect();
                if debug_enabled {
                    let vars =
                        debug_vars_from_slots(&compiled.slot_names, &locals, &slot_initialized);
                    vm.update_top_debug_frame(span, vars);
                }
                let res = vm.invoke_callable_pub(callee, args, span)?;
                stack.push(res);
                ip += 1;
            }
            Op::MakeClosure {
                params,
                body,
                live_scopes,
            } => {
                let env = build_scopes_from_slots(compiled, &locals, live_scopes);
                stack.push(Value::Closure(ClosureValue {
                    params: params.clone(),
                    body: (**body).clone(),
                    env,
                    module_idx: vm.current_module_idx,
                }));
                ip += 1;
            }
            Op::InstallMock(mock) => {
                vm.install_mock_decl(mock);
                ip += 1;
            }
            Op::EvalAstExpr {
                expr,
                live_scopes,
                break_ip,
                continue_ip,
            } => {
                let mut scopes = build_scopes_from_slots(compiled, &locals, live_scopes);
                let (val, flow) = vm.eval_expr_raw(expr, &mut scopes)?;
                sync_slots_from_scopes(compiled, &mut locals, live_scopes, &scopes);
                match flow {
                    Flow::None => {
                        stack.push(val);
                        ip += 1;
                    }
                    Flow::Return(v) => return Ok(*v),
                    Flow::Break => {
                        if let Some(bip) = break_ip {
                            ip = *bip as usize;
                        } else {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::ControlFlowError,
                                "unexpected `break` outside loop",
                                span,
                            ));
                        }
                    }
                    Flow::Continue => {
                        if let Some(cip) = continue_ip {
                            ip = *cip as usize;
                        } else {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::ControlFlowError,
                                "unexpected `continue` outside loop",
                                span,
                            ));
                        }
                    }
                }
            }
        }
    }

    Ok(Value::Unit)
}

fn build_scopes_from_slots(
    compiled: &CompiledFn,
    locals: &[Value],
    live_scopes: &[Vec<u16>],
) -> Vec<BTreeMap<String, Binding>> {
    let mut out = Vec::with_capacity(live_scopes.len().max(1));
    for slots in live_scopes {
        let mut map = BTreeMap::new();
        for &slot in slots {
            let s = slot as usize;
            map.insert(
                compiled.slot_names[s].clone(),
                Binding {
                    value: locals[s].clone(),
                    mutable: compiled.slot_mutable[s],
                },
            );
        }
        out.push(map);
    }
    if out.is_empty() {
        out.push(BTreeMap::new());
    }
    out
}

fn sync_slots_from_scopes(
    compiled: &CompiledFn,
    locals: &mut [Value],
    live_scopes: &[Vec<u16>],
    scopes: &[BTreeMap<String, Binding>],
) {
    for (scope_idx, slots) in live_scopes.iter().enumerate() {
        if let Some(scope) = scopes.get(scope_idx) {
            let mut seen = std::collections::HashSet::with_capacity(slots.len());
            for &slot in slots.iter().rev() {
                let s = slot as usize;
                let name = &compiled.slot_names[s];
                if !seen.insert(name.as_str()) {
                    continue;
                }
                if compiled.slot_mutable[s]
                    && let Some(b) = scope.get(name)
                {
                    locals[s] = b.value.clone();
                }
            }
        }
    }
}

fn eval_unary_op_bc(op: UnaryOp, val: Value, span: Span) -> Result<Value, RuntimeError> {
    match op {
        UnaryOp::Neg => match val {
            Value::Int(n) => n.checked_neg().map(Value::Int).ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::ArithmeticOverflow,
                    "integer negation overflow",
                    span,
                )
            }),
            Value::Float(f) => Ok(Value::Float(-f)),
            other => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot negate {}", other.type_name()),
                span,
            )),
        },
        UnaryOp::Not => match val {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("logical `!` requires Bool, found {}", other.type_name()),
                span,
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use vitro_syntax::parse_module;

    use super::*;
    use crate::run_main;

    #[test]
    fn bytecode_compiler_handles_loops_break_continue_recursion_cow_and_contracts() {
        let src = r#"
module app

type Pos = Int(value > 0)

capability Store {
  fn get(key: String) -> String
}

fn fib(n: Int) -> Int {
  if n <= 1 {
    return n
  }
  return fib(n - 1) + fib(n - 2)
}

fn guarded(x: Pos) -> Pos requires x > 0 ensures |r| r >= x {
  x + 1
}

fn maybe_inc(opt: Option<Int>) -> Option<Int> {
  let v = opt?
  Some(v + 1)
}

async fn double_async(x: Int) -> Int {
  x * 2
}

fn main() -> Int {
  let mut sum = 0
  for i in 0..10 {
    if i == 2 {
      continue
    }
    if i == 8 {
      break
    }
    sum = sum + i
  }
  assert(sum == (0 + 1 + 3 + 4 + 5 + 6 + 7), "for loop break/continue")

  let mut w = 0
  let mut acc = 0
  while w < 5 {
    w = w + 1
    if w == 3 {
      continue
    }
    acc = acc + w
  }
  assert(acc == (1 + 2 + 4 + 5), "while loop continue")

  let mut xs = [1, 2]
  let snap = xs
  xs = xs.push(3)
  assert(xs.len() == 3 && xs[2] == 3, "cow push")
  assert(snap.len() == 2, "cow aliasing list")

  let mut m: Map<String, Int> = Map::new()
  m = m.set("a", 10)
  let snap_m = m
  m = m.set("b", 20)
  m = m.remove("a")
  assert(m.len() == 1 && !m.contains_key("a"), "cow map")
  assert(snap_m.len() == 1 && snap_m.contains_key("a"), "cow aliasing map")

  assert(fib(10) == 55, "recursion")
  assert(guarded(5) == 6, "contracts")
  let f = |z| z + 10
  assert(f(5) == 15, "closure")
  let x = match maybe_inc(Some(4)) {
    Some(v) => v,
    None => 0,
  }
  assert(x == 5, "try and match")
  assert(double_async(7).await == 14, "async await")

  mock Store {
    fn get(key: String) -> String {
      "mocked:" + key
    }
  }
  assert(Store.get("k") == "mocked:k", "inline mock")
  1
}
"#;
        let module = parse_module(src).expect("parse");
        let fn_main = module
            .items
            .iter()
            .find_map(|i| match i {
                vitro_syntax::Item::Function(f) if f.name == "main" => Some(f),
                _ => None,
            })
            .expect("main");
        let compiled = compile_fn_decl(fn_main, false);
        assert!(compiled
            .code
            .iter()
            .any(|op| matches!(op, Op::ListPushLocal(_))));
        assert!(compiled
            .code
            .iter()
            .any(|op| matches!(op, Op::MapSetLocal(_))));
        assert!(compiled
            .code
            .iter()
            .any(|op| matches!(op, Op::MapRemoveLocal(_))));
        let report = run_main("<test>", &module).expect("run bytecode main");
        assert_eq!(report.return_value, Value::Int(1));
    }
}
