use std::collections::{BTreeSet, HashMap, HashSet};
use vitro_syntax::*;

use crate::diagnostic::{CheckReport, Diagnostic, Fix, Severity};
use crate::project::LoadedProgram;
use crate::types::Ty;

#[derive(Debug, Clone)]
pub(crate) struct RawFnAudit {
    pub mod_idx: usize,
    pub module_name: String,
    pub file: String,
    pub function: String,
    pub line: usize,
    pub declared_effects: BTreeSet<String>,
    pub direct_effects: BTreeSet<String>,
    pub direct_callees: BTreeSet<(usize, String)>,
}

#[derive(Debug, Clone)]
struct CapMethodInfo {
    params: Vec<(String, Ty)>,
    return_type: Ty,
    effects: Vec<String>,
}

#[derive(Debug, Clone)]
struct CapabilityInfo {
    methods: HashMap<String, CapMethodInfo>,
}

#[derive(Debug, Clone)]
struct StructInfo {
    type_params: Vec<String>,
    fields: HashMap<String, Ty>,
    field_order: Vec<String>,
}

#[derive(Debug, Clone)]
enum VariantInfo {
    Unit,
    Tuple(Vec<Ty>),
    Struct(HashMap<String, Ty>),
}

#[derive(Debug, Clone)]
struct EnumInfo {
    type_params: Vec<String>,
    variants: HashMap<String, VariantInfo>,
    variant_order: Vec<String>,
}

#[derive(Debug, Clone)]
struct FnInfo {
    type_params: Vec<String>,
    type_bounds: HashMap<String, Vec<String>>,
    params: Vec<(String, Ty)>,
    return_type: Ty,
    effects: Vec<(String, Span)>,
    origin_module: usize,
    origin_name: String,
}

#[derive(Debug, Clone)]
struct TraitMethodInfo {
    is_async: bool,
    has_self: bool,
    params: Vec<(String, Ty)>,
    return_type: Ty,
    effects: Vec<String>,
}

#[derive(Debug, Clone)]
struct TraitInfo {
    assoc_types: Vec<String>,
    default_methods: HashSet<String>,
    methods: HashMap<String, TraitMethodInfo>,
    method_order: Vec<String>,
}

#[derive(Debug, Clone)]
struct ImplMethodInfo {
    is_async: bool,
    has_self: bool,
    params: Vec<(String, Ty)>,
    return_type: Ty,
    effects: Vec<String>,
    origin_module: usize,
    origin_label: String,
}

#[derive(Debug, Clone)]
struct ImplInfo {
    trait_name: Option<String>,
    target_type_key: String,
    assoc_types: HashMap<String, Ty>,
    methods: HashMap<String, ImplMethodInfo>,
}

#[derive(Debug, Clone)]
struct AliasInfo {
    type_params: Vec<String>,
    ty: Ty,
}

#[derive(Debug, Clone)]
struct Binding {
    ty: Ty,
    mutable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopSymbolKind {
    Capability,
    TypeAlias,
    Struct,
    Enum,
    Trait,
    Function,
}

#[derive(Debug, Clone)]
struct TopSymbolEntry {
    kind: TopSymbolKind,
    is_pub: bool,
}

#[derive(Debug, Clone)]
struct ModuleExports {
    top_symbols: HashMap<String, TopSymbolEntry>,
    aliases: HashMap<String, AliasInfo>,
    capabilities: HashMap<String, CapabilityInfo>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    traits: HashMap<String, TraitInfo>,
    functions: HashMap<String, FnInfo>,
    known_structs: HashMap<String, StructInfo>,
    known_enums: HashMap<String, EnumInfo>,
    known_traits: HashMap<String, TraitInfo>,
    impls: Vec<ImplInfo>,
}

pub fn check_module(file: &str, module: &Module) -> Vec<Diagnostic> {
    let mut checker = Checker::new(file, 0, module.path.join("::"));
    checker.collect_symbols(module, None, None);
    checker.check_all_items(module);
    checker.diagnostics
}

pub(crate) fn check_loaded_program(program: &LoadedProgram) -> CheckReport {
    check_loaded_program_with_audit(program).0
}

pub(crate) fn check_loaded_program_with_audit(program: &LoadedProgram) -> (CheckReport, Vec<RawFnAudit>) {
    let n = program.modules.len();
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (idx, lm) in program.modules.iter().enumerate() {
        for item in &lm.module.items {
            if let Item::Import(imp) = item
                && let Some(target_idx) = program.resolve_import_index(idx, &imp.path)
            {
                deps[idx].push(target_idx);
            }
        }
    }

    let order = topo_order(n, &deps);
    let mut exports: Vec<Option<ModuleExports>> = vec![None; n];
    let mut diagnostics_by_mod: Vec<Vec<Diagnostic>> = vec![Vec::new(); n];

    // Phase 1: Collect symbols & signatures in dependency order
    let mut checkers: Vec<Option<Checker<'_>>> = (0..n).map(|_| None).collect();
    for &idx in &order {
        let lm = &program.modules[idx];
        let mut checker = Checker::new(&lm.file, idx, lm.path.join("::"));
        checker.collect_symbols(&lm.module, Some((program, idx)), Some(&exports));
        exports[idx] = Some(checker.export_summary());
        checkers[idx] = Some(checker);
    }

    // Phase 2: Check all bodies in original module order
    let mut all_audits = Vec::new();
    for (idx, lm) in program.modules.iter().enumerate() {
        if let Some(mut checker) = checkers[idx].take() {
            checker.check_all_items(&lm.module);
            diagnostics_by_mod[idx] = checker.diagnostics;
            all_audits.extend(checker.fn_audits);
        }
    }

    let diagnostics = diagnostics_by_mod.into_iter().flatten().collect();
    let report = CheckReport {
        files_checked: program.modules.len(),
        diagnostics,
    };
    (report, all_audits)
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

struct Checker<'a> {
    file: &'a str,
    mod_idx: usize,
    module_name: String,
    diagnostics: Vec<Diagnostic>,
    fn_audits: Vec<RawFnAudit>,

    top_symbols: HashMap<String, TopSymbolEntry>,
    local_symbols: HashSet<String>,
    raw_aliases: HashMap<String, TypeAliasDecl>,
    resolved_aliases: HashMap<String, AliasInfo>,
    struct_type_params: HashMap<String, Vec<String>>,
    enum_type_params: HashMap<String, Vec<String>>,
    capabilities: HashMap<String, CapabilityInfo>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    traits: HashMap<String, TraitInfo>,
    functions: HashMap<String, FnInfo>,
    impls: Vec<ImplInfo>,

    imported_modules: HashMap<String, usize>,
    imported_exports: HashMap<usize, ModuleExports>,
    known_structs: HashMap<String, StructInfo>,
    known_enums: HashMap<String, EnumInfo>,
    known_traits: HashMap<String, TraitInfo>,
}

impl<'a> Checker<'a> {
    fn new(file: &'a str, mod_idx: usize, module_name: String) -> Self {
        let mut checker = Self {
            file,
            mod_idx,
            module_name,
            diagnostics: Vec::new(),
            fn_audits: Vec::new(),
            top_symbols: HashMap::new(),
            local_symbols: HashSet::new(),
            raw_aliases: HashMap::new(),
            resolved_aliases: HashMap::new(),
            struct_type_params: HashMap::new(),
            enum_type_params: HashMap::new(),
            capabilities: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            traits: HashMap::new(),
            functions: HashMap::new(),
            impls: Vec::new(),
            imported_modules: HashMap::new(),
            imported_exports: HashMap::new(),
            known_structs: HashMap::new(),
            known_enums: HashMap::new(),
            known_traits: HashMap::new(),
        };
        checker.register_builtin_capabilities();
        checker
    }

    fn export_summary(&self) -> ModuleExports {
        let mut local_top = HashMap::new();
        for name in &self.local_symbols {
            if let Some(entry) = self.top_symbols.get(name) {
                local_top.insert(name.clone(), entry.clone());
            }
        }
        ModuleExports {
            top_symbols: local_top,
            aliases: self.resolved_aliases.clone(),
            capabilities: self.capabilities.clone(),
            structs: self.structs.clone(),
            enums: self.enums.clone(),
            traits: self.traits.clone(),
            functions: self.functions.clone(),
            known_structs: self.known_structs.clone(),
            known_enums: self.known_enums.clone(),
            known_traits: self.known_traits.clone(),
            impls: self.impls.clone(),
        }
    }

    fn register_builtin_capabilities(&mut self) {
        let cap_method = |params: Vec<(&str, Ty)>, return_type: Ty, effects: Vec<&str>| CapMethodInfo {
            params: params
                .into_iter()
                .map(|(name, ty)| (name.to_string(), ty))
                .collect(),
            return_type,
            effects: effects.into_iter().map(str::to_string).collect(),
        };

        let mut io_methods = HashMap::new();
        io_methods.insert(
            "println".to_string(),
            cap_method(vec![("msg", Ty::String)], Ty::Unit, vec!["io.write"]),
        );
        self.capabilities.insert(
            "io".to_string(),
            CapabilityInfo {
                methods: io_methods,
            },
        );

        let mut sys_clock_methods = HashMap::new();
        sys_clock_methods.insert(
            "now_ms".to_string(),
            cap_method(vec![], Ty::Int, vec!["clock.now"]),
        );
        self.capabilities.insert(
            "sys_clock".to_string(),
            CapabilityInfo {
                methods: sys_clock_methods,
            },
        );

        let mut fs_methods = HashMap::new();
        fs_methods.insert(
            "read_text".to_string(),
            cap_method(
                vec![("path", Ty::String)],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec!["fs.read"],
            ),
        );
        fs_methods.insert(
            "write_text".to_string(),
            cap_method(
                vec![("path", Ty::String), ("content", Ty::String)],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
                vec!["fs.write"],
            ),
        );
        fs_methods.insert(
            "exists".to_string(),
            cap_method(vec![("path", Ty::String)], Ty::Bool, vec!["fs.read"]),
        );
        fs_methods.insert(
            "read_bytes".to_string(),
            cap_method(
                vec![("path", Ty::String)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec!["fs.read"],
            ),
        );
        fs_methods.insert(
            "read_range".to_string(),
            cap_method(
                vec![("path", Ty::String), ("offset", Ty::Int), ("len", Ty::Int)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec!["fs.read"],
            ),
        );
        fs_methods.insert(
            "write_bytes".to_string(),
            cap_method(
                vec![("path", Ty::String), ("data", Ty::Bytes)],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
                vec!["fs.write"],
            ),
        );
        fs_methods.insert(
            "append_bytes".to_string(),
            cap_method(
                vec![("path", Ty::String), ("data", Ty::Bytes)],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
                vec!["fs.write"],
            ),
        );
        fs_methods.insert(
            "sync".to_string(),
            cap_method(
                vec![("path", Ty::String)],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
                vec!["fs.write"],
            ),
        );
        self.capabilities.insert(
            "fs".to_string(),
            CapabilityInfo {
                methods: fs_methods,
            },
        );

        let mut log_methods = HashMap::new();
        log_methods.insert(
            "info".to_string(),
            cap_method(
                vec![("event", Ty::String), ("detail", Ty::String)],
                Ty::Unit,
                vec!["log.write"],
            ),
        );
        log_methods.insert(
            "warn".to_string(),
            cap_method(
                vec![("event", Ty::String), ("detail", Ty::String)],
                Ty::Unit,
                vec!["log.write"],
            ),
        );
        self.capabilities.insert(
            "log".to_string(),
            CapabilityInfo {
                methods: log_methods,
            },
        );

        let mut json_methods = HashMap::new();
        json_methods.insert(
            "stringify_str".to_string(),
            cap_method(vec![("s", Ty::String)], Ty::String, vec![]),
        );
        json_methods.insert(
            "stringify_int".to_string(),
            cap_method(vec![("n", Ty::Int)], Ty::String, vec![]),
        );
        json_methods.insert(
            "pair".to_string(),
            cap_method(
                vec![("k", Ty::String), ("v", Ty::String)],
                Ty::String,
                vec![],
            ),
        );
        json_methods.insert(
            "object".to_string(),
            cap_method(
                vec![("pairs", Ty::List(Box::new(Ty::String)))],
                Ty::String,
                vec![],
            ),
        );
        json_methods.insert(
            "parse_object".to_string(),
            cap_method(
                vec![("raw", Ty::String)],
                Ty::Result(
                    Box::new(Ty::Map(Box::new(Ty::String), Box::new(Ty::String))),
                    Box::new(Ty::String),
                ),
                vec![],
            ),
        );
        json_methods.insert(
            "get_str".to_string(),
            cap_method(
                vec![("raw", Ty::String), ("key", Ty::String)],
                Ty::Option(Box::new(Ty::String)),
                vec![],
            ),
        );
        json_methods.insert(
            "get_int".to_string(),
            cap_method(
                vec![("raw", Ty::String), ("key", Ty::String)],
                Ty::Option(Box::new(Ty::Int)),
                vec![],
            ),
        );
        json_methods.insert(
            "get_bool".to_string(),
            cap_method(
                vec![("raw", Ty::String), ("key", Ty::String)],
                Ty::Option(Box::new(Ty::Bool)),
                vec![],
            ),
        );
        json_methods.insert(
            "get_float".to_string(),
            cap_method(
                vec![("raw", Ty::String), ("key", Ty::String)],
                Ty::Option(Box::new(Ty::Float)),
                vec![],
            ),
        );
        json_methods.insert(
            "get_path".to_string(),
            cap_method(
                vec![("raw", Ty::String), ("path", Ty::String)],
                Ty::Option(Box::new(Ty::String)),
                vec![],
            ),
        );
        json_methods.insert(
            "parse_list".to_string(),
            cap_method(
                vec![("raw", Ty::String)],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::String))),
                    Box::new(Ty::String),
                ),
                vec![],
            ),
        );
        json_methods.insert(
            "encode".to_string(),
            cap_method(vec![("val", Ty::Unknown)], Ty::String, vec![]),
        );
        json_methods.insert(
            "encode_pretty".to_string(),
            cap_method(vec![("val", Ty::Unknown)], Ty::String, vec![]),
        );
        json_methods.insert(
            "decode".to_string(),
            cap_method(
                vec![("raw", Ty::String)],
                Ty::Result(Box::new(Ty::Unknown), Box::new(Ty::String)),
                vec![],
            ),
        );
        self.capabilities.insert(
            "json".to_string(),
            CapabilityInfo {
                methods: json_methods,
            },
        );

        let mut http_methods = HashMap::new();
        http_methods.insert(
            "get".to_string(),
            cap_method(
                vec![("url", Ty::String)],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec!["net.http"],
            ),
        );
        http_methods.insert(
            "post".to_string(),
            cap_method(
                vec![
                    ("url", Ty::String),
                    ("body", Ty::String),
                    ("content_type", Ty::String),
                ],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec!["net.http"],
            ),
        );
        http_methods.insert(
            "request".to_string(),
            cap_method(
                vec![
                    ("method", Ty::String),
                    ("url", Ty::String),
                    (
                        "headers",
                        Ty::Map(Box::new(Ty::String), Box::new(Ty::String)),
                    ),
                    ("body", Ty::String),
                ],
                Ty::Result(
                    Box::new(Ty::Map(Box::new(Ty::String), Box::new(Ty::String))),
                    Box::new(Ty::String),
                ),
                vec!["net.http"],
            ),
        );
        http_methods.insert(
            "respond_once".to_string(),
            cap_method(
                vec![
                    ("port", Ty::Int),
                    ("status", Ty::Int),
                    ("body", Ty::String),
                ],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec!["net.http"],
            ),
        );
        http_methods.insert(
            "serve".to_string(),
            cap_method(
                vec![
                    ("port", Ty::Int),
                    ("max_requests", Ty::Int),
                    (
                        "handler",
                        Ty::Fn(vec![Ty::String, Ty::String], Box::new(Ty::String)),
                    ),
                ],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.http"],
            ),
        );
        self.capabilities.insert(
            "http".to_string(),
            CapabilityInfo {
                methods: http_methods,
            },
        );

        let mut env_methods = HashMap::new();
        env_methods.insert(
            "args".to_string(),
            cap_method(vec![], Ty::List(Box::new(Ty::String)), vec!["env.read"]),
        );
        env_methods.insert(
            "get".to_string(),
            cap_method(
                vec![("key", Ty::String)],
                Ty::Option(Box::new(Ty::String)),
                vec!["env.read"],
            ),
        );
        self.capabilities.insert(
            "env".to_string(),
            CapabilityInfo {
                methods: env_methods,
            },
        );

        let mut hash_methods = HashMap::new();
        hash_methods.insert(
            "sha256".to_string(),
            cap_method(vec![("input", Ty::String)], Ty::String, vec![]),
        );
        self.capabilities.insert(
            "hash".to_string(),
            CapabilityInfo {
                methods: hash_methods,
            },
        );

        let mut task_methods = HashMap::new();
        task_methods.insert(
            "sleep_ms".to_string(),
            cap_method(vec![("ms", Ty::Int)], Ty::Unit, vec!["clock.sleep"]),
        );
        task_methods.insert(
            "spawn".to_string(),
            cap_method(
                vec![("f", Ty::Fn(vec![], Box::new(Ty::Unknown)))],
                Ty::Task(Box::new(Ty::Unknown)),
                vec!["task.spawn"],
            ),
        );
        task_methods.insert(
            "parallel_map".to_string(),
            cap_method(
                vec![
                    ("items", Ty::List(Box::new(Ty::Unknown))),
                    ("f", Ty::Fn(vec![Ty::Unknown], Box::new(Ty::Unknown))),
                ],
                Ty::List(Box::new(Ty::Unknown)),
                vec!["task.spawn"],
            ),
        );
        self.capabilities.insert(
            "task".to_string(),
            CapabilityInfo {
                methods: task_methods,
            },
        );

        let mut async_io_methods = HashMap::new();
        async_io_methods.insert(
            "sleep_ms".to_string(),
            cap_method(
                vec![("ms", Ty::Int)],
                Ty::Future(Box::new(Ty::Unit)),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "yield_now".to_string(),
            cap_method(vec![], Ty::Future(Box::new(Ty::Unit)), vec!["async.io"]),
        );
        async_io_methods.insert(
            "read_text".to_string(),
            cap_method(
                vec![("path", Ty::String)],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::String),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "write_text".to_string(),
            cap_method(
                vec![("path", Ty::String), ("content", Ty::String)],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Unit),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "http_get".to_string(),
            cap_method(
                vec![("url", Ty::String)],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::String),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "http_post".to_string(),
            cap_method(
                vec![
                    ("url", Ty::String),
                    ("body", Ty::String),
                    ("content_type", Ty::String),
                ],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::String),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "http_request".to_string(),
            cap_method(
                vec![
                    ("method", Ty::String),
                    ("url", Ty::String),
                    (
                        "headers",
                        Ty::Map(Box::new(Ty::String), Box::new(Ty::String)),
                    ),
                    ("body", Ty::String),
                ],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Map(Box::new(Ty::String), Box::new(Ty::String))),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "http_serve".to_string(),
            cap_method(
                vec![
                    ("port", Ty::Int),
                    ("max_requests", Ty::Int),
                    (
                        "handler",
                        Ty::Fn(vec![Ty::String, Ty::String], Box::new(Ty::String)),
                    ),
                ],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Int),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "join_all".to_string(),
            cap_method(
                vec![("futures", Ty::List(Box::new(Ty::Future(Box::new(Ty::Unknown)))))],
                Ty::Future(Box::new(Ty::List(Box::new(Ty::Unknown)))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "race".to_string(),
            cap_method(
                vec![("futures", Ty::List(Box::new(Ty::Future(Box::new(Ty::Unknown)))))],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Unknown),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "block_on".to_string(),
            cap_method(
                vec![("future", Ty::Future(Box::new(Ty::Unknown)))],
                Ty::Unknown,
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "with_timeout".to_string(),
            cap_method(
                vec![
                    ("fut", Ty::Future(Box::new(Ty::Unknown))),
                    ("timeout_ms", Ty::Int),
                ],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Unknown),
                    Box::new(Ty::String),
                ))),
                vec!["async.io"],
            ),
        );
        async_io_methods.insert(
            "select_index".to_string(),
            cap_method(
                vec![("futs", Ty::List(Box::new(Ty::Future(Box::new(Ty::Unknown)))))],
                Ty::Future(Box::new(Ty::Int)),
                vec!["async.io"],
            ),
        );
        self.capabilities.insert(
            "async_io".to_string(),
            CapabilityInfo {
                methods: async_io_methods,
            },
        );

