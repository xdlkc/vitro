use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use vitro_syntax::*;

use crate::error::RuntimeError;
use crate::report::{TestCaseResult, TestKind, TraceDocument, sanitize_name};
use crate::stdlib::is_builtin_cap_method;
use crate::value::{EnumVariantKind, Value, ValueKey};
use crate::vm::{MockEntry, MockKey, Program, Vm};

pub const DEFAULT_FUZZ_ITERATIONS: usize = 24;
const MAX_GEN_ATTEMPTS_PER_ITER: usize = 256;
const BASE_SEED: u64 = 0x5649_5452_4F5F_564D; // "VITRO_VM"

#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    pub fn gen_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() % (bound as u64)) as usize
    }

    pub fn gen_i64_range(&mut self, lo: i64, hi: i64) -> i64 {
        if lo >= hi {
            return lo;
        }
        let span = (hi as i128 - lo as i128) as u128 + 1;
        let offset = (self.next_u64() as u128) % span;
        (lo as i128 + offset as i128) as i64
    }
}

fn fnv1a_64(s: &str) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325_u64;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    h
}

pub fn fuzz_contract_functions(
    program: &Arc<Program>,
    trace_dir: Option<&Path>,
) -> Vec<TestCaseResult> {
    let mut results = Vec::new();
    for (mod_idx, m_env) in program.modules.iter().enumerate() {
        let mocks = program.mocks_for_module(mod_idx);
        let mut fn_names: Vec<String> = m_env.functions.keys().cloned().collect();
        fn_names.sort();

        for fn_name in fn_names {
            let Some(func) = m_env.functions.get(&fn_name) else {
                continue;
            };
            if !should_fuzz_function(func, program, mod_idx, &mocks) {
                continue;
            }
            results.push(fuzz_single_function(program, mod_idx, func, trace_dir));
        }
    }
    results
}

fn should_fuzz_function(
    func: &FnDecl,
    program: &Program,
    mod_idx: usize,
    mocks: &HashMap<MockKey, MockEntry>,
) -> bool {
    if func.is_async || !func.type_params.is_empty() {
        return false;
    }

    let has_contract_or_refinement = !func.requires.is_empty()
        || !func.ensures.is_empty()
        || func
            .params
            .iter()
            .any(|p| type_uses_refinement(&p.ty, program, mod_idx, &mut HashSet::new()));
    if !has_contract_or_refinement {
        return false;
    }

    let mut visited_fns = HashSet::new();
    visited_fns.insert((mod_idx, func.name.clone()));
    all_calls_pure_or_mocked(&func.body, program, mod_idx, mocks, &mut visited_fns)
}

fn type_uses_refinement(
    ty: &TypeExpr,
    program: &Program,
    mod_idx: usize,
    visited: &mut HashSet<(usize, String)>,
) -> bool {
    let TypeExpr::Named { name, args, .. } = ty else {
        return false;
    };
    let key = (mod_idx, name.clone());
    if !visited.insert(key.clone()) {
        return false;
    }
    let res = if let Some((alias_mod, alias)) = program.resolve_type_alias(mod_idx, name) {
        alias.constraint.is_some()
            || type_uses_refinement(&alias.base, program, alias_mod, visited)
            || args
                .iter()
                .any(|a| type_uses_refinement(a, program, mod_idx, visited))
    } else if let Some((st_mod, st)) = program.resolve_type_struct(mod_idx, name) {
        st.fields
            .iter()
            .any(|f| type_uses_refinement(&f.ty, program, st_mod, visited))
            || args
                .iter()
                .any(|a| type_uses_refinement(a, program, mod_idx, visited))
    } else if let Some((en_mod, en)) = program.resolve_type_enum(mod_idx, name) {
        en.variants.iter().any(|v| match &v.kind {
            VariantKind::Unit => false,
            VariantKind::Tuple(tys) => tys
                .iter()
                .any(|t| type_uses_refinement(t, program, en_mod, visited)),
            VariantKind::Struct(fields) => fields
                .iter()
                .any(|f| type_uses_refinement(&f.ty, program, en_mod, visited)),
        }) || args
            .iter()
            .any(|a| type_uses_refinement(a, program, mod_idx, visited))
    } else {
        args.iter()
            .any(|a| type_uses_refinement(a, program, mod_idx, visited))
    };
    visited.remove(&key);
    res
}

