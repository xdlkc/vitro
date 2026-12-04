use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use vitro_check::LoadedProgram;
use vitro_syntax::{
    BinOp, Block, CapMethod, CapabilityDecl, ElseBranch, EnumDecl, Expr, ExprKind, FnDecl,
    ImplDecl, ImportItems, Item, Module, Param, Pattern, PatternKind, Stmt, StructDecl,
    TraitDecl, TypeAliasDecl, TypeExpr, UnaryOp, VariantKind,
};

use crate::CodegenError;
use crate::prelude::{
    BUILTIN_CAP_ASYNC_IO_BODY, BUILTIN_CAP_BITS_BODY, BUILTIN_CAP_COMPRESS_BODY,
    BUILTIN_CAP_CRYPTO_BODY, BUILTIN_CAP_ENV_BODY, BUILTIN_CAP_FFI_BODY, BUILTIN_CAP_FS_BODY,
    BUILTIN_CAP_HASH_BODY, BUILTIN_CAP_HTTP_BODY, BUILTIN_CAP_IO_BODY, BUILTIN_CAP_JSON_BODY,
    BUILTIN_CAP_LOG_BODY, BUILTIN_CAP_OTEL_BODY, BUILTIN_CAP_PG_BODY, BUILTIN_CAP_PROTO_BODY,
    BUILTIN_CAP_REGEX_BODY, BUILTIN_CAP_SQLITE_BODY, BUILTIN_CAP_SYS_BODY,
    BUILTIN_CAP_SYS_CLOCK_BODY, BUILTIN_CAP_TASK_BODY, BUILTIN_CAP_TCP_BODY, BUILTIN_CAP_TIME_BODY,
    BUILTIN_CAP_TLS_BODY, PRELUDE_HEADER, builtin_capability_methods,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum InferredTy {
    Int,
    Float,
    Bool,
    String,
    Bytes,
    ByteBuf,
    Unit,
    List(Box<InferredTy>),
    Map(Box<InferredTy>, Box<InferredTy>),
    Option(Box<InferredTy>),
    Result(Box<InferredTy>, Box<InferredTy>),
    Task(Box<InferredTy>),
    Channel(Box<InferredTy>),
    Future(Box<InferredTy>),
    CancelToken,
    AtomicInt,
    RwCell(Box<InferredTy>),
    Fn(Vec<InferredTy>, Box<InferredTy>),
    DynTrait(String),
    Named(String),
    Unknown,
}

#[derive(Clone)]
struct AliasEntry {
    decl: TypeAliasDecl,
    has_refinement: bool,
    refine_path: Option<String>,
}

pub fn emit_rust(module: &Module) -> Result<String, CodegenError> {
    let mut emitter = Emitter::new_single(module);
    emitter.emit_single_module(module)?;
    Ok(emitter.out)
}

pub struct EmittedProgramFiles {
    pub prelude_rs: String,
    pub main_rs: String,
    pub modules: Vec<(String, String)>,
}

impl EmittedProgramFiles {
    pub fn total_bytes(&self) -> usize {
        self.prelude_rs.len()
            + self.main_rs.len()
            + self
                .modules
                .iter()
                .map(|(_, content)| content.len())
                .sum::<usize>()
    }
}

pub fn emit_module_files(module: &Module) -> Result<EmittedProgramFiles, CodegenError> {
    let synthetic = LoadedProgram {
        manifest: None,
        root_dir: PathBuf::new(),
        entry_module: module.path.clone(),
        modules: vec![vitro_check::LoadedModule {
            path: module.path.clone(),
            file: String::new(),
            source: String::new(),
            module: module.clone(),
        }],
        dependencies: Vec::new(),
        import_edges: vec![Default::default()],
    };
    emit_program_files(&synthetic)
}

pub fn emit_program_files(program: &LoadedProgram) -> Result<EmittedProgramFiles, CodegenError> {
    if program.modules.is_empty() {
        return Err(CodegenError {
            message: "cannot emit Rust for empty LoadedProgram".to_string(),
        });
    }

    let entry_idx = program
        .modules
        .iter()
        .position(|m| m.path == program.entry_module)
        .unwrap_or(0);

    let mod_names: Vec<String> = program
        .modules
        .iter()
        .enumerate()
        .map(|(idx, lm)| rust_file_mod_name(idx, &lm.path))
        .collect();

    let prelude_rs = emit_prelude_rust();

    let mut modules = Vec::with_capacity(program.modules.len());
    for (idx, lm) in program.modules.iter().enumerate() {
        let mut mod_emitter =
            Emitter::new_program_module_with_indent(program, idx, mod_names.clone(), 0)?;
        mod_emitter.emit_program_module_file(&lm.module)?;
        modules.push((format!("{}.rs", mod_names[idx]), mod_emitter.out));
    }

    let mut main_rs = String::new();
    let _ = writeln!(
        main_rs,
        "// Vitro program (entry: {})",
        program.entry_module.join("::")
    );
    main_rs.push_str(
        "#![allow(\n    unused_variables,\n    dead_code,\n    unused_mut,\n    unused_parens,\n    unused_imports,\n    unused_assignments,\n    unreachable_code,\n    non_snake_case,\n    non_camel_case_types\n)]\n\n",
    );
    main_rs.push_str("extern crate vitro_prelude;\npub use vitro_prelude::*;\n\n");
    for mod_name in &mod_names {
        let _ = writeln!(main_rs, "pub mod {mod_name};");
    }
    main_rs.push('\n');

    if let Some(main_fn) = program.modules[entry_idx].module.items.iter().find_map(|i| {
        if let Item::Function(f) = i
            && f.name == "main"
        {
            Some(f)
        } else {
            None
        }
    }) {
        let entry_mod = mod_names[entry_idx].clone();
        let entry_emitter =
            Emitter::new_program_module_with_indent(program, entry_idx, mod_names, 0)?;
        let await_suffix = if main_fn.is_async { ".__vt_await()" } else { "" };
        match classify_main_return(main_fn) {
            MainReturnKind::Unit => {
                let _ = writeln!(
                    main_rs,
                    "fn main() {{\n    {entry_mod}::main(){await_suffix};\n}}"
                );
            }
            MainReturnKind::ResultUnit => {
                let ret_ty = main_fn
                    .return_type
                    .as_ref()
                    .map(|t| entry_emitter.emit_type_expr(t))
                    .unwrap_or_else(|| "Result<(), String>".to_string());
                let _ = writeln!(
                    main_rs,
                    "fn main() -> {ret_ty} {{\n    {entry_mod}::main(){await_suffix}\n}}"
                );
            }
            MainReturnKind::Other => {
                let _ = writeln!(
                    main_rs,
                    "fn main() {{\n    let _ = {entry_mod}::main(){await_suffix};\n}}"
                );
            }
        }
    }

    Ok(EmittedProgramFiles {
        prelude_rs,
        main_rs,
        modules,
    })
}

pub fn emit_program_rust(program: &LoadedProgram) -> Result<String, CodegenError> {
    if program.modules.is_empty() {
        return Err(CodegenError {
            message: "cannot emit Rust for empty LoadedProgram".to_string(),
        });
    }

    let entry_idx = program
        .modules
        .iter()
        .position(|m| m.path == program.entry_module)
        .unwrap_or(0);

    let mod_names: Vec<String> = program
        .modules
        .iter()
        .enumerate()
        .map(|(idx, lm)| rust_mod_name(idx, &lm.path))
        .collect();

    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Vitro program (entry: {})",
        program.entry_module.join("::")
    );
    out.push_str(PRELUDE_HEADER);
    out.push('\n');

    emit_program_builtin_capabilities(&mut out, program, &mod_names);

    for (idx, lm) in program.modules.iter().enumerate() {
        let mut mod_emitter = Emitter::new_program_module(program, idx, mod_names.clone())?;
        mod_emitter.emit_program_module(&lm.module)?;
        out.push_str(&mod_emitter.out);
    }

    if let Some(main_fn) = program.modules[entry_idx].module.items.iter().find_map(|i| {
        if let Item::Function(f) = i
            && f.name == "main"
        {
            Some(f)
        } else {
            None
        }
    }) {
        let entry_mod = mod_names[entry_idx].clone();
        let entry_emitter = Emitter::new_program_module(program, entry_idx, mod_names)?;
        let await_suffix = if main_fn.is_async { ".__vt_await()" } else { "" };
        match classify_main_return(main_fn) {
            MainReturnKind::Unit => {
                let _ = writeln!(out, "fn main() {{\n    {entry_mod}::main(){await_suffix};\n}}");
            }
            MainReturnKind::ResultUnit => {
                let ret_ty = main_fn
                    .return_type
                    .as_ref()
                    .map(|t| entry_emitter.emit_type_expr(t))
                    .unwrap_or_else(|| "Result<(), String>".to_string());
                let _ = writeln!(
                    out,
                    "fn main() -> {ret_ty} {{\n    {entry_mod}::main(){await_suffix}\n}}"
                );
            }
            MainReturnKind::Other => {
                let _ = writeln!(out, "fn main() {{\n    let _ = {entry_mod}::main(){await_suffix};\n}}");
            }
        }
    }

    Ok(out)
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum MainReturnKind {
    Unit,
    ResultUnit,
    Other,
}

fn classify_main_return(func: &FnDecl) -> MainReturnKind {
    match &func.return_type {
        None => MainReturnKind::Unit,
        Some(TypeExpr::Named { name, .. }) if name == "Unit" => MainReturnKind::Unit,
        Some(TypeExpr::Named { name, args, .. })
            if name == "Result"
                && args.len() == 2
                && matches!(&args[0], TypeExpr::Named { name: ok_name, .. } if ok_name == "Unit") =>
        {
            MainReturnKind::ResultUnit
        }
        Some(_) => MainReturnKind::Other,
    }
}

const BUILTIN_CAPS: [(&str, &str); 23] = [
    ("io", BUILTIN_CAP_IO_BODY),
    ("sys_clock", BUILTIN_CAP_SYS_CLOCK_BODY),
    ("fs", BUILTIN_CAP_FS_BODY),
    ("log", BUILTIN_CAP_LOG_BODY),
    ("json", BUILTIN_CAP_JSON_BODY),
    ("http", BUILTIN_CAP_HTTP_BODY),
    ("env", BUILTIN_CAP_ENV_BODY),
    ("hash", BUILTIN_CAP_HASH_BODY),
    ("task", BUILTIN_CAP_TASK_BODY),
    ("async_io", BUILTIN_CAP_ASYNC_IO_BODY),
    ("sqlite", BUILTIN_CAP_SQLITE_BODY),
    ("pg", BUILTIN_CAP_PG_BODY),
    ("bits", BUILTIN_CAP_BITS_BODY),
    ("tcp", BUILTIN_CAP_TCP_BODY),
    ("sys", BUILTIN_CAP_SYS_BODY),
    ("ffi", BUILTIN_CAP_FFI_BODY),
    ("crypto", BUILTIN_CAP_CRYPTO_BODY),
    ("tls", BUILTIN_CAP_TLS_BODY),
    ("proto", BUILTIN_CAP_PROTO_BODY),
    ("compress", BUILTIN_CAP_COMPRESS_BODY),
    ("regex", BUILTIN_CAP_REGEX_BODY),
    ("time", BUILTIN_CAP_TIME_BODY),
    ("otel", BUILTIN_CAP_OTEL_BODY),
];

pub fn emit_prelude_rust() -> String {
    let mut out = String::with_capacity(PRELUDE_HEADER.len() + 32768);
    out.push_str(PRELUDE_HEADER);
    out.push('\n');
    for (cap_name, body) in BUILTIN_CAPS {
        let _ = writeln!(out, "pub mod {} {{", safe_ident(cap_name));
        let _ = writeln!(out, "    use super::*;");
        out.push_str(body);
        out.push_str("\n}\n\n");
    }
    out
}

fn emit_program_builtin_capabilities(
    out: &mut String,
    program: &LoadedProgram,
    mod_names: &[String],
) {
    let mut custom_methods: HashMap<&str, Vec<(usize, &CapMethod)>> = HashMap::new();
    let mut seen_methods: HashSet<(&str, String)> = HashSet::new();

    for (idx, lm) in program.modules.iter().enumerate() {
        for item in &lm.module.items {
            if let Item::Capability(c) = item
                && let Some((key, _)) = BUILTIN_CAPS.iter().find(|(name, _)| *name == c.name)
            {
                let builtin = builtin_capability_methods(key).unwrap_or(&[]);
                for m in &c.methods {
                    if !builtin.contains(&m.name.as_str())
                        && seen_methods.insert((*key, m.name.clone()))
                    {
                        custom_methods.entry(*key).or_default().push((idx, m));
                    }
                }
            }
        }
    }

    for (cap_name, body) in BUILTIN_CAPS {
        let _ = writeln!(out, "pub mod {} {{", safe_ident(cap_name));
        let _ = writeln!(out, "    use super::*;");
        out.push_str(body);
        out.push('\n');
        if let Some(methods) = custom_methods.get(cap_name) {
            for (mod_idx, method) in methods {
                if let Ok(e) = Emitter::new_program_module(program, *mod_idx, mod_names.to_vec()) {
                    emit_cap_stub_method_into(out, cap_name, method, &e, 1);
                }
            }
        }
        out.push_str("}\n\n");
    }
}

fn emit_cap_stub_method_into(
    out: &mut String,
    cap_name: &str,
    method: &CapMethod,
    emitter: &Emitter,
    indent: usize,
) {
    let pad = "    ".repeat(indent);
    let params: Vec<String> = method
        .params
        .iter()
        .map(|p| format!("{}: {}", safe_ident(&p.name), emitter.emit_type_expr(&p.ty)))
        .collect();
    let ret = method
        .return_type
        .as_ref()
        .map(|t| emitter.emit_type_expr(t))
        .unwrap_or_else(|| "()".to_string());
    let _ = writeln!(
        out,
        "{pad}pub fn {}({}) -> {} {{",
        safe_ident(&method.name),
        params.join(", "),
        ret
    );
    let _ = writeln!(
        out,
        "{pad}    panic!(\"unimplemented capability `{}.{}`\");",
        cap_name, method.name
    );
    let _ = writeln!(out, "{pad}}}");
}

struct Emitter {
    out: String,
    module_idx: Option<usize>,
    indent_offset: usize,
    program_mod_names: Vec<String>,
    imported_modules: HashMap<String, usize>,
    imported_uses: Vec<String>,
    aliases: HashMap<String, AliasEntry>,
    capabilities: HashMap<String, CapabilityDecl>,
    structs: HashMap<String, StructDecl>,
    enums: HashMap<String, EnumDecl>,
    traits: HashMap<String, TraitDecl>,
    functions: HashMap<String, FnDecl>,
    scopes: Vec<HashMap<String, InferredTy>>,
    current_ret_ty: InferredTy,
    in_trait_default: bool,
    tmp_counter: usize,
}

impl Emitter {
    fn new_single(module: &Module) -> Self {
        let mut emitter = Self {
            out: String::new(),
            module_idx: None,
            indent_offset: 0,
            program_mod_names: Vec::new(),
            imported_modules: HashMap::new(),
            imported_uses: Vec::new(),
            aliases: HashMap::new(),
            capabilities: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            traits: HashMap::new(),
            functions: HashMap::new(),
            scopes: Vec::new(),
            current_ret_ty: InferredTy::Unknown,
            in_trait_default: false,
            tmp_counter: 0,
        };
        emitter.collect_local_symbols(module);
        emitter
    }

    fn new_program_module(
        program: &LoadedProgram,
        module_idx: usize,
        mod_names: Vec<String>,
    ) -> Result<Self, CodegenError> {
        Self::new_program_module_with_indent(program, module_idx, mod_names, 1)
    }

    fn new_program_module_with_indent(
        program: &LoadedProgram,
        module_idx: usize,
        mod_names: Vec<String>,
        indent_offset: usize,
    ) -> Result<Self, CodegenError> {
        let mut emitter = Self {
            out: String::new(),
            module_idx: Some(module_idx),
            indent_offset,
            program_mod_names: mod_names,
            imported_modules: HashMap::new(),
            imported_uses: Vec::new(),
            aliases: HashMap::new(),
            capabilities: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            traits: HashMap::new(),
            functions: HashMap::new(),
            scopes: Vec::new(),
            current_ret_ty: InferredTy::Unknown,
            in_trait_default: false,
            tmp_counter: 0,
        };

        let current_mod = &program.modules[module_idx].module;
        let mut seen_uses: HashSet<String> = HashSet::new();

        for item in &current_mod.items {
            let Item::Import(imp) = item else {
                continue;
            };
            let import_name = imp.path.join("::");
            let Some(target_idx) = resolve_import_index(program, module_idx, &imp.path) else {
                return Err(CodegenError {
                    message: format!("cannot resolve import `{import_name}` in codegen"),
                });
            };
            let target_rust_mod = emitter.program_mod_names[target_idx].clone();
            let target_mod = &program.modules[target_idx].module;
            let target_refined = compute_refined_aliases(target_mod);

            for t_item in &target_mod.items {
                if let Item::Trait(tr) = t_item
                    && tr.is_pub
                {
                    let use_stmt = format!(
                        "use crate::{target_rust_mod}::{} as _;",
                        safe_ident(&tr.name)
                    );
                    if seen_uses.insert(use_stmt.clone()) {
                        emitter.imported_uses.push(use_stmt);
                    }
                }
            }

            match &imp.items {
                ImportItems::Module => {
                    let mut keys = vec![import_name.clone()];
                    if let Some(short) = imp.path.last()
                        && short != &import_name
                    {
                        keys.push(short.clone());
                    }
                    for key in keys {
                        emitter.imported_modules.insert(key.clone(), target_idx);
                        for t_item in &target_mod.items {
                            match t_item {
                                Item::TypeAlias(t) if t.is_pub => {
                                    let qname = format!("{key}::{}", t.name);
                                    let has_ref = target_refined.contains(&t.name);
                                    let refine_path = has_ref.then(|| {
                                        format!(
                                            "crate::{target_rust_mod}::__vitro_refine_{}",
                                            safe_ident(&t.name)
                                        )
                                    });
                                    emitter.aliases.insert(
                                        qname,
                                        AliasEntry {
                                            decl: t.clone(),
                                            has_refinement: has_ref,
                                            refine_path,
                                        },
                                    );
                                }
                                Item::Struct(s) if s.is_pub => {
                                    emitter
                                        .structs
                                        .insert(format!("{key}::{}", s.name), s.clone());
                                }
                                Item::Enum(e) if e.is_pub => {
                                    emitter
                                        .enums
                                        .insert(format!("{key}::{}", e.name), e.clone());
                                }
                                Item::Trait(tr) if tr.is_pub => {
                                    emitter
                                        .traits
                                        .insert(format!("{key}::{}", tr.name), tr.clone());
                                    let use_stmt = format!(
                                        "use crate::{target_rust_mod}::{} as _;",
                                        safe_ident(&tr.name)
                                    );
                                    if seen_uses.insert(use_stmt.clone()) {
                                        emitter.imported_uses.push(use_stmt);
                                    }
                                }
                                Item::Function(f) if f.is_pub => {
                                    emitter
                                        .functions
                                        .insert(format!("{key}::{}", f.name), f.clone());
                                }
                                _ => {}
                            }
                        }
                    }
                }
                ImportItems::All => {
                    for t_item in &target_mod.items {
                        if let Some((name, is_pub)) = item_name_and_pub(t_item)
                            && is_pub
                            && !(matches!(t_item, Item::Function(_)) && name == "main")
                        {
                            emitter.register_imported_item(
                                t_item,
                                name,
                                &target_rust_mod,
                                &target_refined,
                                &mut seen_uses,
                            );
                        }
                    }
                }
                ImportItems::Named(names) => {
                    for name in names {
                        if let Some(t_item) = target_mod.items.iter().find(|it| {
                            item_name_and_pub(it).is_some_and(|(n, _)| n == name.as_str())
                        }) {
                            emitter.register_imported_item(
                                t_item,
                                name,
                                &target_rust_mod,
                                &target_refined,
                                &mut seen_uses,
                            );
                        }
                    }
                }
            }
        }

        emitter.collect_local_symbols(current_mod);
        Ok(emitter)
    }

    fn register_imported_item(
        &mut self,
        item: &Item,
        name: &str,
        target_rust_mod: &str,
        target_refined: &HashSet<String>,
        seen_uses: &mut HashSet<String>,
    ) {
        let is_builtin_cap =
            matches!(item, Item::Capability(c) if builtin_capability_methods(&c.name).is_some());
        if !is_builtin_cap {
            let use_stmt = format!("use crate::{target_rust_mod}::{};", safe_ident(name));
            if seen_uses.insert(use_stmt.clone()) {
                self.imported_uses.push(use_stmt);
            }
        }
        match item {
            Item::TypeAlias(t) => {
                let has_ref = target_refined.contains(&t.name);
                let refine_path = has_ref.then(|| {
                    format!(
                        "crate::{target_rust_mod}::__vitro_refine_{}",
                        safe_ident(&t.name)
                    )
                });
                self.aliases.insert(
                    t.name.clone(),
                    AliasEntry {
                        decl: t.clone(),
                        has_refinement: has_ref,
                        refine_path,
                    },
                );
            }
            Item::Struct(s) => {
                self.structs.insert(s.name.clone(), s.clone());
            }
            Item::Enum(e) => {
                self.enums.insert(e.name.clone(), e.clone());
            }
            Item::Trait(tr) => {
                self.traits.insert(tr.name.clone(), tr.clone());
            }
            Item::Function(f) => {
                self.functions.insert(f.name.clone(), f.clone());
            }
            Item::Capability(c) => {
                self.capabilities.insert(c.name.clone(), c.clone());
            }
            Item::Import(_) | Item::Impl(_) | Item::Test(_) | Item::Mock(_) => {}
        }
    }

    fn collect_local_symbols(&mut self, module: &Module) {
        let refined = compute_refined_aliases(module);
        for item in &module.items {
            match item {
                Item::TypeAlias(t) => {
                    let has_ref = refined.contains(&t.name);
                    let refine_path = has_ref.then(|| format!("__vitro_refine_{}", safe_ident(&t.name)));
                    self.aliases.insert(
                        t.name.clone(),
                        AliasEntry {
                            decl: t.clone(),
                            has_refinement: has_ref,
                            refine_path,
                        },
                    );
                }
                Item::Capability(c) => {
                    self.capabilities.insert(c.name.clone(), c.clone());
                }
                Item::Struct(s) => {
                    self.structs.insert(s.name.clone(), s.clone());
                }
                Item::Enum(e) => {
                    self.enums.insert(e.name.clone(), e.clone());
                }
                Item::Trait(tr) => {
                    self.traits.insert(tr.name.clone(), tr.clone());
                }
                Item::Function(f) => {
                    self.functions.insert(f.name.clone(), f.clone());
                }
                Item::Import(_) | Item::Impl(_) | Item::Test(_) | Item::Mock(_) => {}
            }
        }
    }

    fn pad(&self, extra: usize) -> String {
        "    ".repeat(self.indent_offset + extra)
    }

    fn fresh_var(&mut self, prefix: &str) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("{prefix}_{id}")
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn insert_local(&mut self, name: &str, ty: InferredTy) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), ty);
        }
    }

    fn lookup_local(&self, name: &str) -> Option<&InferredTy> {
        for scope in self.scopes.iter().rev() {
            if let Some(ty) = scope.get(name) {
                return Some(ty);
            }
        }
        None
    }

    fn has_local(&self, name: &str) -> bool {
        self.lookup_local(name).is_some()
    }

    fn is_capability(&self, name: &str) -> bool {
        builtin_capability_methods(name).is_some() || self.capabilities.contains_key(name)
    }

    fn is_user_defined_type(&self, name: &str) -> bool {
        self.structs.contains_key(name)
            || self.enums.contains_key(name)
            || self.aliases.contains_key(name)
    }

    fn emit_single_module(&mut self, module: &Module) -> Result<(), CodegenError> {
        let _ = writeln!(self.out, "// Vitro module: {}", module.path.join("::"));
        self.out.push_str(PRELUDE_HEADER);
        self.out.push('\n');

        self.emit_single_capability_modules(module);
        self.emit_module_items(module)?;
        Ok(())
    }

    fn emit_program_module(&mut self, module: &Module) -> Result<(), CodegenError> {
        let mod_idx = self.module_idx.expect("program module index");
        let rust_mod = self.program_mod_names[mod_idx].clone();
        let _ = writeln!(self.out, "// Vitro module: {}", module.path.join("::"));
        let _ = writeln!(self.out, "pub mod {rust_mod} {{");
        let _ = writeln!(self.out, "    use super::*;");
        for use_stmt in &self.imported_uses {
            let _ = writeln!(self.out, "    {use_stmt}");
        }
        if !self.imported_uses.is_empty() {
            self.out.push('\n');
        }

        self.emit_custom_capability_modules(module);
        self.emit_module_items(module)?;
        self.out.push_str("}\n\n");
        Ok(())
    }

    fn emit_program_module_file(&mut self, module: &Module) -> Result<(), CodegenError> {
        let _ = writeln!(self.out, "// Vitro module: {}", module.path.join("::"));
        let _ = writeln!(self.out, "use vitro_prelude::*;");
        for use_stmt in &self.imported_uses {
            let _ = writeln!(self.out, "{use_stmt}");
        }
        self.out.push('\n');

        self.emit_custom_capability_modules(module);
        self.emit_module_items(module)?;
        Ok(())
    }

    fn emit_module_items(&mut self, module: &Module) -> Result<(), CodegenError> {
        let pad = self.pad(0);
        for item in &module.items {
            match item {
                Item::Import(imp) => {
                    let _ = writeln!(self.out, "{pad}// import {}", imp.path.join("::"));
                }
                Item::Capability(_) => {}
                Item::TypeAlias(t) => self.emit_type_alias(t)?,
                Item::Struct(s) => self.emit_struct(s),
                Item::Enum(e) => self.emit_enum(e),
                Item::Trait(tr) => self.emit_trait(tr)?,
                Item::Impl(im) => self.emit_impl(im)?,
                Item::Function(f) => self.emit_function(f)?,
                Item::Test(t) => {
                    let _ = writeln!(self.out, "{pad}// test \"{}\" skipped in AOT build\n", t.name);
                }
                Item::Mock(m) => {
                    let _ = writeln!(
                        self.out,
                        "{pad}// mock `{}` skipped in AOT build\n",
                        m.capability
                    );
                }
            }
        }
        Ok(())
    }

    fn emit_single_capability_modules(&mut self, module: &Module) {
        let mut custom_caps_for_builtin: HashMap<&str, Vec<&CapabilityDecl>> = HashMap::new();
        for item in &module.items {
            if let Item::Capability(c) = item
                && let Some((key, _)) = BUILTIN_CAPS.iter().find(|(name, _)| *name == c.name)
            {
                custom_caps_for_builtin.entry(*key).or_default().push(c);
            }
        }

        for (cap_name, body) in BUILTIN_CAPS {
            let _ = writeln!(self.out, "pub mod {} {{", safe_ident(cap_name));
            let _ = writeln!(self.out, "    use super::*;");
            self.out.push_str(body);
            self.out.push('\n');
            if let Some(decls) = custom_caps_for_builtin.get(cap_name) {
                let builtin_methods = builtin_capability_methods(cap_name).unwrap_or(&[]);
                for decl in decls {
                    for method in &decl.methods {
                        if !builtin_methods.contains(&method.name.as_str()) {
                            let mut stub = String::new();
                            emit_cap_stub_method_into(&mut stub, &decl.name, method, self, 1);
                            self.out.push_str(&stub);
                        }
                    }
                }
            }
            self.out.push_str("}\n\n");
        }

        self.emit_custom_capability_modules(module);
    }

    fn emit_custom_capability_modules(&mut self, module: &Module) {
        let pad = self.pad(0);
        let mut emitted_custom = HashSet::new();
        for item in &module.items {
            if let Item::Capability(c) = item
                && builtin_capability_methods(&c.name).is_none()
                && emitted_custom.insert(c.name.clone())
            {
                let _ = writeln!(self.out, "{pad}pub mod {} {{", safe_ident(&c.name));
                let _ = writeln!(self.out, "{pad}    use super::*;");
                for method in &c.methods {
                    let mut stub = String::new();
                    emit_cap_stub_method_into(
                        &mut stub,
                        &c.name,
                        method,
                        self,
                        self.indent_offset + 1,
                    );
                    self.out.push_str(&stub);
                }
                let _ = writeln!(self.out, "{pad}}}\n");
            }
        }
    }

    fn emit_type_alias(&mut self, decl: &TypeAliasDecl) -> Result<(), CodegenError> {
        let pad = self.pad(0);
        let base_ty = self.emit_type_expr(&decl.base);
        let name = safe_ident(&decl.name);
        let tp_decl = if decl.type_params.is_empty() {
            String::new()
        } else {
            let tps: Vec<String> = decl.type_params.iter().map(|t| safe_ident(t)).collect();
            format!("<{}>", tps.join(", "))
        };
        let _ = writeln!(self.out, "{pad}pub type {name}{tp_decl} = {base_ty};");

        let has_refinement = self
            .aliases
            .get(&decl.name)
            .is_some_and(|a| a.has_refinement);
        if has_refinement {
            let fn_tps = if decl.type_params.is_empty() {
                String::new()
            } else {
                let mut bounds = vec!["Clone", "Send", "Sync", "'static"];
                if let Some(c) = &decl.constraint {
                    let ops = collect_expr_ops(c);
                    if ops.has_eq {
                        bounds.push("PartialEq");
                    }
                    if ops.has_ord {
                        bounds.push("PartialOrd");
                    }
                }
                let bound_str = bounds.join(" + ");
                let tps: Vec<String> = decl
                    .type_params
                    .iter()
                    .map(|t| format!("{}: {bound_str}", safe_ident(t)))
                    .collect();
                format!("<{}>", tps.join(", "))
            };
            let _ = writeln!(
                self.out,
                "{pad}pub fn __vitro_refine_{}{fn_tps}(v: &{base_ty}) -> bool {{",
                safe_ident(&decl.name)
            );

            let mut checks = Vec::new();
            if let TypeExpr::Named { name: base_name, .. } = &decl.base
                && let Some(base_alias) = self.aliases.get(base_name)
                && let Some(refine_path) = &base_alias.refine_path
            {
                checks.push(format!("{refine_path}(v)"));
            }
            if let Some(constraint) = &decl.constraint {
                let expr_str = self.emit_constraint_expr(constraint)?;
                checks.push(expr_str);
            }
            if checks.is_empty() {
                let _ = writeln!(self.out, "{pad}    true");
            } else {
                let _ = writeln!(self.out, "{pad}    {}", checks.join(" && "));
            }
            let _ = writeln!(self.out, "{pad}}}\n");
        } else {
            self.out.push('\n');
        }
        Ok(())
    }

    fn emit_constraint_expr(&mut self, expr: &Expr) -> Result<String, CodegenError> {
        match &expr.kind {
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let mut parts = Vec::new();
                if let Some(s) = start {
                    let s_str = self.emit_constraint_expr(s)?;
                    parts.push(format!("(*v >= {s_str})"));
                }
                if let Some(e) = end {
                    let e_str = self.emit_constraint_expr(e)?;
                    let op = if *inclusive { "<=" } else { "<" };
                    parts.push(format!("(*v {op} {e_str})"));
                }
                if parts.is_empty() {
                    Ok("true".to_string())
                } else {
                    Ok(parts.join(" && "))
                }
            }
            ExprKind::Ident(name) => {
                if name == "len" {
                    Ok("VitroLen::__vt_len(v)".to_string())
                } else if !self.functions.contains_key(name)
                    && !self.is_capability(name)
                    && !self.enums.contains_key(name)
                {
                    Ok("v.clone()".to_string())
                } else {
                    Ok(safe_ident(name))
                }
            }
            ExprKind::Binary { op, left, right } => {
                let l = self.emit_constraint_expr(left)?;
                let r = self.emit_constraint_expr(right)?;
                Ok(emit_binary_op(*op, &l, &r))
            }
            ExprKind::Unary { op, expr: inner } => {
                let inner_s = self.emit_constraint_expr(inner)?;
                match op {
                    UnaryOp::Neg => Ok(format!("(-({inner_s}))")),
                    UnaryOp::Not => Ok(format!("(!({inner_s}))")),
                }
            }
            ExprKind::MethodCall {
                receiver,
                method,
                args,
                ..
            } => {
                let r = self.emit_constraint_expr(receiver)?;
                let recv_ty = self.infer_expr_ty(receiver);
                let mut a_strs = Vec::with_capacity(args.len());
                for a in args {
                    a_strs.push(self.emit_constraint_expr(a)?);
                }
                Ok(emit_value_method_call(&r, &recv_ty, method, &a_strs))
            }
            _ => self.emit_expr(expr),
        }
    }

    fn emit_struct(&mut self, decl: &StructDecl) {
        let pad = self.pad(0);
        let has_fn = decl.fields.iter().any(|f| type_expr_contains_fn(&f.ty));
        let derive_attr = if has_fn {
            "#[derive(Clone)]"
        } else {
            "#[derive(Clone, Debug, PartialEq)]"
        };
        let _ = writeln!(self.out, "{pad}{derive_attr}");
        let tp_decl = format_type_params_plain(&decl.type_params);
        let sname = safe_ident(&decl.name);
        let _ = writeln!(self.out, "{pad}pub struct {sname}{tp_decl} {{");
        for f in &decl.fields {
            let _ = writeln!(
                self.out,
                "{pad}    pub {}: {},",
                safe_ident(&f.name),
                self.emit_type_expr(&f.ty)
            );
        }
        let _ = writeln!(self.out, "{pad}}}\n");

        if decl
            .fields
            .iter()
            .all(|f| type_expr_is_json_compatible(&f.ty))
        {
            self.emit_struct_json_impls(decl);
        }
    }

    fn emit_struct_json_impls(&mut self, decl: &StructDecl) {
        let pad = self.pad(0);
        let sname = safe_ident(&decl.name);
        let tp_use = format_type_params_plain(&decl.type_params);
        let tp_enc = format_json_impl_bounds(&decl.type_params, "crate::VitroJsonEncode");
        let tp_dec = format_json_impl_bounds(&decl.type_params, "crate::VitroJsonDecode");

        let _ = writeln!(
            self.out,
            "{pad}impl{tp_enc} crate::VitroJsonEncode for {sname}{tp_use} {{"
        );
        let _ = writeln!(
            self.out,
            "{pad}    fn __vt_to_json_val(&self) -> crate::__VtJsonVal {{"
        );
        let _ = writeln!(
            self.out,
            "{pad}        let mut __vt_j_map = std::collections::BTreeMap::new();"
        );
        for f in &decl.fields {
            let fnm = safe_ident(&f.name);
            let _ = writeln!(
                self.out,
                "{pad}        __vt_j_map.insert({}.to_string(), crate::VitroJsonEncode::__vt_to_json_val(&self.{fnm}));",
                escape_rust_string(&f.name)
            );
        }
        let _ = writeln!(
            self.out,
            "{pad}        crate::__VtJsonVal::Object(__vt_j_map)"
        );
        let _ = writeln!(self.out, "{pad}    }}");
        let _ = writeln!(self.out, "{pad}}}\n");

        let _ = writeln!(
            self.out,
            "{pad}impl{tp_dec} crate::VitroJsonDecode for {sname}{tp_use} {{"
        );
        let _ = writeln!(
            self.out,
            "{pad}    fn __vt_from_json_val(__vt_j_v: &crate::__VtJsonVal) -> Result<Self, String> {{"
        );
        let _ = writeln!(
            self.out,
            "{pad}        let crate::__VtJsonVal::Object(__vt_j_obj) = __vt_j_v else {{ return Err(format!(\"expected JSON object for `{}`: {{}}\", __vt_j_v.to_compact_string())); }};",
            decl.name
        );
        let _ = writeln!(self.out, "{pad}        Ok(Self {{");
        for f in &decl.fields {
            let fnm = safe_ident(&f.name);
            let key_lit = escape_rust_string(&f.name);
            if type_expr_is_option(&f.ty) {
                let _ = writeln!(
                    self.out,
                    "{pad}            {fnm}: match __vt_j_obj.get({key_lit}) {{ Some(__fv) => crate::VitroJsonDecode::__vt_from_json_val(__fv)?, None => None }},"
                );
            } else {
                let _ = writeln!(
                    self.out,
                    "{pad}            {fnm}: crate::VitroJsonDecode::__vt_from_json_val(__vt_j_obj.get({key_lit}).ok_or_else(|| format!(\"missing field `{}` for struct `{}`\"))?)?,",
                    f.name, decl.name
                );
            }
        }
        let _ = writeln!(self.out, "{pad}        }})");
        let _ = writeln!(self.out, "{pad}    }}");
        let _ = writeln!(self.out, "{pad}}}\n");
    }

    fn emit_enum(&mut self, decl: &EnumDecl) {
        let pad = self.pad(0);
        let has_fn = decl.variants.iter().any(|v| match &v.kind {
            VariantKind::Unit => false,
            VariantKind::Tuple(tys) => tys.iter().any(type_expr_contains_fn),
            VariantKind::Struct(fs) => fs.iter().any(|f| type_expr_contains_fn(&f.ty)),
        });
        let derive_attr = if has_fn {
            "#[derive(Clone)]"
        } else {
            "#[derive(Clone, Debug, PartialEq)]"
        };
        let _ = writeln!(self.out, "{pad}{derive_attr}");
        let tp_decl = format_type_params_plain(&decl.type_params);
        let ename = safe_ident(&decl.name);
        let _ = writeln!(self.out, "{pad}pub enum {ename}{tp_decl} {{");
        for v in &decl.variants {
            let v_name = safe_ident(&v.name);
            match &v.kind {
                VariantKind::Unit => {
                    let _ = writeln!(self.out, "{pad}    {v_name},");
                }
                VariantKind::Tuple(tys) => {
                    let ts: Vec<String> = tys.iter().map(|t| self.emit_type_expr(t)).collect();
                    let _ = writeln!(self.out, "{pad}    {v_name}({}),", ts.join(", "));
                }
                VariantKind::Struct(fields) => {
                    let _ = writeln!(self.out, "{pad}    {v_name} {{");
                    for f in fields {
                        let _ = writeln!(
                            self.out,
                            "{pad}        {}: {},",
                            safe_ident(&f.name),
                            self.emit_type_expr(&f.ty)
                        );
                    }
                    let _ = writeln!(self.out, "{pad}    }},");
                }
            }
        }
        let _ = writeln!(self.out, "{pad}}}\n");

        let json_ok = decl.variants.iter().all(|v| match &v.kind {
            VariantKind::Unit => true,
            VariantKind::Tuple(tys) => tys.iter().all(type_expr_is_json_compatible),
            VariantKind::Struct(fs) => fs.iter().all(|f| type_expr_is_json_compatible(&f.ty)),
        });
        if json_ok {
            self.emit_enum_json_impls(decl);
        }
    }

    fn emit_enum_json_impls(&mut self, decl: &EnumDecl) {
        let pad = self.pad(0);
        let ename = safe_ident(&decl.name);
        let tp_use = format_type_params_plain(&decl.type_params);
        let tp_enc = format_json_impl_bounds(&decl.type_params, "crate::VitroJsonEncode");
        let tp_dec = format_json_impl_bounds(&decl.type_params, "crate::VitroJsonDecode");

        let _ = writeln!(
            self.out,
            "{pad}impl{tp_enc} crate::VitroJsonEncode for {ename}{tp_use} {{"
        );
        let _ = writeln!(
            self.out,
            "{pad}    fn __vt_to_json_val(&self) -> crate::__VtJsonVal {{"
        );
        let _ = writeln!(self.out, "{pad}        match self {{");
        for v in &decl.variants {
            let v_ident = safe_ident(&v.name);
            let v_lit = escape_rust_string(&v.name);
            match &v.kind {
                VariantKind::Unit => {
                    let _ = writeln!(
                        self.out,
                        "{pad}            Self::{v_ident} => crate::__VtJsonVal::String({v_lit}.to_string()),"
                    );
                }
                VariantKind::Tuple(tys) => {
                    let bnames: Vec<String> =
                        (0..tys.len()).map(|i| format!("__vt_j_{i}")).collect();
                    let _ = writeln!(
                        self.out,
                        "{pad}            Self::{v_ident}({}) => {{",
                        bnames.join(", ")
                    );
                    let arr_elems: Vec<String> = bnames
                        .iter()
                        .map(|b| format!("crate::VitroJsonEncode::__vt_to_json_val({b})"))
                        .collect();
                    let _ = writeln!(
                        self.out,
                        "{pad}                let mut __m = std::collections::BTreeMap::new();"
                    );
                    let _ = writeln!(
                        self.out,
                        "{pad}                __m.insert({v_lit}.to_string(), crate::__VtJsonVal::Array(vec![{}]));",
                        arr_elems.join(", ")
                    );
                    let _ = writeln!(self.out, "{pad}                crate::__VtJsonVal::Object(__m)");
                    let _ = writeln!(self.out, "{pad}            }}");
                }
                VariantKind::Struct(fields) => {
                    let pat_fields: Vec<String> = fields
                        .iter()
                        .map(|f| format!("{}: __vt_j_{}", safe_ident(&f.name), safe_ident(&f.name)))
                        .collect();
                    let _ = writeln!(
                        self.out,
                        "{pad}            Self::{v_ident} {{ {} }} => {{",
                        pat_fields.join(", ")
                    );
                    let _ = writeln!(
                        self.out,
                        "{pad}                let mut __inner = std::collections::BTreeMap::new();"
                    );
                    for f in fields {
                        let b = format!("__vt_j_{}", safe_ident(&f.name));
                        let _ = writeln!(
                            self.out,
                            "{pad}                __inner.insert({}.to_string(), crate::VitroJsonEncode::__vt_to_json_val({b}));",
                            escape_rust_string(&f.name)
                        );
                    }
                    let _ = writeln!(
                        self.out,
                        "{pad}                let mut __m = std::collections::BTreeMap::new();"
                    );
                    let _ = writeln!(
                        self.out,
                        "{pad}                __m.insert({v_lit}.to_string(), crate::__VtJsonVal::Object(__inner));"
                    );
                    let _ = writeln!(self.out, "{pad}                crate::__VtJsonVal::Object(__m)");
                    let _ = writeln!(self.out, "{pad}            }}");
                }
            }
        }
        let _ = writeln!(self.out, "{pad}        }}");
        let _ = writeln!(self.out, "{pad}    }}");
        let _ = writeln!(self.out, "{pad}}}\n");

        let _ = writeln!(
            self.out,
            "{pad}impl{tp_dec} crate::VitroJsonDecode for {ename}{tp_use} {{"
        );
        let _ = writeln!(
            self.out,
            "{pad}    fn __vt_from_json_val(__vt_j_v: &crate::__VtJsonVal) -> Result<Self, String> {{"
        );
        let _ = writeln!(self.out, "{pad}        match __vt_j_v {{");
        let _ = writeln!(
            self.out,
            "{pad}            crate::__VtJsonVal::String(__s) => match __s.as_str() {{"
        );
        for v in &decl.variants {
            if matches!(v.kind, VariantKind::Unit) {
                let _ = writeln!(
                    self.out,
                    "{pad}                {} => Ok(Self::{}),",
                    escape_rust_string(&v.name),
                    safe_ident(&v.name)
                );
            }
        }
        let _ = writeln!(
            self.out,
            "{pad}                other => Err(format!(\"unknown unit variant `{{other}}` for enum `{}`\")),",
            decl.name
        );
        let _ = writeln!(self.out, "{pad}            }},");
        let _ = writeln!(
            self.out,
            "{pad}            crate::__VtJsonVal::Object(__obj) if __obj.len() == 1 => {{"
        );
        let _ = writeln!(
            self.out,
            "{pad}                let (__vname, __payload) = __obj.iter().next().unwrap();"
        );
        let _ = writeln!(self.out, "{pad}                match __vname.as_str() {{");
        for v in &decl.variants {
            let v_ident = safe_ident(&v.name);
            let v_lit = escape_rust_string(&v.name);
            match &v.kind {
                VariantKind::Unit => {
                    let _ = writeln!(
                        self.out,
                        "{pad}                    {v_lit} => Ok(Self::{v_ident}),"
                    );
                }
                VariantKind::Tuple(tys) => {
                    let _ = writeln!(self.out, "{pad}                    {v_lit} => {{");
                    let _ = writeln!(
                        self.out,
                        "{pad}                        let crate::__VtJsonVal::Array(__arr) = __payload else {{ return Err(\"expected array payload\".to_string()); }};"
                    );
                    let _ = writeln!(
                        self.out,
                        "{pad}                        if __arr.len() != {} {{ return Err(\"variant arity mismatch\".to_string()); }}",
                        tys.len()
                    );
                    let args_dec: Vec<String> = (0..tys.len())
                        .map(|i| format!("crate::VitroJsonDecode::__vt_from_json_val(&__arr[{i}])?"))
                        .collect();
                    let _ = writeln!(
                        self.out,
                        "{pad}                        Ok(Self::{v_ident}({}))",
                        args_dec.join(", ")
                    );
                    let _ = writeln!(self.out, "{pad}                    }}");
                }
                VariantKind::Struct(fields) => {
                    let _ = writeln!(self.out, "{pad}                    {v_lit} => {{");
                    let _ = writeln!(
                        self.out,
                        "{pad}                        let crate::__VtJsonVal::Object(__fobj) = __payload else {{ return Err(\"expected object payload\".to_string()); }};"
                    );
                    let _ = writeln!(self.out, "{pad}                        Ok(Self::{v_ident} {{");
                    for f in fields {
                        let fnm = safe_ident(&f.name);
                        let key_lit = escape_rust_string(&f.name);
                        if type_expr_is_option(&f.ty) {
                            let _ = writeln!(
                                self.out,
                                "{pad}                            {fnm}: match __fobj.get({key_lit}) {{ Some(__fv) => crate::VitroJsonDecode::__vt_from_json_val(__fv)?, None => None }},"
                            );
                        } else {
                            let _ = writeln!(
                                self.out,
                                "{pad}                            {fnm}: crate::VitroJsonDecode::__vt_from_json_val(__fobj.get({key_lit}).ok_or_else(|| format!(\"missing field `{}`\"))?)?,",
                                f.name
                            );
                        }
                    }
                    let _ = writeln!(self.out, "{pad}                        }})");
                    let _ = writeln!(self.out, "{pad}                    }}");
                }
            }
        }
        let _ = writeln!(
            self.out,
            "{pad}                    other => Err(format!(\"unknown variant `{{other}}` for enum `{}`\")),",
            decl.name
        );
        let _ = writeln!(self.out, "{pad}                }}");
        let _ = writeln!(self.out, "{pad}            }}");
        let _ = writeln!(
            self.out,
            "{pad}            _ => Err(format!(\"invalid JSON for enum `{}`\")),",
            decl.name
        );
        let _ = writeln!(self.out, "{pad}        }}");
        let _ = writeln!(self.out, "{pad}    }}");
        let _ = writeln!(self.out, "{pad}}}\n");
    }

    fn emit_trait(&mut self, decl: &TraitDecl) -> Result<(), CodegenError> {
        let pad = self.pad(0);
        let _ = writeln!(self.out, "{pad}pub trait {}: Send + Sync {{", safe_ident(&decl.name));
        for assoc in &decl.assoc_types {
            let _ = writeln!(self.out, "{pad}    type {};", safe_ident(&assoc.name));
        }
        for m in &decl.methods {
            if let Some(body) = &m.default_body {
                let synth_fn = FnDecl {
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
                };
                self.indent_offset += 1;
                self.emit_fn_impl(&synth_fn, true, true, false, Some("Self"))?;
                self.indent_offset -= 1;
                continue;
            }
            let mut params = Vec::new();
            if m.has_self {
                params.push("&self".to_string());
            }
            for p in &m.params {
                params.push(format!("{}: {}", safe_ident(&p.name), self.emit_type_expr(&p.ty)));
            }
            let inner_ret = m
                .return_type
                .as_ref()
                .map(|t| self.emit_type_expr(t))
                .unwrap_or_else(|| "()".to_string());
            let ret_str = if m.is_async {
                format!(" -> VitroFuture<{inner_ret}>")
            } else if inner_ret == "()" {
                String::new()
            } else {
                format!(" -> {inner_ret}")
            };
            let _ = writeln!(
                self.out,
                "{pad}    fn {}({}){ret_str};",
                safe_ident(&m.name),
                params.join(", ")
            );
        }
        let _ = writeln!(self.out, "{pad}}}\n");
        Ok(())
    }

    fn emit_impl(&mut self, decl: &ImplDecl) -> Result<(), CodegenError> {
        let pad = self.pad(0);
        let target_ty_str = self.emit_type_expr(&decl.target_type);
        let target_key = match &decl.target_type {
            TypeExpr::Named { name, .. } => name.rsplit("::").next().unwrap_or(name).to_string(),
            TypeExpr::Fn { .. } | TypeExpr::DynTrait { .. } => String::new(),
        };
        let is_trait_impl = decl.trait_name.is_some();
        match &decl.trait_name {
            Some(tr_segs) => {
                let tr_path = self.resolve_qualified_path(tr_segs);
                let _ = writeln!(self.out, "{pad}impl {tr_path} for {target_ty_str} {{");
            }
            None => {
                let _ = writeln!(self.out, "{pad}impl {target_ty_str} {{");
            }
        }
        self.indent_offset += 1;
        let inner_pad = self.pad(0);
        for ab in &decl.assoc_types {
            let _ = writeln!(
                self.out,
                "{inner_pad}type {} = {};",
                safe_ident(&ab.name),
                self.emit_type_expr(&ab.ty)
            );
        }
        for m in &decl.methods {
            self.emit_fn_with_mode(m, true, is_trait_impl, Some(&target_key))?;
        }
        self.indent_offset -= 1;
        let _ = writeln!(self.out, "{pad}}}\n");
        Ok(())
    }

    fn emit_function(&mut self, func: &FnDecl) -> Result<(), CodegenError> {
        self.emit_fn_with_mode(func, false, false, None)
    }

    fn emit_fn_with_mode(
        &mut self,
        func: &FnDecl,
        in_impl: bool,
        is_trait_impl: bool,
        impl_target_key: Option<&str>,
    ) -> Result<(), CodegenError> {
        self.emit_fn_impl(func, in_impl, is_trait_impl, true, impl_target_key)
    }

    fn emit_fn_impl(
        &mut self,
        func: &FnDecl,
        in_impl: bool,
        is_trait_impl: bool,
        clone_self: bool,
        impl_target_key: Option<&str>,
    ) -> Result<(), CodegenError> {
        let pad = self.pad(0);
        let is_single_mode = self.module_idx.is_none();
        let is_main = !in_impl && func.name == "main";
        let inner_ret_ty = func
            .return_type
            .as_ref()
            .map(|t| self.emit_type_expr(t))
            .unwrap_or_else(|| "()".to_string());
        let sig_ret_ty = if func.is_async {
            format!("VitroFuture<{inner_ret_ty}>")
        } else {
            inner_ret_ty.clone()
        };
        let inferred_ret = func
            .return_type
            .as_ref()
            .map(|t| self.infer_type_expr(t))
            .unwrap_or(InferredTy::Unit);

        let main_kind = classify_main_return(func);
        let is_main_result_or_unit =
            is_main && matches!(main_kind, MainReturnKind::Unit | MainReturnKind::ResultUnit);

        let rust_fn_name = if is_single_mode && is_main && (func.is_async || !is_main_result_or_unit) {
            "__vitro_user_main".to_string()
        } else {
            safe_ident(&func.name)
        };

        let tp_decl = self.format_fn_type_params(func);
        let mut params_str: Vec<String> = Vec::new();
        if func.has_self {
            params_str.push("&self".to_string());
        }
        for p in &func.params {
            params_str.push(format!("{}: {}", safe_ident(&p.name), self.emit_type_expr(&p.ty)));
        }

        let vis = if is_trait_impl || (is_single_mode && is_main && is_main_result_or_unit && !func.is_async) {
            ""
        } else {
            "pub "
        };

        if sig_ret_ty == "()" {
            let _ = writeln!(
                self.out,
                "{pad}{vis}fn {rust_fn_name}{tp_decl}({}) {{",
                params_str.join(", ")
            );
        } else {
            let _ = writeln!(
                self.out,
                "{pad}{vis}fn {rust_fn_name}{tp_decl}({}) -> {sig_ret_ty} {{",
                params_str.join(", ")
            );
        }

        let saved_ret_ty = std::mem::replace(&mut self.current_ret_ty, inferred_ret.clone());
        let saved_in_trait_default = self.in_trait_default;
        self.in_trait_default = !clone_self;

        self.push_scope();
        if func.has_self {
            if clone_self {
                let _ = writeln!(self.out, "{pad}    let __vt_self = self.clone();");
            } else {
                let _ = writeln!(self.out, "{pad}    let __vt_self = self;");
            }
            let self_ty = impl_target_key
                .filter(|k| !k.is_empty())
                .map(|k| InferredTy::Named(k.to_string()))
                .unwrap_or(InferredTy::Unknown);
            self.insert_local("self", self_ty);
        }
        for p in &func.params {
            let ty = self.infer_type_expr(&p.ty);
            self.insert_local(&p.name, ty);
        }

        for p in &func.params {
            self.emit_param_refinement_assert(p, 1);
        }

        for req in &func.requires {
            let req_str = self.emit_expr(req)?;
            let _ = writeln!(
                self.out,
                "{pad}    assert!({req_str}, \"requires contract failed in `{}`\");",
                escape_for_rust_fmt(&func.name)
            );
        }

        let ret_alias_info = func.return_type.as_ref().and_then(|t| match t {
            TypeExpr::Named { name, .. } => self
                .aliases
                .get(name)
                .and_then(|a| a.refine_path.clone().map(|rp| (name.clone(), rp))),
            TypeExpr::Fn { .. } | TypeExpr::DynTrait { .. } => None,
        });

        let needs_post_check = !func.ensures.is_empty() || ret_alias_info.is_some();
        if func.is_async {
            let _ = writeln!(self.out, "{pad}    VitroFuture::__spawn(move || {{");
            if needs_post_check {
                let _ = writeln!(
                    self.out,
                    "{pad}        let __res: {inner_ret_ty} = (|| -> {inner_ret_ty} {{"
                );
                self.emit_block_inner_expected(&func.body, 3, Some(&inferred_ret))?;
                let _ = writeln!(self.out, "{pad}        }})();");
                self.emit_post_checks(func, &inner_ret_ty, &inferred_ret, &ret_alias_info, 2)?;
                let _ = writeln!(self.out, "{pad}        __res");
            } else {
                self.emit_block_inner_expected(&func.body, 2, Some(&inferred_ret))?;
            }
            let _ = writeln!(self.out, "{pad}    }})");
        } else if needs_post_check {
            let _ = writeln!(
                self.out,
                "{pad}    let __res: {inner_ret_ty} = (|| -> {inner_ret_ty} {{"
            );
            self.emit_block_inner_expected(&func.body, 2, Some(&inferred_ret))?;
            let _ = writeln!(self.out, "{pad}    }})();");
            self.emit_post_checks(func, &inner_ret_ty, &inferred_ret, &ret_alias_info, 1)?;
            let _ = writeln!(self.out, "{pad}    __res");
        } else {
            self.emit_block_inner_expected(&func.body, 1, Some(&inferred_ret))?;
        }

        self.pop_scope();
        self.current_ret_ty = saved_ret_ty;
        self.in_trait_default = saved_in_trait_default;
        let _ = writeln!(self.out, "{pad}}}\n");

        if is_single_mode && is_main && (func.is_async || !is_main_result_or_unit) {
            if func.is_async {
                match main_kind {
                    MainReturnKind::Unit => {
                        self.out.push_str(
                            "fn main() {\n    __vitro_user_main().__vt_await();\n}\n\n",
                        );
                    }
                    MainReturnKind::ResultUnit => {
                        let _ = writeln!(
                            self.out,
                            "fn main() -> {inner_ret_ty} {{\n    __vitro_user_main().__vt_await()\n}}\n"
                        );
                    }
                    MainReturnKind::Other => {
                        self.out.push_str(
                            "fn main() {\n    let _ = __vitro_user_main().__vt_await();\n}\n\n",
                        );
                    }
                }
            } else {
                self.out
                    .push_str("fn main() {\n    let _ = __vitro_user_main();\n}\n\n");
            }
        }

        Ok(())
    }

    fn emit_post_checks(
        &mut self,
        func: &FnDecl,
        inner_ret_ty: &str,
        inferred_ret: &InferredTy,
        ret_alias_info: &Option<(String, String)>,
        extra_indent: usize,
    ) -> Result<(), CodegenError> {
        let pad = self.pad(extra_indent);
        for ens in &func.ensures {
            match &ens.kind {
                ExprKind::Closure { params, body } if params.len() == 1 => {
                    let p_name = &params[0].name;
                    self.push_scope();
                    self.insert_local(p_name, inferred_ret.clone());
                    let body_str = self.emit_expr(body)?;
                    self.pop_scope();
                    let _ = writeln!(
                        self.out,
                        "{pad}assert!((|{}: {inner_ret_ty}| {body_str})(__res.clone()), \"ensures contract failed in `{}`\");",
                        safe_ident(p_name),
                        escape_for_rust_fmt(&func.name)
                    );
                }
                _ => {
                    let ens_str = self.emit_expr(ens)?;
                    let _ = writeln!(
                        self.out,
                        "{pad}assert!({ens_str}, \"ensures contract failed in `{}`\");",
                        escape_for_rust_fmt(&func.name)
                    );
                }
            }
        }
        if let Some((alias_name, refine_path)) = ret_alias_info {
            let _ = writeln!(
                self.out,
                "{pad}assert!({refine_path}(&__res), \"refinement failed for return value of type `{}`\");",
                escape_for_rust_fmt(alias_name)
            );
        }
        Ok(())
    }

    fn emit_param_refinement_assert(&mut self, param: &Param, indent: usize) {
        if let TypeExpr::Named { name, .. } = &param.ty
            && let Some(alias) = self.aliases.get(name)
            && let Some(refine_path) = &alias.refine_path
        {
            let pad = self.pad(indent);
            let _ = writeln!(
                self.out,
                "{pad}assert!({refine_path}(&{}), \"refinement failed for parameter `{}` of type `{}`\");",
                safe_ident(&param.name),
                escape_for_rust_fmt(&param.name),
                escape_for_rust_fmt(name),
            );
        }
    }

    fn emit_block_str_expected(
        &mut self,
        block: &Block,
        indent: usize,
        tail_expected: Option<&InferredTy>,
    ) -> Result<String, CodegenError> {
        let mut buf = String::new();
        buf.push_str("{\n");
        let saved = std::mem::take(&mut self.out);
        self.emit_block_inner_expected(block, indent + 1, tail_expected)?;
        buf.push_str(&self.out);
        self.out = saved;
        let pad = self.pad(indent);
        let _ = write!(buf, "{pad}}}");
        Ok(buf)
    }

    fn emit_block_inner_expected(
        &mut self,
        block: &Block,
        indent: usize,
        tail_expected: Option<&InferredTy>,
    ) -> Result<(), CodegenError> {
        let pad = self.pad(indent);
        self.push_scope();
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let {
                    mutable,
                    name,
                    ty,
                    value,
                    ..
                } => {
                    let inferred = if let Some(t) = ty {
                        self.infer_type_expr(t)
                    } else {
                        self.infer_expr_ty(value)
                    };
                    let val_str = self.emit_expr_expected(
                        value,
                        indent,
                        ty.as_ref().map(|_| &inferred),
                    )?;
                    self.insert_local(name, inferred);
                    let mut_kw = if *mutable { "mut " } else { "" };
                    let ident = safe_ident(name);
                    if let Some(t) = ty {
                        let ty_str = self.emit_type_expr(t);
                        let _ = writeln!(self.out, "{pad}let {mut_kw}{ident}: {ty_str} = {val_str};");
                    } else {
                        let _ = writeln!(self.out, "{pad}let {mut_kw}{ident} = {val_str};");
                    }
                }
                Stmt::Assign { target, value, .. } => {
                    let t_ident = safe_ident(target);
                    let target_ty = self.lookup_local(target).cloned();
                    if let ExprKind::MethodCall {
                        receiver,
                        method,
                        type_args,
                        args,
                    } = &value.kind
                        && type_args.is_empty()
                        && matches!(&receiver.kind, ExprKind::Ident(r) if r == target)
                        && ((method == "push" && args.len() == 1)
                            || (method == "set" && args.len() == 2)
                            || (method == "remove" && args.len() == 1))
                    {
                        let push_expected = if method == "push" {
                            match &target_ty {
                                Some(InferredTy::List(elem)) => Some((**elem).clone()),
                                _ => None,
                            }
                        } else {
                            None
                        };
                        let mut arg_bindings = Vec::with_capacity(args.len());
                        for (idx, a) in args.iter().enumerate() {
                            let s = if idx == 0 {
                                self.emit_expr_expected(a, indent, push_expected.as_ref())?
                            } else {
                                self.emit_expr_with_indent(a, indent)?
                            };
                            let _ = writeln!(self.out, "{pad}let __vt_cow_arg_{idx} = {s};");
                            arg_bindings.push(format!("__vt_cow_arg_{idx}"));
                        }
                        let _ = writeln!(
                            self.out,
                            "{pad}let __vt_cow_prev = std::mem::take(&mut {t_ident});"
                        );
                        let call = match method.as_str() {
                            "push" => format!("__vt_cow_prev.__vt_push_owned({})", arg_bindings[0]),
                            "set" => format!(
                                "__vt_cow_prev.__vt_set_owned({}, {})",
                                arg_bindings[0], arg_bindings[1]
                            ),
                            "remove" => {
                                format!("__vt_cow_prev.__vt_remove_owned({})", arg_bindings[0])
                            }
                            _ => unreachable!(),
                        };
                        let _ = writeln!(self.out, "{pad}{t_ident} = {call};");
                    } else {
                        let val_str = self.emit_expr_expected(value, indent, target_ty.as_ref())?;
                        let _ = writeln!(self.out, "{pad}{t_ident} = {val_str};");
                    }
                }
                Stmt::Return { value, .. } => {
                    if let Some(expr) = value {
                        let ret_expected = self.current_ret_ty.clone();
                        let v = self.emit_expr_expected(expr, indent, Some(&ret_expected))?;
                        let _ = writeln!(self.out, "{pad}return {v};");
                    } else {
                        let _ = writeln!(self.out, "{pad}return ();");
                    }
                }
                Stmt::Mock(m) => {
                    let _ = writeln!(
                        self.out,
                        "{pad}// inline mock `{}` ignored in AOT build",
                        m.capability
                    );
                }
                Stmt::Expr { expr, .. } => {
                    let e = self.emit_expr_with_indent(expr, indent)?;
                    let _ = writeln!(self.out, "{pad}{e};");
                }
            }
        }
        if let Some(tail) = &block.tail {
            let t = self.emit_expr_expected(tail, indent, tail_expected)?;
            let _ = writeln!(self.out, "{pad}{t}");
        }
        self.pop_scope();
        Ok(())
    }

    fn emit_expr(&mut self, expr: &Expr) -> Result<String, CodegenError> {
        self.emit_expr_with_indent(expr, 1)
    }

    fn emit_expr_with_indent(
        &mut self,
        expr: &Expr,
        indent: usize,
    ) -> Result<String, CodegenError> {
        self.emit_expr_expected(expr, indent, None)
    }

    fn wrap_dyn_coercion(
        &self,
        expr_str: String,
        expr: &Expr,
        expected: Option<&InferredTy>,
    ) -> String {
        if let Some(InferredTy::DynTrait(rust_tr_path)) = expected {
            let actual = self.infer_expr_ty(expr);
            if !matches!(actual, InferredTy::DynTrait(_)) {
                return format!(
                    "(std::sync::Arc::new({expr_str}) as std::sync::Arc<dyn {rust_tr_path} + Send + Sync>)"
                );
            }
        }
        expr_str
    }

    fn emit_expr_expected(
        &mut self,
        expr: &Expr,
        indent: usize,
        expected: Option<&InferredTy>,
    ) -> Result<String, CodegenError> {
        let raw = match &expr.kind {
            ExprKind::Int(n) => Ok(format!("{n}i64")),
            ExprKind::Float(v) => {
                if v.is_nan() {
                    Ok("f64::NAN".to_string())
                } else if v.is_infinite() {
                    if v.is_sign_positive() {
                        Ok("f64::INFINITY".to_string())
                    } else {
                        Ok("f64::NEG_INFINITY".to_string())
                    }
                } else if v.fract() == 0.0 {
                    Ok(format!("{v:.1}_f64"))
                } else {
                    Ok(format!("{v}_f64"))
                }
            }
            ExprKind::String(s) => Ok(format!("{}.to_string()", escape_rust_string(s))),
            ExprKind::Bool(b) => Ok(if *b { "true" } else { "false" }.to_string()),
            ExprKind::Unit => Ok("()".to_string()),
            ExprKind::Ident(name) => {
                if self.in_trait_default && name == "self" {
                    Ok("__vt_self".to_string())
                } else if self.has_local(name) {
                    let ident = safe_ident(name);
                    if matches!(self.lookup_local(name), Some(InferredTy::Unknown) | None) {
                        Ok(format!("Clone::clone(&{ident})"))
                    } else {
                        Ok(format!("{ident}.clone()"))
                    }
                } else if name == "None" {
                    Ok("None".to_string())
                } else if self.functions.contains_key(name) {
                    Ok(format!("std::sync::Arc::new({})", safe_ident(name)))
                } else {
                    Ok(format!("Clone::clone(&{})", safe_ident(name)))
                }
            }
            ExprKind::Path(segments) => Ok(self.resolve_value_path(segments)),
            ExprKind::Binary { op, left, right } => {
                let l = self.emit_expr_with_indent(left, indent)?;
                let r = self.emit_expr_with_indent(right, indent)?;
                if *op == BinOp::Add {
                    let lt = self.infer_expr_ty(left);
                    let rt = self.infer_expr_ty(right);
                    if matches!(lt, InferredTy::Int | InferredTy::Float)
                        || matches!(rt, InferredTy::Int | InferredTy::Float)
                    {
                        return Ok(format!("({l} + {r})"));
                    }
                }
                Ok(emit_binary_op(*op, &l, &r))
            }
            ExprKind::Unary { op, expr: inner } => {
                let inner_s = self.emit_expr_with_indent(inner, indent)?;
                match op {
                    UnaryOp::Neg => Ok(format!("(-({inner_s}))")),
                    UnaryOp::Not => Ok(format!("(!({inner_s}))")),
                }
            }
            ExprKind::Call { callee, args } => {
                let param_expected: Vec<Option<InferredTy>> = match &callee.kind {
                    ExprKind::Ident(name) if !self.has_local(name) => self
                        .functions
                        .get(name)
                        .map(|f| {
                            f.params
                                .iter()
                                .map(|p| Some(self.infer_type_expr(&p.ty)))
                                .collect()
                        })
                        .unwrap_or_default(),
                    ExprKind::Path(segments) => self
                        .functions
                        .get(&segments.join("::"))
                        .or_else(|| segments.last().and_then(|s| self.functions.get(s)))
                        .map(|f| {
                            f.params
                                .iter()
                                .map(|p| Some(self.infer_type_expr(&p.ty)))
                                .collect()
                        })
                        .unwrap_or_else(|| {
                            if segments.len() == 2
                                && segments[0] == "RwCell"
                                && segments[1] == "new"
                                && !self.is_user_defined_type("RwCell")
                                && let Some(InferredTy::RwCell(inner)) = expected
                            {
                                vec![Some((**inner).clone())]
                            } else {
                                Vec::new()
                            }
                        }),
                    _ => Vec::new(),
                };
                let mut arg_strs = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    let p_exp = param_expected.get(i).and_then(|o| o.as_ref());
                    arg_strs.push(self.emit_expr_expected(a, indent, p_exp)?);
                }
                match &callee.kind {
                    ExprKind::Ident(name) => {
                        let callee_name =
                            if !self.has_local(name) && !self.functions.contains_key(name) {
                                match name.as_str() {
                                    "Ok" => "Ok".to_string(),
                                    "Err" => "Err".to_string(),
                                    "Some" => "Some".to_string(),
                                    "assert" => "__vitro_assert".to_string(),
                                    "to_string" => "__vitro_to_string".to_string(),
                                    "min" => "__vitro_min".to_string(),
                                    "max" => "__vitro_max".to_string(),
                                    "parse_int" => "__vitro_parse_int".to_string(),
                                    _ => safe_ident(name),
                                }
                            } else {
                                safe_ident(name)
                            };
                        Ok(format!("{callee_name}({})", arg_strs.join(", ")))
                    }
                    ExprKind::Path(segments) => {
                        if segments.len() == 2 && segments[0] == "Map" && segments[1] == "new" {
                            Ok("VitroMap::new()".to_string())
                        } else if segments.len() == 2
                            && segments[0] == "Channel"
                            && segments[1] == "new"
                            && !self.is_user_defined_type("Channel")
                        {
                            Ok("VitroChannel::new()".to_string())
                        } else if segments.len() == 2
                            && segments[0] == "Bytes"
                            && !self.is_user_defined_type("Bytes")
                            && matches!(
                                segments[1].as_str(),
                                "new" | "from_string" | "from_list" | "from_hex"
                            )
                        {
                            Ok(format!("VitroBytes::{}({})", segments[1], arg_strs.join(", ")))
                        } else if segments.len() == 2
                            && segments[0] == "ByteBuf"
                            && !self.is_user_defined_type("ByteBuf")
                            && matches!(segments[1].as_str(), "new" | "with_capacity")
                        {
                            Ok(format!(
                                "VitroByteBuf::{}({})",
                                segments[1],
                                arg_strs.join(", ")
                            ))
                        } else if segments.len() == 2
                            && segments[0] == "CancelToken"
                            && segments[1] == "new"
                            && !self.is_user_defined_type("CancelToken")
                        {
                            Ok("VitroCancelToken::new()".to_string())
                        } else if segments.len() == 2
                            && segments[0] == "AtomicInt"
                            && segments[1] == "new"
                            && !self.is_user_defined_type("AtomicInt")
                        {
                            Ok(format!("VitroAtomicInt::new({})", arg_strs.join(", ")))
                        } else if segments.len() == 2
                            && segments[0] == "RwCell"
                            && segments[1] == "new"
                            && !self.is_user_defined_type("RwCell")
                        {
                            Ok(format!("VitroRwCell::new({})", arg_strs.join(", ")))
                        } else {
                            let path = self.resolve_qualified_path(segments);
                            Ok(format!("{path}({})", arg_strs.join(", ")))
                        }
                    }
                    _ => {
                        let c = self.emit_expr_with_indent(callee, indent)?;
                        Ok(format!("({c})({})", arg_strs.join(", ")))
                    }
                }
            }
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
                args,
            } => {
                let recv_ty = self.infer_expr_ty(receiver);
                let first_arg_expected = if method == "push" && args.len() == 1 {
                    match &recv_ty {
                        InferredTy::List(elem) => Some((**elem).clone()),
                        InferredTy::Bytes => Some(InferredTy::Int),
                        _ => None,
                    }
                } else if method == "update" && args.len() == 1 {
                    match &recv_ty {
                        InferredTy::RwCell(inner) => Some(InferredTy::Fn(
                            vec![(**inner).clone()],
                            inner.clone(),
                        )),
                        _ => None,
                    }
                } else {
                    None
                };
                let mut arg_strs = Vec::with_capacity(args.len());
                for (idx, a) in args.iter().enumerate() {
                    if idx == 0 {
                        arg_strs.push(self.emit_expr_expected(
                            a,
                            indent,
                            first_arg_expected.as_ref(),
                        )?);
                    } else {
                        arg_strs.push(self.emit_expr_with_indent(a, indent)?);
                    }
                }
                let turbo = if type_args.is_empty() {
                    String::new()
                } else {
                    let ts: Vec<String> =
                        type_args.iter().map(|t| self.emit_type_expr(t)).collect();
                    format!("::<{}>", ts.join(", "))
                };
                if let ExprKind::Ident(cap_name) = &receiver.kind
                    && !self.has_local(cap_name)
                    && self.is_capability(cap_name)
                {
                    return Ok(self.wrap_dyn_coercion(
                        format!(
                            "{}::{}{turbo}({})",
                            safe_ident(cap_name),
                            safe_ident(method),
                            arg_strs.join(", ")
                        ),
                        expr,
                        expected,
                    ));
                }
                if let ExprKind::Path(segments) = &receiver.kind
                    && segments.len() >= 2
                {
                    let mod_key = segments[..segments.len() - 1].join("::");
                    let cap_name = segments.last().unwrap();
                    if let Some(&target_idx) = self.imported_modules.get(&mod_key) {
                        let target_mod = &self.program_mod_names[target_idx];
                        return Ok(self.wrap_dyn_coercion(
                            format!(
                                "crate::{target_mod}::{}::{}{turbo}({})",
                                safe_ident(cap_name),
                                safe_ident(method),
                                arg_strs.join(", ")
                            ),
                            expr,
                            expected,
                        ));
                    }
                }
                let recv_str = self.emit_borrow_target(receiver, indent)?;
                if matches!(recv_ty, InferredTy::Named(_) | InferredTy::DynTrait(_)) {
                    Ok(format!(
                        "({recv_str}).{}({})",
                        safe_ident(method),
                        arg_strs.join(", ")
                    ))
                } else {
                    Ok(emit_value_method_call(
                        &recv_str,
                        &recv_ty,
                        method,
                        &arg_strs,
                    ))
                }
            }
            ExprKind::Field { object, field } => {
                let obj = self.emit_borrow_target(object, indent)?;
                match &object.kind {
                    ExprKind::Ident(_) | ExprKind::Field { .. } => {
                        Ok(format!("{obj}.{}.clone()", safe_ident(field)))
                    }
                    _ => Ok(format!("({obj}).{}.clone()", safe_ident(field))),
                }
            }
            ExprKind::Index { target, index } => {
                let tgt = self.emit_borrow_target(target, indent)?;
                let idx = self.emit_expr_with_indent(index, indent)?;
                Ok(format!("VitroIndex::__vt_index(&({tgt}), {idx})"))
            }
            ExprKind::StructLit { path, fields } => {
                if path.is_empty() {
                    return Err(CodegenError {
                        message: "empty struct literal path".to_string(),
                    });
                }
                let st_decl = self
                    .structs
                    .get(&path.join("::"))
                    .or_else(|| path.last().and_then(|s| self.structs.get(s)))
                    .cloned();
                let p = self.resolve_qualified_path(path);
                let mut fs = Vec::with_capacity(fields.len());
                for f in fields {
                    let f_exp = st_decl
                        .as_ref()
                        .and_then(|st| st.fields.iter().find(|fd| fd.name == f.name))
                        .map(|fd| self.infer_type_expr(&fd.ty));
                    let v = self.emit_expr_expected(&f.value, indent, f_exp.as_ref())?;
                    fs.push(format!("{}: {v}", safe_ident(&f.name)));
                }
                Ok(format!("{p} {{ {} }}", fs.join(", ")))
            }
            ExprKind::ListLit(items) => {
                let elem_expected = match expected {
                    Some(InferredTy::List(inner)) => Some(inner.as_ref()),
                    _ => None,
                };
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    parts.push(self.emit_expr_expected(item, indent, elem_expected)?);
                }
                Ok(format!("VitroList::from_vec(vec![{}])", parts.join(", ")))
            }
            ExprKind::Try(inner) => {
                let s = self.emit_expr_with_indent(inner, indent)?;
                Ok(format!("({s})?"))
            }
            ExprKind::Await(inner) => {
                let s = self.emit_expr_with_indent(inner, indent)?;
                Ok(format!("({s}).__vt_await()"))
            }
            ExprKind::Closure { params, body } => {
                let mut bound: HashSet<String> =
                    params.iter().map(|p| p.name.clone()).collect();
                let mut captured = Vec::new();
                let mut captured_seen = HashSet::new();
                self.collect_free_locals(body, &mut bound, &mut captured, &mut captured_seen);

                let ps: Vec<String> = params
                    .iter()
                    .map(|p| match &p.ty {
                        Some(ty) => format!("{}: {}", safe_ident(&p.name), self.emit_type_expr(ty)),
                        None => safe_ident(&p.name),
                    })
                    .collect();

                self.push_scope();
                let exp_params = match expected {
                    Some(InferredTy::Fn(ps, _)) => Some(ps.as_slice()),
                    _ => None,
                };
                for (idx, p) in params.iter().enumerate() {
                    let ty = p
                        .ty
                        .as_ref()
                        .map(|t| self.infer_type_expr(t))
                        .or_else(|| exp_params.and_then(|ps| ps.get(idx).cloned()))
                        .unwrap_or(InferredTy::Unknown);
                    self.insert_local(&p.name, ty);
                }
                let b = self.emit_expr_with_indent(body, indent)?;
                self.pop_scope();

                if captured.is_empty() {
                    Ok(format!("std::sync::Arc::new(move |{}| {b})", ps.join(", ")))
                } else {
                    let clones: Vec<String> = captured
                        .iter()
                        .map(|name| {
                            let id = safe_ident(name);
                            format!("let {id} = Clone::clone(&{id});")
                        })
                        .collect();
                    Ok(format!(
                        "{{ {} std::sync::Arc::new(move |{}| {b}) }}",
                        clones.join(" "),
                        ps.join(", ")
                    ))
                }
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.emit_if_expected(cond, then_branch, else_branch.as_ref(), indent, expected),
            ExprKind::Match { scrutinee, arms } => self.emit_match(scrutinee, arms, indent),
            ExprKind::While { cond, body } => {
                let c = self.emit_expr_with_indent(cond, indent)?;
                let b = self.emit_block_str_expected(body, indent, None)?;
                Ok(format!("while {c} {b}"))
            }
            ExprKind::For { var, iter, body } => {
                let iter_str = match &iter.kind {
                    ExprKind::Range {
                        start,
                        end,
                        inclusive,
                    } => {
                        let Some(s) = start else {
                            return Err(CodegenError {
                                message: "`for` loop range must have a start bound".to_string(),
                            });
                        };
                        let s_str = self.emit_expr_with_indent(s, indent)?;
                        match end {
                            Some(e) => {
                                let e_str = self.emit_expr_with_indent(e, indent)?;
                                let op = if *inclusive { "..=" } else { ".." };
                                format!("({s_str}){op}({e_str})")
                            }
                            None => format!("({s_str}).."),
                        }
                    }
                    _ => self.emit_expr_with_indent(iter, indent)?,
                };
                let elem_ty = match self.infer_expr_ty(iter) {
                    InferredTy::List(inner) => *inner,
                    _ => InferredTy::Unknown,
                };
                self.push_scope();
                self.insert_local(var, elem_ty);
                let b = self.emit_block_str_expected(body, indent, None)?;
                self.pop_scope();
                Ok(format!("for {} in {iter_str} {b}", safe_ident(var)))
            }
            ExprKind::Break => Ok("break".to_string()),
            ExprKind::Continue => Ok("continue".to_string()),
            ExprKind::Block(blk) => self.emit_block_str_expected(blk, indent, expected),
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let s = match start {
                    Some(e) => self.emit_expr_with_indent(e, indent)?,
                    None => String::new(),
                };
                let e = match end {
                    Some(e) => self.emit_expr_with_indent(e, indent)?,
                    None => String::new(),
                };
                let op = if *inclusive { "..=" } else { ".." };
                Ok(format!("({s}{op}{e})"))
            }
        }?;
        if matches!(expr.kind, ExprKind::If { .. } | ExprKind::Block(_)) {
            Ok(raw)
        } else {
            Ok(self.wrap_dyn_coercion(raw, expr, expected))
        }
    }

    fn resolve_qualified_path(&self, segments: &[String]) -> String {
        if segments.len() == 1 && segments[0] == "Self" {
            return "Self".to_string();
        }
        if segments.len() >= 2 {
            let mod_key = segments[..segments.len() - 1].join("::");
            let item = segments.last().unwrap();
            if let Some(&target_idx) = self.imported_modules.get(&mod_key) {
                return format!(
                    "crate::{}::{}",
                    self.program_mod_names[target_idx],
                    safe_ident(item)
                );
            }
        }
        if segments.len() >= 3 {
            let mod_key = segments[..segments.len() - 2].join("::");
            let enum_name = &segments[segments.len() - 2];
            let variant_name = &segments[segments.len() - 1];
            if let Some(&target_idx) = self.imported_modules.get(&mod_key) {
                return format!(
                    "crate::{}::{}::{}",
                    self.program_mod_names[target_idx],
                    safe_ident(enum_name),
                    safe_ident(variant_name)
                );
            }
        }
        segments
            .iter()
            .map(|s| safe_ident(s))
            .collect::<Vec<_>>()
            .join("::")
    }

    fn resolve_value_path(&self, segments: &[String]) -> String {
        let resolved = self.resolve_qualified_path(segments);
        if segments.len() >= 2 {
            let mod_key = segments[..segments.len() - 1].join("::");
            let item = segments.last().unwrap();
            if self.imported_modules.contains_key(&mod_key)
                && self.functions.contains_key(&format!("{mod_key}::{item}"))
            {
                return format!("std::sync::Arc::new({resolved})");
            }
        }
        resolved
    }

    fn collect_free_locals(
        &self,
        expr: &Expr,
        bound: &mut HashSet<String>,
        out: &mut Vec<String>,
        seen: &mut HashSet<String>,
    ) {
        match &expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::String(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Path(_)
            | ExprKind::Break
            | ExprKind::Continue => {}
            ExprKind::Ident(name) => {
                if !bound.contains(name) && self.has_local(name) && seen.insert(name.clone()) {
                    out.push(name.clone());
                }
            }
            ExprKind::Binary { left, right, .. } => {
                self.collect_free_locals(left, bound, out, seen);
                self.collect_free_locals(right, bound, out, seen);
            }
            ExprKind::Unary { expr: inner, .. }
            | ExprKind::Try(inner)
            | ExprKind::Await(inner) => {
                self.collect_free_locals(inner, bound, out, seen);
            }
            ExprKind::Call { callee, args } => {
                self.collect_free_locals(callee, bound, out, seen);
                for a in args {
                    self.collect_free_locals(a, bound, out, seen);
                }
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                self.collect_free_locals(receiver, bound, out, seen);
                for a in args {
                    self.collect_free_locals(a, bound, out, seen);
                }
            }
            ExprKind::Field { object, .. } => {
                self.collect_free_locals(object, bound, out, seen);
            }
            ExprKind::Index { target, index } => {
                self.collect_free_locals(target, bound, out, seen);
                self.collect_free_locals(index, bound, out, seen);
            }
            ExprKind::StructLit { fields, .. } => {
                for f in fields {
                    self.collect_free_locals(&f.value, bound, out, seen);
                }
            }
            ExprKind::ListLit(items) => {
                for item in items {
                    self.collect_free_locals(item, bound, out, seen);
                }
            }
            ExprKind::Closure { params, body } => {
                let mut inner_bound = bound.clone();
                for p in params {
                    inner_bound.insert(p.name.clone());
                }
                self.collect_free_locals(body, &mut inner_bound, out, seen);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.collect_free_locals(cond, bound, out, seen);
                self.collect_free_locals_block(then_branch, bound, out, seen);
                if let Some(eb) = else_branch {
                    match eb {
                        ElseBranch::Block(blk) => {
                            self.collect_free_locals_block(blk, bound, out, seen);
                        }
                        ElseBranch::If(elif) => {
                            self.collect_free_locals(elif, bound, out, seen);
                        }
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.collect_free_locals(scrutinee, bound, out, seen);
                for arm in arms {
                    let mut arm_bound = bound.clone();
                    collect_pattern_bindings(&arm.pattern, &mut arm_bound);
                    self.collect_free_locals(&arm.body, &mut arm_bound, out, seen);
                }
            }
            ExprKind::While { cond, body } => {
                self.collect_free_locals(cond, bound, out, seen);
                self.collect_free_locals_block(body, bound, out, seen);
            }
            ExprKind::For { var, iter, body } => {
                self.collect_free_locals(iter, bound, out, seen);
                let mut body_bound = bound.clone();
                body_bound.insert(var.clone());
                self.collect_free_locals_block(body, &body_bound, out, seen);
            }
            ExprKind::Block(blk) => {
                self.collect_free_locals_block(blk, bound, out, seen);
            }
            ExprKind::Range { start, end, .. } => {
                if let Some(s) = start {
                    self.collect_free_locals(s, bound, out, seen);
                }
                if let Some(e) = end {
                    self.collect_free_locals(e, bound, out, seen);
                }
            }
        }
    }

    fn collect_free_locals_block(
        &self,
        block: &Block,
        bound: &HashSet<String>,
        out: &mut Vec<String>,
        seen: &mut HashSet<String>,
    ) {
        let mut cur_bound = bound.clone();
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { name, value, .. } => {
                    self.collect_free_locals(value, &mut cur_bound, out, seen);
                    cur_bound.insert(name.clone());
                }
                Stmt::Assign { value, .. } => {
                    self.collect_free_locals(value, &mut cur_bound, out, seen);
                }
                Stmt::Return { value: Some(v), .. } => {
                    self.collect_free_locals(v, &mut cur_bound, out, seen);
                }
                Stmt::Return { value: None, .. } | Stmt::Mock(_) => {}
                Stmt::Expr { expr, .. } => {
                    self.collect_free_locals(expr, &mut cur_bound, out, seen);
                }
            }
        }
        if let Some(tail) = &block.tail {
            self.collect_free_locals(tail, &mut cur_bound, out, seen);
        }
    }

    fn emit_borrow_target(&mut self, expr: &Expr, indent: usize) -> Result<String, CodegenError> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                if name == "None" && !self.has_local("None") {
                    Ok("None".to_string())
                } else {
                    Ok(safe_ident(name))
                }
            }
            ExprKind::Field { object, field } => {
                let obj = self.emit_borrow_target(object, indent)?;
                Ok(format!("{obj}.{}", safe_ident(field)))
            }
            _ => self.emit_expr_with_indent(expr, indent),
        }
    }

    fn emit_if_expected(
        &mut self,
        cond: &Expr,
        then_branch: &Block,
        else_branch: Option<&ElseBranch>,
        indent: usize,
        expected: Option<&InferredTy>,
    ) -> Result<String, CodegenError> {
        let c = self.emit_expr_with_indent(cond, indent)?;
        let then_s = self.emit_block_str_expected(then_branch, indent, expected)?;
        match else_branch {
            None => Ok(format!("if {c} {then_s}")),
            Some(ElseBranch::Block(blk)) => {
                let else_s = self.emit_block_str_expected(blk, indent, expected)?;
                Ok(format!("if {c} {then_s} else {else_s}"))
            }
            Some(ElseBranch::If(elif)) => {
                let elif_s = self.emit_expr_expected(elif, indent, expected)?;
                Ok(format!("if {c} {then_s} else {elif_s}"))
            }
        }
    }

    fn emit_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[vitro_syntax::MatchArm],
        indent: usize,
    ) -> Result<String, CodegenError> {
        let scrut_ty = self.infer_expr_ty(scrutinee);
        let has_top_string_pat = arms
            .iter()
            .any(|arm| matches!(arm.pattern.kind, PatternKind::String(_)));
        let is_string_match = scrut_ty == InferredTy::String || has_top_string_pat;

        let scrut_s = self.emit_expr_with_indent(scrutinee, indent)?;
        let pad = self.pad(indent);
        let arm_pad = self.pad(indent + 1);

        let mut out = String::new();
        if is_string_match {
            let _ = writeln!(out, "match ({scrut_s}).as_str() {{");
        } else {
            let _ = writeln!(out, "match {scrut_s} {{");
        }

        for arm in arms {
            self.push_scope();
            let mut guards = Vec::new();
            let mut rebind_str_ident: Option<String> = None;

            let pat_str = if is_string_match {
                match &arm.pattern.kind {
                    PatternKind::String(s) => escape_rust_string(s),
                    PatternKind::Wildcard => "_".to_string(),
                    PatternKind::Ident(name) => {
                        let ident = safe_ident(name);
                        self.insert_local(name, InferredTy::String);
                        rebind_str_ident = Some(ident.clone());
                        ident
                    }
                    _ => self.emit_pattern(&arm.pattern, &mut guards)?,
                }
            } else {
                self.emit_pattern(&arm.pattern, &mut guards)?
            };

            let body_s = self.emit_expr_with_indent(&arm.body, indent + 1)?;
            self.pop_scope();

            let final_body = if let Some(ident) = rebind_str_ident {
                format!("{{ let {ident} = {ident}.to_string(); {body_s} }}")
            } else {
                body_s
            };

            let guard_clause = if guards.is_empty() {
                String::new()
            } else {
                format!(" if {}", guards.join(" && "))
            };

            let _ = writeln!(out, "{arm_pad}{pat_str}{guard_clause} => {final_body},");
        }

        let _ = write!(out, "{pad}}}");
        Ok(out)
    }

    fn emit_pattern(
        &mut self,
        pat: &Pattern,
        guards: &mut Vec<String>,
    ) -> Result<String, CodegenError> {
        match &pat.kind {
            PatternKind::Wildcard => Ok("_".to_string()),
            PatternKind::Ident(name) => {
                if name == "None" && !self.has_local("None") {
                    Ok("None".to_string())
                } else {
                    self.insert_local(name, InferredTy::Unknown);
                    Ok(safe_ident(name))
                }
            }
            PatternKind::Int(n) => Ok(format!("{n}i64")),
            PatternKind::Bool(b) => Ok(if *b { "true" } else { "false" }.to_string()),
            PatternKind::String(s) => {
                let tmp = self.fresh_var("__pat_str");
                guards.push(format!("{tmp} == {}", escape_rust_string(s)));
                Ok(tmp)
            }
            PatternKind::Variant { path, args } => {
                let p = self.resolve_qualified_path(path);
                if args.is_empty() {
                    Ok(p)
                } else {
                    let mut a_strs = Vec::with_capacity(args.len());
                    for a in args {
                        a_strs.push(self.emit_pattern(a, guards)?);
                    }
                    Ok(format!("{p}({})", a_strs.join(", ")))
                }
            }
            PatternKind::StructVariant {
                path,
                fields,
                has_rest,
            } => {
                let p = self.resolve_qualified_path(path);
                let mut f_strs = Vec::with_capacity(fields.len());
                for f in fields {
                    let f_name = safe_ident(&f.name);
                    match &f.pattern {
                        Some(sub) => {
                            let sub_str = self.emit_pattern(sub, guards)?;
                            f_strs.push(format!("{f_name}: {sub_str}"));
                        }
                        None => {
                            self.insert_local(&f.name, InferredTy::Unknown);
                            f_strs.push(f_name);
                        }
                    }
                }
                if *has_rest {
                    f_strs.push("..".to_string());
                }
                Ok(format!("{p} {{ {} }}", f_strs.join(", ")))
            }
        }
    }

    fn emit_type_expr(&self, ty: &TypeExpr) -> String {
        match ty {
            TypeExpr::Fn {
                params,
                return_type,
                ..
            } => {
                let ps: Vec<String> = params.iter().map(|p| self.emit_type_expr(p)).collect();
                let ret = self.emit_type_expr(return_type);
                format!(
                    "std::sync::Arc<dyn Fn({}) -> {} + Send + Sync>",
                    ps.join(", "),
                    ret
                )
            }
            TypeExpr::DynTrait { path, .. } => {
                format!(
                    "std::sync::Arc<dyn {} + Send + Sync>",
                    self.resolve_qualified_path(path)
                )
            }
            TypeExpr::Named { name, args, .. } => match name.as_str() {
                "Int" => "i64".to_string(),
                "Float" => "f64".to_string(),
                "Bool" => "bool".to_string(),
                "String" => "String".to_string(),
                "Unit" => "()".to_string(),
                "Option" => {
                    let inner = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    format!("Option<{inner}>")
                }
                "Result" => {
                    let ok = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    let err = args
                        .get(1)
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "String".to_string());
                    format!("Result<{ok}, {err}>")
                }
                "List" => {
                    let item = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    format!("VitroList<{item}>")
                }
                "Map" => {
                    let k = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "String".to_string());
                    let v = args
                        .get(1)
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    format!("VitroMap<{k}, {v}>")
                }
                "Task" if !self.is_user_defined_type("Task") => {
                    let inner = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    format!("VitroTask<{inner}>")
                }
                "Channel" if !self.is_user_defined_type("Channel") => {
                    let inner = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    format!("VitroChannel<{inner}>")
                }
                "Future" if !self.is_user_defined_type("Future") => {
                    let inner = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    format!("VitroFuture<{inner}>")
                }
                "Bytes" if !self.is_user_defined_type("Bytes") => "VitroBytes".to_string(),
                "ByteBuf" if !self.is_user_defined_type("ByteBuf") => "VitroByteBuf".to_string(),
                "CancelToken" if !self.is_user_defined_type("CancelToken") => {
                    "VitroCancelToken".to_string()
                }
                "AtomicInt" if !self.is_user_defined_type("AtomicInt") => {
                    "VitroAtomicInt".to_string()
                }
                "RwCell" if !self.is_user_defined_type("RwCell") => {
                    let inner = args
                        .first()
                        .map(|t| self.emit_type_expr(t))
                        .unwrap_or_else(|| "()".to_string());
                    format!("VitroRwCell<{inner}>")
                }
                "Self" => "Self".to_string(),
                other => {
                    let base = if let Some((mod_key, item_name)) = other.rsplit_once("::") {
                        if let Some(&target_idx) = self.imported_modules.get(mod_key) {
                            format!(
                                "crate::{}::{}",
                                self.program_mod_names[target_idx],
                                safe_ident(item_name)
                            )
                        } else {
                            other
                                .split("::")
                                .map(|seg| {
                                    if seg == "Self" {
                                        "Self".to_string()
                                    } else {
                                        safe_ident(seg)
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join("::")
                        }
                    } else {
                        safe_ident(other)
                    };
                    if args.is_empty() {
                        base
                    } else {
                        let args_s: Vec<String> =
                            args.iter().map(|t| self.emit_type_expr(t)).collect();
                        format!("{base}<{}>", args_s.join(", "))
                    }
                }
            },
        }
    }

    fn infer_type_expr(&self, ty: &TypeExpr) -> InferredTy {
        self.infer_type_expr_inner(ty, &mut HashSet::new())
    }

    fn infer_type_expr_inner(&self, ty: &TypeExpr, visiting: &mut HashSet<String>) -> InferredTy {
        match ty {
            TypeExpr::Fn {
                params,
                return_type,
                ..
            } => {
                let ps = params
                    .iter()
                    .map(|p| self.infer_type_expr_inner(p, visiting))
                    .collect();
                let r = self.infer_type_expr_inner(return_type, visiting);
                InferredTy::Fn(ps, Box::new(r))
            }
            TypeExpr::DynTrait { path, .. } => InferredTy::DynTrait(self.resolve_qualified_path(path)),
            TypeExpr::Named { name, args, .. } => match name.as_str() {
                "Int" => InferredTy::Int,
                "Float" => InferredTy::Float,
                "Bool" => InferredTy::Bool,
                "String" => InferredTy::String,
                "Unit" => InferredTy::Unit,
                "Option" => {
                    let inner = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::Option(Box::new(inner))
                }
                "Result" => {
                    let ok = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    let err = args
                        .get(1)
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::Result(Box::new(ok), Box::new(err))
                }
                "List" => {
                    let item = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::List(Box::new(item))
                }
                "Map" => {
                    let k = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    let v = args
                        .get(1)
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::Map(Box::new(k), Box::new(v))
                }
                "Task" if !self.is_user_defined_type("Task") => {
                    let inner = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::Task(Box::new(inner))
                }
                "Channel" if !self.is_user_defined_type("Channel") => {
                    let inner = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::Channel(Box::new(inner))
                }
                "Future" if !self.is_user_defined_type("Future") => {
                    let inner = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::Future(Box::new(inner))
                }
                "Bytes" if !self.is_user_defined_type("Bytes") => InferredTy::Bytes,
                "ByteBuf" if !self.is_user_defined_type("ByteBuf") => InferredTy::ByteBuf,
                "CancelToken" if !self.is_user_defined_type("CancelToken") => {
                    InferredTy::CancelToken
                }
                "AtomicInt" if !self.is_user_defined_type("AtomicInt") => InferredTy::AtomicInt,
                "RwCell" if !self.is_user_defined_type("RwCell") => {
                    let inner = args
                        .first()
                        .map(|t| self.infer_type_expr_inner(t, visiting))
                        .unwrap_or(InferredTy::Unknown);
                    InferredTy::RwCell(Box::new(inner))
                }
                other => {
                    if let Some(alias) = self.aliases.get(other)
                        && visiting.insert(other.to_string())
                    {
                        let res = self.infer_type_expr_inner(&alias.decl.base, visiting);
                        visiting.remove(other);
                        res
                    } else {
                        InferredTy::Named(other.to_string())
                    }
                }
            },
        }
    }

    fn infer_expr_ty(&self, expr: &Expr) -> InferredTy {
        match &expr.kind {
            ExprKind::Int(_) => InferredTy::Int,
            ExprKind::Float(_) => InferredTy::Float,
            ExprKind::String(_) => InferredTy::String,
            ExprKind::Bool(_) => InferredTy::Bool,
            ExprKind::Unit => InferredTy::Unit,
            ExprKind::Ident(name) => self.lookup_local(name).cloned().unwrap_or(InferredTy::Unknown),
            ExprKind::Binary { op, left, right } => match op {
                BinOp::Add => {
                    let l = self.infer_expr_ty(left);
                    if l != InferredTy::Unknown {
                        l
                    } else {
                        self.infer_expr_ty(right)
                    }
                }
                BinOp::Eq
                | BinOp::NotEq
                | BinOp::Lt
                | BinOp::LtEq
                | BinOp::Gt
                | BinOp::GtEq
                | BinOp::And
                | BinOp::Or => InferredTy::Bool,
                _ => self.infer_expr_ty(left),
            },
            ExprKind::Call { callee, args } => match &callee.kind {
                ExprKind::Ident(name) => {
                    if !self.has_local(name) && !self.functions.contains_key(name) {
                        match name.as_str() {
                            "to_string" => InferredTy::String,
                            "min" | "max" => InferredTy::Int,
                            "parse_int" => InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            ),
                            _ => InferredTy::Unknown,
                        }
                    } else if let Some(f) = self.functions.get(name) {
                        f.return_type
                            .as_ref()
                            .map(|t| self.infer_type_expr(t))
                            .unwrap_or(InferredTy::Unit)
                    } else if let Some(InferredTy::Fn(_, ret)) = self.lookup_local(name) {
                        (**ret).clone()
                    } else {
                        InferredTy::Unknown
                    }
                }
                ExprKind::Path(segments) if segments.len() >= 2 => {
                    if segments.len() == 2
                        && segments[0] == "Channel"
                        && segments[1] == "new"
                        && !self.is_user_defined_type("Channel")
                    {
                        return InferredTy::Channel(Box::new(InferredTy::Unknown));
                    }
                    if segments.len() == 2
                        && segments[0] == "Bytes"
                        && !self.is_user_defined_type("Bytes")
                    {
                        return match segments[1].as_str() {
                            "new" | "from_string" | "from_list" => InferredTy::Bytes,
                            "from_hex" => InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            ),
                            _ => InferredTy::Unknown,
                        };
                    }
                    if segments.len() == 2
                        && segments[0] == "ByteBuf"
                        && !self.is_user_defined_type("ByteBuf")
                        && matches!(segments[1].as_str(), "new" | "with_capacity")
                    {
                        return InferredTy::ByteBuf;
                    }
                    if segments.len() == 2
                        && segments[0] == "CancelToken"
                        && segments[1] == "new"
                        && !self.is_user_defined_type("CancelToken")
                    {
                        return InferredTy::CancelToken;
                    }
                    if segments.len() == 2
                        && segments[0] == "AtomicInt"
                        && segments[1] == "new"
                        && !self.is_user_defined_type("AtomicInt")
                    {
                        return InferredTy::AtomicInt;
                    }
                    if segments.len() == 2
                        && segments[0] == "RwCell"
                        && segments[1] == "new"
                        && !self.is_user_defined_type("RwCell")
                    {
                        let inner = args
                            .first()
                            .map(|a| self.infer_expr_ty(a))
                            .unwrap_or(InferredTy::Unknown);
                        return InferredTy::RwCell(Box::new(inner));
                    }
                    let key = segments.join("::");
                    if let Some(f) = self.functions.get(&key) {
                        f.return_type
                            .as_ref()
                            .map(|t| self.infer_type_expr(t))
                            .unwrap_or(InferredTy::Unit)
                    } else {
                        InferredTy::Unknown
                    }
                }
                _ => InferredTy::Unknown,
            },
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
                args,
            } => {
                if let ExprKind::Ident(cap) = &receiver.kind
                    && !self.has_local(cap)
                {
                    match (cap.as_str(), method.as_str()) {
                        (
                            "json",
                            "stringify_str"
                            | "stringify_int"
                            | "pair"
                            | "object"
                            | "encode"
                            | "encode_pretty",
                        ) => {
                            return InferredTy::String;
                        }
                        ("json", "decode") => {
                            let inner = type_args
                                .first()
                                .map(|t| self.infer_type_expr(t))
                                .unwrap_or(InferredTy::Unknown);
                            return InferredTy::Result(
                                Box::new(inner),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("json", "parse_object") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Map(
                                    Box::new(InferredTy::String),
                                    Box::new(InferredTy::String),
                                )),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("json", "parse_list") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::List(Box::new(InferredTy::String))),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("json", "get_str" | "get_path") => {
                            return InferredTy::Option(Box::new(InferredTy::String));
                        }
                        ("json", "get_int") => {
                            return InferredTy::Option(Box::new(InferredTy::Int));
                        }
                        ("json", "get_bool") => {
                            return InferredTy::Option(Box::new(InferredTy::Bool));
                        }
                        ("json", "get_float") => {
                            return InferredTy::Option(Box::new(InferredTy::Float));
                        }
                        ("hash", "sha256") => return InferredTy::String,
                        ("env", "args") => {
                            return InferredTy::List(Box::new(InferredTy::String));
                        }
                        ("env", "get") => {
                            return InferredTy::Option(Box::new(InferredTy::String));
                        }
                        ("task", "sleep_ms") => return InferredTy::Unit,
                        ("task", "spawn") => {
                            let inner = args
                                .first()
                                .map(|a| self.infer_callable_return_ty(a))
                                .unwrap_or(InferredTy::Unknown);
                            return InferredTy::Task(Box::new(inner));
                        }
                        ("task", "parallel_map") => {
                            let inner = args
                                .get(1)
                                .map(|a| self.infer_callable_return_ty(a))
                                .unwrap_or(InferredTy::Unknown);
                            return InferredTy::List(Box::new(inner));
                        }
                        ("http", "get" | "post" | "respond_once") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::String),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("http", "request") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Map(
                                    Box::new(InferredTy::String),
                                    Box::new(InferredTy::String),
                                )),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("http", "serve") | ("sqlite" | "pg", "exec" | "exec_params") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("sqlite" | "pg", "query" | "query_params") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::List(Box::new(InferredTy::Map(
                                    Box::new(InferredTy::String),
                                    Box::new(InferredTy::String),
                                )))),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("async_io", "sleep_ms" | "yield_now") => {
                            return InferredTy::Future(Box::new(InferredTy::Unit));
                        }
                        ("async_io", "read_text" | "http_get" | "http_post") => {
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(InferredTy::String),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("async_io", "http_request") => {
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(InferredTy::Map(
                                    Box::new(InferredTy::String),
                                    Box::new(InferredTy::String),
                                )),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("async_io", "write_text") => {
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(InferredTy::Unit),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("async_io", "http_serve") => {
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("async_io", "join_all") => {
                            let inner = args
                                .first()
                                .and_then(|a| match self.infer_expr_ty(a) {
                                    InferredTy::List(elem) => match *elem {
                                        InferredTy::Future(f_inner) => Some(*f_inner),
                                        _ => None,
                                    },
                                    _ => None,
                                })
                                .unwrap_or(InferredTy::Unknown);
                            return InferredTy::Future(Box::new(InferredTy::List(Box::new(inner))));
                        }
                        ("async_io", "race") => {
                            let inner = args
                                .first()
                                .and_then(|a| match self.infer_expr_ty(a) {
                                    InferredTy::List(elem) => match *elem {
                                        InferredTy::Future(f_inner) => Some(*f_inner),
                                        _ => None,
                                    },
                                    _ => None,
                                })
                                .unwrap_or(InferredTy::Unknown);
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(inner),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("async_io", "block_on") => {
                            return args
                                .first()
                                .and_then(|a| match self.infer_expr_ty(a) {
                                    InferredTy::Future(inner) => Some(*inner),
                                    _ => None,
                                })
                                .unwrap_or(InferredTy::Unknown);
                        }
                        ("async_io", "with_timeout") => {
                            let inner = args
                                .first()
                                .and_then(|a| match self.infer_expr_ty(a) {
                                    InferredTy::Future(inner) => Some(*inner),
                                    _ => None,
                                })
                                .unwrap_or(InferredTy::Unknown);
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(inner),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("async_io", "select_index") => {
                            return InferredTy::Future(Box::new(InferredTy::Int));
                        }
                        ("bits", "and" | "or" | "xor" | "not" | "shl" | "shr") => {
                            return InferredTy::Int;
                        }
                        ("bits", "u32_be") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("bits", "put_u32_be") => return InferredTy::Bytes,
                        (
                            "tcp",
                            "listen"
                            | "accept"
                            | "connect"
                            | "write"
                            | "listen_unix"
                            | "connect_unix",
                        ) => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("tcp", "local_addr") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::String),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("tcp", "read") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("tcp", "close") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Unit),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("tcp", "accept_async" | "write_async") => {
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("tcp", "read_async") => {
                            return InferredTy::Future(Box::new(InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            )));
                        }
                        ("fs", "read_bytes" | "read_range") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("fs", "write_bytes" | "append_bytes" | "sync") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Unit),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("sys", "pid") => return InferredTy::Int,
                        ("sys", "install_signal_trap") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Unit),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("sys", "signal_triggered") => return InferredTy::Bool,
                        ("ffi", "call_c") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("ffi", "exec_plugin" | "call_c_bytes") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("crypto", "hmac_sha256") => return InferredTy::Bytes,
                        (
                            "crypto",
                            "hmac_sha256_hex" | "base64_encode" | "base64url_encode",
                        ) => {
                            return InferredTy::String;
                        }
                        ("crypto", "constant_time_eq") => return InferredTy::Bool,
                        (
                            "crypto",
                            "base64_decode"
                            | "base64url_decode"
                            | "aead_encrypt"
                            | "aead_decrypt"
                            | "random_bytes",
                        ) => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("crypto", "jwt_sign_hs256" | "jwt_verify_hs256") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::String),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("tls", "connect" | "connect_mtls" | "write") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("tls", "read") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("tls", "close") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Unit),
                                Box::new(InferredTy::String),
                            );
                        }
                        (
                            "proto",
                            "encode_varint"
                            | "encode_field_varint"
                            | "encode_field_bytes"
                            | "encode_field_string"
                            | "grpc_frame"
                            | "ws_encode_frame",
                        ) => return InferredTy::Bytes,
                        ("proto", "decode_varint") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::List(Box::new(InferredTy::Int))),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("proto", "decode_fields") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Map(
                                    Box::new(InferredTy::String),
                                    Box::new(InferredTy::List(Box::new(InferredTy::Bytes))),
                                )),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("proto", "grpc_unframe") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("proto", "ws_decode_frame") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Map(
                                    Box::new(InferredTy::String),
                                    Box::new(InferredTy::String),
                                )),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("compress", "lz4_compress") => return InferredTy::Bytes,
                        ("compress", "lz4_decompress") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bytes),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("compress", "crc32") => return InferredTy::Int,
                        ("regex", "is_match") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Bool),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("regex", "find") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Option(Box::new(InferredTy::String))),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("regex", "find_all") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::List(Box::new(InferredTy::String))),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("regex", "replace_all") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::String),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("time", "format_rfc3339") => return InferredTy::String,
                        ("time", "parse_rfc3339") => {
                            return InferredTy::Result(
                                Box::new(InferredTy::Int),
                                Box::new(InferredTy::String),
                            );
                        }
                        ("time", "add_ms" | "diff_ms") => return InferredTy::Int,
                        ("otel", "span_start") => return InferredTy::Int,
                        ("otel", "span_end" | "metric_inc" | "metric_gauge") => {
                            return InferredTy::Unit;
                        }
                        ("otel", "export_json") => return InferredTy::String,
                        _ => {}
                    }
                    if let Some(c) = self.capabilities.get(cap)
                        && let Some(m) = c.methods.iter().find(|m| m.name == *method)
                    {
                        return m
                            .return_type
                            .as_ref()
                            .map(|t| self.infer_type_expr(t))
                            .unwrap_or(InferredTy::Unit);
                    }
                }
                match method.as_str() {
                    "trim" | "to_upper" | "to_lower" | "replace" | "to_hex" => InferredTy::String,
                    "join" if args.len() == 1 => InferredTy::String,
                    "join" if args.is_empty() => {
                        let inner = match self.infer_expr_ty(receiver) {
                            InferredTy::Task(t) => *t,
                            _ => InferredTy::Unknown,
                        };
                        InferredTy::Result(Box::new(inner), Box::new(InferredTy::String))
                    }
                    "send" => InferredTy::Result(
                        Box::new(InferredTy::Unit),
                        Box::new(InferredTy::String),
                    ),
                    "recv" | "try_recv" | "recv_timeout" => {
                        let inner = match self.infer_expr_ty(receiver) {
                            InferredTy::Channel(t) => *t,
                            _ => InferredTy::Unknown,
                        };
                        InferredTy::Option(Box::new(inner))
                    }
                    "close" | "cancel" | "store" | "write" | "write_bytes" | "write_string"
                    | "write_u8" | "write_u32_be" | "clear" => InferredTy::Unit,
                    "split" => InferredTy::List(Box::new(InferredTy::String)),
                    "filter" => self.infer_expr_ty(receiver),
                    "len" | "load" | "fetch_add" => InferredTy::Int,
                    "is_empty"
                    | "contains"
                    | "starts_with"
                    | "contains_key"
                    | "is_ready"
                    | "is_cancelled"
                    | "compare_exchange" => InferredTy::Bool,
                    "slice" | "concat" | "freeze" => InferredTy::Bytes,
                    "push" => match self.infer_expr_ty(receiver) {
                        InferredTy::Bytes => InferredTy::Bytes,
                        other => other,
                    },
                    "to_string" => InferredTy::Result(
                        Box::new(InferredTy::String),
                        Box::new(InferredTy::String),
                    ),
                    "to_list" => InferredTy::List(Box::new(InferredTy::Int)),
                    "find" => InferredTy::Option(Box::new(InferredTy::Int)),
                    "child" => InferredTy::CancelToken,
                    "read" | "update" => match self.infer_expr_ty(receiver) {
                        InferredTy::RwCell(inner) => *inner,
                        _ => InferredTy::Unknown,
                    },
                    "get" => match self.infer_expr_ty(receiver) {
                        InferredTy::Bytes => InferredTy::Option(Box::new(InferredTy::Int)),
                        InferredTy::List(inner) | InferredTy::Map(_, inner) => {
                            InferredTy::Option(inner)
                        }
                        _ => InferredTy::Unknown,
                    },
                    _ => InferredTy::Unknown,
                }
            }
            ExprKind::ListLit(items) => {
                let inner = items
                    .first()
                    .map(|e| self.infer_expr_ty(e))
                    .unwrap_or(InferredTy::Unknown);
                InferredTy::List(Box::new(inner))
            }
            ExprKind::Field { object, field } => {
                if let InferredTy::Named(struct_name) = self.infer_expr_ty(object)
                    && let Some(st) = self.structs.get(&struct_name)
                    && let Some(f) = st.fields.iter().find(|f| f.name == *field)
                {
                    return self.infer_type_expr(&f.ty);
                }
                InferredTy::Unknown
            }
            ExprKind::Try(inner) => match self.infer_expr_ty(inner) {
                InferredTy::Result(ok, _) => *ok,
                InferredTy::Option(v) => *v,
                _ => InferredTy::Unknown,
            },
            ExprKind::Await(inner) => match self.infer_expr_ty(inner) {
                InferredTy::Future(t) => *t,
                _ => InferredTy::Unknown,
            },
            ExprKind::StructLit { path, .. } => InferredTy::Named(path.join("::")),
            _ => InferredTy::Unknown,
        }
    }

    fn infer_callable_return_ty(&self, expr: &Expr) -> InferredTy {
        match &expr.kind {
            ExprKind::Closure { body, .. } => self.infer_expr_ty(body),
            ExprKind::Ident(name) => {
                if let Some(InferredTy::Fn(_, ret)) = self.lookup_local(name) {
                    (**ret).clone()
                } else if let Some(f) = self.functions.get(name) {
                    f.return_type
                        .as_ref()
                        .map(|t| self.infer_type_expr(t))
                        .unwrap_or(InferredTy::Unit)
                } else {
                    InferredTy::Unknown
                }
            }
            ExprKind::Path(segments) if segments.len() >= 2 => {
                let key = segments.join("::");
                if let Some(f) = self.functions.get(&key) {
                    f.return_type
                        .as_ref()
                        .map(|t| self.infer_type_expr(t))
                        .unwrap_or(InferredTy::Unit)
                } else {
                    InferredTy::Unknown
                }
            }
            _ => InferredTy::Unknown,
        }
    }
}