        let mut sqlite_methods = HashMap::new();
        sqlite_methods.insert(
            "exec".to_string(),
            cap_method(
                vec![("db_path", Ty::String), ("sql", Ty::String)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["db.write"],
            ),
        );
        sqlite_methods.insert(
            "exec_params".to_string(),
            cap_method(
                vec![
                    ("db_path", Ty::String),
                    ("sql", Ty::String),
                    ("params", Ty::List(Box::new(Ty::String))),
                ],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["db.write"],
            ),
        );
        sqlite_methods.insert(
            "query".to_string(),
            cap_method(
                vec![("db_path", Ty::String), ("sql", Ty::String)],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::Map(
                        Box::new(Ty::String),
                        Box::new(Ty::String),
                    )))),
                    Box::new(Ty::String),
                ),
                vec!["db.read"],
            ),
        );
        sqlite_methods.insert(
            "query_params".to_string(),
            cap_method(
                vec![
                    ("db_path", Ty::String),
                    ("sql", Ty::String),
                    ("params", Ty::List(Box::new(Ty::String))),
                ],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::Map(
                        Box::new(Ty::String),
                        Box::new(Ty::String),
                    )))),
                    Box::new(Ty::String),
                ),
                vec!["db.read"],
            ),
        );
        self.capabilities.insert(
            "sqlite".to_string(),
            CapabilityInfo {
                methods: sqlite_methods,
            },
        );

        let mut pg_methods = HashMap::new();
        pg_methods.insert(
            "exec".to_string(),
            cap_method(
                vec![("conn_url", Ty::String), ("sql", Ty::String)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["db.write"],
            ),
        );
        pg_methods.insert(
            "exec_params".to_string(),
            cap_method(
                vec![
                    ("conn_url", Ty::String),
                    ("sql", Ty::String),
                    ("params", Ty::List(Box::new(Ty::String))),
                ],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["db.write"],
            ),
        );
        pg_methods.insert(
            "query".to_string(),
            cap_method(
                vec![("conn_url", Ty::String), ("sql", Ty::String)],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::Map(
                        Box::new(Ty::String),
                        Box::new(Ty::String),
                    )))),
                    Box::new(Ty::String),
                ),
                vec!["db.read"],
            ),
        );
        pg_methods.insert(
            "query_params".to_string(),
            cap_method(
                vec![
                    ("conn_url", Ty::String),
                    ("sql", Ty::String),
                    ("params", Ty::List(Box::new(Ty::String))),
                ],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::Map(
                        Box::new(Ty::String),
                        Box::new(Ty::String),
                    )))),
                    Box::new(Ty::String),
                ),
                vec!["db.read"],
            ),
        );
        self.capabilities.insert(
            "pg".to_string(),
            CapabilityInfo {
                methods: pg_methods,
            },
        );

        let mut bits_methods = HashMap::new();
        bits_methods.insert(
            "and".to_string(),
            cap_method(vec![("a", Ty::Int), ("b", Ty::Int)], Ty::Int, vec![]),
        );
        bits_methods.insert(
            "or".to_string(),
            cap_method(vec![("a", Ty::Int), ("b", Ty::Int)], Ty::Int, vec![]),
        );
        bits_methods.insert(
            "xor".to_string(),
            cap_method(vec![("a", Ty::Int), ("b", Ty::Int)], Ty::Int, vec![]),
        );
        bits_methods.insert(
            "not".to_string(),
            cap_method(vec![("a", Ty::Int)], Ty::Int, vec![]),
        );
        bits_methods.insert(
            "shl".to_string(),
            cap_method(vec![("a", Ty::Int), ("n", Ty::Int)], Ty::Int, vec![]),
        );
        bits_methods.insert(
            "shr".to_string(),
            cap_method(vec![("a", Ty::Int), ("n", Ty::Int)], Ty::Int, vec![]),
        );
        bits_methods.insert(
            "u32_be".to_string(),
            cap_method(
                vec![("b", Ty::Bytes), ("offset", Ty::Int)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec![],
            ),
        );
        bits_methods.insert(
            "put_u32_be".to_string(),
            cap_method(vec![("n", Ty::Int)], Ty::Bytes, vec![]),
        );
        self.capabilities.insert(
            "bits".to_string(),
            CapabilityInfo {
                methods: bits_methods,
            },
        );

        let mut tcp_methods = HashMap::new();
        tcp_methods.insert(
            "listen".to_string(),
            cap_method(
                vec![("addr", Ty::String)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "local_addr".to_string(),
            cap_method(
                vec![("listener_id", Ty::Int)],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "accept".to_string(),
            cap_method(
                vec![("listener_id", Ty::Int), ("timeout_ms", Ty::Int)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "connect".to_string(),
            cap_method(
                vec![("addr", Ty::String), ("timeout_ms", Ty::Int)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "read".to_string(),
            cap_method(
                vec![("conn_id", Ty::Int), ("max_bytes", Ty::Int)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "write".to_string(),
            cap_method(
                vec![("conn_id", Ty::Int), ("data", Ty::Bytes)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "close".to_string(),
            cap_method(
                vec![("handle_id", Ty::Int)],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "listen_unix".to_string(),
            cap_method(
                vec![("path", Ty::String)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "connect_unix".to_string(),
            cap_method(
                vec![("path", Ty::String), ("timeout_ms", Ty::Int)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tcp_methods.insert(
            "accept_async".to_string(),
            cap_method(
                vec![("listener_id", Ty::Int)],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Int),
                    Box::new(Ty::String),
                ))),
                vec!["net.tcp", "async.io"],
            ),
        );
        tcp_methods.insert(
            "read_async".to_string(),
            cap_method(
                vec![("conn_id", Ty::Int), ("max_bytes", Ty::Int)],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Bytes),
                    Box::new(Ty::String),
                ))),
                vec!["net.tcp", "async.io"],
            ),
        );
        tcp_methods.insert(
            "write_async".to_string(),
            cap_method(
                vec![("conn_id", Ty::Int), ("data", Ty::Bytes)],
                Ty::Future(Box::new(Ty::Result(
                    Box::new(Ty::Int),
                    Box::new(Ty::String),
                ))),
                vec!["net.tcp", "async.io"],
            ),
        );
        self.capabilities.insert(
            "tcp".to_string(),
            CapabilityInfo {
                methods: tcp_methods,
            },
        );

        let mut sys_methods = HashMap::new();
        sys_methods.insert(
            "pid".to_string(),
            cap_method(vec![], Ty::Int, vec!["sys.info"]),
        );
        sys_methods.insert(
            "install_signal_trap".to_string(),
            cap_method(
                vec![("name", Ty::String)],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
                vec!["sys.signal"],
            ),
        );
        sys_methods.insert(
            "signal_triggered".to_string(),
            cap_method(vec![("name", Ty::String)], Ty::Bool, vec!["sys.signal"]),
        );
        self.capabilities.insert(
            "sys".to_string(),
            CapabilityInfo {
                methods: sys_methods,
            },
        );

        let mut ffi_methods = HashMap::new();
        ffi_methods.insert(
            "call_c".to_string(),
            cap_method(
                vec![
                    ("lib_path", Ty::String),
                    ("symbol", Ty::String),
                    ("args", Ty::List(Box::new(Ty::Int))),
                ],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["ffi.unsafe"],
            ),
        );
        ffi_methods.insert(
            "call_c_bytes".to_string(),
            cap_method(
                vec![
                    ("lib_path", Ty::String),
                    ("symbol", Ty::String),
                    ("input", Ty::Bytes),
                    ("out_cap", Ty::Int),
                ],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec!["ffi.unsafe"],
            ),
        );
        ffi_methods.insert(
            "exec_plugin".to_string(),
            cap_method(
                vec![
                    ("binary", Ty::String),
                    ("stdin_bytes", Ty::Bytes),
                    ("timeout_ms", Ty::Int),
                ],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec!["ffi.unsafe"],
            ),
        );
        self.capabilities.insert(
            "ffi".to_string(),
            CapabilityInfo {
                methods: ffi_methods,
            },
        );

        let mut crypto_methods = HashMap::new();
        crypto_methods.insert(
            "hmac_sha256".to_string(),
            cap_method(
                vec![("key", Ty::Bytes), ("data", Ty::Bytes)],
                Ty::Bytes,
                vec![],
            ),
        );
        crypto_methods.insert(
            "hmac_sha256_hex".to_string(),
            cap_method(
                vec![("key", Ty::Bytes), ("data", Ty::Bytes)],
                Ty::String,
                vec![],
            ),
        );
        crypto_methods.insert(
            "constant_time_eq".to_string(),
            cap_method(
                vec![("a", Ty::Bytes), ("b", Ty::Bytes)],
                Ty::Bool,
                vec![],
            ),
        );
        crypto_methods.insert(
            "base64_encode".to_string(),
            cap_method(vec![("data", Ty::Bytes)], Ty::String, vec![]),
        );
        crypto_methods.insert(
            "base64_decode".to_string(),
            cap_method(
                vec![("s", Ty::String)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec![],
            ),
        );
        crypto_methods.insert(
            "base64url_encode".to_string(),
            cap_method(vec![("data", Ty::Bytes)], Ty::String, vec![]),
        );
        crypto_methods.insert(
            "base64url_decode".to_string(),
            cap_method(
                vec![("s", Ty::String)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec![],
            ),
        );
        crypto_methods.insert(
            "jwt_sign_hs256".to_string(),
            cap_method(
                vec![("payload_json", Ty::String), ("secret", Ty::String)],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec![],
            ),
        );
        crypto_methods.insert(
            "jwt_verify_hs256".to_string(),
            cap_method(
                vec![("token", Ty::String), ("secret", Ty::String)],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec![],
            ),
        );
        crypto_methods.insert(
            "aead_encrypt".to_string(),
            cap_method(
                vec![
                    ("key32", Ty::Bytes),
                    ("nonce12", Ty::Bytes),
                    ("aad", Ty::Bytes),
                    ("plaintext", Ty::Bytes),
                ],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec![],
            ),
        );
        crypto_methods.insert(
            "aead_decrypt".to_string(),
            cap_method(
                vec![
                    ("key32", Ty::Bytes),
                    ("nonce12", Ty::Bytes),
                    ("aad", Ty::Bytes),
                    ("ciphertext", Ty::Bytes),
                ],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec![],
            ),
        );
        crypto_methods.insert(
            "random_bytes".to_string(),
            cap_method(
                vec![("len", Ty::Int)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec!["sys.random"],
            ),
        );
        self.capabilities.insert(
            "crypto".to_string(),
            CapabilityInfo {
                methods: crypto_methods,
            },
        );

        let mut tls_methods = HashMap::new();
        tls_methods.insert(
            "connect".to_string(),
            cap_method(
                vec![
                    ("host", Ty::String),
                    ("port", Ty::Int),
                    ("ca_cert_path", Ty::String),
                ],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tls_methods.insert(
            "connect_mtls".to_string(),
            cap_method(
                vec![
                    ("host", Ty::String),
                    ("port", Ty::Int),
                    ("ca_cert", Ty::String),
                    ("client_cert", Ty::String),
                    ("client_key", Ty::String),
                ],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tls_methods.insert(
            "read".to_string(),
            cap_method(
                vec![("conn_id", Ty::Int), ("max_bytes", Ty::Int)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tls_methods.insert(
            "write".to_string(),
            cap_method(
                vec![("conn_id", Ty::Int), ("data", Ty::Bytes)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        tls_methods.insert(
            "close".to_string(),
            cap_method(
                vec![("conn_id", Ty::Int)],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
                vec!["net.tcp"],
            ),
        );
        self.capabilities.insert(
            "tls".to_string(),
            CapabilityInfo {
                methods: tls_methods,
            },
        );

        let mut proto_methods = HashMap::new();
        proto_methods.insert(
            "encode_varint".to_string(),
            cap_method(vec![("n", Ty::Int)], Ty::Bytes, vec![]),
        );
        proto_methods.insert(
            "decode_varint".to_string(),
            cap_method(
                vec![("b", Ty::Bytes), ("offset", Ty::Int)],
                Ty::Result(Box::new(Ty::List(Box::new(Ty::Int))), Box::new(Ty::String)),
                vec![],
            ),
        );
        proto_methods.insert(
            "encode_field_varint".to_string(),
            cap_method(
                vec![("field_num", Ty::Int), ("val", Ty::Int)],
                Ty::Bytes,
                vec![],
            ),
        );
        proto_methods.insert(
            "encode_field_bytes".to_string(),
            cap_method(
                vec![("field_num", Ty::Int), ("data", Ty::Bytes)],
                Ty::Bytes,
                vec![],
            ),
        );
        proto_methods.insert(
            "encode_field_string".to_string(),
            cap_method(
                vec![("field_num", Ty::Int), ("s", Ty::String)],
                Ty::Bytes,
                vec![],
            ),
        );
        proto_methods.insert(
            "decode_fields".to_string(),
            cap_method(
                vec![("b", Ty::Bytes)],
                Ty::Result(
                    Box::new(Ty::Map(
                        Box::new(Ty::String),
                        Box::new(Ty::List(Box::new(Ty::Bytes))),
                    )),
                    Box::new(Ty::String),
                ),
                vec![],
            ),
        );
        proto_methods.insert(
            "grpc_frame".to_string(),
            cap_method(vec![("payload", Ty::Bytes)], Ty::Bytes, vec![]),
        );
        proto_methods.insert(
            "grpc_unframe".to_string(),
            cap_method(
                vec![("frame", Ty::Bytes)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec![],
            ),
        );
        proto_methods.insert(
            "ws_encode_frame".to_string(),
            cap_method(
                vec![
                    ("opcode", Ty::Int),
                    ("payload", Ty::Bytes),
                    ("masked", Ty::Bool),
                ],
                Ty::Bytes,
                vec![],
            ),
        );
        proto_methods.insert(
            "ws_decode_frame".to_string(),
            cap_method(
                vec![("frame", Ty::Bytes)],
                Ty::Result(
                    Box::new(Ty::Map(Box::new(Ty::String), Box::new(Ty::String))),
                    Box::new(Ty::String),
                ),
                vec![],
            ),
        );
        self.capabilities.insert(
            "proto".to_string(),
            CapabilityInfo {
                methods: proto_methods,
            },
        );

        let mut compress_methods = HashMap::new();
        compress_methods.insert(
            "lz4_compress".to_string(),
            cap_method(vec![("data", Ty::Bytes)], Ty::Bytes, vec![]),
        );
        compress_methods.insert(
            "lz4_decompress".to_string(),
            cap_method(
                vec![("data", Ty::Bytes), ("max_size", Ty::Int)],
                Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
                vec![],
            ),
        );
        compress_methods.insert(
            "crc32".to_string(),
            cap_method(vec![("data", Ty::Bytes)], Ty::Int, vec![]),
        );
        self.capabilities.insert(
            "compress".to_string(),
            CapabilityInfo {
                methods: compress_methods,
            },
        );

        let mut regex_methods = HashMap::new();
        regex_methods.insert(
            "is_match".to_string(),
            cap_method(
                vec![("pattern", Ty::String), ("text", Ty::String)],
                Ty::Result(Box::new(Ty::Bool), Box::new(Ty::String)),
                vec![],
            ),
        );
        regex_methods.insert(
            "find".to_string(),
            cap_method(
                vec![("pattern", Ty::String), ("text", Ty::String)],
                Ty::Result(
                    Box::new(Ty::Option(Box::new(Ty::String))),
                    Box::new(Ty::String),
                ),
                vec![],
            ),
        );
        regex_methods.insert(
            "find_all".to_string(),
            cap_method(
                vec![("pattern", Ty::String), ("text", Ty::String)],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::String))),
                    Box::new(Ty::String),
                ),
                vec![],
            ),
        );
        regex_methods.insert(
            "replace_all".to_string(),
            cap_method(
                vec![
                    ("pattern", Ty::String),
                    ("text", Ty::String),
                    ("replacement", Ty::String),
                ],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
                vec![],
            ),
        );
        self.capabilities.insert(
            "regex".to_string(),
            CapabilityInfo {
                methods: regex_methods,
            },
        );

        let mut time_methods = HashMap::new();
        time_methods.insert(
            "format_rfc3339".to_string(),
            cap_method(vec![("epoch_ms", Ty::Int)], Ty::String, vec![]),
        );
        time_methods.insert(
            "parse_rfc3339".to_string(),
            cap_method(
                vec![("s", Ty::String)],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                vec![],
            ),
        );
        time_methods.insert(
            "add_ms".to_string(),
            cap_method(
                vec![("epoch_ms", Ty::Int), ("delta_ms", Ty::Int)],
                Ty::Int,
                vec![],
            ),
        );
        time_methods.insert(
            "diff_ms".to_string(),
            cap_method(vec![("a_ms", Ty::Int), ("b_ms", Ty::Int)], Ty::Int, vec![]),
        );
        self.capabilities.insert(
            "time".to_string(),
            CapabilityInfo {
                methods: time_methods,
            },
        );

        let mut otel_methods = HashMap::new();
        otel_methods.insert(
            "span_start".to_string(),
            cap_method(
                vec![
                    ("name", Ty::String),
                    (
                        "attrs",
                        Ty::Map(Box::new(Ty::String), Box::new(Ty::String)),
                    ),
                ],
                Ty::Int,
                vec!["obs.trace"],
            ),
        );
        otel_methods.insert(
            "span_end".to_string(),
            cap_method(
                vec![("span_id", Ty::Int), ("status", Ty::String)],
                Ty::Unit,
                vec!["obs.trace"],
            ),
        );
        otel_methods.insert(
            "metric_inc".to_string(),
            cap_method(
                vec![
                    ("name", Ty::String),
                    ("delta", Ty::Int),
                    (
                        "labels",
                        Ty::Map(Box::new(Ty::String), Box::new(Ty::String)),
                    ),
                ],
                Ty::Unit,
                vec!["obs.trace"],
            ),
        );
        otel_methods.insert(
            "metric_gauge".to_string(),
            cap_method(
                vec![
                    ("name", Ty::String),
                    ("value", Ty::Float),
                    (
                        "labels",
                        Ty::Map(Box::new(Ty::String), Box::new(Ty::String)),
                    ),
                ],
                Ty::Unit,
                vec!["obs.trace"],
            ),
        );
        otel_methods.insert(
            "export_json".to_string(),
            cap_method(vec![], Ty::String, vec!["obs.trace"]),
        );
        self.capabilities.insert(
            "otel".to_string(),
            CapabilityInfo {
                methods: otel_methods,
            },
        );
    }

    fn emit(
        &mut self,
        code: &'static str,
        severity: Severity,
        span: Span,
        message: impl Into<String>,
        hint: Option<String>,
        fix: Option<Fix>,
    ) {
        self.diagnostics.push(Diagnostic {
            code,
            severity,
            file: self.file.to_string(),
            span,
            message: message.into(),
            hint,
            fix,
        });
    }

    fn register_top_symbol(
        &mut self,
        name: &str,
        kind: TopSymbolKind,
        is_pub: bool,
        span: Span,
    ) -> bool {
        if self.top_symbols.contains_key(name) {
            self.emit(
                "E1002",
                Severity::Error,
                span,
                format!("duplicate top-level definition `{name}`"),
                Some(format!("Rename or remove the duplicate definition of `{name}`.")),
                None,
            );
            false
        } else {
            self.top_symbols
                .insert(name.to_string(), TopSymbolEntry { kind, is_pub });
            self.local_symbols.insert(name.to_string());
            true
        }
    }

    fn import_item_from_exports(
        &mut self,
        name: &str,
        entry: &TopSymbolEntry,
        target: &ModuleExports,
        span: Span,
    ) {
        if self.top_symbols.contains_key(name) {
            self.emit(
                "E1002",
                Severity::Error,
                span,
                format!("imported symbol `{name}` duplicates an existing definition"),
                None,
                None,
            );
            return;
        }
        self.top_symbols.insert(name.to_string(), entry.clone());
        match entry.kind {
            TopSymbolKind::TypeAlias => {
                if let Some(a) = target.aliases.get(name) {
                    self.resolved_aliases.insert(name.to_string(), a.clone());
                }
            }
            TopSymbolKind::Struct => {
                if let Some(s) = target.structs.get(name) {
                    self.structs.insert(name.to_string(), s.clone());
                    self.known_structs.insert(name.to_string(), s.clone());
                }
            }
            TopSymbolKind::Enum => {
                if let Some(e) = target.enums.get(name) {
                    self.enums.insert(name.to_string(), e.clone());
                    self.known_enums.insert(name.to_string(), e.clone());
                }
            }
            TopSymbolKind::Trait => {
                if let Some(tr) = target.traits.get(name) {
                    self.traits.insert(name.to_string(), tr.clone());
                    self.known_traits.insert(name.to_string(), tr.clone());
                }
            }
            TopSymbolKind::Capability => {
                if let Some(c) = target.capabilities.get(name) {
                    self.capabilities.insert(name.to_string(), c.clone());
                }
            }
            TopSymbolKind::Function => {
                if let Some(f) = target.functions.get(name) {
                    self.functions.insert(name.to_string(), f.clone());
                }
            }
        }
    }

    fn process_imports(
        &mut self,
        module: &Module,
        program_ctx: Option<(&LoadedProgram, usize)>,
        exports: Option<&[Option<ModuleExports>]>,
    ) {
        for item in &module.items {
            let Item::Import(imp) = item else {
                continue;
            };
            let import_name = imp.path.join("::");
            let (Some((program, mod_idx)), Some(exports_slice)) = (program_ctx, exports) else {
                self.emit(
                    "E1001",
                    Severity::Error,
                    imp.span,
                    format!("cannot resolve `import {import_name}` in single-file mode"),
                    Some("Check the project with `load_program` / `check_program`.".to_string()),
                    None,
                );
                continue;
            };
            let Some(target_idx) = program.resolve_import_index(mod_idx, &imp.path) else {
                self.emit(
                    "E1001",
                    Severity::Error,
                    imp.span,
                    format!("cannot resolve module `{import_name}`"),
                    None,
                    None,
                );
                continue;
            };
            let Some(target) = exports_slice.get(target_idx).and_then(|o| o.as_ref()) else {
                continue;
            };

            self.imported_exports
                .entry(target_idx)
                .or_insert_with(|| target.clone());

            for (k, v) in &target.known_structs {
                self.known_structs.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &target.known_enums {
                self.known_enums.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &target.known_traits {
                self.known_traits.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for im in &target.impls {
                self.impls.push(im.clone());
            }

            match &imp.items {
                ImportItems::Module => {
                    self.imported_modules.insert(import_name.clone(), target_idx);
                    if let Some(short) = imp.path.last() {
                        self.imported_modules.insert(short.clone(), target_idx);
                    }
                }
                ImportItems::All => {
                    let mut keys: Vec<_> = target.top_symbols.keys().cloned().collect();
                    keys.sort();
                    for name in keys {
                        if let Some(entry) = target.top_symbols.get(&name)
                            && entry.is_pub
                        {
                            self.import_item_from_exports(&name, entry, target, imp.span);
                        }
                    }
                }
                ImportItems::Named(names) => {
                    for name in names {
                        match target.top_symbols.get(name) {
                            Some(entry) if entry.is_pub => {
                                self.import_item_from_exports(name, entry, target, imp.span);
                            }
                            Some(_) => {
                                self.emit(
                                    "E1004",
                                    Severity::Error,
                                    imp.span,
                                    format!(
                                        "item `{name}` in module `{import_name}` is private"
                                    ),
                                    Some(format!(
                                        "Mark `{name}` with `pub` in `{import_name}` to export it."
                                    )),
                                    None,
                                );
                            }
                            None => {
                                self.emit(
                                    "E1001",
                                    Severity::Error,
                                    imp.span,
                                    format!("module `{import_name}` has no item `{name}`"),
                                    None,
                                    None,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn collect_symbols(
        &mut self,
        module: &Module,
        program_ctx: Option<(&LoadedProgram, usize)>,
        exports: Option<&[Option<ModuleExports>]>,
    ) {
        // 1a. Process imports first
        self.process_imports(module, program_ctx, exports);

        // 1b. Reserve local top-level names & collect type aliases
        for item in &module.items {
            match item {
                Item::Import(_) | Item::Impl(_) | Item::Test(_) | Item::Mock(_) => {}
                Item::Capability(c) => {
                    self.register_top_symbol(&c.name, TopSymbolKind::Capability, c.is_pub, c.span);
                }
                Item::TypeAlias(t) => {
                    if self.register_top_symbol(&t.name, TopSymbolKind::TypeAlias, t.is_pub, t.span)
                    {
                        self.raw_aliases.insert(t.name.clone(), t.clone());
                    }
                }
                Item::Struct(s) => {
                    if self.register_top_symbol(&s.name, TopSymbolKind::Struct, s.is_pub, s.span) {
                        self.struct_type_params
                            .insert(s.name.clone(), s.type_params.clone());
                    }
                }
                Item::Enum(e) => {
                    if self.register_top_symbol(&e.name, TopSymbolKind::Enum, e.is_pub, e.span) {
                        self.enum_type_params
                            .insert(e.name.clone(), e.type_params.clone());
                    }
                }
                Item::Trait(tr) => {
                    self.register_top_symbol(&tr.name, TopSymbolKind::Trait, tr.is_pub, tr.span);
                }
                Item::Function(f) => {
                    self.register_top_symbol(&f.name, TopSymbolKind::Function, f.is_pub, f.span);
                }
            }
        }

        // 1c. Resolve type aliases (with cycle detection)
        let alias_names: Vec<String> = self.raw_aliases.keys().cloned().collect();
        for name in alias_names {
            let mut visiting = HashSet::new();
            self.resolve_alias(&name, &mut visiting);
        }

        // 1d. Populate structs, enums, capabilities, and traits
        for item in &module.items {
            match item {
                Item::Struct(s) => {
                    self.check_unique_type_params(&s.type_params, &s.name, s.span);
                    let mut fields = HashMap::new();
                    let mut field_order = Vec::new();
                    for f in &s.fields {
                        if fields.contains_key(&f.name) {
                            self.emit(
                                "E1002",
                                Severity::Error,
                                f.span,
                                format!("duplicate field `{}` in struct `{}`", f.name, s.name),
                                None,
                                None,
                            );
                        } else {
                            let ty = self.resolve_type_expr(&f.ty, &s.type_params);
                            fields.insert(f.name.clone(), ty);
                            field_order.push(f.name.clone());
                        }
                    }
                    let info = StructInfo {
                        type_params: s.type_params.clone(),
                        fields,
                        field_order,
                    };
                    self.structs.insert(s.name.clone(), info.clone());
                    self.known_structs.insert(s.name.clone(), info);
                }
                Item::Enum(e) => {
                    self.check_unique_type_params(&e.type_params, &e.name, e.span);
                    let mut variants = HashMap::new();
                    let mut variant_order = Vec::new();
                    for v in &e.variants {
                        if variants.contains_key(&v.name) {
                            self.emit(
                                "E1002",
                                Severity::Error,
                                v.span,
                                format!("duplicate variant `{}` in enum `{}`", v.name, e.name),
                                None,
                                None,
                            );
                            continue;
                        }
                        let v_info = match &v.kind {
                            VariantKind::Unit => VariantInfo::Unit,
                            VariantKind::Tuple(tys) => {
                                let resolved = tys
                                    .iter()
                                    .map(|t| self.resolve_type_expr(t, &e.type_params))
                                    .collect();
                                VariantInfo::Tuple(resolved)
                            }
                            VariantKind::Struct(fields) => {
                                let mut map = HashMap::new();
                                for f in fields {
                                    if map.contains_key(&f.name) {
                                        self.emit(
                                            "E1002",
                                            Severity::Error,
                                            f.span,
                                            format!(
                                                "duplicate field `{}` in variant `{}::{}`",
                                                f.name, e.name, v.name
                                            ),
                                            None,
                                            None,
                                        );
                                    } else {
                                        map.insert(
                                            f.name.clone(),
                                            self.resolve_type_expr(&f.ty, &e.type_params),
                                        );
                                    }
                                }
                                VariantInfo::Struct(map)
                            }
                        };
                        variants.insert(v.name.clone(), v_info);
                        variant_order.push(v.name.clone());
                    }
                    let info = EnumInfo {
                        type_params: e.type_params.clone(),
                        variants,
                        variant_order,
                    };
                    self.enums.insert(e.name.clone(), info.clone());
                    self.known_enums.insert(e.name.clone(), info);
                }
                Item::Capability(c) => {
                    let mut methods = self
                        .capabilities
                        .get(&c.name)
                        .map(|existing| existing.methods.clone())
                        .unwrap_or_default();
                    let mut declared_names = HashSet::new();
                    for m in &c.methods {
                        if !declared_names.insert(m.name.clone()) {
                            self.emit(
                                "E1002",
                                Severity::Error,
                                m.span,
                                format!("duplicate method `{}` in capability `{}`", m.name, c.name),
                                None,
                                None,
                            );
                            continue;
                        }
                        let params = m
                            .params
                            .iter()
                            .map(|p| (p.name.clone(), self.resolve_type_expr(&p.ty, &[])))
                            .collect();
                        let return_type = m
                            .return_type
                            .as_ref()
                            .map(|t| self.resolve_type_expr(t, &[]))
                            .unwrap_or(Ty::Unit);
                        let effects = m.effects.iter().map(EffectRef::as_dotted).collect();
                        methods.insert(
                            m.name.clone(),
                            CapMethodInfo {
                                params,
                                return_type,
                                effects,
                            },
                        );
                    }
                    self.capabilities.insert(
                        c.name.clone(),
                        CapabilityInfo {
                            methods,
                        },
                    );
                }
                Item::Trait(tr) => {
                    let mut assoc_types = Vec::new();
                    let mut seen_assocs = HashSet::new();
                    for assoc in &tr.assoc_types {
                        if !seen_assocs.insert(assoc.name.clone()) {
                            self.emit(
                                "E1002",
                                Severity::Error,
                                assoc.span,
                                format!(
                                    "duplicate associated type `{}` in trait `{}`",
                                    assoc.name, tr.name
                                ),
                                None,
                                None,
                            );
                            continue;
                        }
                        assoc_types.push(assoc.name.clone());
                    }
                    let mut methods = HashMap::new();
                    let mut method_order = Vec::new();
                    let mut default_methods = HashSet::new();
                    let self_tp = vec!["Self".to_string()];
                    for m in &tr.methods {
                        if methods.contains_key(&m.name) {
                            self.emit(
                                "E1002",
                                Severity::Error,
                                m.span,
                                format!("duplicate method `{}` in trait `{}`", m.name, tr.name),
                                None,
                                None,
                            );
                            continue;
                        }
                        if m.default_body.is_some() {
                            default_methods.insert(m.name.clone());
                        }
                        let mut seen_params = HashSet::new();
                        let mut params = Vec::new();
                        for p in &m.params {
                            if !seen_params.insert(p.name.clone()) {
                                self.emit(
                                    "E1002",
                                    Severity::Error,
                                    p.span,
                                    format!(
                                        "duplicate parameter `{}` in trait method `{}.{}`",
                                        p.name, tr.name, m.name
                                    ),
                                    None,
                                    None,
                                );
                            }
                            params.push((p.name.clone(), self.resolve_type_expr(&p.ty, &self_tp)));
                        }
                        let inner_ret = m
                            .return_type
                            .as_ref()
                            .map(|t| self.resolve_type_expr(t, &self_tp))
                            .unwrap_or(Ty::Unit);
                        let effects = m.effects.iter().map(EffectRef::as_dotted).collect();
                        methods.insert(
                            m.name.clone(),
                            TraitMethodInfo {
                                is_async: m.is_async,
                                has_self: m.has_self,
                                params,
                                return_type: inner_ret,
                                effects,
                            },
                        );
                        method_order.push(m.name.clone());
                    }
                    let info = TraitInfo {
                        assoc_types,
                        default_methods,
                        methods,
                        method_order,
                    };
                    self.traits.insert(tr.name.clone(), info.clone());
                    self.known_traits.insert(tr.name.clone(), info);
                }
                _ => {}
            }
        }

        // 1e. Populate functions and validate trait/inherent impls
        for item in &module.items {
            match item {
                Item::Function(f) => {
                    self.check_unique_type_params(&f.type_params, &f.name, f.span);
                    let mut type_bounds: HashMap<String, Vec<String>> = HashMap::new();
                    for bound in &f.type_bounds {
                        let mut resolved = Vec::new();
                        for trait_segs in &bound.traits {
                            if let Some((canon_name, _)) =
                                self.resolve_trait_ref(trait_segs, bound.span)
                                && !resolved.contains(&canon_name)
                            {
                                resolved.push(canon_name);
                            }
                        }
                        type_bounds
                            .entry(bound.param.clone())
                            .or_default()
                            .extend(resolved);
                    }
                    let mut seen_params = HashSet::new();
                    let mut params = Vec::new();
                    for p in &f.params {
                        if !seen_params.insert(p.name.clone()) {
                            self.emit(
                                "E1002",
                                Severity::Error,
                                p.span,
                                format!("duplicate parameter `{}` in function `{}`", p.name, f.name),
                                None,
                                None,
                            );
                        }
                        params.push((p.name.clone(), self.resolve_type_expr(&p.ty, &f.type_params)));
                    }
                    let inner_ret = f
                        .return_type
                        .as_ref()
                        .map(|t| self.resolve_type_expr(t, &f.type_params))
                        .unwrap_or(Ty::Unit);
                    let return_type = if f.is_async {
                        Ty::Future(Box::new(inner_ret))
                    } else {
                        inner_ret
                    };
                    let effects = f
                        .effects
                        .iter()
                        .map(|e| (e.as_dotted(), e.span))
                        .collect();
                    self.functions.insert(
                        f.name.clone(),
                        FnInfo {
                            type_params: f.type_params.clone(),
                            type_bounds,
                            params,
                            return_type,
                            effects,
                            origin_module: self.mod_idx,
                            origin_name: f.name.clone(),
                        },
                    );
                }
                Item::Impl(im) => {
                    self.collect_impl_decl(im);
                }
                _ => {}
            }
        }
    }

    fn resolve_trait_ref(&mut self, segments: &[String], span: Span) -> Option<(String, TraitInfo)> {
        if segments.len() == 1 {
            let name = &segments[0];
            if self.top_symbols.get(name).map(|e| e.kind) == Some(TopSymbolKind::Trait)
                && let Some(tr) = self.traits.get(name)
            {
                return Some((name.clone(), tr.clone()));
            }
            self.emit(
                "E1001",
                Severity::Error,
                span,
                format!("undefined trait `{name}`"),
                None,
                None,
            );
            return None;
        }
        if segments.len() >= 2 {
            let mod_key = segments[..segments.len() - 1].join("::");
            let tr_name = segments.last().unwrap();
            if let Some(&target_idx) = self.imported_modules.get(&mod_key)
                && let Some(target) = self.imported_exports.get(&target_idx).cloned()
            {
                if let Some(entry) = target.top_symbols.get(tr_name) {
                    if !entry.is_pub {
                        self.emit(
                            "E1004",
                            Severity::Error,
                            span,
                            format!("trait `{tr_name}` in module `{mod_key}` is private"),
                            Some(format!("Mark `{tr_name}` with `pub` in `{mod_key}`.")),
                            None,
                        );
                    }
                    if entry.kind == TopSymbolKind::Trait
                        && let Some(tr) = target.traits.get(tr_name)
                    {
                        return Some((tr_name.clone(), tr.clone()));
                    }
                } else {
                    self.emit(
                        "E1001",
                        Severity::Error,
                        span,
                        format!("module `{mod_key}` has no trait `{tr_name}`"),
                        None,
                        None,
                    );
                    return None;
                }
            }
        }
        self.emit(
            "E1001",
            Severity::Error,
            span,
            format!("undefined trait `{}`", segments.join("::")),
            None,
            None,
        );
        None
    }

    fn collect_impl_decl(&mut self, im: &ImplDecl) {
        let target_ty = self.resolve_type_expr(&im.target_type, &[]);
        let Some(target_key) = type_key_for_ty(&target_ty) else {
            if target_ty != Ty::Unknown {
                self.emit(
                    "E2003",
                    Severity::Error,
                    im.target_type.span(),
                    format!("cannot define `impl` for type `{}`", target_ty.display()),
                    None,
                    None,
                );
            }
            return;
        };

        let resolved_trait = im
            .trait_name
            .as_ref()
            .and_then(|segs| self.resolve_trait_ref(segs, im.span));
        let canonical_trait_name = resolved_trait.as_ref().map(|(n, _)| n.clone());

        if let Some(tr_name) = &canonical_trait_name
            && self
                .impls
                .iter()
                .any(|existing| existing.trait_name.as_deref() == Some(tr_name.as_str()) && existing.target_type_key == target_key)
        {
            self.emit(
                "E1002",
                Severity::Error,
                im.span,
                format!("duplicate implementation of trait `{tr_name}` for `{target_key}`"),
                None,
                None,
            );
        }

        let mut self_subst = HashMap::new();
        self_subst.insert("Self".to_string(), target_ty.clone());
        let self_tp = vec!["Self".to_string()];

        let mut assoc_types = HashMap::new();
        for ab in &im.assoc_types {
            let resolved_assoc = self.resolve_type_expr(&ab.ty, &[]);
            if assoc_types.insert(ab.name.clone(), resolved_assoc.clone()).is_some() {
                self.emit(
                    "E1002",
                    Severity::Error,
                    ab.span,
                    format!(
                        "duplicate associated type `{}` in `impl` for `{target_key}`",
                        ab.name
                    ),
                    None,
                    None,
                );
                continue;
            }
            if let Some((tr_name, tr_info)) = &resolved_trait {
                if !tr_info.assoc_types.contains(&ab.name) {
                    self.emit(
                        "E1001",
                        Severity::Error,
                        ab.span,
                        format!(
                            "associated type `{}` is not a member of trait `{tr_name}`",
                            ab.name
                        ),
                        None,
                        None,
                    );
                }
            } else {
                self.emit(
                    "E2003",
                    Severity::Error,
                    ab.span,
                    format!(
                        "associated type `{}` can only be specified inside a trait `impl`",
                        ab.name
                    ),
                    None,
                    None,
                );
            }
            self_subst.insert(format!("Self::{}", ab.name), resolved_assoc);
        }

        if let Some((tr_name, tr_info)) = &resolved_trait {
            for req_assoc in &tr_info.assoc_types {
                if !assoc_types.contains_key(req_assoc) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        im.span,
                        format!(
                            "missing associated type `{req_assoc}` in `impl {tr_name} for {target_key}`"
                        ),
                        None,
                        None,
                    );
                }
            }
        }

        let mut methods = HashMap::new();
        for m in &im.methods {
            if methods.contains_key(&m.name) {
                self.emit(
                    "E1002",
                    Severity::Error,
                    m.span,
                    format!("duplicate method `{}` in `impl` block", m.name),
                    None,
                    None,
                );
                continue;
            }
            if canonical_trait_name.is_none()
                && self.impls.iter().any(|existing| {
                    existing.trait_name.is_none()
                        && existing.target_type_key == target_key
                        && existing.methods.contains_key(&m.name)
                })
            {
                self.emit(
                    "E1002",
                    Severity::Error,
                    m.span,
                    format!("duplicate inherent method `{}` for `{target_key}`", m.name),
                    None,
                    None,
                );
            }

            let mut tp_with_self = m.type_params.clone();
            if !tp_with_self.iter().any(|t| t == "Self") {
                tp_with_self.push("Self".to_string());
            }

            let mut seen_params = HashSet::new();
            let mut params = Vec::new();
            for p in &m.params {
                if !seen_params.insert(p.name.clone()) {
                    self.emit(
                        "E1002",
                        Severity::Error,
                        p.span,
                        format!("duplicate parameter `{}` in method `{}`", p.name, m.name),
                        None,
                        None,
                    );
                }
                let raw = self.resolve_type_expr(&p.ty, &tp_with_self);
                let resolved = substitute_ty(&raw, &self_subst);
                params.push((p.name.clone(), resolved));
            }
            let inner_ret = m
                .return_type
                .as_ref()
                .map(|t| {
                    let raw = self.resolve_type_expr(t, &tp_with_self);
                    substitute_ty(&raw, &self_subst)
                })
                .unwrap_or(Ty::Unit);
            let effects: Vec<String> = m.effects.iter().map(EffectRef::as_dotted).collect();

            if let Some((tr_name, tr_info)) = &resolved_trait {
                if let Some(req_m) = tr_info.methods.get(&m.name) {
                    if m.is_async != req_m.is_async {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            m.span,
                            format!(
                                "method `{}` in `impl {tr_name} for {target_key}` has mismatched `async` modifier",
                                m.name
                            ),
                            None,
                            None,
                        );
                    }
                    if m.has_self != req_m.has_self {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            m.span,
                            format!(
                                "method `{}` in `impl {tr_name} for {target_key}` does not match trait `self` receiver",
                                m.name
                            ),
                            None,
                            None,
                        );
                    }
                    if params.len() != req_m.params.len() {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            m.span,
                            format!(
                                "method `{}` in `impl {tr_name} for {target_key}` expects {} parameter(s), found {}",
                                m.name,
                                req_m.params.len(),
                                params.len()
                            ),
                            None,
                            None,
                        );
                    }
                    for ((p_name, actual_p), (_, trait_p)) in
                        params.iter().zip(req_m.params.iter())
                    {
                        let expected_p = substitute_ty(trait_p, &self_subst);
                        if !actual_p.is_compatible(&expected_p) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                m.span,
                                format!(
                                    "parameter `{p_name}` of `{tr_name}.{}` expects `{}`, found `{}`",
                                    m.name,
                                    expected_p.display(),
                                    actual_p.display()
                                ),
                                None,
                                None,
                            );
                        }
                    }
                    let expected_ret = substitute_ty(&req_m.return_type, &self_subst);
                    if !inner_ret.is_compatible(&expected_ret) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            m.span,
                            format!(
                                "return type of `{tr_name}.{}` expects `{}`, found `{}`",
                                m.name,
                                expected_ret.display(),
                                inner_ret.display()
                            ),
                            None,
                            None,
                        );
                    }
                    for eff in &effects {
                        if !req_m.effects.contains(eff) {
                            self.emit(
                                "E2001",
                                Severity::Error,
                                m.span,
                                format!(
                                    "method `{}` in `impl {tr_name} for {target_key}` declares effect `{eff}` not permitted by trait `{tr_name}`",
                                    m.name
                                ),
                                None,
                                None,
                            );
                        }
                    }
                } else {
                    self.emit(
                        "E1001",
                        Severity::Error,
                        m.span,
                        format!("method `{}` is not a member of trait `{tr_name}`", m.name),
                        None,
                        None,
                    );
                }
            }

            let _ = &self_tp;
            let origin_label = format!("{target_key}.{}", m.name);
            methods.insert(
                m.name.clone(),
                ImplMethodInfo {
                    is_async: m.is_async,
                    has_self: m.has_self,
                    params,
                    return_type: inner_ret,
                    effects,
                    origin_module: self.mod_idx,
                    origin_label,
                },
            );
        }

        if let Some((tr_name, tr_info)) = &resolved_trait {
            for req_name in &tr_info.method_order {
                if !methods.contains_key(req_name) {
                    if tr_info.default_methods.contains(req_name)
                        && let Some(def_m) = tr_info.methods.get(req_name)
                    {
                        let def_params = def_m
                            .params
                            .iter()
                            .map(|(n, t)| (n.clone(), substitute_ty(t, &self_subst)))
                            .collect();
                        let def_ret = substitute_ty(&def_m.return_type, &self_subst);
                        methods.insert(
                            req_name.clone(),
                            ImplMethodInfo {
                                is_async: def_m.is_async,
                                has_self: def_m.has_self,
                                params: def_params,
                                return_type: def_ret,
                                effects: def_m.effects.clone(),
                                origin_module: self.mod_idx,
                                origin_label: format!("{target_key}.{req_name}"),
                            },
                        );
                    } else {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            im.span,
                            format!(
                                "missing method `{req_name}` in `impl {tr_name} for {target_key}`"
                            ),
                            None,
                            None,
                        );
                    }
                }
            }
        }

        self.impls.push(ImplInfo {
            trait_name: canonical_trait_name,
            target_type_key: target_key,
            assoc_types,
            methods,
        });
    }

    fn check_unique_type_params(&mut self, type_params: &[String], owner: &str, span: Span) {
        let mut seen = HashSet::new();
        for tp in type_params {
            if !seen.insert(tp.clone()) {
                self.emit(
                    "E1002",
                    Severity::Error,
                    span,
                    format!("duplicate type parameter `{tp}` on `{owner}`"),
                    None,
                    None,
                );
            }
        }
    }

    fn resolve_alias(&mut self, name: &str, visiting: &mut HashSet<String>) -> AliasInfo {
        if let Some(info) = self.resolved_aliases.get(name) {
            return info.clone();
        }
        if !visiting.insert(name.to_string()) {
            if let Some(decl) = self.raw_aliases.get(name) {
                self.emit(
                    "E2003",
                    Severity::Error,
                    decl.span,
                    format!("cyclic type alias `{name}`"),
                    None,
                    None,
                );
            }
            return AliasInfo {
                type_params: Vec::new(),
                ty: Ty::Unknown,
            };
        }
        let info = if let Some(decl) = self.raw_aliases.get(name).cloned() {
            self.check_unique_type_params(&decl.type_params, name, decl.span);
            let ty = self.resolve_type_expr_inner(&decl.base, &decl.type_params, visiting);
            AliasInfo {
                type_params: decl.type_params,
                ty,
            }
        } else {
            AliasInfo {
                type_params: Vec::new(),
                ty: Ty::Unknown,
            }
        };
        visiting.remove(name);
        self.resolved_aliases.insert(name.to_string(), info.clone());
        info
    }

    fn resolve_type_expr(&mut self, expr: &TypeExpr, type_params: &[String]) -> Ty {
        let mut visiting = HashSet::new();
        self.resolve_type_expr_inner(expr, type_params, &mut visiting)
    }

    fn resolve_type_expr_inner(
        &mut self,
        expr: &TypeExpr,
        type_params: &[String],
        visiting: &mut HashSet<String>,
    ) -> Ty {
        match expr {
            TypeExpr::Fn {
                params,
                return_type,
                ..
            } => {
                let p_tys = params
                    .iter()
                    .map(|p| self.resolve_type_expr_inner(p, type_params, visiting))
                    .collect();
                let r_ty = self.resolve_type_expr_inner(return_type, type_params, visiting);
                Ty::Fn(p_tys, Box::new(r_ty))
            }
            TypeExpr::DynTrait { path, span } => {
                if let Some((canon_name, tr_info)) = self.resolve_trait_ref(path, *span) {
                    self.check_dyn_trait_object_safety(&canon_name, &tr_info, *span);
                    Ty::DynTrait(canon_name)
                } else {
                    Ty::Unknown
                }
            }
            TypeExpr::Named { name, args, span } => {
                if args.is_empty() && type_params.iter().any(|tp| tp == name) {
                    return Ty::TypeVar(name.clone());
                }

                match name.as_str() {
                    "Int" => {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::Int
                    }
                    "Float" => {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::Float
                    }
                    "Bool" => {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::Bool
                    }
                    "String" => {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::String
                    }
                    "Bytes"
                        if !self.top_symbols.contains_key("Bytes")
                            && !self.raw_aliases.contains_key("Bytes") =>
                    {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::Bytes
                    }
                    "ByteBuf"
                        if !self.top_symbols.contains_key("ByteBuf")
                            && !self.raw_aliases.contains_key("ByteBuf") =>
                    {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::ByteBuf
                    }
                    "CancelToken"
                        if !self.top_symbols.contains_key("CancelToken")
                            && !self.raw_aliases.contains_key("CancelToken") =>
                    {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::CancelToken
                    }
                    "AtomicInt"
                        if !self.top_symbols.contains_key("AtomicInt")
                            && !self.raw_aliases.contains_key("AtomicInt") =>
                    {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::AtomicInt
                    }
                    "Unit" => {
                        self.check_type_arg_count(name, args, 0, *span);
                        Ty::Unit
                    }
                    "Option" => {
                        if args.len() != 1 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`Option` expects 1 type argument, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::Option(Box::new(Ty::Unknown));
                        }
                        let inner = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        Ty::Option(Box::new(inner))
                    }
                    "Result" => {
                        if args.len() != 2 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`Result` expects 2 type arguments, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::Result(Box::new(Ty::Unknown), Box::new(Ty::Unknown));
                        }
                        let ok = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        let err = self.resolve_type_expr_inner(&args[1], type_params, visiting);
                        Ty::Result(Box::new(ok), Box::new(err))
                    }
                    "List" => {
                        if args.len() != 1 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`List` expects 1 type argument, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::List(Box::new(Ty::Unknown));
                        }
                        let item = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        Ty::List(Box::new(item))
                    }
                    "Map" => {
                        if args.len() != 2 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`Map` expects 2 type arguments, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::Map(Box::new(Ty::Unknown), Box::new(Ty::Unknown));
                        }
                        let k = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        let v = self.resolve_type_expr_inner(&args[1], type_params, visiting);
                        Ty::Map(Box::new(k), Box::new(v))
                    }
                    "Task"
                        if !self.top_symbols.contains_key("Task")
                            && !self.raw_aliases.contains_key("Task") =>
                    {
                        if args.len() != 1 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`Task` expects 1 type argument, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::Task(Box::new(Ty::Unknown));
                        }
                        let inner = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        Ty::Task(Box::new(inner))
                    }
                    "Channel"
                        if !self.top_symbols.contains_key("Channel")
                            && !self.raw_aliases.contains_key("Channel") =>
                    {
                        if args.len() != 1 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`Channel` expects 1 type argument, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::Channel(Box::new(Ty::Unknown));
                        }
                        let inner = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        Ty::Channel(Box::new(inner))
                    }
                    "Future"
                        if !self.top_symbols.contains_key("Future")
                            && !self.raw_aliases.contains_key("Future") =>
                    {
                        if args.len() != 1 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`Future` expects 1 type argument, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::Future(Box::new(Ty::Unknown));
                        }
                        let inner = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        Ty::Future(Box::new(inner))
                    }
                    "RwCell"
                        if !self.top_symbols.contains_key("RwCell")
                            && !self.raw_aliases.contains_key("RwCell") =>
                    {
                        if args.len() != 1 {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!("`RwCell` expects 1 type argument, found {}", args.len()),
                                None,
                                None,
                            );
                            return Ty::RwCell(Box::new(Ty::Unknown));
                        }
                        let inner = self.resolve_type_expr_inner(&args[0], type_params, visiting);
                        Ty::RwCell(Box::new(inner))
                    }
                    other => {
                        if args.is_empty()
                            && let Some((base, assoc)) = other.split_once("::")
                            && !assoc.contains("::")
                            && type_params.iter().any(|tp| tp == base)
                        {
                            return Ty::AssocProj {
                                base: base.to_string(),
                                assoc: assoc.to_string(),
                            };
                        }
                        if let Some((mod_alias, item_name)) = other.rsplit_once("::") {
                            return self.resolve_qualified_type(
                                mod_alias,
                                item_name,
                                args,
                                *span,
                                type_params,
                                visiting,
                            );
                        }

                        if self.raw_aliases.contains_key(other)
                            || (self.top_symbols.get(other).map(|e| e.kind)
                                == Some(TopSymbolKind::TypeAlias))
                        {
                            let alias = if self.raw_aliases.contains_key(other) {
                                self.resolve_alias(other, visiting)
                            } else {
                                self.resolved_aliases.get(other).cloned().unwrap_or(AliasInfo {
                                    type_params: Vec::new(),
                                    ty: Ty::Unknown,
                                })
                            };
                            return self.instantiate_alias(
                                other,
                                &alias,
                                args,
                                *span,
                                type_params,
                                visiting,
                            );
                        }

                        if matches!(
                            self.top_symbols.get(other).map(|e| e.kind),
                            Some(TopSymbolKind::Struct | TopSymbolKind::Enum)
                        ) {
                            let expected_tp_count = self
                                .structs
                                .get(other)
                                .map(|s| s.type_params.len())
                                .or_else(|| self.enums.get(other).map(|e| e.type_params.len()))
                                .or_else(|| self.struct_type_params.get(other).map(Vec::len))
                                .or_else(|| self.enum_type_params.get(other).map(Vec::len))
                                .unwrap_or(0);
                            return self.instantiate_nominal_type(
                                other,
                                expected_tp_count,
                                args,
                                *span,
                                type_params,
                                visiting,
                            );
                        }

                        self.emit(
                            "E1001",
                            Severity::Error,
                            *span,
                            format!("undefined type `{other}`"),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                }
            }
        }
    }

    fn resolve_qualified_type(
        &mut self,
        mod_alias: &str,
        item_name: &str,
        args: &[TypeExpr],
        span: Span,
        type_params: &[String],
        visiting: &mut HashSet<String>,
    ) -> Ty {
        let Some(&target_idx) = self.imported_modules.get(mod_alias) else {
            self.emit(
                "E1001",
                Severity::Error,
                span,
                format!("undefined module `{mod_alias}` in type `{mod_alias}::{item_name}`"),
                None,
                None,
            );
            return Ty::Unknown;
        };
        let Some(target) = self.imported_exports.get(&target_idx).cloned() else {
            return Ty::Unknown;
        };
        let Some(entry) = target.top_symbols.get(item_name) else {
            self.emit(
                "E1001",
                Severity::Error,
                span,
                format!("module `{mod_alias}` has no type `{item_name}`"),
                None,
                None,
            );
            return Ty::Unknown;
        };
        if !entry.is_pub {
            self.emit(
                "E1004",
                Severity::Error,
                span,
                format!("type `{item_name}` in module `{mod_alias}` is private"),
                Some(format!("Mark `{item_name}` with `pub` in `{mod_alias}`.")),
                None,
            );
        }
        match entry.kind {
            TopSymbolKind::TypeAlias => {
                if let Some(alias) = target.aliases.get(item_name) {
                    self.instantiate_alias(item_name, alias, args, span, type_params, visiting)
                } else {
                    Ty::Unknown
                }
            }
            TopSymbolKind::Struct => {
                let tp_count = target
                    .structs
                    .get(item_name)
                    .map(|s| s.type_params.len())
                    .unwrap_or(0);
                self.instantiate_nominal_type(
                    item_name,
                    tp_count,
                    args,
                    span,
                    type_params,
                    visiting,
                )
            }
            TopSymbolKind::Enum => {
                let tp_count = target
                    .enums
                    .get(item_name)
                    .map(|e| e.type_params.len())
                    .unwrap_or(0);
                self.instantiate_nominal_type(
                    item_name,
                    tp_count,
                    args,
                    span,
                    type_params,
                    visiting,
                )
            }
            _ => {
                self.emit(
                    "E1001",
                    Severity::Error,
                    span,
                    format!("`{mod_alias}::{item_name}` is not a type"),
                    None,
                    None,
                );
                Ty::Unknown
            }
        }
    }

    fn instantiate_alias(
        &mut self,
        name: &str,
        alias: &AliasInfo,
        args: &[TypeExpr],
        span: Span,
        type_params: &[String],
        visiting: &mut HashSet<String>,
    ) -> Ty {
        self.check_type_arg_count(name, args, alias.type_params.len(), span);
        if alias.type_params.is_empty() {
            return alias.ty.clone();
        }
        let mut subst = HashMap::new();
        for (i, tp) in alias.type_params.iter().enumerate() {
            let arg_ty = args
                .get(i)
                .map(|a| self.resolve_type_expr_inner(a, type_params, visiting))
                .unwrap_or(Ty::Unknown);
            subst.insert(tp.clone(), arg_ty);
        }
        substitute_ty(&alias.ty, &subst)
    }

    fn instantiate_nominal_type(
        &mut self,
        name: &str,
        expected_tp_count: usize,
        args: &[TypeExpr],
        span: Span,
        type_params: &[String],
        visiting: &mut HashSet<String>,
    ) -> Ty {
        self.check_type_arg_count(name, args, expected_tp_count, span);
        if expected_tp_count == 0 {
            return Ty::Named(name.to_string());
        }
        let mut resolved_args = Vec::with_capacity(expected_tp_count);
        for i in 0..expected_tp_count {
            let arg_ty = args
                .get(i)
                .map(|a| self.resolve_type_expr_inner(a, type_params, visiting))
                .unwrap_or(Ty::Unknown);
            resolved_args.push(arg_ty);
        }
        Ty::Applied(name.to_string(), resolved_args)
    }

    fn check_type_arg_count(
        &mut self,
        name: &str,
        args: &[TypeExpr],
        expected: usize,
        span: Span,
    ) {
        if args.len() != expected {
            self.emit(
                "E2003",
                Severity::Error,
                span,
                format!(
                    "type `{name}` expects {expected} type argument(s), found {}",
                    args.len()
                ),
                None,
                None,
            );
        }
    }

    fn check_all_items(&mut self, module: &Module) {
        for item in &module.items {
            match item {
                Item::Trait(tr) => self.check_trait(tr),
                Item::Function(func) => self.check_function(func),
                Item::Impl(im) => self.check_impl(im),
                Item::Test(test) => self.check_test(test),
                Item::Mock(mock) => self.check_mock(mock),
                _ => {}
            }
        }
    }

    fn check_trait(&mut self, tr: &TraitDecl) {
        let tp_with_self = vec!["Self".to_string()];
        for m in &tr.methods {
            let Some(body) = &m.default_body else {
                continue;
            };
            let params: Vec<(String, Ty)> = m
                .params
                .iter()
                .map(|p| (p.name.clone(), self.resolve_type_expr(&p.ty, &tp_with_self)))
                .collect();
            let inner_ret = m
                .return_type
                .as_ref()
                .map(|t| self.resolve_type_expr(t, &tp_with_self))
                .unwrap_or(Ty::Unit);
            let declared_effects: HashSet<String> =
                m.effects.iter().map(EffectRef::as_dotted).collect();
            let method_label = format!("{}.{}", tr.name, m.name);
            let mut type_bounds = HashMap::new();
            type_bounds.insert("Self".to_string(), vec![tr.name.clone()]);
            let mut ctx = FnCtx {
                fn_name: method_label.clone(),
                ret_ty: inner_ret.clone(),
                type_params: tp_with_self.clone(),
                type_bounds,
                is_async: m.is_async,
                allow_await: m.is_async,
                declared_effects,
                used_effects: HashSet::new(),
                direct_effects: BTreeSet::new(),
                direct_callees: BTreeSet::new(),
                allow_all_effects: false,
                loop_depth: 0,
                scopes: vec![HashMap::new()],
            };
            if m.has_self {
                ctx.insert_binding("self", Ty::TypeVar("Self".to_string()), false);
            }
            for (p_name, p_ty) in &params {
                ctx.insert_binding(p_name, p_ty.clone(), false);
            }
            let body_ty = self.check_block_expected(body, Some(&inner_ret), &mut ctx);
            if !block_diverges(body) && !self.ty_is_compatible(&body_ty, &inner_ret) {
                let err_span = body.tail.as_ref().map(|e| e.span).unwrap_or(body.span);
                self.emit(
                    "E2003",
                    Severity::Error,
                    err_span,
                    format!(
                        "default method `{method_label}` expects return type `{}`, found `{}`",
                        inner_ret.display(),
                        body_ty.display()
                    ),
                    None,
                    None,
                );
            }
            for eff in &m.effects {
                let eff_name = eff.as_dotted();
                if !ctx.used_effects.contains(&eff_name) {
                    self.emit(
                        "W3001",
                        Severity::Warning,
                        eff.span,
                        format!(
                            "declared effect `{eff_name}` is never used in default method `{method_label}`"
                        ),
                        Some(format!(
                            "Remove `{eff_name}` from `effects [...]` if no longer needed."
                        )),
                        None,
                    );
                }
            }
        }
    }

    fn check_function(&mut self, func: &FnDecl) {
        let Some(fn_info) = self.functions.get(&func.name).cloned() else {
            return;
        };

        let expected_body_ret = if func.is_async {
            match &fn_info.return_type {
                Ty::Future(inner) => (**inner).clone(),
                other => other.clone(),
            }
        } else {
            fn_info.return_type.clone()
        };

        let mut ctx = FnCtx {
            fn_name: func.name.clone(),
            ret_ty: expected_body_ret.clone(),
            type_params: func.type_params.clone(),
            type_bounds: fn_info.type_bounds.clone(),
            is_async: func.is_async,
            allow_await: func.is_async,
            declared_effects: fn_info
                .effects
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
            used_effects: HashSet::new(),
            direct_effects: BTreeSet::new(),
            direct_callees: BTreeSet::new(),
            allow_all_effects: false,
            loop_depth: 0,
            scopes: vec![HashMap::new()],
        };

        for (p_name, p_ty) in &fn_info.params {
            ctx.insert_binding(p_name, p_ty.clone(), false);
        }

        self.check_contracts(&func.requires, &func.ensures, &expected_body_ret, &mut ctx);

        let body_ty = self.check_block_expected(&func.body, Some(&expected_body_ret), &mut ctx);
        let diverges = block_diverges(&func.body);
        if !diverges && !self.ty_is_compatible(&body_ty, &expected_body_ret) {
            let err_span = func
                .body
                .tail
                .as_ref()
                .map(|e| e.span)
                .unwrap_or(func.body.span);
            let msg = if func.body.tail.is_none() {
                format!(
                    "function `{}` expects return type `{}`, but not all control paths return a value",
                    func.name,
                    expected_body_ret.display()
                )
            } else {
                format!(
                    "function `{}` expects return type `{}`, found `{}`",
                    func.name,
                    expected_body_ret.display(),
                    body_ty.display()
                )
            };
            self.emit("E2003", Severity::Error, err_span, msg, None, None);
        }

        for (eff_name, eff_span) in &fn_info.effects {
            if !ctx.used_effects.contains(eff_name) {
                self.emit(
                    "W3001",
                    Severity::Warning,
                    *eff_span,
                    format!(
                        "declared effect `{eff_name}` is never used in function `{}`",
                        func.name
                    ),
                    Some(format!("Remove `{eff_name}` from `effects [...]` if no longer needed.")),
                    None,
                );
            }
        }

        self.fn_audits.push(RawFnAudit {
            mod_idx: self.mod_idx,
            module_name: self.module_name.clone(),
            file: self.file.to_string(),
            function: func.name.clone(),
            line: func.span.line,
            declared_effects: ctx.declared_effects.into_iter().collect(),
            direct_effects: ctx.direct_effects,
            direct_callees: ctx.direct_callees,
        });
    }

    fn check_impl(&mut self, im: &ImplDecl) {
        let target_ty = self.resolve_type_expr(&im.target_type, &[]);
        let target_key = type_key_for_ty(&target_ty).unwrap_or_else(|| target_ty.display());
        let mut self_subst = HashMap::new();
        self_subst.insert("Self".to_string(), target_ty.clone());
        for ab in &im.assoc_types {
            let assoc_ty = self.resolve_type_expr(&ab.ty, &[]);
            self_subst.insert(format!("Self::{}", ab.name), assoc_ty);
        }

        for m in &im.methods {
            let mut tp_with_self = m.type_params.clone();
            if !tp_with_self.iter().any(|t| t == "Self") {
                tp_with_self.push("Self".to_string());
            }
            let mut type_bounds: HashMap<String, Vec<String>> = HashMap::new();
            for bound in &m.type_bounds {
                let mut resolved = Vec::new();
                for trait_segs in &bound.traits {
                    if let Some((canon_name, _)) = self.resolve_trait_ref(trait_segs, bound.span)
                        && !resolved.contains(&canon_name)
                    {
                        resolved.push(canon_name);
                    }
                }
                type_bounds
                    .entry(bound.param.clone())
                    .or_default()
                    .extend(resolved);
            }
            let params: Vec<(String, Ty)> = m
                .params
                .iter()
                .map(|p| {
                    let raw = self.resolve_type_expr(&p.ty, &tp_with_self);
                    (p.name.clone(), substitute_ty(&raw, &self_subst))
                })
                .collect();
            let inner_ret = m
                .return_type
                .as_ref()
                .map(|t| {
                    let raw = self.resolve_type_expr(t, &tp_with_self);
                    substitute_ty(&raw, &self_subst)
                })
                .unwrap_or(Ty::Unit);
            let declared_effects: HashSet<String> =
                m.effects.iter().map(EffectRef::as_dotted).collect();
            let method_label = format!("{target_key}.{}", m.name);

            let mut ctx = FnCtx {
                fn_name: method_label.clone(),
                ret_ty: inner_ret.clone(),
                type_params: m.type_params.clone(),
                type_bounds,
                is_async: m.is_async,
                allow_await: m.is_async,
                declared_effects,
                used_effects: HashSet::new(),
                direct_effects: BTreeSet::new(),
                direct_callees: BTreeSet::new(),
                allow_all_effects: false,
                loop_depth: 0,
                scopes: vec![HashMap::new()],
            };

            if m.has_self {
                ctx.insert_binding("self", target_ty.clone(), false);
            }
            for (p_name, p_ty) in &params {
                ctx.insert_binding(p_name, p_ty.clone(), false);
            }

            self.check_contracts(&m.requires, &m.ensures, &inner_ret, &mut ctx);
            let body_ty = self.check_block_expected(&m.body, Some(&inner_ret), &mut ctx);
            if !block_diverges(&m.body) && !self.ty_is_compatible(&body_ty, &inner_ret) {
                let err_span = m.body.tail.as_ref().map(|e| e.span).unwrap_or(m.body.span);
                self.emit(
                    "E2003",
                    Severity::Error,
                    err_span,
                    format!(
                        "method `{method_label}` expects return type `{}`, found `{}`",
                        inner_ret.display(),
                        body_ty.display()
                    ),
                    None,
                    None,
                );
            }

            for eff in &m.effects {
                let eff_name = eff.as_dotted();
                if !ctx.used_effects.contains(&eff_name) {
                    self.emit(
                        "W3001",
                        Severity::Warning,
                        eff.span,
                        format!(
                            "declared effect `{eff_name}` is never used in method `{method_label}`"
                        ),
                        Some(format!(
                            "Remove `{eff_name}` from `effects [...]` if no longer needed."
                        )),
                        None,
                    );
                }
            }

            self.fn_audits.push(RawFnAudit {
                mod_idx: self.mod_idx,
                module_name: self.module_name.clone(),
                file: self.file.to_string(),
                function: method_label,
                line: m.span.line,
                declared_effects: ctx.declared_effects.into_iter().collect(),
                direct_effects: ctx.direct_effects,
                direct_callees: ctx.direct_callees,
            });
        }
    }

    fn check_test(&mut self, test: &TestDecl) {
        let mut ctx = FnCtx {
            fn_name: format!("test \"{}\"", test.name),
            ret_ty: Ty::Unit,
            type_params: Vec::new(),
            type_bounds: HashMap::new(),
            is_async: false,
            allow_await: true,
            declared_effects: HashSet::new(),
            used_effects: HashSet::new(),
            direct_effects: BTreeSet::new(),
            direct_callees: BTreeSet::new(),
            allow_all_effects: true,
            loop_depth: 0,
            scopes: vec![HashMap::new()],
        };
        self.check_block_expected(&test.body, None, &mut ctx);
    }

    fn check_mock(&mut self, mock: &MockDecl) {
        let cap_opt = self.capabilities.get(&mock.capability).cloned();
        if cap_opt.is_none() {
            self.emit(
                "E1001",
                Severity::Error,
                mock.span,
                format!("undefined capability `{}` in `mock`", mock.capability),
                None,
                None,
            );
        }

        let mut seen_methods = HashSet::new();
        for method in &mock.methods {
            if !seen_methods.insert(method.name.clone()) {
                self.emit(
                    "E1002",
                    Severity::Error,
                    method.span,
                    format!(
                        "duplicate mock for method `{}` on capability `{}`",
                        method.name, mock.capability
                    ),
                    None,
                    None,
                );
            }

            let mut seen_params = HashSet::new();
            let mut params = Vec::new();
            for p in &method.params {
                if !seen_params.insert(p.name.clone()) {
                    self.emit(
                        "E1002",
                        Severity::Error,
                        p.span,
                        format!(
                            "duplicate parameter `{}` in mock method `{}.{}`",
                            p.name, mock.capability, method.name
                        ),
                        None,
                        None,
                    );
                }
                params.push((p.name.clone(), self.resolve_type_expr(&p.ty, &[])));
            }
            let inner_ret_ty = method
                .return_type
                .as_ref()
                .map(|t| self.resolve_type_expr(t, &[]))
                .unwrap_or(Ty::Unit);
            let ret_ty = if method.is_async {
                Ty::Future(Box::new(inner_ret_ty.clone()))
            } else {
                inner_ret_ty.clone()
            };

            if let Some(cap) = &cap_opt {
                if let Some(cap_method) = cap.methods.get(&method.name) {
                    if params.len() != cap_method.params.len() {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            method.span,
                            format!(
                                "mock method `{}.{}` expects {} parameter(s), found {}",
                                mock.capability,
                                method.name,
                                cap_method.params.len(),
                                params.len()
                            ),
                            None,
                            None,
                        );
                    }
                    for ((p_name, p_ty), (_, expected_ty)) in
                        params.iter().zip(cap_method.params.iter())
                    {
                        if !p_ty.is_compatible(expected_ty) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                method.span,
                                format!(
                                    "parameter `{p_name}` of mock `{}.{}` expects `{}`, found `{}`",
                                    mock.capability,
                                    method.name,
                                    expected_ty.display(),
                                    p_ty.display()
                                ),
                                None,
                                None,
                            );
                        }
                    }
                    if !ret_ty.is_compatible(&cap_method.return_type) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            method.span,
                            format!(
                                "mock `{}.{}` expects return type `{}`, found `{}`",
                                mock.capability,
                                method.name,
                                cap_method.return_type.display(),
                                ret_ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                } else {
                    self.emit(
                        "E1001",
                        Severity::Error,
                        method.span,
                        format!(
                            "capability `{}` has no method `{}`",
                            mock.capability, method.name
                        ),
                        None,
                        None,
                    );
                }
            }

            let mut ctx = FnCtx {
                fn_name: format!("{}.{} (mock)", mock.capability, method.name),
                ret_ty: inner_ret_ty.clone(),
                type_params: Vec::new(),
                type_bounds: HashMap::new(),
                is_async: method.is_async,
                allow_await: method.is_async,
                declared_effects: method.effects.iter().map(EffectRef::as_dotted).collect(),
                used_effects: HashSet::new(),
                direct_effects: BTreeSet::new(),
                direct_callees: BTreeSet::new(),
                allow_all_effects: false,
                loop_depth: 0,
                scopes: vec![HashMap::new()],
            };
            for (p_name, p_ty) in &params {
                ctx.insert_binding(p_name, p_ty.clone(), false);
            }
            self.check_contracts(&method.requires, &method.ensures, &inner_ret_ty, &mut ctx);
            let body_ty = self.check_block_expected(&method.body, Some(&inner_ret_ty), &mut ctx);
            if !block_diverges(&method.body) && !body_ty.is_compatible(&inner_ret_ty) {
                let err_span = method
                    .body
                    .tail
                    .as_ref()
                    .map(|e| e.span)
                    .unwrap_or(method.body.span);
                self.emit(
                    "E2003",
                    Severity::Error,
                    err_span,
                    format!(
                        "mock `{}.{}` expects return type `{}`, found `{}`",
                        mock.capability,
                        method.name,
                        inner_ret_ty.display(),
                        body_ty.display()
                    ),
                    None,
                    None,
                );
            }
        }
    }

    fn check_contracts(
        &mut self,
        requires: &[Expr],
        ensures: &[Expr],
        return_type: &Ty,
        ctx: &mut FnCtx,
    ) {
        for req in requires {
            let ty = self.check_expr(req, ctx, true, Some(&Ty::Bool));
            if !ty.is_compatible(&Ty::Bool) {
                self.emit(
                    "E2003",
                    Severity::Error,
                    req.span,
                    format!(
                        "`requires` contract must evaluate to `Bool`, found `{}`",
                        ty.display()
                    ),
                    None,
                    None,
                );
            }
        }

        for ens in ensures {
            match &ens.kind {
                ExprKind::Closure { params, body } => {
                    ctx.push_scope();
                    if params.len() == 1 {
                        if let Some(ann) = &params[0].ty {
                            let ann_ty = self.resolve_type_expr(ann, &ctx.type_params);
                            if !ann_ty.is_compatible(return_type) {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    params[0].span,
                                    format!(
                                        "`ensures` parameter `{}` expects `{}`, found `{}`",
                                        params[0].name,
                                        return_type.display(),
                                        ann_ty.display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                        }
                        ctx.insert_binding(&params[0].name, return_type.clone(), false);
                    } else {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            ens.span,
                            format!(
                                "`ensures` closure expects 1 parameter (the return value), found {}",
                                params.len()
                            ),
                            None,
                            None,
                        );
                    }
                    let body_ty = self.check_expr(body, ctx, true, Some(&Ty::Bool));
                    ctx.pop_scope();
                    if !body_ty.is_compatible(&Ty::Bool) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            body.span,
                            format!(
                                "`ensures` contract must evaluate to `Bool`, found `{}`",
                                body_ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                }
                _ => {
                    let ty = self.check_expr(ens, ctx, true, Some(&Ty::Bool));
                    if !ty.is_compatible(&Ty::Bool) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            ens.span,
                            format!(
                                "`ensures` contract must evaluate to `Bool`, found `{}`",
                                ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                }
            }
        }
    }

    fn check_block(&mut self, block: &Block, ctx: &mut FnCtx) -> Ty {
        self.check_block_expected(block, None, ctx)
    }

    fn check_block_expected(
        &mut self,
        block: &Block,
        expected: Option<&Ty>,
        ctx: &mut FnCtx,
    ) -> Ty {
        ctx.push_scope();
        let mut terminated = false;
        let mut warned_unreachable = false;

        for stmt in &block.stmts {
            if terminated && !warned_unreachable {
                self.emit(
                    "W3002",
                    Severity::Warning,
                    stmt.span(),
                    "unreachable statement",
                    Some("Remove unreachable code after `return`, `break`, or `continue`.".into()),
                    None,
                );
                warned_unreachable = true;
            }

            match stmt {
                Stmt::Let {
                    mutable,
                    name,
                    ty,
                    value,
                    span,
                } => {
                    let ann_ty_opt = ty
                        .as_ref()
                        .map(|ann| self.resolve_type_expr(ann, &ctx.type_params));
                    let val_ty = self.check_expr(value, ctx, false, ann_ty_opt.as_ref());
                    let final_ty = if let Some(ann_ty) = ann_ty_opt {
                        if !self.ty_is_compatible(&val_ty, &ann_ty) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!(
                                    "type mismatch in `let {name}`: expected `{}`, found `{}`",
                                    ann_ty.display(),
                                    val_ty.display()
                                ),
                                None,
                                None,
                            );
                        }
                        ann_ty
                    } else {
                        val_ty
                    };
                    ctx.insert_binding(name, final_ty, *mutable);
                }
                Stmt::Assign {
                    target,
                    value,
                    span,
                } => {
                    let binding_opt = ctx.lookup_binding(target).cloned();
                    let expected_val = binding_opt.as_ref().map(|b| &b.ty);
                    let val_ty = self.check_expr(value, ctx, false, expected_val);
                    if let Some(binding) = binding_opt {
                        if !binding.mutable {
                            self.emit(
                                "E2004",
                                Severity::Error,
                                *span,
                                format!("cannot assign to immutable variable `{target}`"),
                                Some(format!("Declare `{target}` with `let mut {target} = ...`.")),
                                None,
                            );
                        }
                        if !self.ty_is_compatible(&val_ty, &binding.ty) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *span,
                                format!(
                                    "cannot assign `{}` to `{target}` of type `{}`",
                                    val_ty.display(),
                                    binding.ty.display()
                                ),
                                None,
                                None,
                            );
                        }
                    } else {
                        self.emit(
                            "E1001",
                            Severity::Error,
                            *span,
                            format!("undefined variable `{target}`"),
                            None,
                            None,
                        );
                    }
                }
                Stmt::Return { value, span } => {
                    let expected_ret = ctx.ret_ty.clone();
                    let ret_val_ty = if let Some(expr) = value {
                        self.check_expr(expr, ctx, false, Some(&expected_ret))
                    } else {
                        Ty::Unit
                    };
                    if !self.ty_is_compatible(&ret_val_ty, &ctx.ret_ty) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            *span,
                            format!(
                                "return type mismatch: expected `{}`, found `{}`",
                                ctx.ret_ty.display(),
                                ret_val_ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                    terminated = true;
                }
                Stmt::Mock(mock) => {
                    self.check_mock(mock);
                }
                Stmt::Expr { expr, .. } => {
                    self.check_expr(expr, ctx, false, None);
                    if expr_diverges(expr) {
                        terminated = true;
                    }
                }
            }
        }

        let tail_ty = if let Some(tail) = &block.tail {
            if terminated && !warned_unreachable {
                self.emit(
                    "W3002",
                    Severity::Warning,
                    tail.span,
                    "unreachable expression",
                    Some("Remove unreachable code after `return`, `break`, or `continue`.".into()),
                    None,
                );
            }
            self.check_expr(tail, ctx, false, expected)
        } else {
            Ty::Unit
        };
        ctx.pop_scope();
        tail_ty
    }

    fn check_expr(
        &mut self,
        expr: &Expr,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        match &expr.kind {
            ExprKind::Int(_) => Ty::Int,
            ExprKind::Float(_) => Ty::Float,
            ExprKind::String(_) => Ty::String,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Unit => Ty::Unit,
            ExprKind::Ident(name) => {
                if name == "None" {
                    return if let Some(Ty::Option(inner)) = expected {
                        Ty::Option(inner.clone())
                    } else {
                        Ty::Option(Box::new(Ty::Unknown))
                    };
                }
                if let Some(binding) = ctx.lookup_binding(name) {
                    return binding.ty.clone();
                }
                if let Some(fn_info) = self.functions.get(name) {
                    let params = fn_info
                        .params
                        .iter()
                        .map(|(_, t)| replace_type_vars_with_unknown(t, &fn_info.type_params))
                        .collect();
                    let ret = replace_type_vars_with_unknown(
                        &fn_info.return_type,
                        &fn_info.type_params,
                    );
                    return Ty::Fn(params, Box::new(ret));
                }
                if self.capabilities.contains_key(name)
                    || matches!(
                        name.as_str(),
                        "assert"
                            | "to_string"
                            | "min"
                            | "max"
                            | "parse_int"
                            | "Ok"
                            | "Err"
                            | "Some"
                    )
                {
                    return Ty::Unknown;
                }
                self.emit(
                    "E1001",
                    Severity::Error,
                    expr.span,
                    format!("undefined identifier `{name}`"),
                    None,
                    None,
                );
                Ty::Unknown
            }
            ExprKind::Path(segments) => self.check_unit_path_expr(segments, expr.span, expected),
            ExprKind::Binary { op, left, right } => {
                let lhs = self.check_expr(left, ctx, in_contract, None);
                let rhs = self.check_expr(right, ctx, in_contract, None);
                match op {
                    BinOp::Add => {
                        let is_string_add = (lhs == Ty::String && rhs.is_compatible(&Ty::String))
                            || (rhs == Ty::String && lhs.is_compatible(&Ty::String));
                        if is_string_add {
                            return Ty::String;
                        }
                        if !lhs.is_numeric() || !rhs.is_numeric() || !lhs.is_compatible(&rhs) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!(
                                    "arithmetic operator `+` requires compatible numeric or `String` operands, found `{}` and `{}`",
                                    lhs.display(),
                                    rhs.display()
                                ),
                                None,
                                None,
                            );
                            return Ty::Unknown;
                        }
                        if lhs == Ty::Unknown { rhs } else { lhs }
                    }
                    BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                        if !lhs.is_numeric() || !rhs.is_numeric() || !lhs.is_compatible(&rhs) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!(
                                    "arithmetic operator requires compatible numeric operands, found `{}` and `{}`",
                                    lhs.display(),
                                    rhs.display()
                                ),
                                None,
                                None,
                            );
                            return Ty::Unknown;
                        }
                        if lhs == Ty::Unknown { rhs } else { lhs }
                    }
                    BinOp::Eq | BinOp::NotEq => {
                        if !lhs.is_compatible(&rhs) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!(
                                    "cannot compare `{}` and `{}`",
                                    lhs.display(),
                                    rhs.display()
                                ),
                                None,
                                None,
                            );
                        }
                        Ty::Bool
                    }
                    BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                        if !lhs.is_numeric() || !rhs.is_numeric() || !lhs.is_compatible(&rhs) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!(
                                    "ordering comparison requires compatible numeric operands, found `{}` and `{}`",
                                    lhs.display(),
                                    rhs.display()
                                ),
                                None,
                                None,
                            );
                        }
                        Ty::Bool
                    }
                    BinOp::And | BinOp::Or => {
                        if !lhs.is_compatible(&Ty::Bool) || !rhs.is_compatible(&Ty::Bool) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!(
                                    "logical operator requires `Bool` operands, found `{}` and `{}`",
                                    lhs.display(),
                                    rhs.display()
                                ),
                                None,
                                None,
                            );
                        }
                        Ty::Bool
                    }
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                let inner_ty = self.check_expr(inner, ctx, in_contract, None);
                match op {
                    UnaryOp::Neg => {
                        if !inner_ty.is_numeric() {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!(
                                    "unary `-` requires numeric operand, found `{}`",
                                    inner_ty.display()
                                ),
                                None,
                                None,
                            );
                        }
                        inner_ty
                    }
                    UnaryOp::Not => {
                        if !inner_ty.is_compatible(&Ty::Bool) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!("unary `!` requires `Bool`, found `{}`", inner_ty.display()),
                                None,
                                None,
                            );
                        }
                        Ty::Bool
                    }
                }
            }
            ExprKind::Call { callee, args } => {
                self.check_call_expr(callee, args, expr.span, ctx, in_contract, expected)
            }
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
                args,
            } => self.check_method_call_expr(
                receiver,
                method,
                type_args,
                args,
                expr.span,
                ctx,
                in_contract,
                expected,
            ),
            ExprKind::Field { object, field } => {
                let obj_ty = self.check_expr(object, ctx, in_contract, None);
                match &obj_ty {
                    Ty::Named(struct_name) | Ty::Applied(struct_name, _) => {
                        let type_args = match &obj_ty {
                            Ty::Applied(_, args) => args.as_slice(),
                            _ => &[],
                        };
                        if let Some(st) = self
                            .structs
                            .get(struct_name)
                            .or_else(|| self.known_structs.get(struct_name))
                            .cloned()
                        {
                            if let Some(raw_f_ty) = st.fields.get(field) {
                                let subst = build_subst(&st.type_params, type_args);
                                return substitute_ty(raw_f_ty, &subst);
                            }
                            self.emit(
                                "E1001",
                                Severity::Error,
                                expr.span,
                                format!("struct `{struct_name}` has no field `{field}`"),
                                None,
                                None,
                            );
                            return Ty::Unknown;
                        }
                        self.emit(
                            "E2003",
                            Severity::Error,
                            expr.span,
                            format!("cannot access field `{field}` on non-struct `{struct_name}`"),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                    Ty::Unknown => Ty::Unknown,
                    other => {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            expr.span,
                            format!("cannot access field `{field}` on type `{}`", other.display()),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                }
            }
            ExprKind::StructLit { path, fields } => {
                self.check_struct_lit(path, fields, expr.span, ctx, in_contract, expected)
            }
            ExprKind::Index { target, index } => {
                let target_ty = self.check_expr(target, ctx, in_contract, None);
                let exp_idx = match &target_ty {
                    Ty::List(_) => Some(&Ty::Int),
                    Ty::Map(k, _) => Some(k.as_ref()),
                    _ => None,
                };
                let index_ty = self.check_expr(index, ctx, in_contract, exp_idx);
                match target_ty {
                    Ty::List(elem_ty) => {
                        if !index_ty.is_compatible(&Ty::Int) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                index.span,
                                format!("list index must be `Int`, found `{}`", index_ty.display()),
                                None,
                                None,
                            );
                        }
                        *elem_ty
                    }
                    Ty::Map(k_ty, v_ty) => {
                        if !index_ty.is_compatible(&k_ty) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                index.span,
                                format!(
                                    "map index expects key type `{}`, found `{}`",
                                    k_ty.display(),
                                    index_ty.display()
                                ),
                                None,
                                None,
                            );
                        }
                        Ty::Option(v_ty)
                    }
                    Ty::Unknown => Ty::Unknown,
                    other => {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            expr.span,
                            format!("cannot index into type `{}`", other.display()),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                }
            }
            ExprKind::ListLit(items) => {
                let mut elem_ty = match expected {
                    Some(Ty::List(inner)) => (**inner).clone(),
                    _ => Ty::Unknown,
                };
                for item in items {
                    let t = self.check_expr(
                        item,
                        ctx,
                        in_contract,
                        if elem_ty == Ty::Unknown {
                            None
                        } else {
                            Some(&elem_ty)
                        },
                    );
                    if elem_ty == Ty::Unknown {
                        elem_ty = t;
                    } else if !self.ty_is_compatible(&t, &elem_ty) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            item.span,
                            format!(
                                "list element type mismatch: expected `{}`, found `{}`",
                                elem_ty.display(),
                                t.display()
                            ),
                            None,
                            None,
                        );
                    }
                }
                Ty::List(Box::new(elem_ty))
            }
            ExprKind::Try(inner) => {
                let inner_ty = self.check_expr(inner, ctx, in_contract, None);
                match inner_ty {
                    Ty::Result(ok_ty, err_ty) => {
                        match &ctx.ret_ty {
                            Ty::Result(_, ret_err) => {
                                if !err_ty.is_compatible(ret_err) {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        expr.span,
                                        format!(
                                            "`?` error type `{}` is not compatible with function error type `{}`",
                                            err_ty.display(),
                                            ret_err.display()
                                        ),
                                        None,
                                        None,
                                    );
                                }
                            }
                            Ty::Unknown => {}
                            other => {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    expr.span,
                                    format!(
                                        "`?` on `Result` requires enclosing function to return `Result`, found `{}`",
                                        other.display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                        }
                        *ok_ty
                    }
                    Ty::Option(inner_opt) => {
                        if !matches!(ctx.ret_ty, Ty::Option(_) | Ty::Unknown) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!(
                                    "`?` on `Option` requires enclosing function to return `Option`, found `{}`",
                                    ctx.ret_ty.display()
                                ),
                                None,
                                None,
                            );
                        }
                        *inner_opt
                    }
                    Ty::Unknown => Ty::Unknown,
                    other => {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            expr.span,
                            format!(
                                "`?` operator can only be applied to `Result` or `Option`, found `{}`",
                                other.display()
                            ),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                }
            }
            ExprKind::Await(inner) => {
                if !ctx.is_async && !ctx.allow_await {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        expr.span,
                        format!(
                            "`.await` is only allowed inside `async fn` or `test` blocks (found in `{}`)",
                            ctx.fn_name
                        ),
                        Some("Mark this function `async fn`, or call `async_io.block_on(fut)`.".into()),
                        None,
                    );
                }
                let exp_fut = expected.map(|e| Ty::Future(Box::new(e.clone())));
                let inner_ty = self.check_expr(inner, ctx, in_contract, exp_fut.as_ref());
                match inner_ty {
                    Ty::Future(t) => *t,
                    Ty::Unknown => Ty::Unknown,
                    other => {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            expr.span,
                            format!(
                                "`.await` requires `Future<_>`, found `{}`",
                                other.display()
                            ),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                }
            }
            ExprKind::Closure { params, body } => {
                self.check_closure_expr(params, body, expr.span, ctx, in_contract, expected)
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond_ty = self.check_expr(cond, ctx, in_contract, Some(&Ty::Bool));
                if !cond_ty.is_compatible(&Ty::Bool) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        cond.span,
                        format!("`if` condition must be `Bool`, found `{}`", cond_ty.display()),
                        None,
                        None,
                    );
                }
                let then_ty = self.check_block_expected(then_branch, expected, ctx);
                if let Some(eb) = else_branch {
                    let else_ty = match eb {
                        ElseBranch::Block(blk) => self.check_block_expected(blk, expected, ctx),
                        ElseBranch::If(elif) => self.check_expr(elif, ctx, in_contract, expected),
                    };
                    let then_div = block_diverges(then_branch);
                    let else_div = else_diverges(eb);
                    if then_div && else_div {
                        return Ty::Unit;
                    }
                    if then_div {
                        return else_ty;
                    }
                    if else_div {
                        return then_ty;
                    }
                    if !then_ty.is_compatible(&else_ty) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            expr.span,
                            format!(
                                "`if` and `else` branches have incompatible types: `{}` vs `{}`",
                                then_ty.display(),
                                else_ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                    if then_ty == Ty::Unknown { else_ty } else { then_ty }
                } else {
                    Ty::Unit
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.check_match(scrutinee, arms, expr.span, ctx, in_contract, expected)
            }
            ExprKind::While { cond, body } => {
                let cond_ty = self.check_expr(cond, ctx, in_contract, Some(&Ty::Bool));
                if !cond_ty.is_compatible(&Ty::Bool) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        cond.span,
                        format!(
                            "`while` condition must be `Bool`, found `{}`",
                            cond_ty.display()
                        ),
                        None,
                        None,
                    );
                }
                ctx.loop_depth += 1;
                self.check_block(body, ctx);
                ctx.loop_depth -= 1;
                Ty::Unit
            }
            ExprKind::For { var, iter, body } => {
                let iter_ty = self.check_expr(iter, ctx, in_contract, None);
                let elem_ty = match iter_ty {
                    Ty::List(elem) => *elem,
                    Ty::Range => Ty::Int,
                    Ty::Unknown => Ty::Unknown,
                    other => {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            iter.span,
                            format!(
                                "`for` iterable must be `List<T>` or `Range`, found `{}`",
                                other.display()
                            ),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                };
                ctx.push_scope();
                ctx.insert_binding(var, elem_ty, false);
                ctx.loop_depth += 1;
                self.check_block(body, ctx);
                ctx.loop_depth -= 1;
                ctx.pop_scope();
                Ty::Unit
            }
            ExprKind::Break => {
                if ctx.loop_depth == 0 {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        expr.span,
                        "`break` cannot be used outside of a loop",
                        None,
                        None,
                    );
                }
                Ty::Unknown
            }
            ExprKind::Continue => {
                if ctx.loop_depth == 0 {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        expr.span,
                        "`continue` cannot be used outside of a loop",
                        None,
                        None,
                    );
                }
                Ty::Unknown
            }
            ExprKind::Block(blk) => self.check_block_expected(blk, expected, ctx),
            ExprKind::Range { start, end, .. } => {
                if let Some(s) = start {
                    let s_ty = self.check_expr(s, ctx, in_contract, Some(&Ty::Int));
                    if !s_ty.is_compatible(&Ty::Int) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            s.span,
                            format!("range bound must be `Int`, found `{}`", s_ty.display()),
                            None,
                            None,
                        );
                    }
                }
                if let Some(e) = end {
                    let e_ty = self.check_expr(e, ctx, in_contract, Some(&Ty::Int));
                    if !e_ty.is_compatible(&Ty::Int) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            e.span,
                            format!("range bound must be `Int`, found `{}`", e_ty.display()),
                            None,
                            None,
                        );
                    }
                }
                Ty::Range
            }
        }
    }

    fn check_closure_expr(
        &mut self,
        params: &[ClosureParam],
        body: &Expr,
        span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        let (exp_params, exp_ret) = match expected {
            Some(Ty::Fn(ps, r)) => (Some(ps.as_slice()), Some((**r).clone())),
            _ => (None, None),
        };

        if let Some(eps) = exp_params
            && eps.len() != params.len()
        {
            self.emit(
                "E2003",
                Severity::Error,
                span,
                format!(
                    "closure expects {} parameter(s), found {}",
                    eps.len(),
                    params.len()
                ),
                None,
                None,
            );
        }

        let mut seen = HashSet::new();
        let mut param_tys = Vec::with_capacity(params.len());
        for (idx, p) in params.iter().enumerate() {
            if !seen.insert(p.name.clone()) {
                self.emit(
                    "E1002",
                    Severity::Error,
                    p.span,
                    format!("duplicate parameter `{}` in closure", p.name),
                    None,
                    None,
                );
            }
            let exp_p = exp_params.and_then(|eps| eps.get(idx));
            let resolved = match &p.ty {
                Some(ty_expr) => {
                    let ann = self.resolve_type_expr(ty_expr, &ctx.type_params);
                    if let Some(et) = exp_p
                        && !ann.is_compatible(et)
                    {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            p.span,
                            format!(
                                "closure parameter `{}` expects `{}`, found `{}`",
                                p.name,
                                et.display(),
                                ann.display()
                            ),
                            None,
                            None,
                        );
                    }
                    ann
                }
                None => exp_p.cloned().unwrap_or(Ty::Unknown),
            };
            param_tys.push(resolved);
        }

        let saved_ret = std::mem::replace(&mut ctx.ret_ty, exp_ret.clone().unwrap_or(Ty::Unknown));
        let saved_loop = std::mem::replace(&mut ctx.loop_depth, 0);
        ctx.push_scope();
        for (p, p_ty) in params.iter().zip(param_tys.iter()) {
            ctx.insert_binding(&p.name, p_ty.clone(), false);
        }

        let body_ty = self.check_expr(body, ctx, in_contract, exp_ret.as_ref());

        ctx.pop_scope();
        ctx.loop_depth = saved_loop;
        ctx.ret_ty = saved_ret;

        if let Some(er) = &exp_ret
            && !expr_diverges(body)
            && !body_ty.is_compatible(er)
        {
            self.emit(
                "E2003",
                Severity::Error,
                body.span,
                format!(
                    "closure body expects `{}`, found `{}`",
                    er.display(),
                    body_ty.display()
                ),
                None,
                None,
            );
        }

        let ret_ty = if body_ty == Ty::Unknown {
            exp_ret.unwrap_or(Ty::Unknown)
        } else {
            body_ty
        };
        Ty::Fn(param_tys, Box::new(ret_ty))
    }

    fn check_call_expr(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        match &callee.kind {
            ExprKind::Ident(name) => {
                if let Some(binding) = ctx.lookup_binding(name).cloned() {
                    return self.check_fn_value_call(&binding.ty, args, call_span, ctx, in_contract);
                }

                match name.as_str() {
                    "Ok" => {
                        let exp_ok = match expected {
                            Some(Ty::Result(ok, _)) => Some(ok.as_ref()),
                            _ => None,
                        };
                        let arg_tys = self.check_args_with_expected(args, &[exp_ok], ctx, in_contract);
                        self.check_arity(name, 1, args.len(), call_span);
                        let ok_ty = arg_tys.into_iter().next().unwrap_or(Ty::Unknown);
                        let err_ty = match expected {
                            Some(Ty::Result(_, err)) => (**err).clone(),
                            _ => Ty::Unknown,
                        };
                        return Ty::Result(Box::new(ok_ty), Box::new(err_ty));
                    }
                    "Err" => {
                        let exp_err = match expected {
                            Some(Ty::Result(_, err)) => Some(err.as_ref()),
                            _ => None,
                        };
                        let arg_tys = self.check_args_with_expected(args, &[exp_err], ctx, in_contract);
                        self.check_arity(name, 1, args.len(), call_span);
                        let err_ty = arg_tys.into_iter().next().unwrap_or(Ty::Unknown);
                        let ok_ty = match expected {
                            Some(Ty::Result(ok, _)) => (**ok).clone(),
                            _ => Ty::Unknown,
                        };
                        return Ty::Result(Box::new(ok_ty), Box::new(err_ty));
                    }
                    "Some" => {
                        let exp_inner = match expected {
                            Some(Ty::Option(inner)) => Some(inner.as_ref()),
                            _ => None,
                        };
                        let arg_tys = self.check_args_with_expected(args, &[exp_inner], ctx, in_contract);
                        self.check_arity(name, 1, args.len(), call_span);
                        let some_ty = arg_tys.into_iter().next().unwrap_or(Ty::Unknown);
                        return Ty::Option(Box::new(some_ty));
                    }
                    _ => {}
                }

                if let Some(fn_info) = self.functions.get(name).cloned() {
                    return self.check_fn_info_call(
                        name,
                        &fn_info,
                        args,
                        call_span,
                        ctx,
                        in_contract,
                        expected,
                    );
                }

                if let Some(ret_ty) = self.check_builtin_call(name, args, call_span, ctx, in_contract)
                {
                    return ret_ty;
                }

                for a in args {
                    self.check_expr(a, ctx, in_contract, None);
                }
                self.emit(
                    "E1001",
                    Severity::Error,
                    callee.span,
                    format!("undefined function `{name}`"),
                    None,
                    None,
                );
                Ty::Unknown
            }
            ExprKind::Path(segments) => {
                if segments.len() == 2 && segments[0] == "Map" && segments[1] == "new" {
                    for a in args {
                        self.check_expr(a, ctx, in_contract, None);
                    }
                    self.check_arity("Map::new", 0, args.len(), call_span);
                    return match expected {
                        Some(Ty::Map(k, v)) => Ty::Map(k.clone(), v.clone()),
                        _ => Ty::Map(Box::new(Ty::Unknown), Box::new(Ty::Unknown)),
                    };
                }
                if segments.len() == 2
                    && segments[0] == "Channel"
                    && segments[1] == "new"
                    && !self.top_symbols.contains_key("Channel")
                {
                    for a in args {
                        self.check_expr(a, ctx, in_contract, None);
                    }
                    self.check_arity("Channel::new", 0, args.len(), call_span);
                    return match expected {
                        Some(Ty::Channel(inner)) => Ty::Channel(inner.clone()),
                        _ => Ty::Channel(Box::new(Ty::Unknown)),
                    };
                }
                if segments.len() == 2
                    && segments[0] == "Bytes"
                    && !self.top_symbols.contains_key("Bytes")
                {
                    match segments[1].as_str() {
                        "new" => {
                            for a in args {
                                self.check_expr(a, ctx, in_contract, None);
                            }
                            self.check_arity("Bytes::new", 0, args.len(), call_span);
                            return Ty::Bytes;
                        }
                        "from_string" => {
                            let params = [("s".to_string(), Ty::String)];
                            let arg_tys = self.check_args_with_expected(
                                args,
                                &[Some(&Ty::String)],
                                ctx,
                                in_contract,
                            );
                            self.check_call_args(
                                "Bytes::from_string",
                                &params,
                                &arg_tys,
                                args,
                                call_span,
                            );
                            return Ty::Bytes;
                        }
                        "from_list" => {
                            let list_int = Ty::List(Box::new(Ty::Int));
                            let params = [("xs".to_string(), list_int.clone())];
                            let arg_tys = self.check_args_with_expected(
                                args,
                                &[Some(&list_int)],
                                ctx,
                                in_contract,
                            );
                            self.check_call_args(
                                "Bytes::from_list",
                                &params,
                                &arg_tys,
                                args,
                                call_span,
                            );
                            return Ty::Bytes;
                        }
                        "from_hex" => {
                            let params = [("hex".to_string(), Ty::String)];
                            let arg_tys = self.check_args_with_expected(
                                args,
                                &[Some(&Ty::String)],
                                ctx,
                                in_contract,
                            );
                            self.check_call_args(
                                "Bytes::from_hex",
                                &params,
                                &arg_tys,
                                args,
                                call_span,
                            );
                            return Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String));
                        }
                        _ => {}
                    }
                }
                if segments.len() == 2
                    && segments[0] == "ByteBuf"
                    && !self.top_symbols.contains_key("ByteBuf")
                {
                    match segments[1].as_str() {
                        "new" => {
                            for a in args {
                                self.check_expr(a, ctx, in_contract, None);
                            }
                            self.check_arity("ByteBuf::new", 0, args.len(), call_span);
                            return Ty::ByteBuf;
                        }
                        "with_capacity" => {
                            let params = [("cap".to_string(), Ty::Int)];
                            let arg_tys = self.check_args_with_expected(
                                args,
                                &[Some(&Ty::Int)],
                                ctx,
                                in_contract,
                            );
                            self.check_call_args(
                                "ByteBuf::with_capacity",
                                &params,
                                &arg_tys,
                                args,
                                call_span,
                            );
                            return Ty::ByteBuf;
                        }
                        _ => {}
                    }
                }
                if segments.len() == 2
                    && segments[0] == "CancelToken"
                    && segments[1] == "new"
                    && !self.top_symbols.contains_key("CancelToken")
                {
                    for a in args {
                        self.check_expr(a, ctx, in_contract, None);
                    }
                    self.check_arity("CancelToken::new", 0, args.len(), call_span);
                    return Ty::CancelToken;
                }
                if segments.len() == 2
                    && segments[0] == "AtomicInt"
                    && segments[1] == "new"
                    && !self.top_symbols.contains_key("AtomicInt")
                {
                    let params = [("val".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("AtomicInt::new", &params, &arg_tys, args, call_span);
                    return Ty::AtomicInt;
                }
                if segments.len() == 2
                    && segments[0] == "RwCell"
                    && segments[1] == "new"
                    && !self.top_symbols.contains_key("RwCell")
                {
                    let exp_inner = match expected {
                        Some(Ty::RwCell(inner)) => Some(inner.as_ref()),
                        _ => None,
                    };
                    let arg_tys =
                        self.check_args_with_expected(args, &[exp_inner], ctx, in_contract);
                    self.check_arity("RwCell::new", 1, args.len(), call_span);
                    let inner_ty = arg_tys
                        .into_iter()
                        .next()
                        .filter(|t| *t != Ty::Unknown)
                        .or_else(|| exp_inner.cloned())
                        .unwrap_or(Ty::Unknown);
                    return Ty::RwCell(Box::new(inner_ty));
                }

                // Check module-qualified function call `mod::fn(...)`
                if segments.len() >= 2 {
                    let mod_key = segments[..segments.len() - 1].join("::");
                    let item_name = segments.last().unwrap();
                    if let Some(&target_idx) = self.imported_modules.get(&mod_key)
                        && let Some(target) = self.imported_exports.get(&target_idx).cloned()
                    {
                        if let Some(entry) = target.top_symbols.get(item_name) {
                            if !entry.is_pub {
                                self.emit(
                                    "E1004",
                                    Severity::Error,
                                    callee.span,
                                    format!(
                                        "function `{item_name}` in module `{mod_key}` is private"
                                    ),
                                    Some(format!(
                                        "Mark `{item_name}` with `pub` in `{mod_key}`."
                                    )),
                                    None,
                                );
                            }
                            if entry.kind == TopSymbolKind::Function
                                && let Some(fn_info) = target.functions.get(item_name)
                            {
                                return self.check_fn_info_call(
                                    &format!("{mod_key}::{item_name}"),
                                    fn_info,
                                    args,
                                    call_span,
                                    ctx,
                                    in_contract,
                                    expected,
                                );
                            }
                        } else {
                            for a in args {
                                self.check_expr(a, ctx, in_contract, None);
                            }
                            self.emit(
                                "E1001",
                                Severity::Error,
                                callee.span,
                                format!("module `{mod_key}` has no function `{item_name}`"),
                                None,
                                None,
                            );
                            return Ty::Unknown;
                        }
                    }
                }

                // Enum tuple variant constructor: `Enum::Variant(...)` or `mod::Enum::Variant(...)`
                if let Some((enum_name, variant_name, en_opt)) =
                    self.resolve_enum_variant_target(segments, callee.span)
                {
                    if let Some(en) = en_opt {
                        return self.check_enum_tuple_constructor(
                            &enum_name,
                            &variant_name,
                            &en,
                            args,
                            callee.span,
                            call_span,
                            ctx,
                            in_contract,
                            expected,
                        );
                    }
                    for a in args {
                        self.check_expr(a, ctx, in_contract, None);
                    }
                    return Ty::Unknown;
                }

                for a in args {
                    self.check_expr(a, ctx, in_contract, None);
                }
                self.emit(
                    "E1001",
                    Severity::Error,
                    callee.span,
                    format!("undefined constructor `{}`", segments.join("::")),
                    None,
                    None,
                );
                Ty::Unknown
            }
            _ => {
                let callee_ty = self.check_expr(callee, ctx, in_contract, None);
                self.check_fn_value_call(&callee_ty, args, call_span, ctx, in_contract)
            }
        }
    }

    fn check_fn_value_call(
        &mut self,
        fn_ty: &Ty,
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
    ) -> Ty {
        match fn_ty {
            Ty::Fn(param_tys, ret_ty) => {
                let exp_opts: Vec<Option<&Ty>> = param_tys.iter().map(Some).collect();
                let arg_tys = self.check_args_with_expected(args, &exp_opts, ctx, in_contract);
                let named: Vec<(String, Ty)> = param_tys
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (format!("arg{i}"), t.clone()))
                    .collect();
                self.check_call_args("closure", &named, &arg_tys, args, call_span);
                (**ret_ty).clone()
            }
            Ty::Unknown => {
                for a in args {
                    self.check_expr(a, ctx, in_contract, None);
                }
                Ty::Unknown
            }
            other => {
                for a in args {
                    self.check_expr(a, ctx, in_contract, None);
                }
                self.emit(
                    "E2003",
                    Severity::Error,
                    call_span,
                    format!("cannot call value of non-function type `{}`", other.display()),
                    None,
                    None,
                );
                Ty::Unknown
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_fn_info_call(
        &mut self,
        callee_name: &str,
        fn_info: &FnInfo,
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        let mut subst = HashMap::new();
        let mut arg_tys = vec![Ty::Unknown; args.len()];

        // Pass 1: non-closure arguments
        for (i, arg) in args.iter().enumerate() {
            if matches!(arg.kind, ExprKind::Closure { .. }) {
                continue;
            }
            let exp_ty = fn_info.params.get(i).map(|(_, p_ty)| {
                let sub = substitute_ty(p_ty, &subst);
                replace_type_vars_with_unknown(&sub, &fn_info.type_params)
            });
            let actual = self.check_expr(arg, ctx, in_contract, exp_ty.as_ref());
            if let Some((_, formal)) = fn_info.params.get(i) {
                unify_ty(formal, &actual, &fn_info.type_params, &mut subst);
            }
            arg_tys[i] = actual;
        }

        // Pass 2: closure arguments (now informed by type params inferred in pass 1)
        for (i, arg) in args.iter().enumerate() {
            if !matches!(arg.kind, ExprKind::Closure { .. }) {
                continue;
            }
            let exp_ty = fn_info.params.get(i).map(|(_, p_ty)| {
                let sub = substitute_ty(p_ty, &subst);
                replace_type_vars_with_unknown(&sub, &fn_info.type_params)
            });
            let actual = self.check_expr(arg, ctx, in_contract, exp_ty.as_ref());
            if let Some((_, formal)) = fn_info.params.get(i) {
                unify_ty(formal, &actual, &fn_info.type_params, &mut subst);
            }
            arg_tys[i] = actual;
        }

        // Fill any remaining type params from expected return type
        if let Some(exp_ret) = expected {
            unify_ty(&fn_info.return_type, exp_ret, &fn_info.type_params, &mut subst);
        }

        let concrete_params: Vec<(String, Ty)> = fn_info
            .params
            .iter()
            .map(|(p_name, p_ty)| {
                let sub = self.substitute_ty_with_assocs(p_ty, &subst, &fn_info.type_bounds);
                (
                    p_name.clone(),
                    replace_type_vars_with_unknown(&sub, &fn_info.type_params),
                )
            })
            .collect();

        self.check_call_args(callee_name, &concrete_params, &arg_tys, args, call_span);

        for (tp, req_traits) in &fn_info.type_bounds {
            if let Some(bound_ty) = subst.get(tp)
                && *bound_ty != Ty::Unknown
            {
                for req_trait in req_traits {
                    if !self.check_type_satisfies_trait(bound_ty, req_trait, &ctx.type_bounds) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            call_span,
                            format!(
                                "type `{}` does not satisfy trait bound `{req_trait}` for `{callee_name}`",
                                bound_ty.display()
                            ),
                            Some(format!(
                                "Implement `{req_trait}` for `{}` with `impl {req_trait} for {}`.",
                                bound_ty.display(),
                                bound_ty.display()
                            )),
                            None,
                        );
                    }
                }
            }
        }

        let effects: Vec<String> = fn_info.effects.iter().map(|(e, _)| e.clone()).collect();
        self.record_and_check_effects(&effects, call_span, ctx, in_contract, false);
        ctx.direct_callees
            .insert((fn_info.origin_module, fn_info.origin_name.clone()));

        let ret_sub = self.substitute_ty_with_assocs(&fn_info.return_type, &subst, &fn_info.type_bounds);
        replace_type_vars_with_unknown(&ret_sub, &fn_info.type_params)
    }

    fn check_args_with_expected(
        &mut self,
        args: &[Expr],
        expected: &[Option<&Ty>],
        ctx: &mut FnCtx,
        in_contract: bool,
    ) -> Vec<Ty> {
        args.iter()
            .enumerate()
            .map(|(i, a)| {
                let exp = expected.get(i).copied().flatten();
                self.check_expr(a, ctx, in_contract, exp)
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn check_method_call_expr(
        &mut self,
        receiver: &Expr,
        method: &str,
        type_args: &[TypeExpr],
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        // Direct capability call: `cap.method(...)`
        if let ExprKind::Ident(cap_name) = &receiver.kind
            && ctx.lookup_binding(cap_name).is_none()
        {
            if let Some(cap) = self.capabilities.get(cap_name).cloned() {
                return self.check_capability_method_call(
                    cap_name,
                    &cap,
                    method,
                    type_args,
                    args,
                    call_span,
                    ctx,
                    in_contract,
                    expected,
                );
            }
            for a in args {
                self.check_expr(a, ctx, in_contract, None);
            }
            self.emit(
                "E1001",
                Severity::Error,
                receiver.span,
                format!("undefined capability or variable `{cap_name}`"),
                None,
                None,
            );
            return Ty::Unknown;
        }

        // Module-qualified capability call: `mod::cap.method(...)`
        if let ExprKind::Path(segments) = &receiver.kind
            && segments.len() >= 2
        {
            let mod_key = segments[..segments.len() - 1].join("::");
            let cap_name = segments.last().unwrap();
            if let Some(&target_idx) = self.imported_modules.get(&mod_key)
                && let Some(target) = self.imported_exports.get(&target_idx).cloned()
            {
                if let Some(entry) = target.top_symbols.get(cap_name) {
                    if !entry.is_pub {
                        self.emit(
                            "E1004",
                            Severity::Error,
                            receiver.span,
                            format!("capability `{cap_name}` in module `{mod_key}` is private"),
                            Some(format!("Mark `{cap_name}` with `pub` in `{mod_key}`.")),
                            None,
                        );
                    }
                    if entry.kind == TopSymbolKind::Capability
                        && let Some(cap) = target.capabilities.get(cap_name)
                    {
                        return self.check_capability_method_call(
                            &format!("{mod_key}::{cap_name}"),
                            cap,
                            method,
                            type_args,
                            args,
                            call_span,
                            ctx,
                            in_contract,
                            expected,
                        );
                    }
                } else {
                    for a in args {
                        self.check_expr(a, ctx, in_contract, None);
                    }
                    self.emit(
                        "E1001",
                        Severity::Error,
                        receiver.span,
                        format!("module `{mod_key}` has no capability `{cap_name}`"),
                        None,
                        None,
                    );
                    return Ty::Unknown;
                }
            }
        }

        if !type_args.is_empty() {
            self.emit(
                "E2003",
                Severity::Error,
                call_span,
                format!("method `{method}` does not accept type arguments"),
                None,
                None,
            );
        }

        // Value method call
        let recv_ty = self.check_expr(receiver, ctx, in_contract, None);
        if recv_ty == Ty::Unknown {
            for a in args {
                self.check_expr(a, ctx, in_contract, None);
            }
            return Ty::Unknown;
        }
        if let Some(ret_ty) = self.check_builtin_method(
            receiver,
            &recv_ty,
            method,
            args,
            call_span,
            ctx,
            in_contract,
            expected,
        ) {
            return ret_ty;
        }
        if let Some(ret_ty) = self.check_trait_or_impl_method(
            &recv_ty,
            method,
            args,
            call_span,
            ctx,
            in_contract,
        ) {
            return ret_ty;
        }
        self.emit(
            "E1001",
            Severity::Error,
            call_span,
            format!("type `{}` has no method `{method}`", recv_ty.display()),
            None,
            None,
        );
        Ty::Unknown
    }

    fn check_type_satisfies_trait(
        &self,
        ty: &Ty,
        trait_name: &str,
        outer_bounds: &HashMap<String, Vec<String>>,
    ) -> bool {
        match ty {
            Ty::Unknown => true,
            Ty::TypeVar(tp) => outer_bounds
                .get(tp)
                .is_some_and(|bounds| bounds.iter().any(|b| b == trait_name)),
            Ty::DynTrait(dt) => dt == trait_name,
            other => {
                let Some(type_key) = type_key_for_ty(other) else {
                    return false;
                };
                self.impls.iter().any(|im| {
                    im.trait_name.as_deref() == Some(trait_name) && im.target_type_key == type_key
                })
            }
        }
    }

    fn check_trait_or_impl_method(
        &mut self,
        recv_ty: &Ty,
        method: &str,
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
    ) -> Option<Ty> {
        if let Ty::TypeVar(tp) = recv_ty {
            let bound_traits = ctx.type_bounds.get(tp).cloned().unwrap_or_default();
            for tr_name in bound_traits {
                if let Some(tr) = self
                    .traits
                    .get(&tr_name)
                    .or_else(|| self.known_traits.get(&tr_name))
                    .cloned()
                    && let Some(m_info) = tr.methods.get(method)
                {
                    if !m_info.has_self {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            call_span,
                            format!(
                                "method `{tr_name}.{method}` has no `self` parameter and cannot be called on a value"
                            ),
                            None,
                            None,
                        );
                    }
                    let mut self_subst = HashMap::new();
                    self_subst.insert("Self".to_string(), recv_ty.clone());
                    for assoc in &tr.assoc_types {
                        self_subst.insert(
                            format!("Self::{assoc}"),
                            Ty::AssocProj {
                                base: tp.clone(),
                                assoc: assoc.clone(),
                            },
                        );
                    }
                    let params: Vec<(String, Ty)> = m_info
                        .params
                        .iter()
                        .map(|(n, t)| (n.clone(), substitute_ty(t, &self_subst)))
                        .collect();
                    let exp_opts: Vec<Option<&Ty>> = params.iter().map(|(_, t)| Some(t)).collect();
                    let arg_tys =
                        self.check_args_with_expected(args, &exp_opts, ctx, in_contract);
                    self.check_call_args(
                        &format!("{tr_name}.{method}"),
                        &params,
                        &arg_tys,
                        args,
                        call_span,
                    );
                    self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                    let ret = substitute_ty(&m_info.return_type, &self_subst);
                    return Some(if m_info.is_async {
                        Ty::Future(Box::new(ret))
                    } else {
                        ret
                    });
                }
            }
            for a in args {
                self.check_expr(a, ctx, in_contract, None);
            }
            return None;
        }

        if let Ty::DynTrait(tr_name) = recv_ty {
            if let Some(tr) = self
                .traits
                .get(tr_name)
                .or_else(|| self.known_traits.get(tr_name))
                .cloned()
                && let Some(m_info) = tr.methods.get(method)
            {
                if !m_info.has_self {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        call_span,
                        format!(
                            "method `{tr_name}.{method}` has no `self` parameter and cannot be called on `dyn {tr_name}`"
                        ),
                        None,
                        None,
                    );
                }
                let params: Vec<(String, Ty)> = m_info.params.clone();
                let exp_opts: Vec<Option<&Ty>> = params.iter().map(|(_, t)| Some(t)).collect();
                let arg_tys = self.check_args_with_expected(args, &exp_opts, ctx, in_contract);
                self.check_call_args(
                    &format!("{tr_name}.{method}"),
                    &params,
                    &arg_tys,
                    args,
                    call_span,
                );
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                let ret = m_info.return_type.clone();
                return Some(if m_info.is_async {
                    Ty::Future(Box::new(ret))
                } else {
                    ret
                });
            }
            for a in args {
                self.check_expr(a, ctx, in_contract, None);
            }
            return None;
        }

        let type_key = type_key_for_ty(recv_ty)?;
        let found = self
            .impls
            .iter()
            .filter(|im| im.target_type_key == type_key)
            .find_map(|im| im.methods.get(method).cloned());
        if let Some(m_info) = found {
            if !m_info.has_self {
                self.emit(
                    "E2003",
                    Severity::Error,
                    call_span,
                    format!(
                        "method `{type_key}.{method}` has no `self` parameter and cannot be called on a value"
                    ),
                    None,
                    None,
                );
            }
            let exp_opts: Vec<Option<&Ty>> = m_info.params.iter().map(|(_, t)| Some(t)).collect();
            let arg_tys = self.check_args_with_expected(args, &exp_opts, ctx, in_contract);
            self.check_call_args(
                &format!("{type_key}.{method}"),
                &m_info.params,
                &arg_tys,
                args,
                call_span,
            );
            self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, false);
            ctx.direct_callees
                .insert((m_info.origin_module, m_info.origin_label));
            return Some(if m_info.is_async {
                Ty::Future(Box::new(m_info.return_type))
            } else {
                m_info.return_type
            });
        }

        for a in args {
            self.check_expr(a, ctx, in_contract, None);
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn check_capability_method_call(
        &mut self,
        cap_name: &str,
        cap: &CapabilityInfo,
        method: &str,
        type_args: &[TypeExpr],
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        if let Some(m_info) = cap.methods.get(method) {
            if cap_name == "json" && method == "decode" {
                self.check_arity("json.decode", 1, args.len(), call_span);
                let raw_arg_tys =
                    self.check_args_with_expected(args, &[Some(&Ty::String)], ctx, in_contract);
                if let Some(first_ty) = raw_arg_tys.first()
                    && !Ty::String.is_compatible(first_ty)
                {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        args[0].span,
                        format!(
                            "argument `raw` of `json.decode` expects `String`, found `{}`",
                            first_ty.display()
                        ),
                        None,
                        None,
                    );
                }
                let target_ty = if type_args.len() == 1 {
                    self.resolve_type_expr(&type_args[0], &ctx.type_params)
                } else {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        call_span,
                        format!(
                            "method `json.decode` requires 1 type argument (for example `json.decode::<MyStruct>(raw)`), found {}",
                            type_args.len()
                        ),
                        None,
                        None,
                    );
                    Ty::Unknown
                };
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return Ty::Result(Box::new(target_ty), Box::new(Ty::String));
            }
            if !type_args.is_empty() {
                self.emit(
                    "E2003",
                    Severity::Error,
                    call_span,
                    format!("method `{cap_name}.{method}` does not accept type arguments"),
                    None,
                    None,
                );
            }
            if cap_name == "task" && method == "spawn" {
                self.check_arity("task.spawn", 1, args.len(), call_span);
                let exp_ret = match expected {
                    Some(Ty::Task(inner)) => (**inner).clone(),
                    _ => Ty::Unknown,
                };
                let exp_fn = Ty::Fn(vec![], Box::new(exp_ret));
                let arg_tys =
                    self.check_args_with_expected(args, &[Some(&exp_fn)], ctx, in_contract);
                let inner_ty = match arg_tys.first() {
                    Some(Ty::Fn(p_tys, r_ty)) => {
                        if !p_tys.is_empty() {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                args[0].span,
                                format!(
                                    "`task.spawn` expects `Fn() -> _`, found `{}`",
                                    arg_tys[0].display()
                                ),
                                None,
                                None,
                            );
                        }
                        (**r_ty).clone()
                    }
                    Some(Ty::Unknown) | None => Ty::Unknown,
                    Some(other) => {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            args[0].span,
                            format!(
                                "`task.spawn` expects a function `Fn() -> _`, found `{}`",
                                other.display()
                            ),
                            None,
                            None,
                        );
                        Ty::Unknown
                    }
                };
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return Ty::Task(Box::new(inner_ty));
            }
            if cap_name == "task" && method == "parallel_map" {
                self.check_arity("task.parallel_map", 2, args.len(), call_span);
                let elem_ty = if let Some(items_expr) = args.first() {
                    let items_ty = self.check_expr(items_expr, ctx, in_contract, None);
                    match items_ty {
                        Ty::List(elem) => *elem,
                        Ty::Unknown => Ty::Unknown,
                        other => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                items_expr.span,
                                format!(
                                    "argument `items` of `task.parallel_map` expects `List<_>`, found `{}`",
                                    other.display()
                                ),
                                None,
                                None,
                            );
                            Ty::Unknown
                        }
                    }
                } else {
                    Ty::Unknown
                };
                let exp_ret = match expected {
                    Some(Ty::List(u)) => (**u).clone(),
                    _ => Ty::Unknown,
                };
                let out_elem = if let Some(fn_expr) = args.get(1) {
                    let exp_fn = Ty::Fn(vec![elem_ty.clone()], Box::new(exp_ret));
                    let fn_ty = self.check_expr(fn_expr, ctx, in_contract, Some(&exp_fn));
                    match &fn_ty {
                        Ty::Fn(p_tys, r_ty) => {
                            if p_tys.len() != 1 || !p_tys[0].is_compatible(&elem_ty) {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    fn_expr.span,
                                    format!(
                                        "`task.parallel_map` callback expects `Fn({}) -> _`, found `{}`",
                                        elem_ty.display(),
                                        fn_ty.display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                            (**r_ty).clone()
                        }
                        Ty::Unknown => Ty::Unknown,
                        other => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                fn_expr.span,
                                format!(
                                    "`task.parallel_map` expects a function `Fn({}) -> _`, found `{}`",
                                    elem_ty.display(),
                                    other.display()
                                ),
                                None,
                                None,
                            );
                            Ty::Unknown
                        }
                    }
                } else {
                    Ty::Unknown
                };
                for extra in args.iter().skip(2) {
                    self.check_expr(extra, ctx, in_contract, None);
                }
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return Ty::List(Box::new(out_elem));
            }
            if cap_name == "async_io" && method == "join_all" {
                self.check_arity("async_io.join_all", 1, args.len(), call_span);
                let exp_elem = match expected {
                    Some(Ty::Future(inner)) => match inner.as_ref() {
                        Ty::List(elem) => Some(Ty::List(Box::new(Ty::Future(elem.clone())))),
                        _ => None,
                    },
                    _ => None,
                };
                let inner_ty = if let Some(arg) = args.first() {
                    let arg_ty = self.check_expr(arg, ctx, in_contract, exp_elem.as_ref());
                    match arg_ty {
                        Ty::List(item_ty) => match *item_ty {
                            Ty::Future(f_inner) => *f_inner,
                            Ty::Unknown => Ty::Unknown,
                            other => {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    arg.span,
                                    format!(
                                        "argument `futures` of `async_io.join_all` expects `List<Future<_>>`, found `List<{}>`",
                                        other.display()
                                    ),
                                    None,
                                    None,
                                );
                                Ty::Unknown
                            }
                        },
                        Ty::Unknown => Ty::Unknown,
                        other => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                arg.span,
                                format!(
                                    "argument `futures` of `async_io.join_all` expects `List<Future<_>>`, found `{}`",
                                    other.display()
                                ),
                                None,
                                None,
                            );
                            Ty::Unknown
                        }
                    }
                } else {
                    Ty::Unknown
                };
                for extra in args.iter().skip(1) {
                    self.check_expr(extra, ctx, in_contract, None);
                }
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return Ty::Future(Box::new(Ty::List(Box::new(inner_ty))));
            }
            if cap_name == "async_io" && method == "race" {
                self.check_arity("async_io.race", 1, args.len(), call_span);
                let exp_arg = match expected {
                    Some(Ty::Future(inner)) => match inner.as_ref() {
                        Ty::Result(ok, _) => Some(Ty::List(Box::new(Ty::Future(ok.clone())))),
                        _ => None,
                    },
                    _ => None,
                };
                let inner_ty = if let Some(arg) = args.first() {
                    let arg_ty = self.check_expr(arg, ctx, in_contract, exp_arg.as_ref());
                    match arg_ty {
                        Ty::List(item_ty) => match *item_ty {
                            Ty::Future(f_inner) => *f_inner,
                            Ty::Unknown => Ty::Unknown,
                            other => {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    arg.span,
                                    format!(
                                        "argument `futures` of `async_io.race` expects `List<Future<_>>`, found `List<{}>`",
                                        other.display()
                                    ),
                                    None,
                                    None,
                                );
                                Ty::Unknown
                            }
                        },
                        Ty::Unknown => Ty::Unknown,
                        other => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                arg.span,
                                format!(
                                    "argument `futures` of `async_io.race` expects `List<Future<_>>`, found `{}`",
                                    other.display()
                                ),
                                None,
                                None,
                            );
                            Ty::Unknown
                        }
                    }
                } else {
                    Ty::Unknown
                };
                for extra in args.iter().skip(1) {
                    self.check_expr(extra, ctx, in_contract, None);
                }
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return Ty::Future(Box::new(Ty::Result(
                    Box::new(inner_ty),
                    Box::new(Ty::String),
                )));
            }
            if cap_name == "async_io" && method == "block_on" {
                self.check_arity("async_io.block_on", 1, args.len(), call_span);
                let exp_fut = expected.map(|e| Ty::Future(Box::new(e.clone())));
                let inner_ty = if let Some(arg) = args.first() {
                    let arg_ty = self.check_expr(arg, ctx, in_contract, exp_fut.as_ref());
                    match arg_ty {
                        Ty::Future(inner) => *inner,
                        Ty::Unknown => Ty::Unknown,
                        other => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                arg.span,
                                format!(
                                    "argument `future` of `async_io.block_on` expects `Future<_>`, found `{}`",
                                    other.display()
                                ),
                                None,
                                None,
                            );
                            Ty::Unknown
                        }
                    }
                } else {
                    Ty::Unknown
                };
                for extra in args.iter().skip(1) {
                    self.check_expr(extra, ctx, in_contract, None);
                }
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return inner_ty;
            }
            if cap_name == "async_io" && method == "with_timeout" {
                self.check_arity("async_io.with_timeout", 2, args.len(), call_span);
                let exp_fut = match expected {
                    Some(Ty::Future(inner)) => match inner.as_ref() {
                        Ty::Result(ok, _) => Some(Ty::Future(ok.clone())),
                        _ => None,
                    },
                    _ => None,
                };
                let inner_ty = if let Some(arg0) = args.first() {
                    let arg0_ty = self.check_expr(arg0, ctx, in_contract, exp_fut.as_ref());
                    match arg0_ty {
                        Ty::Future(inner) => *inner,
                        Ty::Unknown => Ty::Unknown,
                        other => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                arg0.span,
                                format!(
                                    "argument `fut` of `async_io.with_timeout` expects `Future<_>`, found `{}`",
                                    other.display()
                                ),
                                None,
                                None,
                            );
                            Ty::Unknown
                        }
                    }
                } else {
                    Ty::Unknown
                };
                if let Some(arg1) = args.get(1) {
                    let arg1_ty = self.check_expr(arg1, ctx, in_contract, Some(&Ty::Int));
                    if !arg1_ty.is_compatible(&Ty::Int) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            arg1.span,
                            format!(
                                "argument `timeout_ms` of `async_io.with_timeout` expects `Int`, found `{}`",
                                arg1_ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                }
                for extra in args.iter().skip(2) {
                    self.check_expr(extra, ctx, in_contract, None);
                }
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return Ty::Future(Box::new(Ty::Result(
                    Box::new(inner_ty),
                    Box::new(Ty::String),
                )));
            }
            if cap_name == "async_io" && method == "select_index" {
                self.check_arity("async_io.select_index", 1, args.len(), call_span);
                if let Some(arg) = args.first() {
                    let arg_ty = self.check_expr(arg, ctx, in_contract, None);
                    match arg_ty {
                        Ty::List(item_ty) => match *item_ty {
                            Ty::Future(_) | Ty::Unknown => {}
                            other => {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    arg.span,
                                    format!(
                                        "argument `futs` of `async_io.select_index` expects `List<Future<_>>`, found `List<{}>`",
                                        other.display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                        },
                        Ty::Unknown => {}
                        other => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                arg.span,
                                format!(
                                    "argument `futs` of `async_io.select_index` expects `List<Future<_>>`, found `{}`",
                                    other.display()
                                ),
                                None,
                                None,
                            );
                        }
                    }
                }
                for extra in args.iter().skip(1) {
                    self.check_expr(extra, ctx, in_contract, None);
                }
                self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
                return Ty::Future(Box::new(Ty::Int));
            }
            let full_name = format!("{cap_name}.{method}");
            let exp_opts: Vec<Option<&Ty>> = m_info.params.iter().map(|(_, t)| Some(t)).collect();
            let arg_tys = self.check_args_with_expected(args, &exp_opts, ctx, in_contract);
            self.check_call_args(&full_name, &m_info.params, &arg_tys, args, call_span);
            self.record_and_check_effects(&m_info.effects, call_span, ctx, in_contract, true);
            return m_info.return_type.clone();
        }
        for a in args {
            self.check_expr(a, ctx, in_contract, None);
        }
        self.emit(
            "E1001",
            Severity::Error,
            call_span,
            format!("capability `{cap_name}` has no method `{method}`"),
            None,
            None,
        );
        Ty::Unknown
    }

    fn resolve_enum_variant_target(
        &mut self,
        segments: &[String],
        span: Span,
    ) -> Option<(String, String, Option<EnumInfo>)> {
        if segments.len() == 2 {
            let enum_name = &segments[0];
            let variant_name = &segments[1];
            if self.top_symbols.get(enum_name).map(|e| e.kind) == Some(TopSymbolKind::Enum) {
                return Some((
                    enum_name.clone(),
                    variant_name.clone(),
                    self.enums.get(enum_name).cloned(),
                ));
            }
            return None;
        }
        if segments.len() >= 3 {
            let mod_key = segments[..segments.len() - 2].join("::");
            let enum_name = &segments[segments.len() - 2];
            let variant_name = &segments[segments.len() - 1];
            if let Some(&target_idx) = self.imported_modules.get(&mod_key)
                && let Some(target) = self.imported_exports.get(&target_idx).cloned()
            {
                if let Some(entry) = target.top_symbols.get(enum_name) {
                    if !entry.is_pub {
                        self.emit(
                            "E1004",
                            Severity::Error,
                            span,
                            format!("enum `{enum_name}` in module `{mod_key}` is private"),
                            Some(format!("Mark `{enum_name}` with `pub` in `{mod_key}`.")),
                            None,
                        );
                    }
                    if entry.kind == TopSymbolKind::Enum {
                        return Some((
                            enum_name.clone(),
                            variant_name.clone(),
                            target.enums.get(enum_name).cloned(),
                        ));
                    }
                } else {
                    self.emit(
                        "E1001",
                        Severity::Error,
                        span,
                        format!("module `{mod_key}` has no enum `{enum_name}`"),
                        None,
                        None,
                    );
                    return Some((enum_name.clone(), variant_name.clone(), None));
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn check_enum_tuple_constructor(
        &mut self,
        enum_name: &str,
        variant_name: &str,
        en: &EnumInfo,
        args: &[Expr],
        callee_span: Span,
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        let Some(variant) = en.variants.get(variant_name) else {
            for a in args {
                self.check_expr(a, ctx, in_contract, None);
            }
            self.emit(
                "E1001",
                Severity::Error,
                callee_span,
                format!("enum `{enum_name}` has no variant `{variant_name}`"),
                None,
                None,
            );
            return Ty::Unknown;
        };

        let mut subst = HashMap::new();
        if let Some(Ty::Applied(exp_name, exp_args)) = expected
            && exp_name == enum_name
        {
            for (tp, arg_ty) in en.type_params.iter().zip(exp_args.iter()) {
                if *arg_ty != Ty::Unknown {
                    subst.insert(tp.clone(), arg_ty.clone());
                }
            }
        }

        match variant {
            VariantInfo::Tuple(expected_tys) => {
                let exp_opts: Vec<Option<Ty>> = expected_tys
                    .iter()
                    .map(|t| {
                        let sub = substitute_ty(t, &subst);
                        Some(replace_type_vars_with_unknown(&sub, &en.type_params))
                    })
                    .collect();
                let exp_refs: Vec<Option<&Ty>> = exp_opts.iter().map(|o| o.as_ref()).collect();
                let arg_tys = self.check_args_with_expected(args, &exp_refs, ctx, in_contract);

                self.check_arity(
                    &format!("{enum_name}::{variant_name}"),
                    expected_tys.len(),
                    args.len(),
                    call_span,
                );
                for (i, (actual, formal)) in arg_tys.iter().zip(expected_tys.iter()).enumerate() {
                    unify_ty(formal, actual, &en.type_params, &mut subst);
                    let concrete = replace_type_vars_with_unknown(
                        &substitute_ty(formal, &subst),
                        &en.type_params,
                    );
                    if !actual.is_compatible(&concrete) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            args[i].span,
                            format!(
                                "argument type mismatch for `{enum_name}::{variant_name}`: expected `{}`, found `{}`",
                                concrete.display(),
                                actual.display()
                            ),
                            None,
                            None,
                        );
                    }
                }
            }
            VariantInfo::Unit => {
                for a in args {
                    self.check_expr(a, ctx, in_contract, None);
                }
                self.emit(
                    "E2003",
                    Severity::Error,
                    call_span,
                    format!("`{enum_name}::{variant_name}` is a unit variant and takes no arguments"),
                    None,
                    None,
                );
            }
            VariantInfo::Struct(_) => {
                for a in args {
                    self.check_expr(a, ctx, in_contract, None);
                }
                self.emit(
                    "E2003",
                    Severity::Error,
                    call_span,
                    format!("`{enum_name}::{variant_name}` is a struct variant; construct it with `{enum_name}::{variant_name} {{ ... }}`"),
                    None,
                    None,
                );
            }
        }

        instantiate_nominal_from_subst(enum_name, &en.type_params, &subst)
    }

    fn check_unit_path_expr(
        &mut self,
        segments: &[String],
        span: Span,
        expected: Option<&Ty>,
    ) -> Ty {
        // Module-qualified function reference (`mod::fn`)
        if segments.len() >= 2 {
            let mod_key = segments[..segments.len() - 1].join("::");
            let item_name = segments.last().unwrap();
            if let Some(&target_idx) = self.imported_modules.get(&mod_key)
                && let Some(target) = self.imported_exports.get(&target_idx).cloned()
                && let Some(entry) = target.top_symbols.get(item_name)
            {
                if !entry.is_pub {
                    self.emit(
                        "E1004",
                        Severity::Error,
                        span,
                        format!("item `{item_name}` in module `{mod_key}` is private"),
                        Some(format!("Mark `{item_name}` with `pub` in `{mod_key}`.")),
                        None,
                    );
                }
                if entry.kind == TopSymbolKind::Function
                    && let Some(fn_info) = target.functions.get(item_name)
                {
                    let params = fn_info
                        .params
                        .iter()
                        .map(|(_, t)| replace_type_vars_with_unknown(t, &fn_info.type_params))
                        .collect();
                    let ret = replace_type_vars_with_unknown(
                        &fn_info.return_type,
                        &fn_info.type_params,
                    );
                    return Ty::Fn(params, Box::new(ret));
                }
            }
        }

        if let Some((enum_name, variant_name, en_opt)) =
            self.resolve_enum_variant_target(segments, span)
        {
            if let Some(en) = en_opt {
                let mut subst = HashMap::new();
                if let Some(Ty::Applied(exp_name, exp_args)) = expected
                    && exp_name == &enum_name
                {
                    for (tp, arg_ty) in en.type_params.iter().zip(exp_args.iter()) {
                        if *arg_ty != Ty::Unknown {
                            subst.insert(tp.clone(), arg_ty.clone());
                        }
                    }
                }
                if let Some(v_info) = en.variants.get(&variant_name) {
                    match v_info {
                        VariantInfo::Unit => {
                            return instantiate_nominal_from_subst(
                                &enum_name,
                                &en.type_params,
                                &subst,
                            );
                        }
                        VariantInfo::Tuple(_) => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                span,
                                format!("`{enum_name}::{variant_name}` expects arguments `(...)`"),
                                None,
                                None,
                            );
                            return instantiate_nominal_from_subst(
                                &enum_name,
                                &en.type_params,
                                &subst,
                            );
                        }
                        VariantInfo::Struct(_) => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                span,
                                format!("`{enum_name}::{variant_name}` expects struct fields `{{ ... }}`"),
                                None,
                                None,
                            );
                            return instantiate_nominal_from_subst(
                                &enum_name,
                                &en.type_params,
                                &subst,
                            );
                        }
                    }
                }
                self.emit(
                    "E1001",
                    Severity::Error,
                    span,
                    format!("enum `{enum_name}` has no variant `{variant_name}`"),
                    None,
                    None,
                );
                return Ty::Unknown;
            }
            return Ty::Unknown;
        }

        self.emit(
            "E1001",
            Severity::Error,
            span,
            format!("undefined path `{}`", segments.join("::")),
            None,
            None,
        );
        Ty::Unknown
    }

    fn check_struct_lit(
        &mut self,
        path: &[String],
        fields: &[StructFieldInit],
        span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        // Resolve struct or struct-variant target
        let mut resolved_struct: Option<(String, StructInfo)> = None;
        let mut resolved_variant: Option<(String, String, EnumInfo)> = None;
        let mut handled_error = false;

        if path.len() == 1 {
            let name = &path[0];
            if self.top_symbols.get(name).map(|e| e.kind) == Some(TopSymbolKind::Struct)
                && let Some(st) = self.structs.get(name).cloned()
            {
                resolved_struct = Some((name.clone(), st));
            }
        } else if path.len() >= 2 {
            // Try `mod::Struct` first
            let mod_key = path[..path.len() - 1].join("::");
            let item_name = path.last().unwrap();
            if let Some(&target_idx) = self.imported_modules.get(&mod_key)
                && let Some(target) = self.imported_exports.get(&target_idx).cloned()
            {
                if let Some(entry) = target.top_symbols.get(item_name) {
                    if !entry.is_pub {
                        self.emit(
                            "E1004",
                            Severity::Error,
                            span,
                            format!("struct `{item_name}` in module `{mod_key}` is private"),
                            Some(format!("Mark `{item_name}` with `pub` in `{mod_key}`.")),
                            None,
                        );
                    }
                    if entry.kind == TopSymbolKind::Struct
                        && let Some(st) = target.structs.get(item_name)
                    {
                        resolved_struct = Some((item_name.clone(), st.clone()));
                    }
                } else {
                    self.emit(
                        "E1001",
                        Severity::Error,
                        span,
                        format!("module `{mod_key}` has no struct `{item_name}`"),
                        None,
                        None,
                    );
                    handled_error = true;
                }
            }

            // Else try `Enum::Variant` or `mod::Enum::Variant`
            if resolved_struct.is_none()
                && !handled_error
                && let Some((enum_name, variant_name, en_opt)) =
                    self.resolve_enum_variant_target(path, span)
            {
                if let Some(en) = en_opt {
                    resolved_variant = Some((enum_name, variant_name, en));
                } else {
                    handled_error = true;
                }
            }
        }

        if let Some((struct_name, st)) = resolved_struct {
            let mut subst = HashMap::new();
            if let Some(Ty::Applied(exp_name, exp_args)) = expected
                && exp_name == &struct_name
            {
                for (tp, arg_ty) in st.type_params.iter().zip(exp_args.iter()) {
                    if *arg_ty != Ty::Unknown {
                        subst.insert(tp.clone(), arg_ty.clone());
                    }
                }
            }

            let mut evaluated_fields = Vec::with_capacity(fields.len());
            for f in fields {
                let exp_f = st.fields.get(&f.name).map(|raw_ty| {
                    let sub = substitute_ty(raw_ty, &subst);
                    replace_type_vars_with_unknown(&sub, &st.type_params)
                });
                let f_ty = self.check_expr(&f.value, ctx, in_contract, exp_f.as_ref());
                if let Some(formal) = st.fields.get(&f.name) {
                    unify_ty(formal, &f_ty, &st.type_params, &mut subst);
                }
                evaluated_fields.push((f.name.clone(), f_ty, f.span));
            }

            let mut seen = HashSet::new();
            for (f_name, f_ty, f_span) in &evaluated_fields {
                if !seen.insert(f_name.clone()) {
                    self.emit(
                        "E1002",
                        Severity::Error,
                        *f_span,
                        format!("duplicate field `{f_name}` in `{struct_name}` literal"),
                        None,
                        None,
                    );
                    continue;
                }
                if let Some(raw_expected) = st.fields.get(f_name) {
                    let concrete = replace_type_vars_with_unknown(
                        &substitute_ty(raw_expected, &subst),
                        &st.type_params,
                    );
                    if !self.ty_is_compatible(f_ty, &concrete) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            *f_span,
                            format!(
                                "field `{f_name}` of `{struct_name}` expects `{}`, found `{}`",
                                concrete.display(),
                                f_ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                } else {
                    self.emit(
                        "E1001",
                        Severity::Error,
                        *f_span,
                        format!("struct `{struct_name}` has no field `{f_name}`"),
                        None,
                        None,
                    );
                }
            }
            for req in &st.field_order {
                if !seen.contains(req) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        span,
                        format!("missing field `{req}` in `{struct_name}` literal"),
                        None,
                        None,
                    );
                }
            }
            return instantiate_nominal_from_subst(&struct_name, &st.type_params, &subst);
        }

        if let Some((enum_name, variant_name, en)) = resolved_variant {
            if let Some(VariantInfo::Struct(expected_fields)) = en.variants.get(&variant_name) {
                let mut subst = HashMap::new();
                if let Some(Ty::Applied(exp_name, exp_args)) = expected
                    && exp_name == &enum_name
                {
                    for (tp, arg_ty) in en.type_params.iter().zip(exp_args.iter()) {
                        if *arg_ty != Ty::Unknown {
                            subst.insert(tp.clone(), arg_ty.clone());
                        }
                    }
                }

                let mut evaluated_fields = Vec::with_capacity(fields.len());
                for f in fields {
                    let exp_f = expected_fields.get(&f.name).map(|raw_ty| {
                        let sub = substitute_ty(raw_ty, &subst);
                        replace_type_vars_with_unknown(&sub, &en.type_params)
                    });
                    let f_ty = self.check_expr(&f.value, ctx, in_contract, exp_f.as_ref());
                    if let Some(formal) = expected_fields.get(&f.name) {
                        unify_ty(formal, &f_ty, &en.type_params, &mut subst);
                    }
                    evaluated_fields.push((f.name.clone(), f_ty, f.span));
                }

                let mut seen = HashSet::new();
                for (f_name, f_ty, f_span) in &evaluated_fields {
                    if !seen.insert(f_name.clone()) {
                        self.emit(
                            "E1002",
                            Severity::Error,
                            *f_span,
                            format!(
                                "duplicate field `{f_name}` in `{enum_name}::{variant_name}`"
                            ),
                            None,
                            None,
                        );
                        continue;
                    }
                    if let Some(raw_expected) = expected_fields.get(f_name) {
                        let concrete = replace_type_vars_with_unknown(
                            &substitute_ty(raw_expected, &subst),
                            &en.type_params,
                        );
                        if !self.ty_is_compatible(f_ty, &concrete) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *f_span,
                                format!(
                                    "field `{f_name}` of `{enum_name}::{variant_name}` expects `{}`, found `{}`",
                                    concrete.display(),
                                    f_ty.display()
                                ),
                                None,
                                None,
                            );
                        }
                    } else {
                        self.emit(
                            "E1001",
                            Severity::Error,
                            *f_span,
                            format!("variant `{enum_name}::{variant_name}` has no field `{f_name}`"),
                            None,
                            None,
                        );
                    }
                }
                for req in expected_fields.keys() {
                    if !seen.contains(req) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            span,
                            format!("missing field `{req}` in `{enum_name}::{variant_name}`"),
                            None,
                            None,
                        );
                    }
                }
                return instantiate_nominal_from_subst(&enum_name, &en.type_params, &subst);
            }
            for f in fields {
                self.check_expr(&f.value, ctx, in_contract, None);
            }
            self.emit(
                "E1001",
                Severity::Error,
                span,
                format!("`{enum_name}::{variant_name}` is not a struct variant"),
                None,
                None,
            );
            return Ty::Unknown;
        }

        for f in fields {
            self.check_expr(&f.value, ctx, in_contract, None);
        }
        if !handled_error {
            self.emit(
                "E1001",
                Severity::Error,
                span,
                format!("undefined struct or variant `{}`", path.join("::")),
                None,
                None,
            );
        }
        Ty::Unknown
    }

    fn check_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Ty {
        let scrut_ty = self.check_expr(scrutinee, ctx, in_contract, None);
        let mut arm_ty = Ty::Unknown;
        let mut covered_wildcard = false;
        let mut covered_variants: HashSet<String> = HashSet::new();

        for arm in arms {
            ctx.push_scope();
            self.bind_pattern(
                &arm.pattern,
                &scrut_ty,
                ctx,
                &mut covered_wildcard,
                &mut covered_variants,
            );
            let body_ty = self.check_expr(&arm.body, ctx, in_contract, expected);
            ctx.pop_scope();

            let arm_diverges = expr_diverges(&arm.body);
            if !arm_diverges {
                if arm_ty == Ty::Unknown {
                    arm_ty = body_ty;
                } else if !body_ty.is_compatible(&arm_ty) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        arm.body.span,
                        format!(
                            "match arm type mismatch: expected `{}`, found `{}`",
                            arm_ty.display(),
                            body_ty.display()
                        ),
                        None,
                        None,
                    );
                }
            }
        }

        if !covered_wildcard {
            match &scrut_ty {
                Ty::Result(_, _) => {
                    let mut missing = Vec::new();
                    if !covered_variants.contains("Ok") {
                        missing.push("Ok(_)");
                    }
                    if !covered_variants.contains("Err") {
                        missing.push("Err(_)");
                    }
                    if !missing.is_empty() {
                        self.emit(
                            "E2002",
                            Severity::Error,
                            span,
                            format!(
                                "non-exhaustive `match` on `Result`: missing {}",
                                missing.join(", ")
                            ),
                            Some(format!("Add match arm(s) for {} or `_`.", missing.join(", "))),
                            None,
                        );
                    }
                }
                Ty::Option(_) => {
                    let mut missing = Vec::new();
                    if !covered_variants.contains("Some") {
                        missing.push("Some(_)");
                    }
                    if !covered_variants.contains("None") {
                        missing.push("None");
                    }
                    if !missing.is_empty() {
                        self.emit(
                            "E2002",
                            Severity::Error,
                            span,
                            format!(
                                "non-exhaustive `match` on `Option`: missing {}",
                                missing.join(", ")
                            ),
                            Some(format!("Add match arm(s) for {} or `_`.", missing.join(", "))),
                            None,
                        );
                    }
                }
                Ty::Named(enum_name) | Ty::Applied(enum_name, _) => {
                    if let Some(en) = self
                        .enums
                        .get(enum_name)
                        .or_else(|| self.known_enums.get(enum_name))
                    {
                        let missing: Vec<String> = en
                            .variant_order
                            .iter()
                            .filter(|v| !covered_variants.contains(*v))
                            .map(|v| format!("{enum_name}::{v}"))
                            .collect();
                        if !missing.is_empty() {
                            self.emit(
                                "E2002",
                                Severity::Error,
                                span,
                                format!(
                                    "non-exhaustive `match` on `{enum_name}`: missing {}",
                                    missing.join(", ")
                                ),
                                Some(format!("Add match arm(s) for {}.", missing.join(", "))),
                                None,
                            );
                        }
                    }
                }
                _ => {}
            }
        }

        if arms.is_empty() {
            Ty::Unit
        } else {
            arm_ty
        }
    }

    fn bind_pattern(
        &mut self,
        pattern: &Pattern,
        expected_ty: &Ty,
        ctx: &mut FnCtx,
        covered_wildcard: &mut bool,
        covered_variants: &mut HashSet<String>,
    ) {
        match &pattern.kind {
            PatternKind::Wildcard => {
                *covered_wildcard = true;
            }
            PatternKind::Ident(name) => {
                if name == "None" && matches!(expected_ty, Ty::Option(_) | Ty::Unknown) {
                    covered_variants.insert("None".to_string());
                    return;
                }
                *covered_wildcard = true;
                ctx.insert_binding(name, expected_ty.clone(), false);
            }
            PatternKind::Int(_) => {
                if !expected_ty.is_compatible(&Ty::Int) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        pattern.span,
                        format!("integer pattern cannot match `{}`", expected_ty.display()),
                        None,
                        None,
                    );
                }
            }
            PatternKind::Bool(_) => {
                if !expected_ty.is_compatible(&Ty::Bool) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        pattern.span,
                        format!("boolean pattern cannot match `{}`", expected_ty.display()),
                        None,
                        None,
                    );
                }
            }
            PatternKind::String(_) => {
                if !expected_ty.is_compatible(&Ty::String) {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        pattern.span,
                        format!("string pattern cannot match `{}`", expected_ty.display()),
                        None,
                        None,
                    );
                }
            }
            PatternKind::Variant { path, args } => {
                let short = path.last().map(String::as_str).unwrap_or("");
                if path.len() == 1
                    || (path.len() == 2 && matches!(path[0].as_str(), "Result" | "Option"))
                {
                    match short {
                        "Ok" => {
                            covered_variants.insert("Ok".to_string());
                            let ok_ty = match expected_ty {
                                Ty::Result(ok, _) => (**ok).clone(),
                                Ty::Unknown => Ty::Unknown,
                                other => {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        pattern.span,
                                        format!("`Ok` pattern cannot match `{}`", other.display()),
                                        None,
                                        None,
                                    );
                                    Ty::Unknown
                                }
                            };
                            self.check_arity("Ok", 1, args.len(), pattern.span);
                            if let Some(arg) = args.first() {
                                let mut dummy_w = false;
                                let mut dummy_v = HashSet::new();
                                self.bind_pattern(arg, &ok_ty, ctx, &mut dummy_w, &mut dummy_v);
                            }
                            return;
                        }
                        "Err" => {
                            covered_variants.insert("Err".to_string());
                            let err_ty = match expected_ty {
                                Ty::Result(_, err) => (**err).clone(),
                                Ty::Unknown => Ty::Unknown,
                                other => {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        pattern.span,
                                        format!("`Err` pattern cannot match `{}`", other.display()),
                                        None,
                                        None,
                                    );
                                    Ty::Unknown
                                }
                            };
                            self.check_arity("Err", 1, args.len(), pattern.span);
                            if let Some(arg) = args.first() {
                                let mut dummy_w = false;
                                let mut dummy_v = HashSet::new();
                                self.bind_pattern(arg, &err_ty, ctx, &mut dummy_w, &mut dummy_v);
                            }
                            return;
                        }
                        "Some" => {
                            covered_variants.insert("Some".to_string());
                            let inner_ty = match expected_ty {
                                Ty::Option(inner) => (**inner).clone(),
                                Ty::Unknown => Ty::Unknown,
                                other => {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        pattern.span,
                                        format!("`Some` pattern cannot match `{}`", other.display()),
                                        None,
                                        None,
                                    );
                                    Ty::Unknown
                                }
                            };
                            self.check_arity("Some", 1, args.len(), pattern.span);
                            if let Some(arg) = args.first() {
                                let mut dummy_w = false;
                                let mut dummy_v = HashSet::new();
                                self.bind_pattern(arg, &inner_ty, ctx, &mut dummy_w, &mut dummy_v);
                            }
                            return;
                        }
                        "None" => {
                            covered_variants.insert("None".to_string());
                            self.check_arity("None", 0, args.len(), pattern.span);
                            return;
                        }
                        _ => {}
                    }
                }

                if let Some((enum_name, variant_name, en_opt)) =
                    self.resolve_enum_variant_target(path, pattern.span)
                {
                    if let (Ty::Named(exp_enum) | Ty::Applied(exp_enum, _), _) =
                        (expected_ty, &enum_name)
                        && exp_enum != &enum_name
                    {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            pattern.span,
                            format!(
                                "pattern `{enum_name}::{variant_name}` cannot match `{exp_enum}`"
                            ),
                            None,
                            None,
                        );
                    }
                    let type_args = match expected_ty {
                        Ty::Applied(exp_enum, targs) if exp_enum == &enum_name => targs.as_slice(),
                        _ => &[],
                    };
                    if let Some(en) = en_opt {
                        if let Some(v_info) = en.variants.get(&variant_name) {
                            covered_variants.insert(variant_name.clone());
                            let subst = build_subst(&en.type_params, type_args);
                            match v_info {
                                VariantInfo::Unit => {
                                    if !args.is_empty() {
                                        self.emit(
                                            "E2003",
                                            Severity::Error,
                                            pattern.span,
                                            format!("unit variant `{enum_name}::{variant_name}` takes no arguments"),
                                            None,
                                            None,
                                        );
                                    }
                                }
                                VariantInfo::Tuple(tys) => {
                                    self.check_arity(
                                        &format!("{enum_name}::{variant_name}"),
                                        tys.len(),
                                        args.len(),
                                        pattern.span,
                                    );
                                    for (arg_pat, raw_ty) in args.iter().zip(tys.iter()) {
                                        let concrete = replace_type_vars_with_unknown(
                                            &substitute_ty(raw_ty, &subst),
                                            &en.type_params,
                                        );
                                        let mut dummy_w = false;
                                        let mut dummy_v = HashSet::new();
                                        self.bind_pattern(
                                            arg_pat,
                                            &concrete,
                                            ctx,
                                            &mut dummy_w,
                                            &mut dummy_v,
                                        );
                                    }
                                }
                                VariantInfo::Struct(_) => {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        pattern.span,
                                        format!("`{enum_name}::{variant_name}` is a struct variant; match with `{{ ... }}`"),
                                        None,
                                        None,
                                    );
                                }
                            }
                            return;
                        }
                        self.emit(
                            "E1001",
                            Severity::Error,
                            pattern.span,
                            format!("enum `{enum_name}` has no variant `{variant_name}`"),
                            None,
                            None,
                        );
                        return;
                    }
                    return;
                }

                self.emit(
                    "E1001",
                    Severity::Error,
                    pattern.span,
                    format!("undefined pattern `{}`", path.join("::")),
                    None,
                    None,
                );
            }
            PatternKind::StructVariant {
                path,
                fields,
                has_rest: _,
            } => {
                if let Some((enum_name, variant_name, en_opt)) =
                    self.resolve_enum_variant_target(path, pattern.span)
                {
                    if let Ty::Named(exp_enum) | Ty::Applied(exp_enum, _) = expected_ty
                        && exp_enum != &enum_name
                    {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            pattern.span,
                            format!(
                                "pattern `{enum_name}::{variant_name}` cannot match `{exp_enum}`"
                            ),
                            None,
                            None,
                        );
                    }
                    let type_args = match expected_ty {
                        Ty::Applied(exp_enum, targs) if exp_enum == &enum_name => targs.as_slice(),
                        _ => &[],
                    };
                    if let Some(en) = en_opt {
                        if let Some(VariantInfo::Struct(v_fields)) = en.variants.get(&variant_name)
                        {
                            covered_variants.insert(variant_name.clone());
                            let subst = build_subst(&en.type_params, type_args);
                            for f in fields {
                                if let Some(raw_f_ty) = v_fields.get(&f.name) {
                                    let f_ty = replace_type_vars_with_unknown(
                                        &substitute_ty(raw_f_ty, &subst),
                                        &en.type_params,
                                    );
                                    if let Some(sub) = &f.pattern {
                                        let mut dummy_w = false;
                                        let mut dummy_v = HashSet::new();
                                        self.bind_pattern(
                                            sub,
                                            &f_ty,
                                            ctx,
                                            &mut dummy_w,
                                            &mut dummy_v,
                                        );
                                    } else {
                                        ctx.insert_binding(&f.name, f_ty, false);
                                    }
                                } else {
                                    self.emit(
                                        "E1001",
                                        Severity::Error,
                                        f.span,
                                        format!(
                                            "variant `{enum_name}::{variant_name}` has no field `{}`",
                                            f.name
                                        ),
                                        None,
                                        None,
                                    );
                                }
                            }
                            return;
                        }
                        self.emit(
                            "E1001",
                            Severity::Error,
                            pattern.span,
                            format!("`{enum_name}::{variant_name}` is not a struct variant"),
                            None,
                            None,
                        );
                        return;
                    }
                    return;
                }
                self.emit(
                    "E1001",
                    Severity::Error,
                    pattern.span,
                    format!("undefined struct variant pattern `{}`", path.join("::")),
                    None,
                    None,
                );
            }
        }
    }

    fn check_builtin_call(
        &mut self,
        name: &str,
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
    ) -> Option<Ty> {
        match name {
            "assert" => {
                let params = [("cond".to_string(), Ty::Bool), ("msg".to_string(), Ty::String)];
                let exp: Vec<Option<&Ty>> = params.iter().map(|(_, t)| Some(t)).collect();
                let arg_tys = self.check_args_with_expected(args, &exp, ctx, in_contract);
                self.check_call_args("assert", &params, &arg_tys, args, call_span);
                Some(Ty::Unit)
            }
            "to_string" => {
                let arg_tys = self.check_args_with_expected(args, &[None], ctx, in_contract);
                self.check_arity("to_string", 1, args.len(), call_span);
                if let Some(ty) = arg_tys.first()
                    && !matches!(
                        ty,
                        Ty::Int | Ty::Float | Ty::Bool | Ty::String | Ty::Unknown
                    )
                {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        args[0].span,
                        format!(
                            "`to_string` expects `Int`, `Float`, `Bool`, or `String`, found `{}`",
                            ty.display()
                        ),
                        None,
                        None,
                    );
                }
                Some(Ty::String)
            }
            "min" | "max" => {
                let params = [("a".to_string(), Ty::Int), ("b".to_string(), Ty::Int)];
                let exp: Vec<Option<&Ty>> = params.iter().map(|(_, t)| Some(t)).collect();
                let arg_tys = self.check_args_with_expected(args, &exp, ctx, in_contract);
                self.check_call_args(name, &params, &arg_tys, args, call_span);
                Some(Ty::Int)
            }
            "parse_int" => {
                let params = [("s".to_string(), Ty::String)];
                let exp: Vec<Option<&Ty>> = params.iter().map(|(_, t)| Some(t)).collect();
                let arg_tys = self.check_args_with_expected(args, &exp, ctx, in_contract);
                self.check_call_args("parse_int", &params, &arg_tys, args, call_span);
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_builtin_method(
        &mut self,
        receiver: &Expr,
        recv_ty: &Ty,
        method: &str,
        args: &[Expr],
        call_span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        expected: Option<&Ty>,
    ) -> Option<Ty> {
        match recv_ty {
            Ty::String => match method {
                "len" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("String.len", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                "contains" => {
                    let params = [("s".to_string(), Ty::String)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::String)], ctx, in_contract);
                    self.check_call_args("String.contains", &params, &arg_tys, args, call_span);
                    Some(Ty::Bool)
                }
                "starts_with" => {
                    let params = [("s".to_string(), Ty::String)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::String)], ctx, in_contract);
                    self.check_call_args("String.starts_with", &params, &arg_tys, args, call_span);
                    Some(Ty::Bool)
                }
                "trim" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("String.trim", 0, args.len(), call_span);
                    Some(Ty::String)
                }
                "to_upper" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("String.to_upper", 0, args.len(), call_span);
                    Some(Ty::String)
                }
                "to_lower" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("String.to_lower", 0, args.len(), call_span);
                    Some(Ty::String)
                }
                "split" => {
                    let params = [("sep".to_string(), Ty::String)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::String)], ctx, in_contract);
                    self.check_call_args("String.split", &params, &arg_tys, args, call_span);
                    Some(Ty::List(Box::new(Ty::String)))
                }
                "replace" => {
                    let params = [
                        ("from".to_string(), Ty::String),
                        ("to".to_string(), Ty::String),
                    ];
                    let arg_tys = self.check_args_with_expected(
                        args,
                        &[Some(&Ty::String), Some(&Ty::String)],
                        ctx,
                        in_contract,
                    );
                    self.check_call_args("String.replace", &params, &arg_tys, args, call_span);
                    Some(Ty::String)
                }
                _ => None,
            },
            Ty::List(elem_ty) => match method {
                "len" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("List.len", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                "is_empty" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("List.is_empty", 0, args.len(), call_span);
                    Some(Ty::Bool)
                }
                "get" => {
                    let params = [("i".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("List.get", &params, &arg_tys, args, call_span);
                    Some(Ty::Option(elem_ty.clone()))
                }
                "push" => {
                    let params = [("v".to_string(), (**elem_ty).clone())];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(elem_ty)], ctx, in_contract);
                    self.check_call_args("List.push", &params, &arg_tys, args, call_span);
                    let refined = if **elem_ty == Ty::Unknown {
                        arg_tys.first().cloned().unwrap_or(Ty::Unknown)
                    } else {
                        (**elem_ty).clone()
                    };
                    Some(Ty::List(Box::new(refined)))
                }
                "map" => {
                    self.check_arity("List.map", 1, args.len(), call_span);
                    let exp_ret = match expected {
                        Some(Ty::List(u)) => (**u).clone(),
                        _ => Ty::Unknown,
                    };
                    let exp_fn = Ty::Fn(vec![(**elem_ty).clone()], Box::new(exp_ret));
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&exp_fn)], ctx, in_contract);
                    let out_elem = match arg_tys.first() {
                        Some(Ty::Fn(p_tys, r_ty)) => {
                            if p_tys.len() != 1 || !p_tys[0].is_compatible(elem_ty) {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    args[0].span,
                                    format!(
                                        "`List.map` callback expects `Fn({}) -> _`, found `{}`",
                                        elem_ty.display(),
                                        arg_tys[0].display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                            (**r_ty).clone()
                        }
                        Some(Ty::Unknown) | None => Ty::Unknown,
                        Some(other) => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                args[0].span,
                                format!(
                                    "`List.map` expects a function `Fn({}) -> _`, found `{}`",
                                    elem_ty.display(),
                                    other.display()
                                ),
                                None,
                                None,
                            );
                            Ty::Unknown
                        }
                    };
                    Some(Ty::List(Box::new(out_elem)))
                }
                "filter" => {
                    self.check_arity("List.filter", 1, args.len(), call_span);
                    let exp_fn = Ty::Fn(vec![(**elem_ty).clone()], Box::new(Ty::Bool));
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&exp_fn)], ctx, in_contract);
                    if let Some(arg_ty) = arg_tys.first() {
                        match arg_ty {
                            Ty::Fn(p_tys, r_ty) => {
                                if p_tys.len() != 1
                                    || !p_tys[0].is_compatible(elem_ty)
                                    || !r_ty.is_compatible(&Ty::Bool)
                                {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        args[0].span,
                                        format!(
                                            "`List.filter` callback expects `Fn({}) -> Bool`, found `{}`",
                                            elem_ty.display(),
                                            arg_ty.display()
                                        ),
                                        None,
                                        None,
                                    );
                                }
                            }
                            Ty::Unknown => {}
                            other => {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    args[0].span,
                                    format!(
                                        "`List.filter` expects a function `Fn({}) -> Bool`, found `{}`",
                                        elem_ty.display(),
                                        other.display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                        }
                    }
                    Some(Ty::List(elem_ty.clone()))
                }
                "fold" => {
                    self.check_arity("List.fold", 2, args.len(), call_span);
                    let init_ty = if let Some(init_expr) = args.first() {
                        self.check_expr(init_expr, ctx, in_contract, expected)
                    } else {
                        Ty::Unknown
                    };
                    let mut final_acc = init_ty.clone();
                    if let Some(fn_expr) = args.get(1) {
                        let exp_fn = Ty::Fn(
                            vec![init_ty.clone(), (**elem_ty).clone()],
                            Box::new(init_ty.clone()),
                        );
                        let fn_ty = self.check_expr(fn_expr, ctx, in_contract, Some(&exp_fn));
                        match &fn_ty {
                            Ty::Fn(p_tys, r_ty) => {
                                if p_tys.len() != 2
                                    || !p_tys[0].is_compatible(&init_ty)
                                    || !p_tys[1].is_compatible(elem_ty)
                                    || !r_ty.is_compatible(&init_ty)
                                {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        fn_expr.span,
                                        format!(
                                            "`List.fold` callback expects `Fn({}, {}) -> {}`, found `{}`",
                                            init_ty.display(),
                                            elem_ty.display(),
                                            init_ty.display(),
                                            fn_ty.display()
                                        ),
                                        None,
                                        None,
                                    );
                                }
                                if final_acc == Ty::Unknown {
                                    final_acc = (**r_ty).clone();
                                }
                            }
                            Ty::Unknown => {}
                            other => {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    fn_expr.span,
                                    format!(
                                        "`List.fold` expects a function `Fn({}, {}) -> {}`, found `{}`",
                                        init_ty.display(),
                                        elem_ty.display(),
                                        init_ty.display(),
                                        other.display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                        }
                    }
                    for extra in args.iter().skip(2) {
                        self.check_expr(extra, ctx, in_contract, None);
                    }
                    Some(final_acc)
                }
                "join" => {
                    if !elem_ty.is_compatible(&Ty::String) {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            call_span,
                            format!(
                                "`List.join` requires `List<String>`, found `List<{}>`",
                                elem_ty.display()
                            ),
                            None,
                            None,
                        );
                    }
                    let params = [("sep".to_string(), Ty::String)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::String)], ctx, in_contract);
                    self.check_call_args("List.join", &params, &arg_tys, args, call_span);
                    Some(Ty::String)
                }
                _ => None,
            },
            Ty::Map(k_ty, v_ty) => match method {
                "get" => {
                    let params = [("k".to_string(), (**k_ty).clone())];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(k_ty)], ctx, in_contract);
                    self.check_call_args("Map.get", &params, &arg_tys, args, call_span);
                    Some(Ty::Option(v_ty.clone()))
                }
                "set" => {
                    let params = [
                        ("k".to_string(), (**k_ty).clone()),
                        ("v".to_string(), (**v_ty).clone()),
                    ];
                    let arg_tys = self.check_args_with_expected(
                        args,
                        &[Some(k_ty), Some(v_ty)],
                        ctx,
                        in_contract,
                    );
                    self.check_call_args("Map.set", &params, &arg_tys, args, call_span);
                    let refined_k = if **k_ty == Ty::Unknown {
                        arg_tys.first().cloned().unwrap_or(Ty::Unknown)
                    } else {
                        (**k_ty).clone()
                    };
                    let refined_v = if **v_ty == Ty::Unknown {
                        arg_tys.get(1).cloned().unwrap_or(Ty::Unknown)
                    } else {
                        (**v_ty).clone()
                    };
                    Some(Ty::Map(Box::new(refined_k), Box::new(refined_v)))
                }
                "remove" => {
                    let params = [("k".to_string(), (**k_ty).clone())];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(k_ty)], ctx, in_contract);
                    self.check_call_args("Map.remove", &params, &arg_tys, args, call_span);
                    let refined_k = if **k_ty == Ty::Unknown {
                        arg_tys.first().cloned().unwrap_or(Ty::Unknown)
                    } else {
                        (**k_ty).clone()
                    };
                    Some(Ty::Map(Box::new(refined_k), v_ty.clone()))
                }
                "contains_key" => {
                    let params = [("k".to_string(), (**k_ty).clone())];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(k_ty)], ctx, in_contract);
                    self.check_call_args("Map.contains_key", &params, &arg_tys, args, call_span);
                    Some(Ty::Bool)
                }
                "len" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Map.len", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                _ => None,
            },
            Ty::Task(inner) => match method {
                "join" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Task.join", 0, args.len(), call_span);
                    Some(Ty::Result(
                        Box::new((**inner).clone()),
                        Box::new(Ty::String),
                    ))
                }
                _ => None,
            },
            Ty::Channel(inner) => match method {
                "send" => {
                    let params = [("val".to_string(), (**inner).clone())];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(inner)], ctx, in_contract);
                    self.check_call_args("Channel.send", &params, &arg_tys, args, call_span);
                    if **inner == Ty::Unknown
                        && args.len() == 1
                        && let Some(val_ty) = arg_tys.first()
                        && *val_ty != Ty::Unknown
                        && let ExprKind::Ident(var_name) = &receiver.kind
                    {
                        ctx.update_binding_ty(var_name, Ty::Channel(Box::new(val_ty.clone())));
                    }
                    Some(Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)))
                }
                "recv" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Channel.recv", 0, args.len(), call_span);
                    Some(Ty::Option(inner.clone()))
                }
                "recv_timeout" => {
                    let params = [("timeout_ms".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("Channel.recv_timeout", &params, &arg_tys, args, call_span);
                    Some(Ty::Option(inner.clone()))
                }
                "try_recv" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Channel.try_recv", 0, args.len(), call_span);
                    Some(Ty::Option(inner.clone()))
                }
                "close" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Channel.close", 0, args.len(), call_span);
                    Some(Ty::Unit)
                }
                _ => None,
            },
            Ty::Future(_) => match method {
                "is_ready" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Future.is_ready", 0, args.len(), call_span);
                    Some(Ty::Bool)
                }
                _ => None,
            },
            Ty::Bytes => match method {
                "len" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Bytes.len", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                "is_empty" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Bytes.is_empty", 0, args.len(), call_span);
                    Some(Ty::Bool)
                }
                "get" => {
                    let params = [("i".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("Bytes.get", &params, &arg_tys, args, call_span);
                    Some(Ty::Option(Box::new(Ty::Int)))
                }
                "slice" => {
                    let params = [
                        ("start".to_string(), Ty::Int),
                        ("end".to_string(), Ty::Int),
                    ];
                    let arg_tys = self.check_args_with_expected(
                        args,
                        &[Some(&Ty::Int), Some(&Ty::Int)],
                        ctx,
                        in_contract,
                    );
                    self.check_call_args("Bytes.slice", &params, &arg_tys, args, call_span);
                    Some(Ty::Bytes)
                }
                "concat" => {
                    let params = [("other".to_string(), Ty::Bytes)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Bytes)], ctx, in_contract);
                    self.check_call_args("Bytes.concat", &params, &arg_tys, args, call_span);
                    Some(Ty::Bytes)
                }
                "push" => {
                    let params = [("b".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("Bytes.push", &params, &arg_tys, args, call_span);
                    Some(Ty::Bytes)
                }
                "to_string" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Bytes.to_string", 0, args.len(), call_span);
                    Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
                }
                "to_hex" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Bytes.to_hex", 0, args.len(), call_span);
                    Some(Ty::String)
                }
                "to_list" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("Bytes.to_list", 0, args.len(), call_span);
                    Some(Ty::List(Box::new(Ty::Int)))
                }
                "starts_with" => {
                    let params = [("prefix".to_string(), Ty::Bytes)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Bytes)], ctx, in_contract);
                    self.check_call_args("Bytes.starts_with", &params, &arg_tys, args, call_span);
                    Some(Ty::Bool)
                }
                "find" => {
                    let params = [("needle".to_string(), Ty::Bytes)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Bytes)], ctx, in_contract);
                    self.check_call_args("Bytes.find", &params, &arg_tys, args, call_span);
                    Some(Ty::Option(Box::new(Ty::Int)))
                }
                _ => None,
            },
            Ty::ByteBuf => match method {
                "write_bytes" => {
                    let params = [("b".to_string(), Ty::Bytes)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Bytes)], ctx, in_contract);
                    self.check_call_args("ByteBuf.write_bytes", &params, &arg_tys, args, call_span);
                    Some(Ty::Unit)
                }
                "write_string" => {
                    let params = [("s".to_string(), Ty::String)];
                    let arg_tys = self.check_args_with_expected(
                        args,
                        &[Some(&Ty::String)],
                        ctx,
                        in_contract,
                    );
                    self.check_call_args(
                        "ByteBuf.write_string",
                        &params,
                        &arg_tys,
                        args,
                        call_span,
                    );
                    Some(Ty::Unit)
                }
                "write_u8" => {
                    let params = [("v".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("ByteBuf.write_u8", &params, &arg_tys, args, call_span);
                    Some(Ty::Unit)
                }
                "write_u32_be" => {
                    let params = [("v".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args(
                        "ByteBuf.write_u32_be",
                        &params,
                        &arg_tys,
                        args,
                        call_span,
                    );
                    Some(Ty::Unit)
                }
                "len" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("ByteBuf.len", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                "clear" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("ByteBuf.clear", 0, args.len(), call_span);
                    Some(Ty::Unit)
                }
                "freeze" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("ByteBuf.freeze", 0, args.len(), call_span);
                    Some(Ty::Bytes)
                }
                _ => None,
            },
            Ty::CancelToken => match method {
                "cancel" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("CancelToken.cancel", 0, args.len(), call_span);
                    Some(Ty::Unit)
                }
                "is_cancelled" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("CancelToken.is_cancelled", 0, args.len(), call_span);
                    Some(Ty::Bool)
                }
                "child" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("CancelToken.child", 0, args.len(), call_span);
                    Some(Ty::CancelToken)
                }
                _ => None,
            },
            Ty::AtomicInt => match method {
                "load" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("AtomicInt.load", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                "store" => {
                    let params = [("val".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("AtomicInt.store", &params, &arg_tys, args, call_span);
                    Some(Ty::Unit)
                }
                "fetch_add" => {
                    let params = [("delta".to_string(), Ty::Int)];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&Ty::Int)], ctx, in_contract);
                    self.check_call_args("AtomicInt.fetch_add", &params, &arg_tys, args, call_span);
                    Some(Ty::Int)
                }
                "compare_exchange" => {
                    let params = [
                        ("expected".to_string(), Ty::Int),
                        ("new_val".to_string(), Ty::Int),
                    ];
                    let arg_tys = self.check_args_with_expected(
                        args,
                        &[Some(&Ty::Int), Some(&Ty::Int)],
                        ctx,
                        in_contract,
                    );
                    self.check_call_args(
                        "AtomicInt.compare_exchange",
                        &params,
                        &arg_tys,
                        args,
                        call_span,
                    );
                    Some(Ty::Bool)
                }
                _ => None,
            },
            Ty::RwCell(inner) => match method {
                "read" => {
                    let _ = self.check_args_with_expected(args, &[], ctx, in_contract);
                    self.check_arity("RwCell.read", 0, args.len(), call_span);
                    Some((**inner).clone())
                }
                "write" => {
                    let params = [("val".to_string(), (**inner).clone())];
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(inner)], ctx, in_contract);
                    self.check_call_args("RwCell.write", &params, &arg_tys, args, call_span);
                    if **inner == Ty::Unknown
                        && args.len() == 1
                        && let Some(val_ty) = arg_tys.first()
                        && *val_ty != Ty::Unknown
                        && let ExprKind::Ident(var_name) = &receiver.kind
                    {
                        ctx.update_binding_ty(var_name, Ty::RwCell(Box::new(val_ty.clone())));
                    }
                    Some(Ty::Unit)
                }
                "update" => {
                    self.check_arity("RwCell.update", 1, args.len(), call_span);
                    let exp_ret = if **inner == Ty::Unknown {
                        expected.cloned().unwrap_or(Ty::Unknown)
                    } else {
                        (**inner).clone()
                    };
                    let exp_fn = Ty::Fn(vec![(**inner).clone()], Box::new(exp_ret));
                    let arg_tys =
                        self.check_args_with_expected(args, &[Some(&exp_fn)], ctx, in_contract);
                    let mut final_ty = (**inner).clone();
                    if let Some(arg_ty) = arg_tys.first() {
                        match arg_ty {
                            Ty::Fn(p_tys, r_ty) => {
                                if p_tys.len() != 1
                                    || !self.ty_is_compatible(&p_tys[0], inner)
                                    || !self.ty_is_compatible(r_ty, inner)
                                {
                                    self.emit(
                                        "E2003",
                                        Severity::Error,
                                        args[0].span,
                                        format!(
                                            "`RwCell.update` callback expects `Fn({}) -> {}`, found `{}`",
                                            inner.display(),
                                            inner.display(),
                                            arg_ty.display()
                                        ),
                                        None,
                                        None,
                                    );
                                }
                                if final_ty == Ty::Unknown && **r_ty != Ty::Unknown {
                                    final_ty = (**r_ty).clone();
                                }
                            }
                            Ty::Unknown => {}
                            other => {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    args[0].span,
                                    format!(
                                        "`RwCell.update` expects a function `Fn({}) -> {}`, found `{}`",
                                        inner.display(),
                                        inner.display(),
                                        other.display()
                                    ),
                                    None,
                                    None,
                                );
                            }
                        }
                    }
                    Some(final_ty)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn check_arity(&mut self, name: &str, expected: usize, actual: usize, span: Span) {
        if expected != actual {
            self.emit(
                "E2003",
                Severity::Error,
                span,
                format!("`{name}` expects {expected} argument(s), found {actual}"),
                None,
                None,
            );
        }
    }

    fn check_call_args(
        &mut self,
        callee_name: &str,
        params: &[(String, Ty)],
        arg_tys: &[Ty],
        args: &[Expr],
        call_span: Span,
    ) {
        self.check_arity(callee_name, params.len(), arg_tys.len(), call_span);
        for (i, ((p_name, expected), actual)) in params.iter().zip(arg_tys.iter()).enumerate() {
            if !self.ty_is_compatible(actual, expected) {
                self.emit(
                    "E2003",
                    Severity::Error,
                    args[i].span,
                    format!(
                        "argument `{p_name}` of `{callee_name}` expects `{}`, found `{}`",
                        expected.display(),
                        actual.display()
                    ),
                    None,
                    None,
                );
            }
        }
    }

    fn ty_is_compatible(&self, actual: &Ty, expected: &Ty) -> bool {
        if actual.is_compatible(expected) {
            return true;
        }
        match (actual, expected) {
            (other, Ty::DynTrait(tr_name)) => {
                self.check_type_satisfies_trait(other, tr_name, &HashMap::new())
            }
            (Ty::Option(a), Ty::Option(b)) => self.ty_is_compatible(a, b),
            (Ty::Result(ok1, err1), Ty::Result(ok2, err2)) => {
                self.ty_is_compatible(ok1, ok2) && self.ty_is_compatible(err1, err2)
            }
            (Ty::List(a), Ty::List(b)) => self.ty_is_compatible(a, b),
            (Ty::Map(k1, v1), Ty::Map(k2, v2)) => {
                self.ty_is_compatible(k1, k2) && self.ty_is_compatible(v1, v2)
            }
            (Ty::Task(a), Ty::Task(b)) => self.ty_is_compatible(a, b),
            (Ty::Channel(a), Ty::Channel(b)) => self.ty_is_compatible(a, b),
            (Ty::Future(a), Ty::Future(b)) => self.ty_is_compatible(a, b),
            (Ty::RwCell(a), Ty::RwCell(b)) => self.ty_is_compatible(a, b),
            _ => false,
        }
    }

    fn check_dyn_trait_object_safety(&mut self, tr_name: &str, tr: &TraitInfo, span: Span) {
        if !tr.assoc_types.is_empty() {
            self.emit(
                "E2003",
                Severity::Error,
                span,
                format!(
                    "trait `{tr_name}` cannot be made into `dyn {tr_name}` because it declares associated types"
                ),
                None,
                None,
            );
        }
        for m_name in &tr.method_order {
            let Some(m) = tr.methods.get(m_name) else {
                continue;
            };
            if !m.has_self {
                self.emit(
                    "E2003",
                    Severity::Error,
                    span,
                    format!(
                        "trait `{tr_name}` is not object-safe for `dyn`: method `{m_name}` has no `self` parameter"
                    ),
                    None,
                    None,
                );
            }
            if m.params.iter().any(|(_, t)| ty_mentions_var(t, "Self"))
                || ty_mentions_var(&m.return_type, "Self")
            {
                self.emit(
                    "E2003",
                    Severity::Error,
                    span,
                    format!(
                        "trait `{tr_name}` is not object-safe for `dyn`: method `{m_name}` references `Self`"
                    ),
                    None,
                    None,
                );
            }
        }
    }

    fn substitute_ty_with_assocs(
        &self,
        ty: &Ty,
        subst: &HashMap<String, Ty>,
        bounds: &HashMap<String, Vec<String>>,
    ) -> Ty {
        match ty {
            Ty::AssocProj { base, assoc } => {
                if let Some(direct) = subst.get(&format!("{base}::{assoc}")) {
                    return direct.clone();
                }
                if let Some(concrete) = subst.get(base)
                    && *concrete != Ty::Unknown
                    && *concrete != Ty::TypeVar(base.clone())
                    && let Some(key) = type_key_for_ty(concrete)
                {
                    let preferred_traits = bounds.get(base);
                    if let Some(bound_ty) = self.impls.iter().find_map(|im| {
                        let trait_ok = preferred_traits.is_none_or(|pts| {
                            im.trait_name.as_ref().is_some_and(|tn| pts.contains(tn))
                        });
                        if trait_ok && im.target_type_key == key {
                            im.assoc_types.get(assoc).cloned()
                        } else {
                            None
                        }
                    }) {
                        return bound_ty;
                    }
                    if let Some(bound_ty) = self.impls.iter().find_map(|im| {
                        if im.target_type_key == key {
                            im.assoc_types.get(assoc).cloned()
                        } else {
                            None
                        }
                    }) {
                        return bound_ty;
                    }
                }
                Ty::AssocProj {
                    base: base.clone(),
                    assoc: assoc.clone(),
                }
            }
            Ty::Applied(name, args) => Ty::Applied(
                name.clone(),
                args.iter()
                    .map(|a| self.substitute_ty_with_assocs(a, subst, bounds))
                    .collect(),
            ),
            Ty::Option(inner) => Ty::Option(Box::new(
                self.substitute_ty_with_assocs(inner, subst, bounds),
            )),
            Ty::Result(ok, err) => Ty::Result(
                Box::new(self.substitute_ty_with_assocs(ok, subst, bounds)),
                Box::new(self.substitute_ty_with_assocs(err, subst, bounds)),
            ),
            Ty::List(item) => Ty::List(Box::new(
                self.substitute_ty_with_assocs(item, subst, bounds),
            )),
            Ty::Map(k, v) => Ty::Map(
                Box::new(self.substitute_ty_with_assocs(k, subst, bounds)),
                Box::new(self.substitute_ty_with_assocs(v, subst, bounds)),
            ),
            Ty::Task(inner) => Ty::Task(Box::new(
                self.substitute_ty_with_assocs(inner, subst, bounds),
            )),
            Ty::Channel(inner) => Ty::Channel(Box::new(
                self.substitute_ty_with_assocs(inner, subst, bounds),
            )),
            Ty::Future(inner) => Ty::Future(Box::new(
                self.substitute_ty_with_assocs(inner, subst, bounds),
            )),
            Ty::RwCell(inner) => Ty::RwCell(Box::new(
                self.substitute_ty_with_assocs(inner, subst, bounds),
            )),
            Ty::Fn(params, ret) => Ty::Fn(
                params
                    .iter()
                    .map(|p| self.substitute_ty_with_assocs(p, subst, bounds))
                    .collect(),
                Box::new(self.substitute_ty_with_assocs(ret, subst, bounds)),
            ),
            other => substitute_ty(other, subst),
        }
    }

    fn record_and_check_effects(
        &mut self,
        effects: &[String],
        span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
        is_direct: bool,
    ) {
        for eff in effects {
            ctx.used_effects.insert(eff.clone());
            if is_direct {
                ctx.direct_effects.insert(eff.clone());
            }
            if in_contract {
                self.emit(
                    "E2001",
                    Severity::Error,
                    span,
                    format!("contract in `{}` cannot invoke effect `{eff}`", ctx.fn_name),
                    Some("Move effectful calls out of `requires` / `ensures` contracts.".into()),
                    None,
                );
            } else if !ctx.allow_all_effects && !ctx.declared_effects.contains(eff) {
                self.emit(
                    "E2001",
                    Severity::Error,
                    span,
                    format!(
                        "function `{}` invokes effect `{eff}`, which is not declared in its `effects [...]` clause",
                        ctx.fn_name
                    ),
                    Some(format!(
                        "Add `{eff}` to the `effects [...]` list of `{}`.",
                        ctx.fn_name
                    )),
                    Some(Fix::AddEffect {
                        target_fn: ctx.fn_name.clone(),
                        effect: eff.clone(),
                    }),
                );
            }
        }
    }
}