fn all_calls_pure_or_mocked(
    block: &Block,
    program: &Program,
    mod_idx: usize,
    mocks: &HashMap<MockKey, MockEntry>,
    visited_fns: &mut HashSet<(usize, String)>,
) -> bool {
    for stmt in &block.stmts {
        let ok = match stmt {
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } => {
                expr_pure_or_mocked(value, program, mod_idx, mocks, visited_fns)
            }
            Stmt::Return { value, .. } => value
                .as_ref()
                .is_none_or(|e| expr_pure_or_mocked(e, program, mod_idx, mocks, visited_fns)),
            Stmt::Mock(_) => false,
            Stmt::Expr { expr, .. } => {
                expr_pure_or_mocked(expr, program, mod_idx, mocks, visited_fns)
            }
        };
        if !ok {
            return false;
        }
    }
    block
        .tail
        .as_ref()
        .is_none_or(|t| expr_pure_or_mocked(t, program, mod_idx, mocks, visited_fns))
}

fn expr_pure_or_mocked(
    expr: &Expr,
    program: &Program,
    mod_idx: usize,
    mocks: &HashMap<MockKey, MockEntry>,
    visited_fns: &mut HashSet<(usize, String)>,
) -> bool {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Ident(_)
        | ExprKind::Path(_)
        | ExprKind::Break
        | ExprKind::Continue => true,
        ExprKind::Binary { left, right, .. } => {
            expr_pure_or_mocked(left, program, mod_idx, mocks, visited_fns)
                && expr_pure_or_mocked(right, program, mod_idx, mocks, visited_fns)
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::Await(expr)
        | ExprKind::Field { object: expr, .. } => {
            expr_pure_or_mocked(expr, program, mod_idx, mocks, visited_fns)
        }
        ExprKind::Index { target, index } => {
            expr_pure_or_mocked(target, program, mod_idx, mocks, visited_fns)
                && expr_pure_or_mocked(index, program, mod_idx, mocks, visited_fns)
        }
        ExprKind::ListLit(items) => items
            .iter()
            .all(|i| expr_pure_or_mocked(i, program, mod_idx, mocks, visited_fns)),
        ExprKind::StructLit { fields, .. } => fields
            .iter()
            .all(|f| expr_pure_or_mocked(&f.value, program, mod_idx, mocks, visited_fns)),
        ExprKind::Closure { body, .. } => {
            expr_pure_or_mocked(body, program, mod_idx, mocks, visited_fns)
        }
        ExprKind::Block(blk) => all_calls_pure_or_mocked(blk, program, mod_idx, mocks, visited_fns),
        ExprKind::While { cond, body } => {
            expr_pure_or_mocked(cond, program, mod_idx, mocks, visited_fns)
                && all_calls_pure_or_mocked(body, program, mod_idx, mocks, visited_fns)
        }
        ExprKind::For { iter, body, .. } => {
            expr_pure_or_mocked(iter, program, mod_idx, mocks, visited_fns)
                && all_calls_pure_or_mocked(body, program, mod_idx, mocks, visited_fns)
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            expr_pure_or_mocked(cond, program, mod_idx, mocks, visited_fns)
                && all_calls_pure_or_mocked(then_branch, program, mod_idx, mocks, visited_fns)
                && else_branch.as_ref().is_none_or(|eb| match eb {
                    ElseBranch::Block(b) => {
                        all_calls_pure_or_mocked(b, program, mod_idx, mocks, visited_fns)
                    }
                    ElseBranch::If(elif) => {
                        expr_pure_or_mocked(elif, program, mod_idx, mocks, visited_fns)
                    }
                })
        }
        ExprKind::Match { scrutinee, arms } => {
            expr_pure_or_mocked(scrutinee, program, mod_idx, mocks, visited_fns)
                && arms
                    .iter()
                    .all(|a| expr_pure_or_mocked(&a.body, program, mod_idx, mocks, visited_fns))
        }
        ExprKind::Range { start, end, .. } => {
            start
                .as_ref()
                .is_none_or(|s| expr_pure_or_mocked(s, program, mod_idx, mocks, visited_fns))
                && end
                    .as_ref()
                    .is_none_or(|e| expr_pure_or_mocked(e, program, mod_idx, mocks, visited_fns))
        }
        ExprKind::Call { callee, args } => {
            if !args
                .iter()
                .all(|a| expr_pure_or_mocked(a, program, mod_idx, mocks, visited_fns))
            {
                return false;
            }
            if let ExprKind::Ident(fn_name) = &callee.kind
                && let Some((target_mod, called)) = program.resolve_function(mod_idx, fn_name)
                && visited_fns.insert((target_mod, called.name.clone()))
            {
                return all_calls_pure_or_mocked(
                    &called.body,
                    program,
                    target_mod,
                    mocks,
                    visited_fns,
                );
            }
            if let ExprKind::Path(segments) = &callee.kind
                && let Some((target_mod, called)) =
                    program.resolve_qualified_function(mod_idx, segments)
                && visited_fns.insert((target_mod, called.name.clone()))
            {
                return all_calls_pure_or_mocked(
                    &called.body,
                    program,
                    target_mod,
                    mocks,
                    visited_fns,
                );
            }
            expr_pure_or_mocked(callee, program, mod_idx, mocks, visited_fns)
        }
        ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            if !args
                .iter()
                .all(|a| expr_pure_or_mocked(a, program, mod_idx, mocks, visited_fns))
            {
                return false;
            }
            if let ExprKind::Ident(cap_name) = &receiver.kind {
                let m_env = program.modules.get(mod_idx);
                let is_user_cap = m_env.is_some_and(|m| {
                    m.capabilities.contains_key(cap_name)
                        || m.imported_items.get(cap_name).is_some_and(|&(ti, ref on)| {
                            program
                                .modules
                                .get(ti)
                                .is_some_and(|tm| tm.capabilities.contains_key(on))
                        })
                });
                let is_std_cap = matches!(
                    cap_name.as_str(),
                    "io" | "sys_clock"
                        | "fs"
                        | "log"
                        | "json"
                        | "http"
                        | "env"
                        | "hash"
                        | "bits"
                        | "tcp"
                        | "sys"
                        | "ffi"
                        | "task"
                        | "async_io"
                );
                if is_user_cap || is_std_cap {
                    if matches!(cap_name.as_str(), "json" | "hash" | "bits" | "io" | "log") {
                        return true;
                    }
                    let key = program.resolve_capability_key(mod_idx, cap_name, method);
                    return mocks.contains_key(&key);
                }
            }
            if let ExprKind::Path(segments) = &receiver.kind
                && segments.len() >= 2
            {
                let mod_key = segments[..segments.len() - 1].join("::");
                let cap_name = segments.last().unwrap();
                if let Some(&target_idx) = program
                    .modules
                    .get(mod_idx)
                    .and_then(|m| m.imported_modules.get(&mod_key))
                    && program
                        .modules
                        .get(target_idx)
                        .is_some_and(|tm| tm.capabilities.contains_key(cap_name))
                {
                    let key = MockKey {
                        origin_module: if is_builtin_cap_method(cap_name, method) {
                            None
                        } else {
                            Some(target_idx)
                        },
                        capability: cap_name.clone(),
                        method: method.clone(),
                    };
                    return mocks.contains_key(&key);
                }
            }
            expr_pure_or_mocked(receiver, program, mod_idx, mocks, visited_fns)
        }
    }
}

