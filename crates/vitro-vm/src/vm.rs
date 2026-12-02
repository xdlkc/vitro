use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vitro_check::LoadedProgram;
use vitro_syntax::*;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::json::{
    json_escape, json_get_bool, json_get_float, json_get_int, json_get_path, json_get_str,
    json_parse_list, json_parse_object_map, parse_json, value_to_wire_json, wire_json_to_value,
};
use crate::report::CapabilityTraceEvent;
use crate::stdlib::{
    async_http_get_nonblocking, bind_async_http_listener, http_request_raw, is_builtin_cap_method,
    pg_exec_impl, pg_query_impl, run_async_http_server, schedule_timer_ms, serve_http_concurrent,
    sha256_hex, sqlite_exec_impl, sqlite_query_impl,
};
use crate::value::{
    Binding, ChannelHandle, ClosureValue, EnumVariantKind, FutureHandle, LogEntry, TaskHandle,
    Value, ValueKey,
};

const DEFAULT_MAX_STEPS: usize = 2_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MockKey {
    pub origin_module: Option<usize>,
    pub capability: String,
    pub method: String,
}

#[derive(Debug, Clone)]
pub struct MockEntry {
    pub func: FnDecl,
    pub module_idx: usize,
}

#[derive(Debug, Clone)]
pub struct ModuleEnv {
    pub file: String,
    pub module_name: String,
    pub path: Vec<String>,
    pub type_aliases: HashMap<String, TypeAliasDecl>,
    pub structs: HashMap<String, StructDecl>,
    pub enums: HashMap<String, EnumDecl>,
    pub capabilities: HashMap<String, CapabilityDecl>,
    pub functions: HashMap<String, FnDecl>,
    pub impl_methods: HashMap<(String, String), FnDecl>,
    pub traits: HashMap<String, TraitDecl>,
    pub trait_impls: Vec<(Vec<String>, String)>,
    pub tests: Vec<TestDecl>,
    pub module_mocks: HashMap<(String, String), FnDecl>,
    pub imported_modules: HashMap<String, usize>,
    pub imported_items: HashMap<String, (usize, String)>,
}

fn target_type_key_from_expr(ty: &TypeExpr) -> Option<String> {
    match ty {
        TypeExpr::Named { name, .. } => Some(name.rsplit("::").next().unwrap_or(name).to_string()),
        TypeExpr::Fn { .. } | TypeExpr::DynTrait { .. } => None,
    }
}

impl ModuleEnv {
    fn from_ast(file: impl Into<String>, module: &Module) -> Self {
        let mut type_aliases = HashMap::new();
        let mut structs = HashMap::new();
        let mut enums = HashMap::new();
        let mut capabilities = HashMap::new();
        let mut functions = HashMap::new();
        let mut impl_methods = HashMap::new();
        let mut traits = HashMap::new();
        let mut trait_impls = Vec::new();
        let mut tests = Vec::new();
        let mut module_mocks = HashMap::new();

        for item in &module.items {
            match item {
                Item::Import(_) => {}
                Item::Trait(tr) => {
                    traits.insert(tr.name.clone(), tr.clone());
                }
                Item::Impl(im) => {
                    if let Some(tkey) = target_type_key_from_expr(&im.target_type) {
                        if let Some(tr_path) = &im.trait_name {
                            trait_impls.push((tr_path.clone(), tkey.clone()));
                        }
                        for m in &im.methods {
                            impl_methods.insert((tkey.clone(), m.name.clone()), m.clone());
                        }
                    }
                }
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
                        module_mocks
                            .insert((m.capability.clone(), method.name.clone()), method.clone());
                    }
                }
            }
        }

        Self {
            file: file.into(),
            module_name: module.path.join("::"),
            path: module.path.clone(),
            type_aliases,
            structs,
            enums,
            capabilities,
            functions,
            impl_methods,
            traits,
            trait_impls,
            tests,
            module_mocks,
            imported_modules: HashMap::new(),
            imported_items: HashMap::new(),
        }
    }

    fn public_item_names(&self, ast: &Module) -> Vec<String> {
        let mut names = Vec::new();
        for item in &ast.items {
            match item {
                Item::Capability(c) if c.is_pub => names.push(c.name.clone()),
                Item::TypeAlias(t) if t.is_pub => names.push(t.name.clone()),
                Item::Struct(s) if s.is_pub => names.push(s.name.clone()),
                Item::Enum(e) if e.is_pub => names.push(e.name.clone()),
                Item::Trait(tr) if tr.is_pub => names.push(tr.name.clone()),
                Item::Function(f) if f.is_pub => names.push(f.name.clone()),
                _ => {}
            }
        }
        names
    }
}

#[derive(Debug, Clone)]
pub struct Program {
    pub file: String,
    pub module_name: String,
    pub type_aliases: HashMap<String, TypeAliasDecl>,
    pub structs: HashMap<String, StructDecl>,
    pub enums: HashMap<String, EnumDecl>,
    pub capabilities: HashMap<String, CapabilityDecl>,
    pub functions: HashMap<String, FnDecl>,
    pub impl_methods: HashMap<(String, String), (usize, FnDecl)>,
    pub tests: Vec<TestDecl>,
    pub module_mocks: HashMap<(String, String), FnDecl>,
    pub modules: Vec<ModuleEnv>,
    pub entry_module_idx: usize,
    pub deps: Vec<Vec<usize>>,
    pub resolved_mocks: HashMap<MockKey, MockEntry>,
    pub compiled_fns: HashMap<(usize, String), crate::bytecode::CompiledFn>,
    pub compiled_impls: HashMap<(usize, String, String), crate::bytecode::CompiledFn>,
}

fn synth_default_method_fn(m: &TraitMethod, body: &Block) -> FnDecl {
    FnDecl {
        is_pub: true,
        is_async: m.is_async,
        has_self: m.has_self,
        name: m.name.clone(),
        type_params: Vec::new(),
        type_bounds: Vec::new(),
        params: m.params.clone(),
        return_type: m.return_type.clone(),
        effects: m.effects.clone(),
        requires: Vec::new(),
        ensures: Vec::new(),
        body: body.clone(),
        span: m.span,
    }
}

fn resolve_trait_for_impl(modules: &[ModuleEnv], mod_idx: usize, tr_path: &[String]) -> Option<(usize, TraitDecl)> {
    let cur = modules.get(mod_idx)?;
    if tr_path.len() == 1 {
        let name = &tr_path[0];
        if let Some(tr) = cur.traits.get(name) {
            return Some((mod_idx, tr.clone()));
        }
        if let Some(&(target_idx, ref orig_name)) = cur.imported_items.get(name)
            && let Some(tr) = modules.get(target_idx).and_then(|tm| tm.traits.get(orig_name))
        {
            return Some((target_idx, tr.clone()));
        }
        return None;
    }
    let mod_key = tr_path[..tr_path.len() - 1].join("::");
    let item_name = tr_path.last()?;
    let &target_idx = cur.imported_modules.get(&mod_key)?;
    let tr = modules.get(target_idx)?.traits.get(item_name)?.clone();
    Some((target_idx, tr))
}

fn synthesize_trait_defaults(modules: &mut [ModuleEnv]) {
    for mod_idx in 0..modules.len() {
        let trait_impls = modules[mod_idx].trait_impls.clone();
        for (tr_path, tkey) in trait_impls {
            let Some((trait_mod_idx, tr_decl)) = resolve_trait_for_impl(modules, mod_idx, &tr_path)
            else {
                continue;
            };
            for m in &tr_decl.methods {
                let Some(body) = &m.default_body else {
                    continue;
                };
                if modules[mod_idx]
                    .impl_methods
                    .contains_key(&(tkey.clone(), m.name.clone()))
                {
                    continue;
                }
                modules[trait_mod_idx]
                    .impl_methods
                    .entry((tkey.clone(), m.name.clone()))
                    .or_insert_with(|| synth_default_method_fn(m, body));
            }
        }
    }
}

pub type CompiledFnMap = HashMap<(usize, String), crate::bytecode::CompiledFn>;
pub type CompiledImplMap = HashMap<(usize, String, String), crate::bytecode::CompiledFn>;

fn compile_program_bytecode(modules: &[ModuleEnv]) -> (CompiledFnMap, CompiledImplMap) {
    let mut compiled_fns = HashMap::new();
    let mut compiled_impls = HashMap::new();
    for (mod_idx, m_env) in modules.iter().enumerate() {
        for (name, fn_decl) in &m_env.functions {
            compiled_fns.insert(
                (mod_idx, name.clone()),
                crate::bytecode::compile_fn_decl(fn_decl, false),
            );
        }
        for ((type_name, method_name), fn_decl) in &m_env.impl_methods {
            compiled_impls.insert(
                (mod_idx, type_name.clone(), method_name.clone()),
                crate::bytecode::compile_fn_decl(fn_decl, true),
            );
        }
    }
    (compiled_fns, compiled_impls)
}

impl Program {
    pub fn from_module(file: impl Into<String>, module: &Module) -> Self {
        let file_str = file.into();
        let env = ModuleEnv::from_ast(file_str.clone(), module);
        let mut resolved_mocks = HashMap::new();
        for item in &module.items {
            if let Item::Mock(m) = item {
                for method in &m.methods {
                    let key = make_mock_key(
                        std::slice::from_ref(&env),
                        0,
                        &m.capability,
                        &method.name,
                    );
                    resolved_mocks.insert(
                        key,
                        MockEntry {
                            func: method.clone(),
                            module_idx: 0,
                        },
                    );
                }
            }
        }

        let mut modules = vec![env];
        synthesize_trait_defaults(&mut modules);
        let impl_methods = modules[0]
            .impl_methods
            .iter()
            .map(|(k, v)| (k.clone(), (0, v.clone())))
            .collect();
        let env = &modules[0];
        let (compiled_fns, compiled_impls) = compile_program_bytecode(&modules);

        Self {
            file: file_str,
            module_name: env.module_name.clone(),
            type_aliases: env.type_aliases.clone(),
            structs: env.structs.clone(),
            enums: env.enums.clone(),
            capabilities: env.capabilities.clone(),
            functions: env.functions.clone(),
            impl_methods,
            tests: env.tests.clone(),
            module_mocks: env.module_mocks.clone(),
            modules: vec![env.clone()],
            entry_module_idx: 0,
            deps: vec![Vec::new()],
            resolved_mocks,
            compiled_fns,
            compiled_impls,
        }
    }

    pub fn from_loaded_program(loaded: &LoadedProgram) -> Self {
        if loaded.modules.is_empty() {
            return Self {
                file: "<empty>".to_string(),
                module_name: String::new(),
                type_aliases: HashMap::new(),
                structs: HashMap::new(),
                enums: HashMap::new(),
                capabilities: HashMap::new(),
                functions: HashMap::new(),
                impl_methods: HashMap::new(),
                tests: Vec::new(),
                module_mocks: HashMap::new(),
                modules: Vec::new(),
                entry_module_idx: 0,
                deps: Vec::new(),
                resolved_mocks: HashMap::new(),
                compiled_fns: HashMap::new(),
                compiled_impls: HashMap::new(),
            };
        }

        let entry_idx = loaded
            .modules
            .iter()
            .position(|m| m.path == loaded.entry_module)
            .unwrap_or(0);

        let mut modules: Vec<ModuleEnv> = loaded
            .modules
            .iter()
            .map(|lm| ModuleEnv::from_ast(lm.file.clone(), &lm.module))
            .collect();

        let n = modules.len();
        let mut deps = vec![Vec::new(); n];

        for (idx, lm) in loaded.modules.iter().enumerate() {
            for item in &lm.module.items {
                let Item::Import(imp) = item else {
                    continue;
                };
                let Some(target_idx) = loaded.resolve_import_index(idx, &imp.path) else {
                    continue;
                };
                deps[idx].push(target_idx);
                match &imp.items {
                    ImportItems::Module => {
                        let full = imp.path.join("::");
                        modules[idx].imported_modules.insert(full, target_idx);
                        if let Some(short) = imp.path.last() {
                            modules[idx]
                                .imported_modules
                                .insert(short.clone(), target_idx);
                        }
                    }
                    ImportItems::All => {
                        let pub_names = modules[target_idx].public_item_names(&loaded.modules[target_idx].module);
                        for name in pub_names {
                            modules[idx]
                                .imported_items
                                .insert(name.clone(), (target_idx, name));
                        }
                    }
                    ImportItems::Named(names) => {
                        for name in names {
                            modules[idx]
                                .imported_items
                                .insert(name.clone(), (target_idx, name.clone()));
                        }
                    }
                }
            }
        }

        let order = topo_order(n, &deps);
        let mut resolved_mocks = HashMap::new();
        for &mod_idx in &order {
            for item in &loaded.modules[mod_idx].module.items {
                if let Item::Mock(m) = item {
                    for method in &m.methods {
                        let key = make_mock_key(&modules, mod_idx, &m.capability, &method.name);
                        resolved_mocks.insert(
                            key,
                            MockEntry {
                                func: method.clone(),
                                module_idx: mod_idx,
                            },
                        );
                    }
                }
            }
        }

        synthesize_trait_defaults(&mut modules);

        let mut impl_methods = HashMap::new();
        for (idx, m_env) in modules.iter().enumerate() {
            for (k, v) in &m_env.impl_methods {
                impl_methods.insert(k.clone(), (idx, v.clone()));
            }
        }

        let (compiled_fns, compiled_impls) = compile_program_bytecode(&modules);
        let entry = &modules[entry_idx];
        Self {
            file: entry.file.clone(),
            module_name: entry.module_name.clone(),
            type_aliases: entry.type_aliases.clone(),
            structs: entry.structs.clone(),
            enums: entry.enums.clone(),
            capabilities: entry.capabilities.clone(),
            functions: entry.functions.clone(),
            impl_methods,
            tests: entry.tests.clone(),
            module_mocks: entry.module_mocks.clone(),
            modules,
            entry_module_idx: entry_idx,
            deps,
            resolved_mocks,
            compiled_fns,
            compiled_impls,
        }
    }