fn item_name_and_pub(item: &Item) -> Option<(&str, bool)> {
    match item {
        Item::Capability(c) => Some((&c.name, c.is_pub)),
        Item::TypeAlias(t) => Some((&t.name, t.is_pub)),
        Item::Struct(s) => Some((&s.name, s.is_pub)),
        Item::Enum(e) => Some((&e.name, e.is_pub)),
        Item::Trait(tr) => Some((&tr.name, tr.is_pub)),
        Item::Function(f) => Some((&f.name, f.is_pub)),
        Item::Import(_) | Item::Impl(_) | Item::Test(_) | Item::Mock(_) => None,
    }
}

fn compute_refined_aliases(module: &Module) -> HashSet<String> {
    let mut raw: HashMap<&str, &TypeAliasDecl> = HashMap::new();
    for item in &module.items {
        if let Item::TypeAlias(t) = item {
            raw.insert(&t.name, t);
        }
    }
    let mut refined = HashSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for (name, decl) in &raw {
            if refined.contains(*name) {
                continue;
            }
            let base_refined = match &decl.base {
                TypeExpr::Named { name: bn, .. } => refined.contains(bn.as_str()),
                TypeExpr::Fn { .. } | TypeExpr::DynTrait { .. } => false,
            };
            if decl.constraint.is_some() || base_refined {
                refined.insert((*name).to_string());
                changed = true;
            }
        }
    }
    refined
}