struct FnCtx {
    fn_name: String,
    ret_ty: Ty,
    type_params: Vec<String>,
    type_bounds: HashMap<String, Vec<String>>,
    is_async: bool,
    allow_await: bool,
    declared_effects: HashSet<String>,
    used_effects: HashSet<String>,
    direct_effects: BTreeSet<String>,
    direct_callees: BTreeSet<(usize, String)>,
    allow_all_effects: bool,
    loop_depth: usize,
    scopes: Vec<HashMap<String, Binding>>,
}

fn type_key_for_ty(ty: &Ty) -> Option<String> {
    match ty {
        Ty::Int => Some("Int".to_string()),
        Ty::Float => Some("Float".to_string()),
        Ty::Bool => Some("Bool".to_string()),
        Ty::String => Some("String".to_string()),
        Ty::Bytes => Some("Bytes".to_string()),
        Ty::ByteBuf => Some("ByteBuf".to_string()),
        Ty::CancelToken => Some("CancelToken".to_string()),
        Ty::AtomicInt => Some("AtomicInt".to_string()),
        Ty::Unit => Some("Unit".to_string()),
        Ty::Named(name) | Ty::Applied(name, _) => Some(name.clone()),
        Ty::List(_) => Some("List".to_string()),
        Ty::Option(_) => Some("Option".to_string()),
        Ty::Result(_, _) => Some("Result".to_string()),
        Ty::Map(_, _) => Some("Map".to_string()),
        Ty::Task(_) => Some("Task".to_string()),
        Ty::Channel(_) => Some("Channel".to_string()),
        Ty::Future(_) => Some("Future".to_string()),
        Ty::RwCell(_) => Some("RwCell".to_string()),
        _ => None,
    }
}