    pub fn resolve_impl_method(&self, type_name: &str, method: &str) -> Option<(usize, &FnDecl)> {
        self.impl_methods
            .get(&(type_name.to_string(), method.to_string()))
            .map(|(idx, fn_decl)| (*idx, fn_decl))
    }

    pub fn mocks_for_module(&self, target_mod_idx: usize) -> HashMap<MockKey, MockEntry> {
        let n = self.modules.len();
        if n == 0 || target_mod_idx >= n {
            return HashMap::new();
        }
        let mut order = topo_order(n, &self.deps);
        order.retain(|&idx| idx != target_mod_idx);
        order.push(target_mod_idx);

        let mut mocks = HashMap::new();
        for mod_idx in order {
            let m_env = &self.modules[mod_idx];
            for ((cap, method_name), fn_decl) in &m_env.module_mocks {
                let key = make_mock_key(&self.modules, mod_idx, cap, method_name);
                mocks.insert(
                    key,
                    MockEntry {
                        func: fn_decl.clone(),
                        module_idx: mod_idx,
                    },
                );
            }
        }
        mocks
    }

    pub fn resolve_function(&self, mod_idx: usize, name: &str) -> Option<(usize, &FnDecl)> {
        let m = self.modules.get(mod_idx)?;
        if let Some(f) = m.functions.get(name) {
            return Some((mod_idx, f));
        }
        if let Some(&(target_idx, ref orig_name)) = m.imported_items.get(name)
            && let Some(f) = self.modules.get(target_idx)?.functions.get(orig_name)
        {
            return Some((target_idx, f));
        }
        None
    }

    pub fn resolve_qualified_function(
        &self,
        mod_idx: usize,
        segments: &[String],
    ) -> Option<(usize, &FnDecl)> {
        if segments.len() < 2 {
            return None;
        }
        let m = self.modules.get(mod_idx)?;
        let mod_key = segments[..segments.len() - 1].join("::");
        let item_name = segments.last()?;
        let &target_idx = m.imported_modules.get(&mod_key)?;
        let f = self.modules.get(target_idx)?.functions.get(item_name)?;
        Some((target_idx, f))
    }

    pub fn resolve_struct(&self, mod_idx: usize, path: &[String]) -> Option<(usize, &StructDecl)> {
        let m = self.modules.get(mod_idx)?;
        if path.len() == 1 {
            let name = &path[0];
            if let Some(st) = m.structs.get(name) {
                return Some((mod_idx, st));
            }
            if let Some(&(target_idx, ref orig_name)) = m.imported_items.get(name)
                && let Some(st) = self.modules.get(target_idx)?.structs.get(orig_name)
            {
                return Some((target_idx, st));
            }
            return None;
        }
        if path.len() >= 2 {
            let mod_key = path[..path.len() - 1].join("::");
            let item_name = path.last()?;
            let &target_idx = m.imported_modules.get(&mod_key)?;
            let st = self.modules.get(target_idx)?.structs.get(item_name)?;
            return Some((target_idx, st));
        }
        None
    }

    pub fn resolve_enum(&self, mod_idx: usize, path: &[String]) -> Option<(usize, &EnumDecl)> {
        let m = self.modules.get(mod_idx)?;
        if path.len() == 1 {
            let name = &path[0];
            if let Some(en) = m.enums.get(name) {
                return Some((mod_idx, en));
            }
            if let Some(&(target_idx, ref orig_name)) = m.imported_items.get(name)
                && let Some(en) = self.modules.get(target_idx)?.enums.get(orig_name)
            {
                return Some((target_idx, en));
            }
            return None;
        }
        if path.len() >= 2 {
            let mod_key = path[..path.len() - 1].join("::");
            let item_name = path.last()?;
            let &target_idx = m.imported_modules.get(&mod_key)?;
            let en = self.modules.get(target_idx)?.enums.get(item_name)?;
            return Some((target_idx, en));
        }
        None
    }

    pub fn resolve_type_alias(
        &self,
        mod_idx: usize,
        name: &str,
    ) -> Option<(usize, &TypeAliasDecl)> {
        let m = self.modules.get(mod_idx)?;
        if let Some(pos) = name.rfind("::") {
            let mod_key = &name[..pos];
            let item_name = &name[pos + 2..];
            let &target_idx = m.imported_modules.get(mod_key)?;
            let alias = self.modules.get(target_idx)?.type_aliases.get(item_name)?;
            return Some((target_idx, alias));
        }
        if let Some(alias) = m.type_aliases.get(name) {
            return Some((mod_idx, alias));
        }
        if let Some(&(target_idx, ref orig_name)) = m.imported_items.get(name)
            && let Some(alias) = self.modules.get(target_idx)?.type_aliases.get(orig_name)
        {
            return Some((target_idx, alias));
        }
        None
    }

    pub fn resolve_type_struct(&self, mod_idx: usize, name: &str) -> Option<(usize, &StructDecl)> {
        let segs: Vec<String> = name.split("::").map(str::to_string).collect();
        self.resolve_struct(mod_idx, &segs)
    }

    pub fn resolve_type_enum(&self, mod_idx: usize, name: &str) -> Option<(usize, &EnumDecl)> {
        let segs: Vec<String> = name.split("::").map(str::to_string).collect();
        self.resolve_enum(mod_idx, &segs)
    }

    pub fn resolve_capability_key(&self, mod_idx: usize, cap_name: &str, method: &str) -> MockKey {
        make_mock_key(&self.modules, mod_idx, cap_name, method)
    }
}

fn make_mock_key(modules: &[ModuleEnv], mod_idx: usize, cap_name: &str, method: &str) -> MockKey {
    if is_builtin_cap_method(cap_name, method) {
        return MockKey {
            origin_module: None,
            capability: cap_name.to_string(),
            method: method.to_string(),
        };
    }
    if let Some(m) = modules.get(mod_idx) {
        if m.capabilities.contains_key(cap_name) {
            return MockKey {
                origin_module: Some(mod_idx),
                capability: cap_name.to_string(),
                method: method.to_string(),
            };
        }
        if let Some(&(target_idx, ref orig_name)) = m.imported_items.get(cap_name)
            && modules
                .get(target_idx)
                .is_some_and(|tm| tm.capabilities.contains_key(orig_name))
        {
            return MockKey {
                origin_module: Some(target_idx),
                capability: orig_name.clone(),
                method: method.to_string(),
            };
        }
    }
    MockKey {
        origin_module: None,
        capability: cap_name.to_string(),
        method: method.to_string(),
    }
}

fn topo_order(n: usize, deps: &[Vec<usize>]) -> Vec<usize> {
    let mut visited = vec![false; n];
    let mut order = Vec::with_capacity(n);
    fn dfs(u: usize, deps: &[Vec<usize>], visited: &mut [bool], order: &mut Vec<usize>) {
        if visited[u] {
            return;
        }
        visited[u] = true;
        for &v in &deps[u] {
            dfs(v, deps, visited, order);
        }
        order.push(u);
    }
    for i in 0..n {
        dfs(i, deps, &mut visited, &mut order);
    }
    order
}

#[derive(Debug, Clone)]
pub enum HostMode {
    Live,
    Replay {
        events: Vec<CapabilityTraceEvent>,
        cursor: usize,
    },
}

pub(crate) enum Flow {
    None,
    Return(Box<Value>),
    Break,
    Continue,
}

pub struct Vm {
    pub program: Arc<Program>,
    pub current_module_idx: usize,
    pub mocks: HashMap<MockKey, MockEntry>,
    pub mode: HostMode,
    pub prog_args: Option<Vec<String>>,
    pub stdout: Arc<Mutex<Vec<String>>>,
    pub logs: Arc<Mutex<Vec<LogEntry>>>,
    pub trace: Arc<Mutex<Vec<CapabilityTraceEvent>>>,
    pub steps: usize,
    pub max_steps: usize,
}

impl Vm {
    pub fn new_live(program: Arc<Program>) -> Self {
        let entry_idx = program.entry_module_idx;
        Self::new_live_in_module(program, entry_idx)
    }

    pub fn new_live_in_module(program: Arc<Program>, mod_idx: usize) -> Self {
        let mocks = program.mocks_for_module(mod_idx);
        Self {
            program,
            current_module_idx: mod_idx,
            mocks,
            mode: HostMode::Live,
            prog_args: None,
            stdout: Arc::new(Mutex::new(Vec::new())),
            logs: Arc::new(Mutex::new(Vec::new())),
            trace: Arc::new(Mutex::new(Vec::new())),
            steps: 0,
            max_steps: DEFAULT_MAX_STEPS,
        }
    }

    pub fn new_replay(program: Arc<Program>, events: Vec<CapabilityTraceEvent>) -> Self {
        let entry_idx = program.entry_module_idx;
        Self::new_replay_in_module(program, entry_idx, events)
    }

    pub fn new_replay_in_module(
        program: Arc<Program>,
        mod_idx: usize,
        events: Vec<CapabilityTraceEvent>,
    ) -> Self {
        let mocks = program.mocks_for_module(mod_idx);
        Self {
            program,
            current_module_idx: mod_idx,
            mocks,
            mode: HostMode::Replay { events, cursor: 0 },
            prog_args: None,
            stdout: Arc::new(Mutex::new(Vec::new())),
            logs: Arc::new(Mutex::new(Vec::new())),
            trace: Arc::new(Mutex::new(Vec::new())),
            steps: 0,
            max_steps: DEFAULT_MAX_STEPS,
        }
    }

    pub fn spawn_child(&self) -> Self {
        Self {
            program: Arc::clone(&self.program),
            current_module_idx: self.current_module_idx,
            mocks: self.mocks.clone(),
            mode: HostMode::Live,
            prog_args: self.prog_args.clone(),
            stdout: Arc::clone(&self.stdout),
            logs: Arc::clone(&self.logs),
            trace: Arc::clone(&self.trace),
            steps: 0,
            max_steps: self.max_steps,
        }
    }