fn type_expr_contains_fn(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Fn { .. } | TypeExpr::DynTrait { .. } => true,
        TypeExpr::Named { args, .. } => args.iter().any(type_expr_contains_fn),
    }
}

fn format_type_params_plain(type_params: &[String]) -> String {
    if type_params.is_empty() {
        String::new()
    } else {
        let tps: Vec<String> = type_params.iter().map(|t| safe_ident(t)).collect();
        format!("<{}>", tps.join(", "))
    }
}

#[derive(Default)]
struct ExprOps {
    has_eq: bool,
    has_ord: bool,
}

fn collect_expr_ops(expr: &Expr) -> ExprOps {
    let mut ops = ExprOps::default();
    walk_expr_ops(expr, &mut ops);
    ops
}

fn walk_expr_ops(expr: &Expr, ops: &mut ExprOps) {
    match &expr.kind {
        ExprKind::Binary { op, left, right } => {
            match op {
                BinOp::Eq | BinOp::NotEq => ops.has_eq = true,
                BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => ops.has_ord = true,
                _ => {}
            }
            walk_expr_ops(left, ops);
            walk_expr_ops(right, ops);
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Try(inner)
        | ExprKind::Await(inner) => {
            walk_expr_ops(inner, ops);
        }
        ExprKind::Call { callee, args } => {
            walk_expr_ops(callee, ops);
            for a in args {
                walk_expr_ops(a, ops);
            }
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            walk_expr_ops(receiver, ops);
            for a in args {
                walk_expr_ops(a, ops);
            }
        }
        ExprKind::Field { object, .. } => walk_expr_ops(object, ops),
        ExprKind::Index { target, index } => {
            walk_expr_ops(target, ops);
            walk_expr_ops(index, ops);
        }
        ExprKind::StructLit { fields, .. } => {
            for f in fields {
                walk_expr_ops(&f.value, ops);
            }
        }
        ExprKind::ListLit(items) => {
            for item in items {
                walk_expr_ops(item, ops);
            }
        }
        ExprKind::Closure { body, .. } => walk_expr_ops(body, ops),
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            walk_expr_ops(cond, ops);
            walk_block_ops(then_branch, ops);
            if let Some(eb) = else_branch {
                match eb {
                    ElseBranch::Block(blk) => walk_block_ops(blk, ops),
                    ElseBranch::If(elif) => walk_expr_ops(elif, ops),
                }
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            walk_expr_ops(scrutinee, ops);
            for arm in arms {
                walk_expr_ops(&arm.body, ops);
            }
        }
        ExprKind::While { cond, body } => {
            walk_expr_ops(cond, ops);
            walk_block_ops(body, ops);
        }
        ExprKind::For { iter, body, .. } => {
            walk_expr_ops(iter, ops);
            walk_block_ops(body, ops);
        }
        ExprKind::Block(blk) => walk_block_ops(blk, ops),
        ExprKind::Range { start, end, .. } => {
            if let Some(s) = start {
                walk_expr_ops(s, ops);
            }
            if let Some(e) = end {
                walk_expr_ops(e, ops);
            }
        }
        _ => {}
    }
}

fn walk_block_ops(block: &Block, ops: &mut ExprOps) {
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } => walk_expr_ops(value, ops),
            Stmt::Return { value: Some(v), .. } => walk_expr_ops(v, ops),
            Stmt::Expr { expr, .. } => walk_expr_ops(expr, ops),
            Stmt::Return { value: None, .. } | Stmt::Mock(_) => {}
        }
    }
    if let Some(tail) = &block.tail {
        walk_expr_ops(tail, ops);
    }
}