impl FnCtx {
    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn insert_binding(&mut self, name: &str, ty: Ty, mutable: bool) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), Binding { ty, mutable });
        }
    }

    fn lookup_binding(&self, name: &str) -> Option<&Binding> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some(b);
            }
        }
        None
    }

    fn update_binding_ty(&mut self, name: &str, ty: Ty) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(b) = scope.get_mut(name) {
                b.ty = ty;
                return;
            }
        }
    }
}

fn build_subst(type_params: &[String], type_args: &[Ty]) -> HashMap<String, Ty> {
    let mut subst = HashMap::new();
    for (i, tp) in type_params.iter().enumerate() {
        subst.insert(tp.clone(), type_args.get(i).cloned().unwrap_or(Ty::Unknown));
    }
    subst
}

fn substitute_ty(ty: &Ty, subst: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::TypeVar(name) => subst.get(name).cloned().unwrap_or_else(|| Ty::TypeVar(name.clone())),
        Ty::AssocProj { base, assoc } => {
            if let Some(direct) = subst.get(&format!("{base}::{assoc}")) {
                direct.clone()
            } else {
                Ty::AssocProj {
                    base: base.clone(),
                    assoc: assoc.clone(),
                }
            }
        }
        Ty::Applied(name, args) => Ty::Applied(
            name.clone(),
            args.iter().map(|a| substitute_ty(a, subst)).collect(),
        ),
        Ty::Option(inner) => Ty::Option(Box::new(substitute_ty(inner, subst))),
        Ty::Result(ok, err) => Ty::Result(
            Box::new(substitute_ty(ok, subst)),
            Box::new(substitute_ty(err, subst)),
        ),
        Ty::List(item) => Ty::List(Box::new(substitute_ty(item, subst))),
        Ty::Map(k, v) => Ty::Map(
            Box::new(substitute_ty(k, subst)),
            Box::new(substitute_ty(v, subst)),
        ),
        Ty::Task(inner) => Ty::Task(Box::new(substitute_ty(inner, subst))),
        Ty::Channel(inner) => Ty::Channel(Box::new(substitute_ty(inner, subst))),
        Ty::Future(inner) => Ty::Future(Box::new(substitute_ty(inner, subst))),
        Ty::RwCell(inner) => Ty::RwCell(Box::new(substitute_ty(inner, subst))),
        Ty::Fn(params, ret) => Ty::Fn(
            params.iter().map(|p| substitute_ty(p, subst)).collect(),
            Box::new(substitute_ty(ret, subst)),
        ),
        other => other.clone(),
    }
}