fn fuzz_single_function(
    program: &Arc<Program>,
    mod_idx: usize,
    func: &FnDecl,
    trace_dir: Option<&Path>,
) -> TestCaseResult {
    let m_env = &program.modules[mod_idx];
    let seed = BASE_SEED ^ fnv1a_64(&func.name) ^ (mod_idx as u64);
    let mut rng = SplitMix64::new(seed);
    let hints = collect_int_hints(func, program);
    let case_name = if program.modules.len() > 1
        && mod_idx != program.entry_module_idx
        && !m_env.module_name.is_empty()
    {
        format!("contract_fuzz::{}::{}", m_env.module_name, func.name)
    } else {
        format!("contract_fuzz::{}", func.name)
    };

    let mut valid_runs = 0usize;
    let mut last_trace = Vec::new();
    let mut last_stdout = Vec::new();
    let mut last_logs = Vec::new();
    let empty_subst = HashMap::new();

    for iter in 0..DEFAULT_FUZZ_ITERATIONS {
        let mut candidate: Option<Vec<Value>> = None;
        for _ in 0..MAX_GEN_ATTEMPTS_PER_ITER {
            let mut args = Vec::with_capacity(func.params.len());
            let mut ok_gen = true;
            for p in &func.params {
                if let Some(v) = gen_value(&mut rng, &p.ty, program, mod_idx, &empty_subst, &hints, 0)
                {
                    args.push(v);
                } else {
                    ok_gen = false;
                    break;
                }
            }
            if !ok_gen {
                continue;
            }
            let mut check_vm = Vm::new_live_in_module(Arc::clone(program), mod_idx);
            if matches!(
                check_vm.check_requires_only_in_module(mod_idx, func, &args),
                Ok(true)
            ) {
                candidate = Some(args);
                break;
            }
        }

        let Some(args) = candidate else {
            if valid_runs == 0 && iter == 0 {
                return TestCaseResult {
                    name: case_name,
                    kind: TestKind::PropertyTest,
                    passed: false,
                    iterations: 0,
                    stdout: Vec::new(),
                    logs: Vec::new(),
                    error: Some(format!(
                        "could not generate valid inputs satisfying `requires` / refinements for `{}`",
                        func.name
                    )),
                    counterexample: None,
                    trace: Vec::new(),
                    trace_json: None,
                    trace_file: None,
                };
            }
            break;
        };

        valid_runs += 1;
        let mut vm = Vm::new_live_in_module(Arc::clone(program), mod_idx);
        match vm.invoke_fn_decl_in_module(mod_idx, func, args.clone(), None) {
            Ok(_) => {
                last_trace = vm.take_trace();
                last_stdout = vm.take_stdout();
                last_logs = vm.take_logs();
            }
            Err(err) => {
                let ce = format_counterexample(&func.params, &args);
                let stdout = vm.take_stdout();
                let logs = vm.take_logs();
                let trace = vm.take_trace();
                let doc = TraceDocument {
                    file: m_env.file.clone(),
                    module_name: m_env.module_name.clone(),
                    target_kind: "fn".into(),
                    target_name: func.name.clone(),
                    args,
                    passed: false,
                    return_value: None,
                    error: Some(err.to_string()),
                    stdout: stdout.clone(),
                    logs: logs.clone(),
                    events: trace.clone(),
                };
                let trace_json = doc.to_json();
                let trace_file = write_trace_if_requested(trace_dir, &case_name, &trace_json);
                return TestCaseResult {
                    name: case_name,
                    kind: TestKind::PropertyTest,
                    passed: false,
                    iterations: valid_runs,
                    stdout,
                    logs,
                    error: Some(err.to_string()),
                    counterexample: Some(ce),
                    trace,
                    trace_json: Some(trace_json),
                    trace_file,
                };
            }
        }
    }

    let doc = TraceDocument {
        file: m_env.file.clone(),
        module_name: m_env.module_name.clone(),
        target_kind: "fn".into(),
        target_name: func.name.clone(),
        args: Vec::new(),
        passed: true,
        return_value: Some(Value::Unit),
        error: None,
        stdout: last_stdout.clone(),
        logs: last_logs.clone(),
        events: last_trace.clone(),
    };
    let trace_json = doc.to_json();
    let trace_file = write_trace_if_requested(trace_dir, &case_name, &trace_json);

    TestCaseResult {
        name: case_name,
        kind: TestKind::PropertyTest,
        passed: true,
        iterations: valid_runs,
        stdout: last_stdout,
        logs: last_logs,
        error: None,
        counterexample: None,
        trace: last_trace,
        trace_json: trace_dir.map(|_| trace_json),
        trace_file,
    }
}