fn collect_map_key_params(ty: &TypeExpr, type_params: &[String], out: &mut HashSet<String>) {
    match ty {
        TypeExpr::Fn {
            params,
            return_type,
            ..
        } => {
            for p in params {
                collect_map_key_params(p, type_params, out);
            }
            collect_map_key_params(return_type, type_params, out);
        }
        TypeExpr::DynTrait { .. } => {}
        TypeExpr::Named { name, args, .. } => {
            if name == "Map"
                && let Some(TypeExpr::Named { name: key_name, .. }) = args.first()
                && type_params.contains(key_name)
            {
                out.insert(key_name.clone());
            }
            for a in args {
                collect_map_key_params(a, type_params, out);
            }
        }
    }
}

impl Emitter {
    fn format_fn_type_params(&self, func: &FnDecl) -> String {
        if func.type_params.is_empty() {
            return String::new();
        }
        let mut ops = ExprOps::default();
        walk_block_ops(&func.body, &mut ops);
        for req in &func.requires {
            walk_expr_ops(req, &mut ops);
        }
        for ens in &func.ensures {
            walk_expr_ops(ens, &mut ops);
        }

        let mut map_keys = HashSet::new();
        for p in &func.params {
            collect_map_key_params(&p.ty, &func.type_params, &mut map_keys);
        }
        if let Some(rt) = &func.return_type {
            collect_map_key_params(rt, &func.type_params, &mut map_keys);
        }

        let parts: Vec<String> = func
            .type_params
            .iter()
            .map(|tp| {
                let mut bounds = vec![
                    "Clone".to_string(),
                    "Send".to_string(),
                    "Sync".to_string(),
                    "'static".to_string(),
                ];
                if ops.has_eq {
                    bounds.push("PartialEq".to_string());
                }
                if ops.has_ord {
                    bounds.push("PartialOrd".to_string());
                }
                if map_keys.contains(tp) {
                    bounds.push("Ord".to_string());
                }
                if let Some(tb) = func.type_bounds.iter().find(|b| &b.param == tp) {
                    for tr_segs in &tb.traits {
                        let resolved = self.resolve_qualified_path(tr_segs);
                        if !bounds.contains(&resolved) {
                            bounds.push(resolved);
                        }
                    }
                }
                format!("{}: {}", safe_ident(tp), bounds.join(" + "))
            })
            .collect();
        format!("<{}>", parts.join(", "))
    }
}