fn replace_type_vars_with_unknown(ty: &Ty, type_params: &[String]) -> Ty {
    if type_params.is_empty() {
        return ty.clone();
    }
    match ty {
        Ty::TypeVar(name) if type_params.iter().any(|tp| tp == name) => Ty::Unknown,
        Ty::AssocProj { base, .. } if type_params.iter().any(|tp| tp == base) => Ty::Unknown,
        Ty::Applied(name, args) => Ty::Applied(
            name.clone(),
            args.iter()
                .map(|a| replace_type_vars_with_unknown(a, type_params))
                .collect(),
        ),
        Ty::Option(inner) => {
            Ty::Option(Box::new(replace_type_vars_with_unknown(inner, type_params)))
        }
        Ty::Result(ok, err) => Ty::Result(
            Box::new(replace_type_vars_with_unknown(ok, type_params)),
            Box::new(replace_type_vars_with_unknown(err, type_params)),
        ),
        Ty::List(item) => Ty::List(Box::new(replace_type_vars_with_unknown(item, type_params))),
        Ty::Map(k, v) => Ty::Map(
            Box::new(replace_type_vars_with_unknown(k, type_params)),
            Box::new(replace_type_vars_with_unknown(v, type_params)),
        ),
        Ty::Task(inner) => Ty::Task(Box::new(replace_type_vars_with_unknown(inner, type_params))),
        Ty::Channel(inner) => {
            Ty::Channel(Box::new(replace_type_vars_with_unknown(inner, type_params)))
        }
        Ty::Future(inner) => {
            Ty::Future(Box::new(replace_type_vars_with_unknown(inner, type_params)))
        }
        Ty::RwCell(inner) => {
            Ty::RwCell(Box::new(replace_type_vars_with_unknown(inner, type_params)))
        }
        Ty::Fn(params, ret) => Ty::Fn(
            params
                .iter()
                .map(|p| replace_type_vars_with_unknown(p, type_params))
                .collect(),
            Box::new(replace_type_vars_with_unknown(ret, type_params)),
        ),
        other => other.clone(),
    }
}