    pub fn take_stdout(&self) -> Vec<String> {
        self.stdout
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn take_logs(&self) -> Vec<LogEntry> {
        self.logs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn take_trace(&self) -> Vec<CapabilityTraceEvent> {
        self.trace
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn push_stdout(&self, msg: String) {
        self.stdout
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(msg);
    }

    fn push_log(&self, entry: LogEntry) {
        self.logs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(entry);
    }

    fn push_trace_event(
        &self,
        capability: String,
        method: String,
        args: Vec<Value>,
        result: Value,
    ) {
        let mut guard = self.trace.lock().unwrap_or_else(|p| p.into_inner());
        let seq = guard.len();
        guard.push(CapabilityTraceEvent {
            seq,
            capability,
            method,
            args,
            result,
        });
    }

    pub fn with_prog_args(mut self, prog_args: Option<Vec<String>>) -> Self {
        self.prog_args = prog_args;
        self
    }

    pub fn verify_replay_consumed(&self) -> Result<usize, RuntimeError> {
        match &self.mode {
            HostMode::Live => Ok(self
                .trace
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .len()),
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
        self.run_test_in_module(self.current_module_idx, test)
    }

    pub fn run_test_in_module(
        &mut self,
        mod_idx: usize,
        test: &TestDecl,
    ) -> Result<Value, RuntimeError> {
        let prev_mod = self.current_module_idx;
        self.current_module_idx = mod_idx;
        let mut scopes = vec![BTreeMap::new()];
        let res = self.eval_block(&test.body, &mut scopes);
        self.current_module_idx = prev_mod;
        let (val, flow) = res?;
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
        self.invoke_module_fn(self.current_module_idx, name, args, None)
    }

    pub fn invoke_module_fn(
        &mut self,
        mod_idx: usize,
        name: &str,
        args: Vec<Value>,
        call_span: Option<Span>,
    ) -> Result<Value, RuntimeError> {
        let func = self
            .program
            .modules
            .get(mod_idx)
            .and_then(|m| m.functions.get(name))
            .cloned()
            .ok_or_else(|| {
                RuntimeError::new(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("undefined function `{name}`"),
                )
            })?;
        self.invoke_fn_decl_in_module(mod_idx, &func, args, call_span)
    }

    pub fn invoke_fn_decl(
        &mut self,
        func: &FnDecl,
        args: Vec<Value>,
        call_span: Option<Span>,
    ) -> Result<Value, RuntimeError> {
        self.invoke_fn_decl_in_module(self.current_module_idx, func, args, call_span)
    }

    pub fn invoke_fn_decl_in_module(
        &mut self,
        mod_idx: usize,
        func: &FnDecl,
        args: Vec<Value>,
        call_span: Option<Span>,
    ) -> Result<Value, RuntimeError> {
        self.invoke_fn_decl_with_self(mod_idx, func, None, args, call_span)
    }

    pub fn invoke_fn_decl_with_self(
        &mut self,
        mod_idx: usize,
        func: &FnDecl,
        self_val: Option<Value>,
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

        let prev_mod = self.current_module_idx;
        self.current_module_idx = mod_idx;
        let res = self.invoke_fn_decl_inner(mod_idx, func, self_val, args, call_span);
        self.current_module_idx = prev_mod;
        res
    }

    fn invoke_fn_decl_inner(
        &mut self,
        mod_idx: usize,
        func: &FnDecl,
        self_val: Option<Value>,
        args: Vec<Value>,
        call_span: Option<Span>,
    ) -> Result<Value, RuntimeError> {
        let compiled = match &self_val {
            Some(sv) => self
                .program
                .compiled_impls
                .get(&(mod_idx, sv.type_name().to_string(), func.name.clone()))
                .filter(|c| c.span == func.span)
                .cloned(),
            None => self
                .program
                .compiled_fns
                .get(&(mod_idx, func.name.clone()))
                .filter(|c| c.span == func.span)
                .cloned(),
        };

        let empty_subst = HashMap::new();
        if let Some(ref compiled) = compiled
            && func.requires.is_empty()
            && func.ensures.is_empty()
        {
            for (param, val) in func.params.iter().zip(args.iter()) {
                if func.type_params.is_empty() {
                    self.check_type_refinement_in_module(
                        &param.ty,
                        val,
                        call_span.or(Some(param.span)),
                        mod_idx,
                        &empty_subst,
                    )?;
                }
            }
            if func.is_async {
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                let mut child = self.spawn_child();
                child.current_module_idx = mod_idx;
                let func_bg = func.clone();
                let compiled_bg = compiled.clone();
                std::thread::spawn(move || {
                    let mut empty_scopes = Vec::new();
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        child.eval_async_fn_body_compiled(
                            mod_idx,
                            &func_bg,
                            &compiled_bg,
                            self_val,
                            args,
                            &mut empty_scopes,
                        )
                    }));
                    let res = match outcome {
                        Ok(Ok(val)) => Ok(val),
                        Ok(Err(err)) => Err(err),
                        Err(_) => Err(RuntimeError::with_span(
                            RuntimeErrorKind::ControlFlowError,
                            format!("async function `{}` panicked", func_bg.name),
                            func_bg.span,
                        )),
                    };
                    fut_bg.resolve(res);
                });
                return Ok(Value::Future(fut));
            }
            let mut empty_scopes = Vec::new();
            return self.eval_async_fn_body_compiled(
                mod_idx,
                func,
                compiled,
                self_val,
                args,
                &mut empty_scopes,
            );
        }

        let mut param_scope = BTreeMap::new();
        if let Some(sv) = &self_val {
            param_scope.insert(
                "self".to_string(),
                Binding {
                    value: sv.clone(),
                    mutable: false,
                },
            );
        }
        for (param, val) in func.params.iter().zip(args.iter()) {
            if func.type_params.is_empty() {
                self.check_type_refinement_in_module(
                    &param.ty,
                    val,
                    call_span.or(Some(param.span)),
                    mod_idx,
                    &empty_subst,
                )?;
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

        if let Some(compiled) = compiled {
            if func.is_async {
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                let mut child = self.spawn_child();
                child.current_module_idx = mod_idx;
                let func_bg = func.clone();
                std::thread::spawn(move || {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        child.eval_async_fn_body_compiled(
                            mod_idx,
                            &func_bg,
                            &compiled,
                            self_val,
                            args,
                            &mut scopes,
                        )
                    }));
                    let res = match outcome {
                        Ok(Ok(val)) => Ok(val),
                        Ok(Err(err)) => Err(err),
                        Err(_) => Err(RuntimeError::with_span(
                            RuntimeErrorKind::ControlFlowError,
                            format!("async function `{}` panicked", func_bg.name),
                            func_bg.span,
                        )),
                    };
                    fut_bg.resolve(res);
                });
                return Ok(Value::Future(fut));
            }
            return self.eval_async_fn_body_compiled(
                mod_idx,
                func,
                &compiled,
                self_val,
                args,
                &mut scopes,
            );
        }

        if func.is_async {
            let fut = FutureHandle::new_pending();
            let fut_bg = fut.clone();
            let mut child = self.spawn_child();
            child.current_module_idx = mod_idx;
            let func_bg = func.clone();
            std::thread::spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    child.eval_async_fn_body(mod_idx, &func_bg, &mut scopes)
                }));
                let res = match outcome {
                    Ok(Ok(val)) => Ok(val),
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err(RuntimeError::with_span(
                        RuntimeErrorKind::ControlFlowError,
                        format!("async function `{}` panicked", func_bg.name),
                        func_bg.span,
                    )),
                };
                fut_bg.resolve(res);
            });
            return Ok(Value::Future(fut));
        }

        self.eval_async_fn_body(mod_idx, func, &mut scopes)
    }

    fn eval_async_fn_body_compiled(
        &mut self,
        mod_idx: usize,
        func: &FnDecl,
        compiled: &crate::bytecode::CompiledFn,
        self_val: Option<Value>,
        args: Vec<Value>,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<Value, RuntimeError> {
        let empty_subst = HashMap::new();
        let ret_val = crate::bytecode::exec_compiled_fn(self, mod_idx, compiled, self_val, args)?;

        if func.type_params.is_empty()
            && let Some(ret_ty) = &func.return_type
        {
            self.check_type_refinement_in_module(
                ret_ty,
                &ret_val,
                Some(func.span),
                mod_idx,
                &empty_subst,
            )?;
        }

        if !func.ensures.is_empty() {
            self.check_ensures(&func.name, &func.ensures, &ret_val, scopes)?;
        }

        Ok(ret_val)
    }

    fn eval_async_fn_body(
        &mut self,
        mod_idx: usize,
        func: &FnDecl,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<Value, RuntimeError> {
        let empty_subst = HashMap::new();
        let (tail_val, flow) = self.eval_block(&func.body, scopes)?;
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

        if func.type_params.is_empty()
            && let Some(ret_ty) = &func.return_type
        {
            self.check_type_refinement_in_module(
                ret_ty,
                &ret_val,
                Some(func.span),
                mod_idx,
                &empty_subst,
            )?;
        }

        self.check_ensures(&func.name, &func.ensures, &ret_val, scopes)?;

        Ok(ret_val)
    }

    pub fn check_requires_only(
        &mut self,
        func: &FnDecl,
        args: &[Value],
    ) -> Result<bool, RuntimeError> {
        self.check_requires_only_in_module(self.current_module_idx, func, args)
    }

    pub fn check_requires_only_in_module(
        &mut self,
        mod_idx: usize,
        func: &FnDecl,
        args: &[Value],
    ) -> Result<bool, RuntimeError> {
        if args.len() != func.params.len() {
            return Ok(false);
        }
        let prev_mod = self.current_module_idx;
        self.current_module_idx = mod_idx;

        let empty_subst = HashMap::new();
        let mut param_scope = BTreeMap::new();
        for (param, val) in func.params.iter().zip(args.iter()) {
            if self
                .check_type_refinement_in_module(
                    &param.ty,
                    val,
                    Some(param.span),
                    mod_idx,
                    &empty_subst,
                )
                .is_err()
            {
                self.current_module_idx = prev_mod;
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
            let eval_res = self.eval_expr_value(req, &mut scopes);
            match eval_res {
                Ok(Value::Bool(true)) => {}
                Ok(Value::Bool(false)) => {
                    self.current_module_idx = prev_mod;
                    return Ok(false);
                }
                Ok(other) => {
                    self.current_module_idx = prev_mod;
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "`requires` must evaluate to Bool, found {}",
                            other.type_name()
                        ),
                        req.span,
                    ));
                }
                Err(e) => {
                    self.current_module_idx = prev_mod;
                    return Err(e);
                }
            }
        }
        self.current_module_idx = prev_mod;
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
                        params[0].name.clone(),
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
        let subst = HashMap::new();
        self.check_type_refinement_in_module(ty_expr, val, span, self.current_module_idx, &subst)
    }

    pub fn check_type_refinement_in_module(
        &mut self,
        ty_expr: &TypeExpr,
        val: &Value,
        span: Option<Span>,
        mod_idx: usize,
        subst: &HashMap<String, (TypeExpr, usize)>,
    ) -> Result<(), RuntimeError> {
        let TypeExpr::Named { name, args, .. } = ty_expr else {
            return Ok(());
        };

        if args.is_empty()
            && let Some((concrete_ty, concrete_mod_idx)) = subst.get(name)
        {
            let empty = HashMap::new();
            return self.check_type_refinement_in_module(
                concrete_ty,
                val,
                span,
                *concrete_mod_idx,
                &empty,
            );
        }

        if let Some((alias_mod_idx, alias)) = self
            .program
            .resolve_type_alias(mod_idx, name)
            .map(|(i, a)| (i, a.clone()))
        {
            let alias_subst = build_type_subst(&alias.type_params, args, mod_idx, subst);
            self.check_type_refinement_in_module(
                &alias.base,
                val,
                span,
                alias_mod_idx,
                &alias_subst,
            )?;
            if let Some(constraint) = &alias.constraint {
                self.check_constraint(&alias.name, constraint, val, span, alias_mod_idx)?;
            }
            return Ok(());
        }

        match name.as_str() {
            "Option" if args.len() == 1 => {
                if let Value::Option(Some(inner)) = val {
                    self.check_type_refinement_in_module(&args[0], inner, span, mod_idx, subst)?;
                }
            }
            "Result" if args.len() == 2 => match val {
                Value::Result(Ok(inner)) => {
                    self.check_type_refinement_in_module(&args[0], inner, span, mod_idx, subst)?;
                }
                Value::Result(Err(inner)) => {
                    self.check_type_refinement_in_module(&args[1], inner, span, mod_idx, subst)?;
                }
                _ => {}
            },
            "List" if args.len() == 1 => {
                if let Value::List(items) = val {
                    for item in items.iter() {
                        self.check_type_refinement_in_module(
                            &args[0], item, span, mod_idx, subst,
                        )?;
                    }
                }
            }
            "Map" if args.len() == 2 => {
                if let Value::Map(entries) = val {
                    for (k, v) in entries.iter() {
                        self.check_type_refinement_in_module(
                            &args[0],
                            &k.to_value(),
                            span,
                            mod_idx,
                            subst,
                        )?;
                        self.check_type_refinement_in_module(&args[1], v, span, mod_idx, subst)?;
                    }
                }
            }
            other => {
                if let Some((st_mod_idx, st)) = self
                    .program
                    .resolve_type_struct(mod_idx, other)
                    .map(|(i, s)| (i, s.clone()))
                {
                    if let Value::Struct { fields, .. } = val {
                        let st_subst = build_type_subst(&st.type_params, args, mod_idx, subst);
                        for f in &st.fields {
                            if let Some(fv) = fields.get(&f.name) {
                                self.check_type_refinement_in_module(
                                    &f.ty,
                                    fv,
                                    span,
                                    st_mod_idx,
                                    &st_subst,
                                )?;
                            }
                        }
                    }
                } else if let Some((en_mod_idx, en)) = self
                    .program
                    .resolve_type_enum(mod_idx, other)
                    .map(|(i, e)| (i, e.clone()))
                    && let Value::EnumVariant { variant, kind, .. } = val
                    && let Some(vdecl) = en.variants.iter().find(|v| v.name == *variant)
                {
                    let en_subst = build_type_subst(&en.type_params, args, mod_idx, subst);
                    match (&vdecl.kind, kind) {
                        (VariantKind::Tuple(tys), EnumVariantKind::Tuple(vals)) => {
                            for (t, v) in tys.iter().zip(vals.iter()) {
                                self.check_type_refinement_in_module(
                                    t, v, span, en_mod_idx, &en_subst,
                                )?;
                            }
                        }
                        (VariantKind::Struct(f_decls), EnumVariantKind::Struct(f_vals)) => {
                            for f in f_decls {
                                if let Some(fv) = f_vals.get(&f.name) {
                                    self.check_type_refinement_in_module(
                                        &f.ty, fv, span, en_mod_idx, &en_subst,
                                    )?;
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
        alias_mod_idx: usize,
    ) -> Result<(), RuntimeError> {
        let prev_mod = self.current_module_idx;
        self.current_module_idx = alias_mod_idx;
        let res = self.check_constraint_inner(alias_name, constraint, val, span);
        self.current_module_idx = prev_mod;
        res
    }

    fn check_constraint_inner(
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
                    if let ExprKind::MethodCall {
                        receiver,
                        method,
                        type_args,
                        args,
                    } = &value.kind
                        && type_args.is_empty()
                        && matches!(method.as_str(), "push" | "set" | "remove")
                        && matches!(&receiver.kind, ExprKind::Ident(r) if r == target)
                    {
                        let mut eval_args = Vec::with_capacity(args.len());
                        for a in args {
                            let (av, flow) = self.eval_expr(a, scopes)?;
                            if !matches!(flow, Flow::None) {
                                return Ok((Value::Unit, flow));
                            }
                            eval_args.push(av);
                        }
                        let mut prev_opt = None;
                        for scope in scopes.iter_mut().rev() {
                            if let Some(binding) = scope.get_mut(target) {
                                if !binding.mutable {
                                    return Err(RuntimeError::with_span(
                                        RuntimeErrorKind::TypeError,
                                        format!("cannot assign to immutable variable `{target}`"),
                                        *span,
                                    ));
                                }
                                prev_opt = Some(std::mem::replace(&mut binding.value, Value::Unit));
                                break;
                            }
                        }
                        let Some(prev) = prev_opt else {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::UndefinedSymbol,
                                format!("undefined variable `{target}`"),
                                *span,
                            ));
                        };
                        let res = self.eval_method_or_builtin(
                            prev.clone(),
                            method,
                            eval_args,
                            value.span,
                        );
                        match res {
                            Ok(new_val) => {
                                for scope in scopes.iter_mut().rev() {
                                    if let Some(binding) = scope.get_mut(target) {
                                        binding.value = new_val;
                                        break;
                                    }
                                }
                            }
                            Err(err) => {
                                for scope in scopes.iter_mut().rev() {
                                    if let Some(binding) = scope.get_mut(target) {
                                        binding.value = prev;
                                        break;
                                    }
                                }
                                return Err(err);
                            }
                        }
                    } else {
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
                    let mod_idx = self.current_module_idx;
                    for method in &mock.methods {
                        let key = self.program.resolve_capability_key(
                            mod_idx,
                            &mock.capability,
                            &method.name,
                        );
                        self.mocks.insert(
                            key,
                            MockEntry {
                                func: method.clone(),
                                module_idx: mod_idx,
                            },
                        );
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
                if let Some(b) = lookup_binding(scopes, name) {
                    return Ok((b.value.clone(), Flow::None));
                }
                if let Some((mod_idx, fn_decl)) =
                    self.program.resolve_function(self.current_module_idx, name)
                {
                    return Ok((
                        Value::Function {
                            module_idx: mod_idx,
                            name: fn_decl.name.clone(),
                        },
                        Flow::None,
                    ));
                }
                Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("undefined identifier `{name}`"),
                    expr.span,
                ))
            }
            ExprKind::Path(segments) => {
                if segments.len() == 2 && segments[0] == "Option" && segments[1] == "None" {
                    return Ok((Value::Option(None), Flow::None));
                }
                if let Some((mod_idx, fn_decl)) = self
                    .program
                    .resolve_qualified_function(self.current_module_idx, segments)
                {
                    return Ok((
                        Value::Function {
                            module_idx: mod_idx,
                            name: fn_decl.name.clone(),
                        },
                        Flow::None,
                    ));
                }
                if segments.len() >= 2 {
                    let enum_path = &segments[..segments.len() - 1];
                    let variant = &segments[segments.len() - 1];
                    if let Some((_, en)) =
                        self.program.resolve_enum(self.current_module_idx, enum_path)
                        && let Some(v) = en.variants.iter().find(|v| &v.name == variant)
                        && matches!(v.kind, VariantKind::Unit)
                    {
                        return Ok((
                            Value::EnumVariant {
                                enum_name: en.name.clone(),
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
                self.eval_call(callee, eval_args, expr.span, scopes)
            }
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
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
                    let key = self.program.resolve_capability_key(
                        self.current_module_idx,
                        cap_name,
                        method,
                    );
                    let val = self.call_capability_with_types(
                        key,
                        type_args,
                        eval_args,
                        expr.span,
                    )?;
                    return Ok((val, Flow::None));
                }

                if let ExprKind::Path(segments) = &receiver.kind
                    && segments.len() >= 2
                {
                    let mod_key = segments[..segments.len() - 1].join("::");
                    let cap_name = segments.last().unwrap();
                    if let Some(&target_idx) = self
                        .program
                        .modules
                        .get(self.current_module_idx)
                        .and_then(|m| m.imported_modules.get(&mod_key))
                        && self
                            .program
                            .modules
                            .get(target_idx)
                            .is_some_and(|tm| tm.capabilities.contains_key(cap_name))
                    {
                        let origin_module = if is_builtin_cap_method(cap_name, method) {
                            None
                        } else {
                            Some(target_idx)
                        };
                        let key = MockKey {
                            origin_module,
                            capability: cap_name.clone(),
                            method: method.clone(),
                        };
                        let val = self.call_capability_with_types(
                            key,
                            type_args,
                            eval_args,
                            expr.span,
                        )?;
                        return Ok((val, Flow::None));
                    }
                }

                let (recv_val, flow) = self.eval_expr(receiver, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                let val = self.eval_method_or_builtin(recv_val, method, eval_args, expr.span)?;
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

                if let Some((_, st)) = self.program.resolve_struct(self.current_module_idx, path) {
                    return Ok((
                        Value::Struct {
                            name: st.name.clone(),
                            fields: field_map,
                        },
                        Flow::None,
                    ));
                }

                if path.len() >= 2 {
                    let enum_path = &path[..path.len() - 1];
                    let variant = &path[path.len() - 1];
                    if let Some((_, en)) =
                        self.program.resolve_enum(self.current_module_idx, enum_path)
                        && en
                            .variants
                            .iter()
                            .any(|v| &v.name == variant && matches!(v.kind, VariantKind::Struct(_)))
                    {
                        return Ok((
                            Value::EnumVariant {
                                enum_name: en.name.clone(),
                                variant: variant.clone(),
                                kind: EnumVariantKind::Struct(field_map),
                            },
                            Flow::None,
                        ));
                    }
                }

                if path.len() == 1 {
                    Ok((
                        Value::Struct {
                            name: path[0].clone(),
                            fields: field_map,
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
                Ok((Value::list(out), Flow::None))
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
            ExprKind::Await(inner) => {
                let (val, flow) = self.eval_expr(inner, scopes)?;
                if !matches!(flow, Flow::None) {
                    return Ok((Value::Unit, flow));
                }
                match val {
                    Value::Future(fut) => {
                        let resolved = fut.await_val()?;
                        Ok((resolved, Flow::None))
                    }
                    other => Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("`.await` requires Future, found {}", other.type_name()),
                        expr.span,
                    )),
                }
            }
            ExprKind::Closure { params, body } => Ok((
                Value::Closure(ClosureValue {
                    params: params.iter().map(|p| p.name.clone()).collect(),
                    body: (**body).clone(),
                    env: scopes.clone(),
                    module_idx: self.current_module_idx,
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
                    if match_pattern(
                        &arm.pattern,
                        &scrut_val,
                        &mut bindings,
                        &self.program,
                        self.current_module_idx,
                    ) {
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
                        for item in items.iter().cloned() {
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
    ) -> Result<(Value, Flow), RuntimeError> {
        match &callee.kind {
            ExprKind::Ident(name) => {
                if let Some(binding) = lookup_binding(scopes, name) {
                    let val = self.invoke_callable(binding.value.clone(), args, call_span)?;
                    return Ok((val, Flow::None));
                }

                match name.as_str() {
                    "Ok" => {
                        expect_arity("Ok", 1, args.len(), call_span)?;
                        return Ok((
                            Value::Result(Ok(Box::new(args.into_iter().next().unwrap()))),
                            Flow::None,
                        ));
                    }
                    "Err" => {
                        expect_arity("Err", 1, args.len(), call_span)?;
                        return Ok((
                            Value::Result(Err(Box::new(args.into_iter().next().unwrap()))),
                            Flow::None,
                        ));
                    }
                    "Some" => {
                        expect_arity("Some", 1, args.len(), call_span)?;
                        return Ok((
                            Value::Option(Some(Box::new(args.into_iter().next().unwrap()))),
                            Flow::None,
                        ));
                    }
                    "assert" => {
                        expect_arity("assert", 2, args.len(), call_span)?;
                        let mut it = args.into_iter();
                        let cond = it.next().unwrap();
                        let msg = it.next().unwrap();
                        let Value::Bool(b) = cond else {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!(
                                    "`assert` expects Bool condition, found {}",
                                    cond.type_name()
                                ),
                                call_span,
                            ));
                        };
                        let Value::String(msg_str) = msg else {
                            return Err(RuntimeError::with_span(
                                RuntimeErrorKind::TypeError,
                                format!(
                                    "`assert` expects String message, found {}",
                                    msg.type_name()
                                ),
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
                        return Ok((Value::Unit, Flow::None));
                    }
                    "to_string" => {
                        expect_arity("to_string", 1, args.len(), call_span)?;
                        let val = args.into_iter().next().unwrap();
                        return Ok((Value::String(val.to_vitro_string()), Flow::None));
                    }
                    "min" => {
                        expect_arity("min", 2, args.len(), call_span)?;
                        let (a, b) = expect_two_ints("min", &args, call_span)?;
                        return Ok((Value::Int(a.min(b)), Flow::None));
                    }
                    "max" => {
                        expect_arity("max", 2, args.len(), call_span)?;
                        let (a, b) = expect_two_ints("max", &args, call_span)?;
                        return Ok((Value::Int(a.max(b)), Flow::None));
                    }
                    "parse_int" => {
                        expect_arity("parse_int", 1, args.len(), call_span)?;
                        let s = expect_str(&args[0], "parse_int", call_span)?;
                        let res = match s.parse::<i64>() {
                            Ok(n) => Ok(Box::new(Value::Int(n))),
                            Err(e) => Err(Box::new(Value::String(e.to_string()))),
                        };
                        return Ok((Value::Result(res), Flow::None));
                    }
                    _ => {}
                }

                if let Some((fn_mod_idx, func)) = self
                    .program
                    .resolve_function(self.current_module_idx, name)
                    .map(|(i, f)| (i, f.clone()))
                {
                    let val =
                        self.invoke_fn_decl_in_module(fn_mod_idx, &func, args, Some(call_span))?;
                    return Ok((val, Flow::None));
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
                            return Ok((Value::map(BTreeMap::new()), Flow::None));
                        }
                        ("Channel", "new") => {
                            expect_arity("Channel::new", 0, args.len(), call_span)?;
                            return Ok((Value::Channel(ChannelHandle::new()), Flow::None));
                        }
                        ("Option", "Some") => {
                            expect_arity("Option::Some", 1, args.len(), call_span)?;
                            return Ok((
                                Value::Option(Some(Box::new(args.into_iter().next().unwrap()))),
                                Flow::None,
                            ));
                        }
                        ("Result", "Ok") => {
                            expect_arity("Result::Ok", 1, args.len(), call_span)?;
                            return Ok((
                                Value::Result(Ok(Box::new(args.into_iter().next().unwrap()))),
                                Flow::None,
                            ));
                        }
                        ("Result", "Err") => {
                            expect_arity("Result::Err", 1, args.len(), call_span)?;
                            return Ok((
                                Value::Result(Err(Box::new(args.into_iter().next().unwrap()))),
                                Flow::None,
                            ));
                        }
                        _ => {}
                    }
                }

                if let Some((fn_mod_idx, func)) = self
                    .program
                    .resolve_qualified_function(self.current_module_idx, segments)
                    .map(|(i, f)| (i, f.clone()))
                {
                    let val =
                        self.invoke_fn_decl_in_module(fn_mod_idx, &func, args, Some(call_span))?;
                    return Ok((val, Flow::None));
                }

                if segments.len() >= 2 {
                    let enum_path = &segments[..segments.len() - 1];
                    let variant_name = &segments[segments.len() - 1];
                    if let Some((_, en)) =
                        self.program.resolve_enum(self.current_module_idx, enum_path)
                        && let Some(v) = en.variants.iter().find(|v| &v.name == variant_name)
                    {
                        match &v.kind {
                            VariantKind::Tuple(tys) => {
                                expect_arity(
                                    &format!("{}::{variant_name}", en.name),
                                    tys.len(),
                                    args.len(),
                                    call_span,
                                )?;
                                return Ok((
                                    Value::EnumVariant {
                                        enum_name: en.name.clone(),
                                        variant: variant_name.clone(),
                                        kind: EnumVariantKind::Tuple(args),
                                    },
                                    Flow::None,
                                ));
                            }
                            VariantKind::Unit | VariantKind::Struct(_) => {
                                return Err(RuntimeError::with_span(
                                    RuntimeErrorKind::TypeError,
                                    format!("`{}::{variant_name}` is not a tuple variant", en.name),
                                    call_span,
                                ));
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
                    return Ok((Value::Unit, flow));
                }
                let val = self.invoke_callable(callee_val, args, call_span)?;
                Ok((val, Flow::None))
            }
        }
    }

    fn invoke_callable(
        &mut self,
        callable: Value,
        args: Vec<Value>,
        call_span: Span,
    ) -> Result<Value, RuntimeError> {
        match callable {
            Value::Closure(closure) => self.invoke_closure(closure, args, call_span),
            Value::Function { module_idx, name } => {
                self.invoke_module_fn(module_idx, &name, args, Some(call_span))
            }
            other => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot call value of type {}", other.type_name()),
                call_span,
            )),
        }
    }

    fn invoke_closure(
        &mut self,
        closure: ClosureValue,
        args: Vec<Value>,
        call_span: Span,
    ) -> Result<Value, RuntimeError> {
        expect_arity("<closure>", closure.params.len(), args.len(), call_span)?;
        let prev_mod = self.current_module_idx;
        self.current_module_idx = closure.module_idx;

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
        let res = self.eval_expr(&closure.body, &mut scopes);
        self.current_module_idx = prev_mod;

        let (val, flow) = res?;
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

    fn eval_builtin_method(
        &mut self,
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
                "split" => {
                    expect_arity("String.split", 1, args.len(), span)?;
                    let sep = expect_str(&args[0], "String.split", span)?;
                    let parts = s.split(sep).map(|p| Value::String(p.to_string())).collect();
                    Ok(Value::list(parts))
                }
                "replace" => {
                    expect_arity("String.replace", 2, args.len(), span)?;
                    let from = expect_str(&args[0], "String.replace", span)?;
                    let to = expect_str(&args[1], "String.replace", span)?;
                    Ok(Value::String(s.replace(from, to)))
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
                    Arc::make_mut(&mut items).push(args.into_iter().next().unwrap());
                    Ok(Value::List(items))
                }
                "map" => {
                    expect_arity("List.map", 1, args.len(), span)?;
                    let f = args.into_iter().next().unwrap();
                    let mut out = Vec::with_capacity(items.len());
                    for item in items.iter().cloned() {
                        self.tick(span)?;
                        out.push(self.invoke_callable(f.clone(), vec![item], span)?);
                    }
                    Ok(Value::list(out))
                }
                "filter" => {
                    expect_arity("List.filter", 1, args.len(), span)?;
                    let f = args.into_iter().next().unwrap();
                    let mut out = Vec::new();
                    for item in items.iter().cloned() {
                        self.tick(span)?;
                        let keep = self.invoke_callable(f.clone(), vec![item.clone()], span)?;
                        match keep {
                            Value::Bool(true) => out.push(item),
                            Value::Bool(false) => {}
                            other => {
                                return Err(RuntimeError::with_span(
                                    RuntimeErrorKind::TypeError,
                                    format!(
                                        "List.filter predicate must return Bool, found {}",
                                        other.type_name()
                                    ),
                                    span,
                                ));
                            }
                        }
                    }
                    Ok(Value::list(out))
                }
                "fold" => {
                    expect_arity("List.fold", 2, args.len(), span)?;
                    let mut it = args.into_iter();
                    let mut acc = it.next().unwrap();
                    let f = it.next().unwrap();
                    for item in items.iter().cloned() {
                        self.tick(span)?;
                        acc = self.invoke_callable(f.clone(), vec![acc, item], span)?;
                    }
                    Ok(acc)
                }
                "join" => {
                    expect_arity("List.join", 1, args.len(), span)?;
                    let sep = expect_str(&args[0], "List.join", span)?;
                    let mut strs = Vec::with_capacity(items.len());
                    for item in items.iter() {
                        match item {
                            Value::String(s) => strs.push(s.as_str()),
                            other => {
                                return Err(RuntimeError::with_span(
                                    RuntimeErrorKind::TypeError,
                                    format!(
                                        "List.join requires List<String>, found element of type {}",
                                        other.type_name()
                                    ),
                                    span,
                                ));
                            }
                        }
                    }
                    Ok(Value::String(strs.join(sep)))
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
                    Arc::make_mut(&mut map).insert(key, v_val);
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
                    Arc::make_mut(&mut map).remove(&key);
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
            Value::Task(task) => match method {
                "join" => {
                    expect_arity("Task.join", 0, args.len(), span)?;
                    let res = match task.join() {
                        Ok(val) => Ok(Box::new(val)),
                        Err(msg) => Err(Box::new(Value::String(msg))),
                    };
                    Ok(Value::Result(res))
                }
                _ => Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("Task has no method `{method}`"),
                    span,
                )),
            },
            Value::Channel(ch) => match method {
                "send" => {
                    expect_arity("Channel.send", 1, args.len(), span)?;
                    let val = args.into_iter().next().unwrap();
                    let res = match ch.send(val) {
                        Ok(()) => Ok(Box::new(Value::Unit)),
                        Err(msg) => Err(Box::new(Value::String(msg))),
                    };
                    Ok(Value::Result(res))
                }
                "recv" => {
                    expect_arity("Channel.recv", 0, args.len(), span)?;
                    Ok(Value::Option(ch.recv().map(Box::new)))
                }
                "try_recv" => {
                    expect_arity("Channel.try_recv", 0, args.len(), span)?;
                    Ok(Value::Option(ch.try_recv().map(Box::new)))
                }
                "close" => {
                    expect_arity("Channel.close", 0, args.len(), span)?;
                    ch.close();
                    Ok(Value::Unit)
                }
                _ => Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("Channel has no method `{method}`"),
                    span,
                )),
            },
            Value::Future(fut) => match method {
                "is_ready" => {
                    expect_arity("Future.is_ready", 0, args.len(), span)?;
                    Ok(Value::Bool(fut.is_ready()))
                }
                _ => Err(RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("Future has no method `{method}`"),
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

    fn eval_method_or_builtin(
        &mut self,
        recv_val: Value,
        method: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let impl_target = recv_val
            .impl_type_name()
            .and_then(|tname| {
                self.program
                    .resolve_impl_method(tname, method)
                    .map(|(mod_idx, fn_decl)| (mod_idx, fn_decl.clone()))
            });

        if matches!(recv_val, Value::Struct { .. } | Value::EnumVariant { .. })
            && let Some((impl_mod_idx, fn_decl)) = impl_target
        {
            return self.invoke_fn_decl_with_self(
                impl_mod_idx,
                &fn_decl,
                Some(recv_val),
                args,
                Some(span),
            );
        }

        match self.eval_builtin_method(recv_val.clone(), method, args.clone(), span) {
            Ok(v) => Ok(v),
            Err(err) if err.kind == RuntimeErrorKind::UndefinedSymbol => {
                if let Some((impl_mod_idx, fn_decl)) = impl_target {
                    self.invoke_fn_decl_with_self(
                        impl_mod_idx,
                        &fn_decl,
                        Some(recv_val),
                        args,
                        Some(span),
                    )
                } else {
                    Err(err)
                }
            }
            Err(err) => Err(err),
        }
    }

    fn call_capability_with_types(
        &mut self,
        key: MockKey,
        type_args: &[TypeExpr],
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let cap = key.capability.clone();
        let method = key.method.clone();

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
                self.push_stdout(msg.clone());
            } else if cap == "log"
                && (method == "info" || method == "warn")
                && let (Some(Value::String(event)), Some(Value::String(detail))) =
                    (args.first(), args.get(1))
            {
                self.push_log(LogEntry {
                    level: method.to_string(),
                    event: event.clone(),
                    detail: detail.clone(),
                });
            }

            self.trace
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(ev.clone());
            return Ok(ev.result);
        }

        let result = if let Some(mock_entry) = self.mocks.get(&key).cloned() {
            self.invoke_fn_decl_in_module(
                mock_entry.module_idx,
                &mock_entry.func,
                args.clone(),
                Some(span),
            )?
        } else {
            self.exec_builtin_capability(&cap, &method, type_args, &args, span)?
        };

        self.push_trace_event(cap, method, args, result.clone());
        Ok(result)
    }

    fn exec_builtin_capability(
        &mut self,
        cap: &str,
        method: &str,
        type_args: &[TypeExpr],
        args: &[Value],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match (cap, method) {
            ("io", "println") => {
                expect_arity("io.println", 1, args.len(), span)?;
                let msg = expect_str(&args[0], "io.println", span)?;
                self.push_stdout(msg.to_string());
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
                self.push_log(LogEntry {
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
                        format!(
                            "json.stringify_int expects Int, found {}",
                            args[0].type_name()
                        ),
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
                        format!(
                            "json.object expects List<String>, found {}",
                            args[0].type_name()
                        ),
                        span,
                    ));
                };
                let mut parts = Vec::with_capacity(pairs.len());
                for p in pairs.iter() {
                    parts.push(expect_str(p, "json.object", span)?.to_string());
                }
                Ok(Value::String(format!("{{{}}}", parts.join(","))))
            }
            ("json", "parse_object") => {
                expect_arity("json.parse_object", 1, args.len(), span)?;
                let raw = expect_str(&args[0], "json.parse_object", span)?;
                let res = match json_parse_object_map(raw) {
                    Ok(entries) => {
                        let map = entries
                            .into_iter()
                            .map(|(k, v)| (ValueKey::String(k), Value::String(v)))
                            .collect();
                        Ok(Box::new(Value::map(map)))
                    }
                    Err(err) => Err(Box::new(Value::String(err))),
                };
                Ok(Value::Result(res))
            }
            ("json", "get_str") => {
                expect_arity("json.get_str", 2, args.len(), span)?;
                let raw = expect_str(&args[0], "json.get_str", span)?;
                let key = expect_str(&args[1], "json.get_str", span)?;
                Ok(Value::Option(
                    json_get_str(raw, key).map(|s| Box::new(Value::String(s))),
                ))
            }
            ("json", "get_int") => {
                expect_arity("json.get_int", 2, args.len(), span)?;
                let raw = expect_str(&args[0], "json.get_int", span)?;
                let key = expect_str(&args[1], "json.get_int", span)?;
                Ok(Value::Option(
                    json_get_int(raw, key).map(|n| Box::new(Value::Int(n))),
                ))
            }
            ("json", "get_bool") => {
                expect_arity("json.get_bool", 2, args.len(), span)?;
                let raw = expect_str(&args[0], "json.get_bool", span)?;
                let key = expect_str(&args[1], "json.get_bool", span)?;
                Ok(Value::Option(
                    json_get_bool(raw, key).map(|b| Box::new(Value::Bool(b))),
                ))
            }
            ("json", "get_float") => {
                expect_arity("json.get_float", 2, args.len(), span)?;
                let raw = expect_str(&args[0], "json.get_float", span)?;
                let key = expect_str(&args[1], "json.get_float", span)?;
                Ok(Value::Option(
                    json_get_float(raw, key).map(|f| Box::new(Value::Float(f))),
                ))
            }
            ("json", "get_path") => {
                expect_arity("json.get_path", 2, args.len(), span)?;
                let raw = expect_str(&args[0], "json.get_path", span)?;
                let path = expect_str(&args[1], "json.get_path", span)?;
                Ok(Value::Option(
                    json_get_path(raw, path).map(|s| Box::new(Value::String(s))),
                ))
            }
            ("json", "parse_list") => {
                expect_arity("json.parse_list", 1, args.len(), span)?;
                let raw = expect_str(&args[0], "json.parse_list", span)?;
                let res = match json_parse_list(raw) {
                    Ok(items) => Ok(Box::new(Value::list(
                        items.into_iter().map(Value::String).collect(),
                    ))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("json", "encode") | ("json", "encode_pretty") => {
                expect_arity(&format!("json.{method}"), 1, args.len(), span)?;
                let jval = value_to_wire_json(&args[0]).map_err(|msg| {
                    RuntimeError::with_span(RuntimeErrorKind::TypeError, msg, span)
                })?;
                Ok(Value::String(if method == "encode_pretty" {
                    jval.to_pretty_string()
                } else {
                    jval.to_compact_string()
                }))
            }
            ("json", "decode") => {
                expect_arity("json.decode", 1, args.len(), span)?;
                let raw = expect_str(&args[0], "json.decode", span)?;
                let Some(target_ty) = type_args.first() else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        "json.decode requires a type argument, e.g. `json.decode::<User>(raw)`",
                        span,
                    ));
                };
                let res = match parse_json(raw) {
                    Ok(jval) => {
                        match wire_json_to_value(&jval, target_ty, self.current_module_idx, &self.program) {
                            Ok(v) => Ok(Box::new(v)),
                            Err(e) => Err(Box::new(Value::String(e))),
                        }
                    }
                    Err(e) => Err(Box::new(Value::String(e.message))),
                };
                Ok(Value::Result(res))
            }
            ("hash", "sha256") => {
                expect_arity("hash.sha256", 1, args.len(), span)?;
                let input = expect_str(&args[0], "hash.sha256", span)?;
                Ok(Value::String(sha256_hex(input.as_bytes())))
            }
            ("env", "args") => {
                expect_arity("env.args", 0, args.len(), span)?;
                let items = match &self.prog_args {
                    Some(injected) => injected.iter().cloned().map(Value::String).collect(),
                    None => std::env::args().map(Value::String).collect(),
                };
                Ok(Value::list(items))
            }
            ("env", "get") => {
                expect_arity("env.get", 1, args.len(), span)?;
                let key = expect_str(&args[0], "env.get", span)?;
                Ok(Value::Option(
                    std::env::var(key).ok().map(|v| Box::new(Value::String(v))),
                ))
            }
            ("task", "sleep_ms") => {
                expect_arity("task.sleep_ms", 1, args.len(), span)?;
                let Value::Int(ms) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("task.sleep_ms expects Int, found {}", args[0].type_name()),
                        span,
                    ));
                };
                if ms > 0 {
                    std::thread::sleep(Duration::from_millis(ms as u64));
                }
                Ok(Value::Unit)
            }
            ("task", "spawn") => {
                expect_arity("task.spawn", 1, args.len(), span)?;
                let f = args[0].clone();
                if !matches!(f, Value::Closure(_) | Value::Function { .. }) {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "task.spawn expects Fn() -> T, found {}",
                            f.type_name()
                        ),
                        span,
                    ));
                }
                let mut child = self.spawn_child();
                let jh = std::thread::spawn(move || {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        child.invoke_callable(f, Vec::new(), span)
                    }));
                    match res {
                        Ok(Ok(val)) => Ok(val),
                        Ok(Err(err)) => Err(err.to_string()),
                        Err(_) => Err("task panicked".to_string()),
                    }
                });
                Ok(Value::Task(TaskHandle::new(jh)))
            }
            ("task", "parallel_map") => {
                expect_arity("task.parallel_map", 2, args.len(), span)?;
                let Value::List(items) = &args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "task.parallel_map expects List, found {}",
                            args[0].type_name()
                        ),
                        span,
                    ));
                };
                let f = args[1].clone();
                if !matches!(f, Value::Closure(_) | Value::Function { .. }) {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "task.parallel_map expects Fn(T) -> R, found {}",
                            f.type_name()
                        ),
                        span,
                    ));
                }
                self.exec_parallel_map(items, f, span)
            }
            ("http", "get") => {
                expect_arity("http.get", 1, args.len(), span)?;
                let url = expect_str(&args[0], "http.get", span)?;
                let res = match http_request_raw("GET", url, &BTreeMap::new(), "", false) {
                    Ok((_, body)) => Ok(Box::new(Value::String(body))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("http", "post") => {
                expect_arity("http.post", 3, args.len(), span)?;
                let url = expect_str(&args[0], "http.post", span)?;
                let body = expect_str(&args[1], "http.post", span)?;
                let content_type = expect_str(&args[2], "http.post", span)?;
                let mut headers = BTreeMap::new();
                if !content_type.is_empty() {
                    headers.insert("Content-Type".to_string(), content_type.to_string());
                }
                let res = match http_request_raw("POST", url, &headers, body, false) {
                    Ok((_, resp_body)) => Ok(Box::new(Value::String(resp_body))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("http", "request") => {
                expect_arity("http.request", 4, args.len(), span)?;
                let http_method = expect_str(&args[0], "http.request", span)?;
                let url = expect_str(&args[1], "http.request", span)?;
                let headers = extract_string_map(&args[2], "http.request", span)?;
                let body = expect_str(&args[3], "http.request", span)?;
                let res = match http_request_raw(http_method, url, &headers, body, false) {
                    Ok((status, resp_body)) => Ok(Box::new(http_response_map_val(status, resp_body))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("http", "respond_once") => {
                expect_arity("http.respond_once", 3, args.len(), span)?;
                let Value::Int(port) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "http.respond_once expects Int port, found {}",
                            args[0].type_name()
                        ),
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
            ("http", "serve") => {
                expect_arity("http.serve", 3, args.len(), span)?;
                let Value::Int(port) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("http.serve expects Int port, found {}", args[0].type_name()),
                        span,
                    ));
                };
                let Value::Int(max_requests) = args[1] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "http.serve expects Int max_requests, found {}",
                            args[1].type_name()
                        ),
                        span,
                    ));
                };
                let handler = args[2].clone();
                if !matches!(handler, Value::Closure(_) | Value::Function { .. }) {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "http.serve expects Fn(String, String) -> String handler, found {}",
                            handler.type_name()
                        ),
                        span,
                    ));
                }
                self.exec_http_serve(port, max_requests, handler, span)
            }
            ("async_io", "sleep_ms") => {
                expect_arity("async_io.sleep_ms", 1, args.len(), span)?;
                let Value::Int(ms) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("async_io.sleep_ms expects Int, found {}", args[0].type_name()),
                        span,
                    ));
                };
                if ms <= 0 {
                    return Ok(Value::Future(FutureHandle::ready(Value::Unit)));
                }
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                schedule_timer_ms(ms, move || {
                    fut_bg.resolve(Ok(Value::Unit));
                });
                Ok(Value::Future(fut))
            }
            ("async_io", "yield_now") => {
                expect_arity("async_io.yield_now", 0, args.len(), span)?;
                std::thread::yield_now();
                Ok(Value::Future(FutureHandle::ready(Value::Unit)))
            }
            ("async_io", "read_text") => {
                expect_arity("async_io.read_text", 1, args.len(), span)?;
                let path = expect_str(&args[0], "async_io.read_text", span)?.to_string();
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                std::thread::spawn(move || {
                    let res = match std::fs::read_to_string(&path) {
                        Ok(content) => Ok(Box::new(Value::String(content))),
                        Err(err) => Err(Box::new(Value::String(err.to_string()))),
                    };
                    fut_bg.resolve(Ok(Value::Result(res)));
                });
                Ok(Value::Future(fut))
            }
            ("async_io", "write_text") => {
                expect_arity("async_io.write_text", 2, args.len(), span)?;
                let path = expect_str(&args[0], "async_io.write_text", span)?.to_string();
                let content = expect_str(&args[1], "async_io.write_text", span)?.to_string();
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                std::thread::spawn(move || {
                    let res = match std::fs::write(&path, content) {
                        Ok(()) => Ok(Box::new(Value::Unit)),
                        Err(err) => Err(Box::new(Value::String(err.to_string()))),
                    };
                    fut_bg.resolve(Ok(Value::Result(res)));
                });
                Ok(Value::Future(fut))
            }
            ("async_io", "http_get") => {
                expect_arity("async_io.http_get", 1, args.len(), span)?;
                let url = expect_str(&args[0], "async_io.http_get", span)?.to_string();
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                std::thread::spawn(move || {
                    let res = match async_http_get_nonblocking(&url) {
                        Ok(body) => Ok(Box::new(Value::String(body))),
                        Err(err) => Err(Box::new(Value::String(err))),
                    };
                    fut_bg.resolve(Ok(Value::Result(res)));
                });
                Ok(Value::Future(fut))
            }
            ("async_io", "http_post") => {
                expect_arity("async_io.http_post", 3, args.len(), span)?;
                let url = expect_str(&args[0], "async_io.http_post", span)?.to_string();
                let body = expect_str(&args[1], "async_io.http_post", span)?.to_string();
                let content_type =
                    expect_str(&args[2], "async_io.http_post", span)?.to_string();
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                std::thread::spawn(move || {
                    let mut headers = BTreeMap::new();
                    if !content_type.is_empty() {
                        headers.insert("Content-Type".to_string(), content_type);
                    }
                    let res = match http_request_raw("POST", &url, &headers, &body, true) {
                        Ok((_, resp_body)) => Ok(Box::new(Value::String(resp_body))),
                        Err(err) => Err(Box::new(Value::String(err))),
                    };
                    fut_bg.resolve(Ok(Value::Result(res)));
                });
                Ok(Value::Future(fut))
            }
            ("async_io", "http_request") => {
                expect_arity("async_io.http_request", 4, args.len(), span)?;
                let http_method =
                    expect_str(&args[0], "async_io.http_request", span)?.to_string();
                let url = expect_str(&args[1], "async_io.http_request", span)?.to_string();
                let headers = extract_string_map(&args[2], "async_io.http_request", span)?;
                let body = expect_str(&args[3], "async_io.http_request", span)?.to_string();
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                std::thread::spawn(move || {
                    let res = match http_request_raw(&http_method, &url, &headers, &body, true) {
                        Ok((status, resp_body)) => {
                            Ok(Box::new(http_response_map_val(status, resp_body)))
                        }
                        Err(err) => Err(Box::new(Value::String(err))),
                    };
                    fut_bg.resolve(Ok(Value::Result(res)));
                });
                Ok(Value::Future(fut))
            }
            ("async_io", "http_serve") => {
                expect_arity("async_io.http_serve", 3, args.len(), span)?;
                let Value::Int(port) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "async_io.http_serve expects Int port, found {}",
                            args[0].type_name()
                        ),
                        span,
                    ));
                };
                let Value::Int(max_requests) = args[1] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "async_io.http_serve expects Int max_requests, found {}",
                            args[1].type_name()
                        ),
                        span,
                    ));
                };
                let handler = args[2].clone();
                if !matches!(handler, Value::Closure(_) | Value::Function { .. }) {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "async_io.http_serve expects Fn(String, String) -> String handler, found {}",
                            handler.type_name()
                        ),
                        span,
                    ));
                }
                let listener = match bind_async_http_listener(port, max_requests) {
                    Ok(l) => l,
                    Err(msg) => {
                        return Ok(Value::Future(FutureHandle::ready(Value::Result(Err(
                            Box::new(Value::String(msg)),
                        )))));
                    }
                };
                let fut = FutureHandle::new_pending();
                let fut_bg = fut.clone();
                let parent_vm = self.spawn_child();
                std::thread::spawn(move || {
                    let outcome = run_async_http_server(listener, max_requests, span, || {
                        let mut child = parent_vm.spawn_child();
                        let h = handler.clone();
                        move |method: String, path: String| -> Result<String, RuntimeError> {
                            let resp_val = child.invoke_callable(
                                h,
                                vec![Value::String(method), Value::String(path)],
                                span,
                            )?;
                            match resp_val {
                                Value::String(body) => Ok(body),
                                other => Err(RuntimeError::with_span(
                                    RuntimeErrorKind::TypeError,
                                    format!(
                                        "async_io.http_serve handler must return String, found {}",
                                        other.type_name()
                                    ),
                                    span,
                                )),
                            }
                        }
                    });
                    match outcome {
                        Ok(Ok(served)) => {
                            fut_bg.resolve(Ok(Value::Result(Ok(Box::new(Value::Int(served))))));
                        }
                        Ok(Err(msg)) => {
                            fut_bg.resolve(Ok(Value::Result(Err(Box::new(Value::String(msg))))));
                        }
                        Err(rt_err) => {
                            fut_bg.resolve(Err(rt_err));
                        }
                    }
                });
                Ok(Value::Future(fut))
            }
            ("async_io", "join_all") => {
                expect_arity("async_io.join_all", 1, args.len(), span)?;
                let Value::List(items) = &args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "async_io.join_all expects List<Future>, found {}",
                            args[0].type_name()
                        ),
                        span,
                    ));
                };
                let mut futs = Vec::with_capacity(items.len());
                for item in items.iter() {
                    let Value::Future(f) = item else {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!(
                                "async_io.join_all element must be Future, found {}",
                                item.type_name()
                            ),
                            span,
                        ));
                    };
                    futs.push(f.clone());
                }
                if futs.is_empty() {
                    return Ok(Value::Future(FutureHandle::ready(Value::list(Vec::new()))));
                }
                let out_fut = FutureHandle::new_pending();
                let count = futs.len();
                let state = Arc::new(Mutex::new((count, vec![None; count])));
                for (idx, f) in futs.into_iter().enumerate() {
                    let state_c = Arc::clone(&state);
                    let out_c = out_fut.clone();
                    f.on_ready(move |res| {
                        let done_slots = {
                            let mut guard = state_c.lock().unwrap_or_else(|p| p.into_inner());
                            guard.1[idx] = Some(res.clone());
                            guard.0 -= 1;
                            if guard.0 == 0 {
                                Some(std::mem::take(&mut guard.1))
                            } else {
                                None
                            }
                        };
                        if let Some(slots) = done_slots {
                            let mut vals = Vec::with_capacity(slots.len());
                            for slot in slots {
                                match slot.expect("join_all slot populated") {
                                    Ok(v) => vals.push(v),
                                    Err(err) => {
                                        out_c.resolve(Err(err));
                                        return;
                                    }
                                }
                            }
                            out_c.resolve(Ok(Value::list(vals)));
                        }
                    });
                }
                Ok(Value::Future(out_fut))
            }
            ("async_io", "race") => {
                expect_arity("async_io.race", 1, args.len(), span)?;
                let Value::List(items) = &args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "async_io.race expects List<Future>, found {}",
                            args[0].type_name()
                        ),
                        span,
                    ));
                };
                let mut futs = Vec::with_capacity(items.len());
                for item in items.iter() {
                    let Value::Future(f) = item else {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!(
                                "async_io.race element must be Future, found {}",
                                item.type_name()
                            ),
                            span,
                        ));
                    };
                    futs.push(f.clone());
                }
                if futs.is_empty() {
                    return Ok(Value::Future(FutureHandle::ready(Value::Result(Err(
                        Box::new(Value::String("async_io.race called with empty list".into())),
                    )))));
                }
                let out_fut = FutureHandle::new_pending();
                let claimed = Arc::new(std::sync::atomic::AtomicBool::new(false));
                for f in futs {
                    let claimed_c = Arc::clone(&claimed);
                    let out_c = out_fut.clone();
                    f.on_ready(move |res| {
                        if !claimed_c.swap(true, std::sync::atomic::Ordering::AcqRel) {
                            match res {
                                Ok(v) => {
                                    out_c.resolve(Ok(Value::Result(Ok(Box::new(v.clone())))));
                                }
                                Err(err) => {
                                    out_c.resolve(Ok(Value::Result(Err(Box::new(Value::String(
                                        err.to_string(),
                                    ))))));
                                }
                            }
                        }
                    });
                }
                Ok(Value::Future(out_fut))
            }
            ("async_io", "block_on") => {
                expect_arity("async_io.block_on", 1, args.len(), span)?;
                let Value::Future(fut) = &args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "async_io.block_on expects Future, found {}",
                            args[0].type_name()
                        ),
                        span,
                    ));
                };
                fut.await_val()
            }
            ("sqlite", "exec" | "exec_params") => {
                let with_params = method == "exec_params";
                expect_arity(
                    if with_params { "sqlite.exec_params" } else { "sqlite.exec" },
                    if with_params { 3 } else { 2 },
                    args.len(),
                    span,
                )?;
                let db_path = expect_str(&args[0], &format!("sqlite.{method}"), span)?;
                let sql = expect_str(&args[1], &format!("sqlite.{method}"), span)?;
                let params = if with_params {
                    Some(extract_string_list(&args[2], "sqlite.exec_params", span)?)
                } else {
                    None
                };
                let res = match sqlite_exec_impl(db_path, sql, params.as_deref()) {
                    Ok(n) => Ok(Box::new(Value::Int(n))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("sqlite", "query" | "query_params") => {
                let with_params = method == "query_params";
                expect_arity(
                    if with_params { "sqlite.query_params" } else { "sqlite.query" },
                    if with_params { 3 } else { 2 },
                    args.len(),
                    span,
                )?;
                let db_path = expect_str(&args[0], &format!("sqlite.{method}"), span)?;
                let sql = expect_str(&args[1], &format!("sqlite.{method}"), span)?;
                let params = if with_params {
                    Some(extract_string_list(&args[2], "sqlite.query_params", span)?)
                } else {
                    None
                };
                let res = match sqlite_query_impl(db_path, sql, params.as_deref()) {
                    Ok(rows) => Ok(Box::new(rows_to_vitro_value(rows))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("pg", "exec" | "exec_params") => {
                let with_params = method == "exec_params";
                expect_arity(
                    if with_params { "pg.exec_params" } else { "pg.exec" },
                    if with_params { 3 } else { 2 },
                    args.len(),
                    span,
                )?;
                let conn_url = expect_str(&args[0], &format!("pg.{method}"), span)?;
                let sql = expect_str(&args[1], &format!("pg.{method}"), span)?;
                let params = if with_params {
                    Some(extract_string_list(&args[2], "pg.exec_params", span)?)
                } else {
                    None
                };
                let res = match pg_exec_impl(conn_url, sql, params.as_deref()) {
                    Ok(n) => Ok(Box::new(Value::Int(n))),
                    Err(e) => Err(Box::new(Value::String(e))),
                };
                Ok(Value::Result(res))
            }
            ("pg", "query" | "query_params") => {
                let with_params = method == "query_params";
                expect_arity(
                    if with_params { "pg.query_params" } else { "pg.query" },
                    if with_params { 3 } else { 2 },
                    args.len(),
                    span,
                )?;
                let conn_url = expect_str(&args[0], &format!("pg.{method}"), span)?;
                let sql = expect_str(&args[1], &format!("pg.{method}"), span)?;
                let params = if with_params {
                    Some(extract_string_list(&args[2], "pg.query_params", span)?)
                } else {
                    None
                };
                let res = match pg_query_impl(conn_url, sql, params.as_deref()) {
                    Ok(rows) => Ok(Box::new(rows_to_vitro_value(rows))),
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

    fn exec_parallel_map(
        &mut self,
        items: &[Value],
        f: Value,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        if items.is_empty() {
            return Ok(Value::list(Vec::new()));
        }

        let max_workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);
        let num_workers = items.len().min(max_workers);
        let base = items.len() / num_workers;
        let rem = items.len() % num_workers;

        let mut handles = Vec::with_capacity(num_workers);
        let mut offset = 0usize;
        for worker_idx in 0..num_workers {
            let chunk_len = base + usize::from(worker_idx < rem);
            let chunk = items[offset..offset + chunk_len].to_vec();
            offset += chunk_len;

            let mut child = self.spawn_child();
            let f_clone = f.clone();
            let handle = std::thread::spawn(move || -> Result<Vec<Value>, RuntimeError> {
                let mut out = Vec::with_capacity(chunk.len());
                for item in chunk {
                    child.tick(span)?;
                    out.push(child.invoke_callable(f_clone.clone(), vec![item], span)?);
                }
                Ok(out)
            });
            handles.push(handle);
        }

        let mut results = Vec::with_capacity(items.len());
        let mut first_err: Option<RuntimeError> = None;
        for handle in handles {
            match handle.join() {
                Ok(Ok(chunk_res)) => {
                    if first_err.is_none() {
                        results.extend(chunk_res);
                    }
                }
                Ok(Err(err)) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
                Err(_) => {
                    if first_err.is_none() {
                        first_err = Some(RuntimeError::with_span(
                            RuntimeErrorKind::ControlFlowError,
                            "worker thread panicked in task.parallel_map",
                            span,
                        ));
                    }
                }
            }
        }

        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(Value::list(results))
    }

    fn exec_http_serve(
        &mut self,
        port: i64,
        max_requests: i64,
        handler: Value,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let outcome = serve_http_concurrent(port, max_requests, span, || {
            let mut child = self.spawn_child();
            let handler_clone = handler.clone();
            move |method: String, path: String| -> Result<String, RuntimeError> {
                let resp_val = child.invoke_callable(
                    handler_clone,
                    vec![Value::String(method), Value::String(path)],
                    span,
                )?;
                match resp_val {
                    Value::String(body) => Ok(body),
                    other => Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "http.serve handler must return String, found {}",
                            other.type_name()
                        ),
                        span,
                    )),
                }
            }
        })?;

        match outcome {
            Ok(served) => Ok(Value::Result(Ok(Box::new(Value::Int(served))))),
            Err(err_msg) => Ok(Value::Result(Err(Box::new(Value::String(err_msg))))),
        }
    }
}

fn build_type_subst(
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

fn expect_arity(
    name: &str,
    expected: usize,
    actual: usize,
    span: Span,
) -> Result<(), RuntimeError> {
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

pub(crate) fn eval_binary_op(
    op: BinOp,
    lhs: Value,
    rhs: Value,
    span: Span,
) -> Result<Value, RuntimeError> {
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
                format!(
                    "cannot compute remainder of {} and {}",
                    l.type_name(),
                    r.type_name()
                ),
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

fn match_pattern(
    pattern: &Pattern,
    val: &Value,
    bindings: &mut BTreeMap<String, Binding>,
    program: &Program,
    mod_idx: usize,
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
            if path.len() == 1
                || (path.len() == 2 && matches!(path[0].as_str(), "Result" | "Option"))
            {
                match (short, val) {
                    ("Ok", Value::Result(Ok(inner))) if args.len() == 1 => {
                        return match_pattern(&args[0], inner, bindings, program, mod_idx);
                    }
                    ("Err", Value::Result(Err(inner))) if args.len() == 1 => {
                        return match_pattern(&args[0], inner, bindings, program, mod_idx);
                    }
                    ("Some", Value::Option(Some(inner))) if args.len() == 1 => {
                        return match_pattern(&args[0], inner, bindings, program, mod_idx);
                    }
                    ("None", Value::Option(None)) if args.is_empty() => {
                        return true;
                    }
                    ("Ok" | "Err" | "Some" | "None", _) => return false,
                    _ => {}
                }
            }
            if path.len() >= 2
                && let Value::EnumVariant {
                    enum_name,
                    variant,
                    kind,
                } = val
            {
                let enum_path = &path[..path.len() - 1];
                let pat_variant = &path[path.len() - 1];
                let resolved_enum_name = program
                    .resolve_enum(mod_idx, enum_path)
                    .map(|(_, en)| en.name.as_str())
                    .unwrap_or_else(|| enum_path.last().map(String::as_str).unwrap_or(""));
                if enum_name == resolved_enum_name && variant == pat_variant {
                    return match kind {
                        EnumVariantKind::Unit => args.is_empty(),
                        EnumVariantKind::Tuple(vals) => {
                            vals.len() == args.len()
                                && args
                                    .iter()
                                    .zip(vals.iter())
                                    .all(|(p, v)| match_pattern(p, v, bindings, program, mod_idx))
                        }
                        EnumVariantKind::Struct(_) => false,
                    };
                }
            }
            false
        }
        PatternKind::StructVariant {
            path,
            fields,
            has_rest: _,
        } => {
            if path.len() >= 2
                && let Value::EnumVariant {
                    enum_name,
                    variant,
                    kind: EnumVariantKind::Struct(field_vals),
                } = val
            {
                let enum_path = &path[..path.len() - 1];
                let pat_variant = &path[path.len() - 1];
                let resolved_enum_name = program
                    .resolve_enum(mod_idx, enum_path)
                    .map(|(_, en)| en.name.as_str())
                    .unwrap_or_else(|| enum_path.last().map(String::as_str).unwrap_or(""));
                if enum_name == resolved_enum_name && variant == pat_variant {
                    for fp in fields {
                        let Some(fv) = field_vals.get(&fp.name) else {
                            return false;
                        };
                        if let Some(sub) = &fp.pattern {
                            if !match_pattern(sub, fv, bindings, program, mod_idx) {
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
                    return true;
                }
            }
            false
        }
    }
}

impl Vm {
    pub(crate) fn eval_expr_raw(
        &mut self,
        expr: &Expr,
        scopes: &mut Vec<BTreeMap<String, Binding>>,
    ) -> Result<(Value, Flow), RuntimeError> {
        self.eval_expr(expr, scopes)
    }

    pub(crate) fn invoke_callable_pub(
        &mut self,
        callable: Value,
        args: Vec<Value>,
        call_span: Span,
    ) -> Result<Value, RuntimeError> {
        self.invoke_callable(callable, args, call_span)
    }

    pub(crate) fn eval_method_or_builtin_pub(
        &mut self,
        recv: Value,
        method: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        self.eval_method_or_builtin(recv, method, args, span)
    }

    pub(crate) fn install_mock_decl(&mut self, mock: &MockDecl) {
        let mod_idx = self.current_module_idx;
        for method in &mock.methods {
            let key = self
                .program
                .resolve_capability_key(mod_idx, &mock.capability, &method.name);
            self.mocks.insert(
                key,
                MockEntry {
                    func: method.clone(),
                    module_idx: mod_idx,
                },
            );
        }
    }

    pub(crate) fn eval_global_ident(&self, name: &str, span: Span) -> Result<Value, RuntimeError> {
        if let Some((mod_idx, fn_decl)) = self.program.resolve_function(self.current_module_idx, name)
        {
            return Ok(Value::Function {
                module_idx: mod_idx,
                name: fn_decl.name.clone(),
            });
        }
        Err(RuntimeError::with_span(
            RuntimeErrorKind::UndefinedSymbol,
            format!("undefined identifier `{name}`"),
            span,
        ))
    }

    pub(crate) fn eval_field_access(
        &self,
        obj: Value,
        field: &str,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match obj {
            Value::Struct { name, fields } => fields.get(field).cloned().ok_or_else(|| {
                RuntimeError::with_span(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("struct `{name}` has no field `{field}`"),
                    span,
                )
            }),
            other => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!(
                    "cannot access field `{field}` on value of type {}",
                    other.type_name()
                ),
                span,
            )),
        }
    }

    pub(crate) fn eval_index_access(
        &self,
        target: Value,
        index: Value,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match (target, index) {
            (Value::List(items), Value::Int(idx)) => {
                if idx < 0 || (idx as usize) >= items.len() {
                    Err(RuntimeError::with_span(
                        RuntimeErrorKind::IndexOutOfBounds,
                        format!("list index {idx} out of bounds (len {})", items.len()),
                        span,
                    ))
                } else {
                    Ok(items[idx as usize].clone())
                }
            }
            (Value::Map(map), idx_val) => {
                let key = ValueKey::from_value(&idx_val).ok_or_else(|| {
                    RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!("invalid Map key type {}", idx_val.type_name()),
                        span,
                    )
                })?;
                Ok(Value::Option(map.get(&key).cloned().map(Box::new)))
            }
            (t, i) => Err(RuntimeError::with_span(
                RuntimeErrorKind::TypeError,
                format!("cannot index {} with {}", t.type_name(), i.type_name()),
                span,
            )),
        }
    }

    pub(crate) fn eval_call_named_or_builtin(
        &mut self,
        name: &str,
        args: Vec<Value>,
        call_span: Span,
    ) -> Result<Value, RuntimeError> {
        match name {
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
                let Value::Bool(ok) = args[0] else {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::TypeError,
                        format!(
                            "assert expects Bool as first argument, found {}",
                            args[0].type_name()
                        ),
                        call_span,
                    ));
                };
                let msg = expect_str(&args[1], "assert", call_span)?;
                if !ok {
                    return Err(RuntimeError::with_span(
                        RuntimeErrorKind::AssertionFailed,
                        msg.to_string(),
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
            "parse_int" => {
                expect_arity("parse_int", 1, args.len(), call_span)?;
                let s = expect_str(&args[0], "parse_int", call_span)?;
                let res = match s.parse::<i64>() {
                    Ok(n) => Ok(Box::new(Value::Int(n))),
                    Err(e) => Err(Box::new(Value::String(e.to_string()))),
                };
                return Ok(Value::Result(res));
            }
            _ => {}
        }

        if let Some((fn_mod_idx, func)) = self
            .program
            .resolve_function(self.current_module_idx, name)
            .map(|(i, f)| (i, f.clone()))
        {
            return self.invoke_fn_decl_in_module(fn_mod_idx, &func, args, Some(call_span));
        }

        Err(RuntimeError::with_span(
            RuntimeErrorKind::UndefinedSymbol,
            format!("undefined function `{name}`"),
            call_span,
        ))
    }

    pub(crate) fn eval_call_path(
        &mut self,
        segments: &[String],
        args: Vec<Value>,
        call_span: Span,
    ) -> Result<Value, RuntimeError> {
        if segments.len() == 2 {
            match (segments[0].as_str(), segments[1].as_str()) {
                ("Map", "new") => {
                    expect_arity("Map::new", 0, args.len(), call_span)?;
                    return Ok(Value::map(BTreeMap::new()));
                }
                ("Channel", "new") => {
                    expect_arity("Channel::new", 0, args.len(), call_span)?;
                    return Ok(Value::Channel(ChannelHandle::new()));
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
                _ => {}
            }
        }

        if let Some((fn_mod_idx, func)) = self
            .program
            .resolve_qualified_function(self.current_module_idx, segments)
            .map(|(i, f)| (i, f.clone()))
        {
            return self.invoke_fn_decl_in_module(fn_mod_idx, &func, args, Some(call_span));
        }

        if segments.len() >= 2 {
            let enum_path = &segments[..segments.len() - 1];
            let variant_name = &segments[segments.len() - 1];
            if let Some((_, en)) = self.program.resolve_enum(self.current_module_idx, enum_path)
                && let Some(v) = en.variants.iter().find(|v| &v.name == variant_name)
            {
                match &v.kind {
                    VariantKind::Tuple(tys) => {
                        expect_arity(
                            &format!("{}::{variant_name}", en.name),
                            tys.len(),
                            args.len(),
                            call_span,
                        )?;
                        return Ok(Value::EnumVariant {
                            enum_name: en.name.clone(),
                            variant: variant_name.clone(),
                            kind: EnumVariantKind::Tuple(args),
                        });
                    }
                    VariantKind::Unit | VariantKind::Struct(_) => {
                        return Err(RuntimeError::with_span(
                            RuntimeErrorKind::TypeError,
                            format!("`{}::{variant_name}` is not a tuple variant", en.name),
                            call_span,
                        ));
                    }
                }
            }
        }

        Err(RuntimeError::with_span(
            RuntimeErrorKind::UndefinedSymbol,
            format!("undefined constructor `{}`", segments.join("::")),
            call_span,
        ))
    }

    pub(crate) fn try_eval_cap_ident_call(
        &mut self,
        cap_name: &str,
        method: &str,
        type_args: &[TypeExpr],
        args: &[Value],
        call_span: Span,
    ) -> Result<Option<Value>, RuntimeError> {
        let cur = self.current_module_idx;
        let is_cap = is_builtin_cap_method(cap_name, method)
            || self.program.modules.get(cur).is_some_and(|m| {
                m.capabilities.contains_key(cap_name)
                    || m.imported_items.get(cap_name).is_some_and(|(ti, orig)| {
                        self.program
                            .modules
                            .get(*ti)
                            .is_some_and(|tm| tm.capabilities.contains_key(orig))
                    })
            });
        if is_cap {
            let key = self.program.resolve_capability_key(cur, cap_name, method);
            let val = self.call_capability_with_types(key, type_args, args.to_vec(), call_span)?;
            return Ok(Some(val));
        }

        if let Some(target_idx) = self
            .program
            .modules
            .get(cur)
            .and_then(|m| m.imported_modules.get(cap_name))
            .copied()
            && let Some(func) = self
                .program
                .modules
                .get(target_idx)
                .and_then(|m| m.functions.get(method))
                .cloned()
        {
            let val =
                self.invoke_fn_decl_in_module(target_idx, &func, args.to_vec(), Some(call_span))?;
            return Ok(Some(val));
        }
        Ok(None)
    }
}

fn extract_string_map(
    val: &Value,
    ctx: &str,
    span: Span,
) -> Result<BTreeMap<String, String>, RuntimeError> {
    let Value::Map(entries) = val else {
        return Err(RuntimeError::with_span(
            RuntimeErrorKind::TypeError,
            format!("{ctx} expects Map<String, String>, found {}", val.type_name()),
            span,
        ));
    };
    let mut out = BTreeMap::new();
    for (k, v) in entries.iter() {
        let key_str = match k {
            ValueKey::String(s) => s.clone(),
            other => other.to_string(),
        };
        let val_str = expect_str(v, ctx, span)?.to_string();
        out.insert(key_str, val_str);
    }
    Ok(out)
}

fn extract_string_list(val: &Value, ctx: &str, span: Span) -> Result<Vec<String>, RuntimeError> {
    let Value::List(items) = val else {
        return Err(RuntimeError::with_span(
            RuntimeErrorKind::TypeError,
            format!("{ctx} expects List<String>, found {}", val.type_name()),
            span,
        ));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        out.push(expect_str(item, ctx, span)?.to_string());
    }
    Ok(out)
}

fn rows_to_vitro_value(rows: Vec<BTreeMap<String, String>>) -> Value {
    let list_items = rows
        .into_iter()
        .map(|row| {
            let map = row
                .into_iter()
                .map(|(k, v)| (ValueKey::String(k), Value::String(v)))
                .collect();
            Value::map(map)
        })
        .collect();
    Value::list(list_items)
}

fn http_response_map_val(status: u16, body: String) -> Value {
    let mut map = BTreeMap::new();
    map.insert(
        ValueKey::String("status".to_string()),
        Value::String(status.to_string()),
    );
    map.insert(ValueKey::String("body".to_string()), Value::String(body));
    Value::map(map)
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