fn collect_pattern_bindings(pat: &Pattern, bound: &mut HashSet<String>) {
    match &pat.kind {
        PatternKind::Ident(name) => {
            if name != "None" {
                bound.insert(name.clone());
            }
        }
        PatternKind::Variant { args, .. } => {
            for a in args {
                collect_pattern_bindings(a, bound);
            }
        }
        PatternKind::StructVariant { fields, .. } => {
            for f in fields {
                match &f.pattern {
                    Some(sub) => collect_pattern_bindings(sub, bound),
                    None => {
                        bound.insert(f.name.clone());
                    }
                }
            }
        }
        PatternKind::Wildcard
        | PatternKind::Int(_)
        | PatternKind::Bool(_)
        | PatternKind::String(_) => {}
    }
}

fn rust_mod_name(idx: usize, path: &[String]) -> String {
    if path.is_empty() {
        return format!("__vt_mod_{idx}");
    }
    let slug: String = path
        .join("__")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    format!("__vt_mod_{idx}_{slug}")
}

fn rust_file_mod_name(idx: usize, path: &[String]) -> String {
    if path.is_empty() {
        return format!("m_{idx}");
    }
    let slug: String = path
        .join("__")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    format!("m_{idx}_{slug}")
}

fn resolve_import_index(
    program: &LoadedProgram,
    importer_idx: usize,
    import_path: &[String],
) -> Option<usize> {
    let mut roots = Vec::new();
    if program.manifest.is_some() {
        let src_dir = program.root_dir.join("src");
        if src_dir.is_dir() {
            roots.push(src_dir);
        }
    }
    if let Some(entry) = program.modules.first() {
        let entry_path = Path::new(&entry.file);
        if let Some(parent) = entry_path.parent()
            && !parent.as_os_str().is_empty()
            && !roots.iter().any(|r| same_dir(r, parent))
        {
            roots.push(parent.to_path_buf());
        }
    }
    if !roots.iter().any(|r| same_dir(r, &program.root_dir)) {
        roots.push(program.root_dir.clone());
    }

    let entry_prefix = program.entry_module.first().map(String::as_str);
    let importer_dir = program
        .modules
        .get(importer_idx)
        .and_then(|m| Path::new(&m.file).parent())
        .filter(|p| !p.as_os_str().is_empty());

    if let Some(resolved_file) = resolve_import_file(
        import_path,
        &roots,
        importer_dir,
        program.manifest.as_ref(),
        entry_prefix,
    ) {
        let target_canon = canonical_or_raw(&resolved_file);
        if let Some(idx) = program
            .modules
            .iter()
            .position(|m| canonical_or_raw(Path::new(&m.file)) == target_canon)
        {
            return Some(idx);
        }
    }

    if let Some(idx) = program.modules.iter().position(|m| m.path == import_path) {
        return Some(idx);
    }
    if let Some(manifest) = &program.manifest
        && import_path.len() > 1
        && import_path[0] == manifest.name
        && let Some(idx) = program
            .modules
            .iter()
            .position(|m| m.path == import_path[1..])
    {
        return Some(idx);
    }
    None
}