fn ty_mentions_var(ty: &Ty, var_name: &str) -> bool {
    match ty {
        Ty::TypeVar(name) => name == var_name,
        Ty::AssocProj { base, .. } => base == var_name,
        Ty::Applied(_, args) => args.iter().any(|a| ty_mentions_var(a, var_name)),
        Ty::Option(inner)
        | Ty::List(inner)
        | Ty::Task(inner)
        | Ty::Channel(inner)
        | Ty::Future(inner)
        | Ty::RwCell(inner) => {
            ty_mentions_var(inner, var_name)
        }
        Ty::Result(ok, err) => ty_mentions_var(ok, var_name) || ty_mentions_var(err, var_name),
        Ty::Map(k, v) => ty_mentions_var(k, var_name) || ty_mentions_var(v, var_name),
        Ty::Fn(params, ret) => {
            params.iter().any(|p| ty_mentions_var(p, var_name)) || ty_mentions_var(ret, var_name)
        }
        _ => false,
    }
}

fn unify_ty(
    formal: &Ty,
    actual: &Ty,
    quantified: &[String],
    subst: &mut HashMap<String, Ty>,
) {
    if *actual == Ty::Unknown {
        return;
    }
    match (formal, actual) {
        (Ty::TypeVar(name), act) if quantified.iter().any(|q| q == name) => {
            match subst.get(name) {
                None | Some(Ty::Unknown) => {
                    subst.insert(name.clone(), act.clone());
                }
                Some(prev) if prev.is_compatible(act) => {
                    let merged = merge_more_specific(prev, act);
                    subst.insert(name.clone(), merged);
                }
                _ => {}
            }
        }
        (Ty::Option(f), Ty::Option(a)) => unify_ty(f, a, quantified, subst),
        (Ty::Result(fo, fe), Ty::Result(ao, ae)) => {
            unify_ty(fo, ao, quantified, subst);
            unify_ty(fe, ae, quantified, subst);
        }
        (Ty::List(f), Ty::List(a)) => unify_ty(f, a, quantified, subst),
        (Ty::Map(fk, fv), Ty::Map(ak, av)) => {
            unify_ty(fk, ak, quantified, subst);
            unify_ty(fv, av, quantified, subst);
        }
        (Ty::Task(f), Ty::Task(a)) => unify_ty(f, a, quantified, subst),
        (Ty::Channel(f), Ty::Channel(a)) => unify_ty(f, a, quantified, subst),
        (Ty::Future(f), Ty::Future(a)) => unify_ty(f, a, quantified, subst),
        (Ty::RwCell(f), Ty::RwCell(a)) => unify_ty(f, a, quantified, subst),
        (Ty::Applied(fn1, fa), Ty::Applied(an1, aa)) if fn1 == an1 && fa.len() == aa.len() => {
            for (f, a) in fa.iter().zip(aa.iter()) {
                unify_ty(f, a, quantified, subst);
            }
        }
        (Ty::Fn(fp, fr), Ty::Fn(ap, ar)) if fp.len() == ap.len() => {
            for (f, a) in fp.iter().zip(ap.iter()) {
                unify_ty(f, a, quantified, subst);
            }
            unify_ty(fr, ar, quantified, subst);
        }
        _ => {}
    }
}