pub fn write_trace_if_requested(
    trace_dir: Option<&Path>,
    name: &str,
    trace_json: &str,
) -> Option<String> {
    let dir = trace_dir?;
    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    let path = dir.join(format!("trace_{}.json", sanitize_name(name)));
    if std::fs::write(&path, trace_json).is_ok() {
        Some(path.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn format_counterexample(params: &[Param], args: &[Value]) -> String {
    params
        .iter()
        .zip(args.iter())
        .map(|(p, v)| format!("{} = {v}", p.name))
        .collect::<Vec<_>>()
        .join(", ")
}

fn collect_int_hints(func: &FnDecl, program: &Program) -> Vec<i64> {
    let mut hints = vec![0, 1, -1, 2, -2, 10, -10, 100, -100];
    for req in &func.requires {
        collect_expr_ints(req, &mut hints);
    }
    for m_env in &program.modules {
        for alias in m_env.type_aliases.values() {
            if let Some(c) = &alias.constraint {
                collect_expr_ints(c, &mut hints);
            }
        }
    }
    hints.sort_unstable();
    hints.dedup();
    hints
}

fn collect_expr_ints(expr: &Expr, out: &mut Vec<i64>) {
    match &expr.kind {
        ExprKind::Int(n) => {
            out.push(*n);
            if let Some(prev) = n.checked_sub(1) {
                out.push(prev);
            }
            if let Some(next) = n.checked_add(1) {
                out.push(next);
            }
        }
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => {
            if let ExprKind::Int(n) = expr.kind
                && let Some(neg) = n.checked_neg()
            {
                out.push(neg);
                if let Some(prev) = neg.checked_sub(1) {
                    out.push(prev);
                }
                if let Some(next) = neg.checked_add(1) {
                    out.push(next);
                }
            } else {
                collect_expr_ints(expr, out);
            }
        }
        ExprKind::Binary { left, right, .. } => {
            collect_expr_ints(left, out);
            collect_expr_ints(right, out);
        }
        ExprKind::Range { start, end, .. } => {
            if let Some(s) = start {
                collect_expr_ints(s, out);
            }
            if let Some(e) = end {
                collect_expr_ints(e, out);
            }
        }
        _ => {}
    }
}

fn gen_value(
    rng: &mut SplitMix64,
    ty: &TypeExpr,
    program: &Arc<Program>,
    mod_idx: usize,
    subst: &HashMap<String, (TypeExpr, usize)>,
    hints: &[i64],
    depth: usize,
) -> Option<Value> {
    let TypeExpr::Named { name, args, .. } = ty else {
        return None;
    };

    if args.is_empty()
        && let Some((concrete_ty, concrete_mod)) = subst.get(name)
    {
        let empty = HashMap::new();
        return gen_value(
            rng,
            concrete_ty,
            program,
            *concrete_mod,
            &empty,
            hints,
            depth,
        );
    }

    if let Some((alias_mod, alias)) = program.resolve_type_alias(mod_idx, name) {
        let alias_subst = build_fuzz_subst(&alias.type_params, args, mod_idx, subst);
        return gen_refined_value(rng, alias, program, alias_mod, &alias_subst, hints, depth);
    }

    match name.as_str() {
        "Int" => Some(Value::Int(gen_int(rng, hints))),
        "Float" => {
            let choices = [0.0, 1.0, -1.0, 0.5, -0.5, 2.5, -10.0, 10.0];
            if rng.gen_usize(3) == 0 {
                Some(Value::Float(choices[rng.gen_usize(choices.len())]))
            } else {
                let raw = rng.gen_i64_range(-1000, 1000) as f64 / 10.0;
                Some(Value::Float(raw))
            }
        }
        "Bool" => Some(Value::Bool(rng.next_bool())),
        "String" => {
            let len = if rng.gen_usize(6) == 0 {
                0
            } else {
                rng.gen_usize(17)
            };
            Some(Value::String(gen_string_len(rng, len)))
        }
        "Bytes" => {
            let len = if rng.gen_usize(6) == 0 {
                0
            } else {
                rng.gen_usize(17)
            };
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                bytes.push(rng.gen_usize(256) as u8);
            }
            Some(Value::bytes(bytes))
        }
        "ByteBuf" => {
            let len = if rng.gen_usize(6) == 0 {
                0
            } else {
                rng.gen_usize(17)
            };
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                bytes.push(rng.gen_usize(256) as u8);
            }
            Some(Value::byte_buf(bytes))
        }
        "Unit" => Some(Value::Unit),
        "Option" if args.len() == 1 => {
            if depth >= 3 || rng.gen_usize(4) == 0 {
                Some(Value::Option(None))
            } else {
                let inner = gen_value(rng, &args[0], program, mod_idx, subst, hints, depth + 1)?;
                Some(Value::Option(Some(Box::new(inner))))
            }
        }
        "Result" if args.len() == 2 => {
            if depth >= 3 || rng.next_bool() {
                let ok = gen_value(rng, &args[0], program, mod_idx, subst, hints, depth + 1)?;
                Some(Value::Result(Ok(Box::new(ok))))
            } else {
                let err = gen_value(rng, &args[1], program, mod_idx, subst, hints, depth + 1)?;
                Some(Value::Result(Err(Box::new(err))))
            }
        }
        "List" if args.len() == 1 => {
            let len = if depth >= 3 { 0 } else { rng.gen_usize(6) };
            let mut items = Vec::with_capacity(len);
            for _ in 0..len {
                items.push(gen_value(
                    rng,
                    &args[0],
                    program,
                    mod_idx,
                    subst,
                    hints,
                    depth + 1,
                )?);
            }
            Some(Value::list(items))
        }
        "Map" if args.len() == 2 => {
            let len = if depth >= 3 { 0 } else { rng.gen_usize(5) };
            let mut map = BTreeMap::new();
            for _ in 0..len {
                let k = gen_value(rng, &args[0], program, mod_idx, subst, hints, depth + 1)?;
                let Some(key) = ValueKey::from_value(&k) else {
                    continue;
                };
                let v = gen_value(rng, &args[1], program, mod_idx, subst, hints, depth + 1)?;
                map.insert(key, v);
            }
            Some(Value::map(map))
        }
        other => {
            if let Some((st_mod, st)) = program.resolve_type_struct(mod_idx, other) {
                let st_subst = build_fuzz_subst(&st.type_params, args, mod_idx, subst);
                let mut fields = BTreeMap::new();
                for f in &st.fields {
                    let fv = gen_value(rng, &f.ty, program, st_mod, &st_subst, hints, depth + 1)?;
                    fields.insert(f.name.clone(), fv);
                }
                Some(Value::Struct {
                    name: st.name.clone(),
                    fields,
                })
            } else if let Some((en_mod, en)) = program.resolve_type_enum(mod_idx, other) {
                if en.variants.is_empty() {
                    return None;
                }
                let en_subst = build_fuzz_subst(&en.type_params, args, mod_idx, subst);
                let idx = rng.gen_usize(en.variants.len());
                let v = &en.variants[idx];
                let kind = match &v.kind {
                    VariantKind::Unit => EnumVariantKind::Unit,
                    VariantKind::Tuple(tys) => {
                        let mut vals = Vec::with_capacity(tys.len());
                        for t in tys {
                            vals.push(gen_value(
                                rng,
                                t,
                                program,
                                en_mod,
                                &en_subst,
                                hints,
                                depth + 1,
                            )?);
                        }
                        EnumVariantKind::Tuple(vals)
                    }
                    VariantKind::Struct(f_decls) => {
                        let mut f_map = BTreeMap::new();
                        for f in f_decls {
                            let fv = gen_value(
                                rng,
                                &f.ty,
                                program,
                                en_mod,
                                &en_subst,
                                hints,
                                depth + 1,
                            )?;
                            f_map.insert(f.name.clone(), fv);
                        }
                        EnumVariantKind::Struct(f_map)
                    }
                };
                Some(Value::EnumVariant {
                    enum_name: en.name.clone(),
                    variant: v.name.clone(),
                    kind,
                })
            } else {
                None
            }
        }
    }
}

fn build_fuzz_subst(
    type_params: &[String],
    args: &[TypeExpr],
    arg_mod_idx: usize,
    outer_subst: &HashMap<String, (TypeExpr, usize)>,
) -> HashMap<String, (TypeExpr, usize)> {
    let mut map = HashMap::new();
    for (tp, arg) in type_params.iter().zip(args.iter()) {
        if let TypeExpr::Named {
            name,
            args: inner_args,
            ..
        } = arg
            && inner_args.is_empty()
            && let Some((concrete_ty, concrete_mod)) = outer_subst.get(name)
        {
            map.insert(tp.clone(), (concrete_ty.clone(), *concrete_mod));
        } else {
            map.insert(tp.clone(), (arg.clone(), arg_mod_idx));
        }
    }
    map
}

fn gen_refined_value(
    rng: &mut SplitMix64,
    alias: &TypeAliasDecl,
    program: &Arc<Program>,
    alias_mod_idx: usize,
    alias_subst: &HashMap<String, (TypeExpr, usize)>,
    hints: &[i64],
    depth: usize,
) -> Option<Value> {
    let ty_expr = TypeExpr::Named {
        name: alias.name.clone(),
        args: Vec::new(),
        span: alias.span,
    };

    if let Some(constraint) = &alias.constraint {
        if let ExprKind::Range {
            start,
            end,
            inclusive,
        } = &constraint.kind
        {
            let lo = start
                .as_ref()
                .and_then(|e| eval_const_int(e))
                .unwrap_or(-1000);
            let raw_hi = end
                .as_ref()
                .and_then(|e| eval_const_int(e))
                .map(|h| if *inclusive { h } else { h.saturating_sub(1) })
                .unwrap_or_else(|| lo.saturating_add(1000));
            if lo <= raw_hi {
                for _ in 0..32 {
                    let candidate = match rng.gen_usize(5) {
                        0 => Value::Int(lo),
                        1 => Value::Int(raw_hi),
                        _ => Value::Int(rng.gen_i64_range(lo, raw_hi)),
                    };
                    let mut vm = Vm::new_live_in_module(Arc::clone(program), alias_mod_idx);
                    if vm
                        .check_type_refinement_in_module(
                            &ty_expr,
                            &candidate,
                            None,
                            alias_mod_idx,
                            alias_subst,
                        )
                        .is_ok()
                    {
                        return Some(candidate);
                    }
                }
            }
        }

        // Handle String(len ...) bounds directly
        if let TypeExpr::Named {
            name: base_name,
            args: base_args,
            ..
        } = &alias.base
        {
            if base_name == "String"
                && let Some((min_l, max_l)) = extract_len_bounds(constraint)
            {
                for _ in 0..32 {
                    let len = rng.gen_i64_range(min_l.max(0), max_l.max(min_l.max(0))) as usize;
                    let candidate = Value::String(gen_string_len(rng, len));
                    let mut vm = Vm::new_live_in_module(Arc::clone(program), alias_mod_idx);
                    if vm
                        .check_type_refinement_in_module(
                            &ty_expr,
                            &candidate,
                            None,
                            alias_mod_idx,
                            alias_subst,
                        )
                        .is_ok()
                    {
                        return Some(candidate);
                    }
                }
            }

            // Handle List(len ...) bounds directly
            if base_name == "List"
                && base_args.len() == 1
                && let Some((min_l, max_l)) = extract_len_bounds(constraint)
            {
                for _ in 0..32 {
                    let len =
                        rng.gen_i64_range(min_l.max(0), max_l.max(min_l.max(0)).min(24)) as usize;
                    let mut items = Vec::with_capacity(len);
                    let mut ok = true;
                    for _ in 0..len {
                        if let Some(v) = gen_value(
                            rng,
                            &base_args[0],
                            program,
                            alias_mod_idx,
                            alias_subst,
                            hints,
                            depth + 1,
                        ) {
                            items.push(v);
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        let candidate = Value::list(items);
                        let mut vm = Vm::new_live_in_module(Arc::clone(program), alias_mod_idx);
                        if vm
                            .check_type_refinement_in_module(
                                &ty_expr,
                                &candidate,
                                None,
                                alias_mod_idx,
                                alias_subst,
                            )
                            .is_ok()
                        {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }

    for _ in 0..64 {
        let candidate = gen_value(
            rng,
            &alias.base,
            program,
            alias_mod_idx,
            alias_subst,
            hints,
            depth,
        )?;
        let mut vm = Vm::new_live_in_module(Arc::clone(program), alias_mod_idx);
        if vm
            .check_type_refinement_in_module(
                &ty_expr,
                &candidate,
                None,
                alias_mod_idx,
                alias_subst,
            )
            .is_ok()
        {
            return Some(candidate);
        }
    }
    None
}

fn eval_const_int(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::Int(i) => Some(*i),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => eval_const_int(expr).and_then(|v| v.checked_neg()),
        _ => None,
    }
}

fn extract_len_bounds(expr: &Expr) -> Option<(i64, i64)> {
    match &expr.kind {
        ExprKind::Binary {
            op: BinOp::And,
            left,
            right,
        } => {
            let (l1, h1) = extract_len_bounds(left)?;
            let (l2, h2) = extract_len_bounds(right)?;
            Some((l1.max(l2), h1.min(h2)))
        }
        ExprKind::Binary { op, left, right } => {
            if matches!(&left.kind, ExprKind::Ident(name) if name == "len")
                && let Some(n) = eval_const_int(right)
            {
                return match op {
                    BinOp::Eq => Some((n, n)),
                    BinOp::GtEq => Some((n, (n + 16).max(16))),
                    BinOp::Gt => Some((n + 1, (n + 17).max(17))),
                    BinOp::LtEq => Some((0, n)),
                    BinOp::Lt => Some((0, (n - 1).max(0))),
                    _ => None,
                };
            }
            if matches!(&right.kind, ExprKind::Ident(name) if name == "len")
                && let Some(n) = eval_const_int(left)
            {
                return match op {
                    BinOp::Eq => Some((n, n)),
                    BinOp::LtEq => Some((n, (n + 16).max(16))),
                    BinOp::Lt => Some((n + 1, (n + 17).max(17))),
                    BinOp::GtEq => Some((0, n)),
                    BinOp::Gt => Some((0, (n - 1).max(0))),
                    _ => None,
                };
            }
            None
        }
        _ => None,
    }
}

fn gen_int(rng: &mut SplitMix64, hints: &[i64]) -> i64 {
    match rng.gen_usize(4) {
        0 if !hints.is_empty() => hints[rng.gen_usize(hints.len())],
        1 => rng.gen_i64_range(-20, 20),
        2 => rng.gen_i64_range(0, 100),
        _ => rng.gen_i64_range(-1000, 1000),
    }
}

fn gen_string_len(rng: &mut SplitMix64, len: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_";
    let mut s = String::with_capacity(len);
    for _ in 0..len {
        let idx = rng.gen_usize(ALPHABET.len());
        s.push(ALPHABET[idx] as char);
    }
    s
}

pub fn run_program_result_display(res: &Result<Value, RuntimeError>) -> String {
    match res {
        Ok(v) => format!("ok:{v}"),
        Err(e) => format!("err:{e}"),
    }
}