fn resolve_import_file(
    import_path: &[String],
    search_roots: &[PathBuf],
    current_dir: Option<&Path>,
    manifest: Option<&vitro_check::Manifest>,
    entry_prefix: Option<&str>,
) -> Option<PathBuf> {
    if import_path.is_empty() {
        return None;
    }

    let mut roots: Vec<&Path> = search_roots.iter().map(PathBuf::as_path).collect();
    if let Some(cur) = current_dir
        && !roots.iter().any(|r| same_dir(r, cur))
    {
        roots.push(cur);
    }

    let mut candidate_slices: Vec<&[String]> = vec![import_path];
    if let Some(m) = manifest
        && import_path.len() > 1
        && import_path[0] == m.name
    {
        candidate_slices.push(&import_path[1..]);
    }
    if let Some(prefix) = entry_prefix
        && import_path.len() > 1
        && import_path[0] == prefix
        && manifest.is_none_or(|m| m.name != prefix)
    {
        candidate_slices.push(&import_path[1..]);
    }

    for slice in candidate_slices {
        for root in &roots {
            if let Some(found) = check_slice_under_root(root, slice) {
                return Some(found);
            }
        }
    }

    None
}

fn check_slice_under_root(root: &Path, segments: &[String]) -> Option<PathBuf> {
    if segments.is_empty() {
        return None;
    }
    let mut file_candidate = root.to_path_buf();
    for (idx, seg) in segments.iter().enumerate() {
        if idx + 1 == segments.len() {
            file_candidate.push(format!("{seg}.vt"));
        } else {
            file_candidate.push(seg);
        }
    }
    if file_candidate.is_file() {
        return Some(file_candidate);
    }

    let mut mod_candidate = root.to_path_buf();
    for seg in segments {
        mod_candidate.push(seg);
    }
    mod_candidate.push("mod.vt");
    if mod_candidate.is_file() {
        return Some(mod_candidate);
    }

    None
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    canonical_or_raw(a) == canonical_or_raw(b)
}