fn merge_more_specific(a: &Ty, b: &Ty) -> Ty {
    match (a, b) {
        (Ty::Unknown, other) | (other, Ty::Unknown) => other.clone(),
        (Ty::Option(x), Ty::Option(y)) => Ty::Option(Box::new(merge_more_specific(x, y))),
        (Ty::Result(ox, ex), Ty::Result(oy, ey)) => Ty::Result(
            Box::new(merge_more_specific(ox, oy)),
            Box::new(merge_more_specific(ex, ey)),
        ),
        (Ty::List(x), Ty::List(y)) => Ty::List(Box::new(merge_more_specific(x, y))),
        (Ty::Map(kx, vx), Ty::Map(ky, vy)) => Ty::Map(
            Box::new(merge_more_specific(kx, ky)),
            Box::new(merge_more_specific(vx, vy)),
        ),
        (Ty::Task(x), Ty::Task(y)) => Ty::Task(Box::new(merge_more_specific(x, y))),
        (Ty::Channel(x), Ty::Channel(y)) => Ty::Channel(Box::new(merge_more_specific(x, y))),
        (Ty::Future(x), Ty::Future(y)) => Ty::Future(Box::new(merge_more_specific(x, y))),
        (Ty::RwCell(x), Ty::RwCell(y)) => Ty::RwCell(Box::new(merge_more_specific(x, y))),
        (Ty::Applied(na, xa), Ty::Applied(nb, ya)) if na == nb && xa.len() == ya.len() => {
            Ty::Applied(
                na.clone(),
                xa.iter()
                    .zip(ya.iter())
                    .map(|(x, y)| merge_more_specific(x, y))
                    .collect(),
            )
        }
        (Ty::Fn(pa, ra), Ty::Fn(pb, rb)) if pa.len() == pb.len() => Ty::Fn(
            pa.iter()
                .zip(pb.iter())
                .map(|(x, y)| merge_more_specific(x, y))
                .collect(),
            Box::new(merge_more_specific(ra, rb)),
        ),
        _ => a.clone(),
    }
}