fn emit_binary_op(op: BinOp, l: &str, r: &str) -> String {
    match op {
        BinOp::Add => format!("VitroAdd::__vt_add({l}, {r})"),
        BinOp::Sub => format!("({l} - {r})"),
        BinOp::Mul => format!("({l} * {r})"),
        BinOp::Div => format!("({l} / {r})"),
        BinOp::Rem => format!("({l} % {r})"),
        BinOp::Eq => format!("({l} == {r})"),
        BinOp::NotEq => format!("({l} != {r})"),
        BinOp::Lt => format!("({l} < {r})"),
        BinOp::LtEq => format!("({l} <= {r})"),
        BinOp::Gt => format!("({l} > {r})"),
        BinOp::GtEq => format!("({l} >= {r})"),
        BinOp::And => format!("({l} && {r})"),
        BinOp::Or => format!("({l} || {r})"),
    }
}

fn emit_value_method_call(
    recv: &str,
    recv_ty: &InferredTy,
    method: &str,
    args: &[String],
) -> String {
    match method {
        "len" => format!("VitroLen::__vt_len(&({recv}))"),
        "get" if args.len() == 1 => format!("VitroGet::__vt_get(&({recv}), {})", args[0]),
        "is_empty" if args.is_empty() => format!("({recv}).is_empty()"),
        "push" if args.len() == 1 => match recv_ty {
            InferredTy::Bytes => format!("({recv}).push({})", args[0]),
            InferredTy::List(_) => format!("__vt_list_push(&({recv}), {})", args[0]),
            _ => format!("VitroPush::__vt_push(&({recv}), {})", args[0]),
        },
        "map" if args.len() == 1 => format!("__vt_list_map(&({recv}), {})", args[0]),
        "filter" if args.len() == 1 => format!("__vt_list_filter(&({recv}), {})", args[0]),
        "fold" if args.len() == 2 => {
            format!("__vt_list_fold(&({recv}), {}, {})", args[0], args[1])
        }
        "join" if args.len() == 1 => format!("__vt_list_join(&({recv}), {})", args[0]),
        "set" if args.len() == 2 => {
            format!("__vt_map_set(&({recv}), {}, {})", args[0], args[1])
        }
        "remove" if args.len() == 1 => format!("__vt_map_remove(&({recv}), {})", args[0]),
        "contains_key" if args.len() == 1 => {
            format!("({recv}).contains_key(&({}))", args[0])
        }
        "contains" if args.len() == 1 => {
            format!("({recv}).contains(({}).as_str())", args[0])
        }
        "starts_with" if args.len() == 1 => match recv_ty {
            InferredTy::Bytes => format!("({recv}).starts_with({})", args[0]),
            InferredTy::String => format!("({recv}).starts_with(({}).as_str())", args[0]),
            _ => format!("VitroStartsWith::__vt_starts_with(&({recv}), {})", args[0]),
        },
        "trim" if args.is_empty() => format!("({recv}).trim().to_string()"),
        "to_upper" if args.is_empty() => format!("({recv}).to_uppercase()"),
        "to_lower" if args.is_empty() => format!("({recv}).to_lowercase()"),
        "split" if args.len() == 1 => format!(
            "VitroList::from_vec(({recv}).split(({}).as_str()).map(|__s| __s.to_string()).collect::<Vec<String>>())",
            args[0]
        ),
        "replace" if args.len() == 2 => format!(
            "({recv}).replace(({}).as_str(), ({}).as_str())",
            args[0], args[1]
        ),
        _ => format!("({recv}).{}({})", safe_ident(method), args.join(", ")),
    }
}