fn instantiate_nominal_from_subst(
    name: &str,
    type_params: &[String],
    subst: &HashMap<String, Ty>,
) -> Ty {
    if type_params.is_empty() {
        Ty::Named(name.to_string())
    } else {
        let args = type_params
            .iter()
            .map(|tp| subst.get(tp).cloned().unwrap_or(Ty::Unknown))
            .collect();
        Ty::Applied(name.to_string(), args)
    }
}

fn else_diverges(eb: &ElseBranch) -> bool {
    match eb {
        ElseBranch::Block(b) => block_diverges(b),
        ElseBranch::If(elif) => expr_diverges(elif),
    }
}

fn expr_diverges(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Break | ExprKind::Continue => true,
        ExprKind::Block(b) => block_diverges(b),
        ExprKind::If {
            then_branch,
            else_branch: Some(eb),
            ..
        } => block_diverges(then_branch) && else_diverges(eb),
        ExprKind::Match { arms, .. } => {
            !arms.is_empty() && arms.iter().all(|arm| expr_diverges(&arm.body))
        }
        _ => false,
    }
}

fn stmt_diverges(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return { .. } => true,
        Stmt::Expr { expr, .. } => expr_diverges(expr),
        _ => false,
    }
}

fn block_diverges(block: &Block) -> bool {
    block.stmts.iter().any(stmt_diverges)
        || block.tail.as_deref().is_some_and(expr_diverges)
}