fn escape_rust_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn escape_for_rust_fmt(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('{', "{{")
        .replace('}', "}}")
}

fn safe_ident(name: &str) -> String {
    match name {
        "self" | "Self" | "super" | "crate" => format!("__vt_{name}"),
        "as" | "async" | "await" | "become" | "box" | "do" | "dyn" | "final" | "gen" | "impl"
        | "loop" | "macro" | "mod" | "move" | "override" | "priv" | "pub" | "ref" | "static"
        | "trait" | "try" | "typeof" | "unsafe" | "unsized" | "use" | "virtual" | "where"
        | "yield" | "abstract" => format!("r#{name}"),
        _ => name.to_string(),
    }
}

fn type_expr_is_option(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { name, .. } if name == "Option")
}

fn type_expr_is_json_compatible(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Fn { .. } | TypeExpr::DynTrait { .. } => false,
        TypeExpr::Named { name, args, .. } => {
            if matches!(
                name.as_str(),
                "Task"
                    | "Channel"
                    | "Future"
                    | "Bytes"
                    | "ByteBuf"
                    | "CancelToken"
                    | "AtomicInt"
                    | "RwCell"
            ) {
                return false;
            }
            if name == "Map" {
                let Some(k) = args.first() else {
                    return false;
                };
                if !matches!(k, TypeExpr::Named { name: kn, .. } if kn == "String") {
                    return false;
                }
            }
            args.iter().all(type_expr_is_json_compatible)
        }
    }
}

fn format_json_impl_bounds(params: &[String], bound: &str) -> String {
    if params.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = params
            .iter()
            .map(|p| format!("{}: {bound}", safe_ident(p)))
            .collect();
        format!("<{}>", parts.join(", "))
    }
}
