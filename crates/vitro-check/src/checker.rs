use std::collections::{HashMap, HashSet};
use vitro_syntax::*;

use crate::diagnostic::{Diagnostic, Fix, Severity};
use crate::types::Ty;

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
    variants: HashMap<String, VariantInfo>,
    variant_order: Vec<String>,
}

#[derive(Debug, Clone)]
struct FnInfo {
    params: Vec<(String, Ty)>,
    return_type: Ty,
    effects: Vec<(String, Span)>,
}

#[derive(Debug, Clone)]
struct Binding {
    ty: Ty,
    mutable: bool,
}

#[derive(Debug, Clone)]
enum TopSymbolKind {
    Capability,
    TypeAlias,
    Struct,
    Enum,
    Function,
}

pub fn check_module(file: &str, module: &Module) -> Vec<Diagnostic> {
    let mut checker = Checker::new(file);
    checker.collect_symbols(module);
    checker.check_all_items(module);
    checker.diagnostics
}

struct Checker<'a> {
    file: &'a str,
    diagnostics: Vec<Diagnostic>,

    top_symbols: HashMap<String, TopSymbolKind>,
    raw_aliases: HashMap<String, TypeAliasDecl>,
    resolved_aliases: HashMap<String, Ty>,
    capabilities: HashMap<String, CapabilityInfo>,
    structs: HashMap<String, StructInfo>,
    enums: HashMap<String, EnumInfo>,
    functions: HashMap<String, FnInfo>,
}

impl<'a> Checker<'a> {
    fn new(file: &'a str) -> Self {
        let mut checker = Self {
            file,
            diagnostics: Vec::new(),
            top_symbols: HashMap::new(),
            raw_aliases: HashMap::new(),
            resolved_aliases: HashMap::new(),
            capabilities: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            functions: HashMap::new(),
        };
        checker.register_builtin_capabilities();
        checker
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
        self.capabilities
            .insert("io".to_string(), CapabilityInfo { methods: io_methods });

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
        self.capabilities
            .insert("fs".to_string(), CapabilityInfo { methods: fs_methods });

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
        self.capabilities
            .insert("log".to_string(), CapabilityInfo { methods: log_methods });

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
        self.capabilities.insert(
            "http".to_string(),
            CapabilityInfo {
                methods: http_methods,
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

    fn register_top_symbol(&mut self, name: &str, kind: TopSymbolKind, span: Span) -> bool {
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
            self.top_symbols.insert(name.to_string(), kind);
            true
        }
    }

    fn collect_symbols(&mut self, module: &Module) {
        // 1a. Reserve names & collect type aliases first
        for item in &module.items {
            match item {
                Item::Capability(c) => {
                    self.register_top_symbol(&c.name, TopSymbolKind::Capability, c.span);
                }
                Item::TypeAlias(t) => {
                    if self.register_top_symbol(&t.name, TopSymbolKind::TypeAlias, t.span) {
                        self.raw_aliases.insert(t.name.clone(), t.clone());
                    }
                }
                Item::Struct(s) => {
                    self.register_top_symbol(&s.name, TopSymbolKind::Struct, s.span);
                }
                Item::Enum(e) => {
                    self.register_top_symbol(&e.name, TopSymbolKind::Enum, e.span);
                }
                Item::Function(f) => {
                    self.register_top_symbol(&f.name, TopSymbolKind::Function, f.span);
                }
                Item::Test(_) | Item::Mock(_) => {}
            }
        }

        // 1b. Resolve type aliases (with cycle detection)
        let alias_names: Vec<String> = self.raw_aliases.keys().cloned().collect();
        for name in alias_names {
            let mut visiting = HashSet::new();
            self.resolve_alias(&name, &mut visiting);
        }

        // 1c. Populate structs, enums, capabilities, and function signatures
        for item in &module.items {
            match item {
                Item::Struct(s) => {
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
                            let ty = self.resolve_type_expr(&f.ty);
                            fields.insert(f.name.clone(), ty);
                            field_order.push(f.name.clone());
                        }
                    }
                    self.structs.insert(
                        s.name.clone(),
                        StructInfo {
                            fields,
                            field_order,
                        },
                    );
                }
                Item::Enum(e) => {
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
                                let resolved = tys.iter().map(|t| self.resolve_type_expr(t)).collect();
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
                                        map.insert(f.name.clone(), self.resolve_type_expr(&f.ty));
                                    }
                                }
                                VariantInfo::Struct(map)
                            }
                        };
                        variants.insert(v.name.clone(), v_info);
                        variant_order.push(v.name.clone());
                    }
                    self.enums.insert(
                        e.name.clone(),
                        EnumInfo {
                            variants,
                            variant_order,
                        },
                    );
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
                            .map(|p| (p.name.clone(), self.resolve_type_expr(&p.ty)))
                            .collect();
                        let return_type = m
                            .return_type
                            .as_ref()
                            .map(|t| self.resolve_type_expr(t))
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
                    self.capabilities
                        .insert(c.name.clone(), CapabilityInfo { methods });
                }
                Item::Function(f) => {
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
                        params.push((p.name.clone(), self.resolve_type_expr(&p.ty)));
                    }
                    let return_type = f
                        .return_type
                        .as_ref()
                        .map(|t| self.resolve_type_expr(t))
                        .unwrap_or(Ty::Unit);
                    let effects = f
                        .effects
                        .iter()
                        .map(|e| (e.as_dotted(), e.span))
                        .collect();
                    self.functions.insert(
                        f.name.clone(),
                        FnInfo {
                            params,
                            return_type,
                            effects,
                        },
                    );
                }
                Item::TypeAlias(_) | Item::Test(_) | Item::Mock(_) => {}
            }
        }
    }

    fn resolve_alias(&mut self, name: &str, visiting: &mut HashSet<String>) -> Ty {
        if let Some(ty) = self.resolved_aliases.get(name) {
            return ty.clone();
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
            return Ty::Unknown;
        }
        let ty = if let Some(decl) = self.raw_aliases.get(name).cloned() {
            self.resolve_type_expr_inner(&decl.base, visiting)
        } else {
            Ty::Unknown
        };
        visiting.remove(name);
        self.resolved_aliases.insert(name.to_string(), ty.clone());
        ty
    }

    fn resolve_type_expr(&mut self, expr: &TypeExpr) -> Ty {
        let mut visiting = HashSet::new();
        self.resolve_type_expr_inner(expr, &mut visiting)
    }

    fn resolve_type_expr_inner(
        &mut self,
        expr: &TypeExpr,
        visiting: &mut HashSet<String>,
    ) -> Ty {
        match expr.name.as_str() {
            "Int" => {
                self.check_no_type_args(expr, 0);
                Ty::Int
            }
            "Float" => {
                self.check_no_type_args(expr, 0);
                Ty::Float
            }
            "Bool" => {
                self.check_no_type_args(expr, 0);
                Ty::Bool
            }
            "String" => {
                self.check_no_type_args(expr, 0);
                Ty::String
            }
            "Unit" => {
                self.check_no_type_args(expr, 0);
                Ty::Unit
            }
            "Option" => {
                if expr.args.len() != 1 {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        expr.span,
                        format!("`Option` expects 1 type argument, found {}", expr.args.len()),
                        None,
                        None,
                    );
                    return Ty::Option(Box::new(Ty::Unknown));
                }
                let inner = self.resolve_type_expr_inner(&expr.args[0], visiting);
                Ty::Option(Box::new(inner))
            }
            "Result" => {
                if expr.args.len() != 2 {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        expr.span,
                        format!("`Result` expects 2 type arguments, found {}", expr.args.len()),
                        None,
                        None,
                    );
                    return Ty::Result(Box::new(Ty::Unknown), Box::new(Ty::Unknown));
                }
                let ok = self.resolve_type_expr_inner(&expr.args[0], visiting);
                let err = self.resolve_type_expr_inner(&expr.args[1], visiting);
                Ty::Result(Box::new(ok), Box::new(err))
            }
            "List" => {
                if expr.args.len() != 1 {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        expr.span,
                        format!("`List` expects 1 type argument, found {}", expr.args.len()),
                        None,
                        None,
                    );
                    return Ty::List(Box::new(Ty::Unknown));
                }
                let item = self.resolve_type_expr_inner(&expr.args[0], visiting);
                Ty::List(Box::new(item))
            }
            "Map" => {
                if expr.args.len() != 2 {
                    self.emit(
                        "E2003",
                        Severity::Error,
                        expr.span,
                        format!("`Map` expects 2 type arguments, found {}", expr.args.len()),
                        None,
                        None,
                    );
                    return Ty::Map(Box::new(Ty::Unknown), Box::new(Ty::Unknown));
                }
                let k = self.resolve_type_expr_inner(&expr.args[0], visiting);
                let v = self.resolve_type_expr_inner(&expr.args[1], visiting);
                Ty::Map(Box::new(k), Box::new(v))
            }
            other => {
                if self.raw_aliases.contains_key(other) {
                    return self.resolve_alias(other, visiting);
                }
                if matches!(
                    self.top_symbols.get(other),
                    Some(TopSymbolKind::Struct | TopSymbolKind::Enum)
                ) {
                    self.check_no_type_args(expr, 0);
                    return Ty::Named(other.to_string());
                }
                self.emit(
                    "E1001",
                    Severity::Error,
                    expr.span,
                    format!("undefined type `{other}`"),
                    None,
                    None,
                );
                Ty::Unknown
            }
        }
    }

    fn check_no_type_args(&mut self, expr: &TypeExpr, expected: usize) {
        if expr.args.len() != expected {
            self.emit(
                "E2003",
                Severity::Error,
                expr.span,
                format!(
                    "type `{}` expects {} type argument(s), found {}",
                    expr.name,
                    expected,
                    expr.args.len()
                ),
                None,
                None,
            );
        }
    }

    fn check_all_items(&mut self, module: &Module) {
        for item in &module.items {
            match item {
                Item::Function(func) => self.check_function(func),
                Item::Test(test) => self.check_test(test),
                Item::Mock(mock) => self.check_mock(mock),
                _ => {}
            }
        }
    }

    fn check_function(&mut self, func: &FnDecl) {
        let Some(fn_info) = self.functions.get(&func.name).cloned() else {
            return;
        };

        let mut ctx = FnCtx {
            fn_name: func.name.clone(),
            ret_ty: fn_info.return_type.clone(),
            declared_effects: fn_info
                .effects
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
            used_effects: HashSet::new(),
            allow_all_effects: false,
            loop_depth: 0,
            scopes: vec![HashMap::new()],
        };

        for (p_name, p_ty) in &fn_info.params {
            ctx.insert_binding(p_name, p_ty.clone(), false);
        }

        self.check_contracts(&func.requires, &func.ensures, &fn_info.return_type, &mut ctx);

        let body_ty = self.check_block(&func.body, &mut ctx);
        if !block_diverges(&func.body) && !body_ty.is_compatible(&fn_info.return_type) {
            let err_span = func
                .body
                .tail
                .as_ref()
                .map(|e| e.span)
                .unwrap_or(func.body.span);
            self.emit(
                "E2003",
                Severity::Error,
                err_span,
                format!(
                    "function `{}` expects return type `{}`, found `{}`",
                    func.name,
                    fn_info.return_type.display(),
                    body_ty.display()
                ),
                None,
                None,
            );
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
    }

    fn check_test(&mut self, test: &TestDecl) {
        let mut ctx = FnCtx {
            fn_name: format!("test \"{}\"", test.name),
            ret_ty: Ty::Unit,
            declared_effects: HashSet::new(),
            used_effects: HashSet::new(),
            allow_all_effects: true,
            loop_depth: 0,
            scopes: vec![HashMap::new()],
        };
        self.check_block(&test.body, &mut ctx);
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
                params.push((p.name.clone(), self.resolve_type_expr(&p.ty)));
            }
            let ret_ty = method
                .return_type
                .as_ref()
                .map(|t| self.resolve_type_expr(t))
                .unwrap_or(Ty::Unit);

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
                ret_ty: ret_ty.clone(),
                declared_effects: method.effects.iter().map(EffectRef::as_dotted).collect(),
                used_effects: HashSet::new(),
                allow_all_effects: false,
                loop_depth: 0,
                scopes: vec![HashMap::new()],
            };
            for (p_name, p_ty) in &params {
                ctx.insert_binding(p_name, p_ty.clone(), false);
            }
            self.check_contracts(&method.requires, &method.ensures, &ret_ty, &mut ctx);
            let body_ty = self.check_block(&method.body, &mut ctx);
            if !block_diverges(&method.body) && !body_ty.is_compatible(&ret_ty) {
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
                        ret_ty.display(),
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
            let ty = self.check_expr(req, ctx, true);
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
                        ctx.insert_binding(&params[0], return_type.clone(), false);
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
                    let body_ty = self.check_expr(body, ctx, true);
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
                    let ty = self.check_expr(ens, ctx, true);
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
        ctx.push_scope();
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let {
                    mutable,
                    name,
                    ty,
                    value,
                    span,
                } => {
                    let val_ty = self.check_expr(value, ctx, false);
                    let final_ty = if let Some(ann) = ty {
                        let ann_ty = self.resolve_type_expr(ann);
                        if !val_ty.is_compatible(&ann_ty) {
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
                    let val_ty = self.check_expr(value, ctx, false);
                    if let Some(binding) = ctx.lookup_binding(target).cloned() {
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
                        if !val_ty.is_compatible(&binding.ty) {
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
                    let ret_val_ty = if let Some(expr) = value {
                        self.check_expr(expr, ctx, false)
                    } else {
                        Ty::Unit
                    };
                    if !ret_val_ty.is_compatible(&ctx.ret_ty) {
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
                }
                Stmt::Mock(mock) => {
                    self.check_mock(mock);
                }
                Stmt::Expr { expr, .. } => {
                    self.check_expr(expr, ctx, false);
                }
            }
        }
        let tail_ty = if let Some(tail) = &block.tail {
            self.check_expr(tail, ctx, false)
        } else {
            Ty::Unit
        };
        ctx.pop_scope();
        tail_ty
    }

    fn check_expr(&mut self, expr: &Expr, ctx: &mut FnCtx, in_contract: bool) -> Ty {
        match &expr.kind {
            ExprKind::Int(_) => Ty::Int,
            ExprKind::Float(_) => Ty::Float,
            ExprKind::String(_) => Ty::String,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Unit => Ty::Unit,
            ExprKind::Ident(name) => {
                if name == "None" {
                    return Ty::Option(Box::new(Ty::Unknown));
                }
                if let Some(binding) = ctx.lookup_binding(name) {
                    return binding.ty.clone();
                }
                if self.functions.contains_key(name)
                    || self.capabilities.contains_key(name)
                    || matches!(
                        name.as_str(),
                        "assert" | "to_string" | "min" | "max" | "Ok" | "Err" | "Some"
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
            ExprKind::Path(segments) => self.check_unit_path_expr(segments, expr.span),
            ExprKind::Binary { op, left, right } => {
                let lhs = self.check_expr(left, ctx, in_contract);
                let rhs = self.check_expr(right, ctx, in_contract);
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
                let inner_ty = self.check_expr(inner, ctx, in_contract);
                match op {
                    UnaryOp::Neg => {
                        if !inner_ty.is_numeric() {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                expr.span,
                                format!("unary `-` requires numeric operand, found `{}`", inner_ty.display()),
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
                let arg_tys: Vec<Ty> = args
                    .iter()
                    .map(|a| self.check_expr(a, ctx, in_contract))
                    .collect();

                match &callee.kind {
                    ExprKind::Ident(name) => {
                        match name.as_str() {
                            "Ok" => {
                                self.check_arity(name, 1, args.len(), expr.span);
                                let ok_ty = arg_tys.into_iter().next().unwrap_or(Ty::Unknown);
                                return Ty::Result(Box::new(ok_ty), Box::new(Ty::Unknown));
                            }
                            "Err" => {
                                self.check_arity(name, 1, args.len(), expr.span);
                                let err_ty = arg_tys.into_iter().next().unwrap_or(Ty::Unknown);
                                return Ty::Result(Box::new(Ty::Unknown), Box::new(err_ty));
                            }
                            "Some" => {
                                self.check_arity(name, 1, args.len(), expr.span);
                                let some_ty = arg_tys.into_iter().next().unwrap_or(Ty::Unknown);
                                return Ty::Option(Box::new(some_ty));
                            }
                            _ => {}
                        }

                        if let Some(fn_info) = self.functions.get(name).cloned() {
                            self.check_call_args(name, &fn_info.params, &arg_tys, args, expr.span);
                            let effects: Vec<String> =
                                fn_info.effects.iter().map(|(e, _)| e.clone()).collect();
                            self.record_and_check_effects(&effects, expr.span, ctx, in_contract);
                            return fn_info.return_type;
                        }

                        if let Some(ret_ty) = self.check_builtin_call(name, &arg_tys, args, expr.span)
                        {
                            return ret_ty;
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
                            self.check_arity("Map::new", 0, args.len(), expr.span);
                            return Ty::Map(Box::new(Ty::Unknown), Box::new(Ty::Unknown));
                        }
                        if segments.len() == 2 {
                            let enum_name = &segments[0];
                            let variant_name = &segments[1];
                            if let Some(en) = self.enums.get(enum_name).cloned() {
                                if let Some(variant) = en.variants.get(variant_name) {
                                    match variant {
                                        VariantInfo::Tuple(expected_tys) => {
                                            self.check_arity(
                                                &format!("{enum_name}::{variant_name}"),
                                                expected_tys.len(),
                                                args.len(),
                                                expr.span,
                                            );
                                            for (i, (actual, expected)) in
                                                arg_tys.iter().zip(expected_tys.iter()).enumerate()
                                            {
                                                if !actual.is_compatible(expected) {
                                                    self.emit(
                                                        "E2003",
                                                        Severity::Error,
                                                        args[i].span,
                                                        format!(
                                                            "argument type mismatch for `{enum_name}::{variant_name}`: expected `{}`, found `{}`",
                                                            expected.display(),
                                                            actual.display()
                                                        ),
                                                        None,
                                                        None,
                                                    );
                                                }
                                            }
                                        }
                                        VariantInfo::Unit => {
                                            self.emit(
                                                "E2003",
                                                Severity::Error,
                                                expr.span,
                                                format!("`{enum_name}::{variant_name}` is a unit variant and takes no arguments"),
                                                None,
                                                None,
                                            );
                                        }
                                        VariantInfo::Struct(_) => {
                                            self.emit(
                                                "E2003",
                                                Severity::Error,
                                                expr.span,
                                                format!("`{enum_name}::{variant_name}` is a struct variant; construct it with `{enum_name}::{variant_name} {{ ... }}`"),
                                                None,
                                                None,
                                            );
                                        }
                                    }
                                    return Ty::Named(enum_name.clone());
                                }
                                self.emit(
                                    "E1001",
                                    Severity::Error,
                                    callee.span,
                                    format!("enum `{enum_name}` has no variant `{variant_name}`"),
                                    None,
                                    None,
                                );
                                return Ty::Unknown;
                            }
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
                        self.check_expr(callee, ctx, in_contract);
                        Ty::Unknown
                    }
                }
            }
            ExprKind::MethodCall {
                receiver,
                method,
                args,
            } => {
                let arg_tys: Vec<Ty> = args
                    .iter()
                    .map(|a| self.check_expr(a, ctx, in_contract))
                    .collect();

                if let ExprKind::Ident(cap_name) = &receiver.kind
                    && ctx.lookup_binding(cap_name).is_none()
                {
                    if let Some(cap) = self.capabilities.get(cap_name).cloned() {
                        if let Some(m_info) = cap.methods.get(method) {
                            let full_name = format!("{cap_name}.{method}");
                            self.check_call_args(&full_name, &m_info.params, &arg_tys, args, expr.span);
                            self.record_and_check_effects(
                                &m_info.effects,
                                expr.span,
                                ctx,
                                in_contract,
                            );
                            return m_info.return_type.clone();
                        }
                        self.emit(
                            "E1001",
                            Severity::Error,
                            expr.span,
                            format!("capability `{cap_name}` has no method `{method}`"),
                            None,
                            None,
                        );
                        return Ty::Unknown;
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

                let recv_ty = self.check_expr(receiver, ctx, in_contract);
                if recv_ty == Ty::Unknown {
                    return Ty::Unknown;
                }
                if let Some(ret_ty) =
                    self.check_builtin_method(&recv_ty, method, &arg_tys, args, expr.span)
                {
                    return ret_ty;
                }
                self.emit(
                    "E1001",
                    Severity::Error,
                    expr.span,
                    format!("type `{}` has no method `{method}`", recv_ty.display()),
                    None,
                    None,
                );
                Ty::Unknown
            }
            ExprKind::Field { object, field } => {
                let obj_ty = self.check_expr(object, ctx, in_contract);
                match obj_ty {
                    Ty::Named(struct_name) => {
                        if let Some(st) = self.structs.get(&struct_name) {
                            if let Some(f_ty) = st.fields.get(field) {
                                return f_ty.clone();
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
                self.check_struct_lit(path, fields, expr.span, ctx, in_contract)
            }
            ExprKind::Index { target, index } => {
                let target_ty = self.check_expr(target, ctx, in_contract);
                let index_ty = self.check_expr(index, ctx, in_contract);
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
                let mut elem_ty = Ty::Unknown;
                for item in items {
                    let t = self.check_expr(item, ctx, in_contract);
                    if elem_ty == Ty::Unknown {
                        elem_ty = t;
                    } else if !t.is_compatible(&elem_ty) {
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
                let inner_ty = self.check_expr(inner, ctx, in_contract);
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
            ExprKind::Closure { body, .. } => self.check_expr(body, ctx, in_contract),
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond_ty = self.check_expr(cond, ctx, in_contract);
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
                let then_ty = self.check_block(then_branch, ctx);
                if let Some(eb) = else_branch {
                    let else_ty = match eb {
                        ElseBranch::Block(blk) => self.check_block(blk, ctx),
                        ElseBranch::If(elif) => self.check_expr(elif, ctx, in_contract),
                    };
                    if block_diverges(then_branch) {
                        return else_ty;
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
                self.check_match(scrutinee, arms, expr.span, ctx, in_contract)
            }
            ExprKind::While { cond, body } => {
                let cond_ty = self.check_expr(cond, ctx, in_contract);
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
                let iter_ty = self.check_expr(iter, ctx, in_contract);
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
            ExprKind::Block(blk) => self.check_block(blk, ctx),
            ExprKind::Range { start, end, .. } => {
                if let Some(s) = start {
                    let s_ty = self.check_expr(s, ctx, in_contract);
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
                    let e_ty = self.check_expr(e, ctx, in_contract);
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

    fn check_unit_path_expr(&mut self, segments: &[String], span: Span) -> Ty {
        if segments.len() == 2 {
            let enum_name = &segments[0];
            let variant_name = &segments[1];
            if let Some(en) = self.enums.get(enum_name) {
                if let Some(v_info) = en.variants.get(variant_name) {
                    match v_info {
                        VariantInfo::Unit => return Ty::Named(enum_name.clone()),
                        VariantInfo::Tuple(_) => {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                span,
                                format!("`{enum_name}::{variant_name}` expects arguments `(...)`"),
                                None,
                                None,
                            );
                            return Ty::Named(enum_name.clone());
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
                            return Ty::Named(enum_name.clone());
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
    ) -> Ty {
        let mut evaluated_fields = Vec::with_capacity(fields.len());
        for f in fields {
            let ty = self.check_expr(&f.value, ctx, in_contract);
            evaluated_fields.push((f.name.clone(), ty, f.span));
        }

        if path.len() == 1 {
            let struct_name = &path[0];
            if let Some(st) = self.structs.get(struct_name).cloned() {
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
                    if let Some(expected_ty) = st.fields.get(f_name) {
                        if !f_ty.is_compatible(expected_ty) {
                            self.emit(
                                "E2003",
                                Severity::Error,
                                *f_span,
                                format!(
                                    "field `{f_name}` of `{struct_name}` expects `{}`, found `{}`",
                                    expected_ty.display(),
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
                return Ty::Named(struct_name.clone());
            }
        } else if path.len() == 2 {
            let enum_name = &path[0];
            let variant_name = &path[1];
            if let Some(en) = self.enums.get(enum_name).cloned() {
                if let Some(VariantInfo::Struct(expected_fields)) = en.variants.get(variant_name) {
                    let mut seen = HashSet::new();
                    for (f_name, f_ty, f_span) in &evaluated_fields {
                        if !seen.insert(f_name.clone()) {
                            self.emit(
                                "E1002",
                                Severity::Error,
                                *f_span,
                                format!("duplicate field `{f_name}` in `{enum_name}::{variant_name}`"),
                                None,
                                None,
                            );
                            continue;
                        }
                        if let Some(expected_ty) = expected_fields.get(f_name) {
                            if !f_ty.is_compatible(expected_ty) {
                                self.emit(
                                    "E2003",
                                    Severity::Error,
                                    *f_span,
                                    format!(
                                        "field `{f_name}` of `{enum_name}::{variant_name}` expects `{}`, found `{}`",
                                        expected_ty.display(),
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
                    return Ty::Named(enum_name.clone());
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
        }

        self.emit(
            "E1001",
            Severity::Error,
            span,
            format!("undefined struct or variant `{}`", path.join("::")),
            None,
            None,
        );
        Ty::Unknown
    }

    fn check_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
    ) -> Ty {
        let scrut_ty = self.check_expr(scrutinee, ctx, in_contract);
        let mut arm_ty = Ty::Unknown;
        let mut covered_wildcard = false;
        let mut covered_variants: HashSet<String> = HashSet::new();

        for arm in arms {
            ctx.push_scope();
            self.bind_pattern(&arm.pattern, &scrut_ty, ctx, &mut covered_wildcard, &mut covered_variants);
            let body_ty = self.check_expr(&arm.body, ctx, in_contract);
            ctx.pop_scope();

            let arm_diverges = matches!(&arm.body.kind, ExprKind::Block(b) if block_diverges(b));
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
                            format!("non-exhaustive `match` on `Result`: missing {}", missing.join(", ")),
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
                            format!("non-exhaustive `match` on `Option`: missing {}", missing.join(", ")),
                            Some(format!("Add match arm(s) for {} or `_`.", missing.join(", "))),
                            None,
                        );
                    }
                }
                Ty::Named(enum_name) => {
                    if let Some(en) = self.enums.get(enum_name) {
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

        arm_ty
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
                if path.len() == 1 || (path.len() == 2 && matches!(path[0].as_str(), "Result" | "Option")) {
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

                if path.len() == 2 {
                    let enum_name = &path[0];
                    let variant_name = &path[1];
                    if let Ty::Named(exp_enum) = expected_ty
                        && exp_enum != enum_name
                    {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            pattern.span,
                            format!("pattern `{enum_name}::{variant_name}` cannot match `{exp_enum}`"),
                            None,
                            None,
                        );
                    }
                    if let Some(en) = self.enums.get(enum_name).cloned() {
                        if let Some(v_info) = en.variants.get(variant_name) {
                            covered_variants.insert(variant_name.clone());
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
                                    for (arg_pat, ty) in args.iter().zip(tys.iter()) {
                                        let mut dummy_w = false;
                                        let mut dummy_v = HashSet::new();
                                        self.bind_pattern(arg_pat, ty, ctx, &mut dummy_w, &mut dummy_v);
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
                if path.len() == 2 {
                    let enum_name = &path[0];
                    let variant_name = &path[1];
                    if let Ty::Named(exp_enum) = expected_ty
                        && exp_enum != enum_name
                    {
                        self.emit(
                            "E2003",
                            Severity::Error,
                            pattern.span,
                            format!("pattern `{enum_name}::{variant_name}` cannot match `{exp_enum}`"),
                            None,
                            None,
                        );
                    }
                    if let Some(en) = self.enums.get(enum_name).cloned() {
                        if let Some(VariantInfo::Struct(v_fields)) = en.variants.get(variant_name) {
                            covered_variants.insert(variant_name.clone());
                            for f in fields {
                                if let Some(f_ty) = v_fields.get(&f.name) {
                                    if let Some(sub) = &f.pattern {
                                        let mut dummy_w = false;
                                        let mut dummy_v = HashSet::new();
                                        self.bind_pattern(sub, f_ty, ctx, &mut dummy_w, &mut dummy_v);
                                    } else {
                                        ctx.insert_binding(&f.name, f_ty.clone(), false);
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
        arg_tys: &[Ty],
        args: &[Expr],
        call_span: Span,
    ) -> Option<Ty> {
        match name {
            "assert" => {
                let params = [("cond".to_string(), Ty::Bool), ("msg".to_string(), Ty::String)];
                self.check_call_args("assert", &params, arg_tys, args, call_span);
                Some(Ty::Unit)
            }
            "to_string" => {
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
                self.check_call_args(name, &params, arg_tys, args, call_span);
                Some(Ty::Int)
            }
            _ => None,
        }
    }

    fn check_builtin_method(
        &mut self,
        recv_ty: &Ty,
        method: &str,
        arg_tys: &[Ty],
        args: &[Expr],
        call_span: Span,
    ) -> Option<Ty> {
        match recv_ty {
            Ty::String => match method {
                "len" => {
                    self.check_arity("String.len", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                "contains" => {
                    let params = [("s".to_string(), Ty::String)];
                    self.check_call_args("String.contains", &params, arg_tys, args, call_span);
                    Some(Ty::Bool)
                }
                "starts_with" => {
                    let params = [("s".to_string(), Ty::String)];
                    self.check_call_args("String.starts_with", &params, arg_tys, args, call_span);
                    Some(Ty::Bool)
                }
                "trim" => {
                    self.check_arity("String.trim", 0, args.len(), call_span);
                    Some(Ty::String)
                }
                "to_upper" => {
                    self.check_arity("String.to_upper", 0, args.len(), call_span);
                    Some(Ty::String)
                }
                "to_lower" => {
                    self.check_arity("String.to_lower", 0, args.len(), call_span);
                    Some(Ty::String)
                }
                _ => None,
            },
            Ty::List(elem_ty) => match method {
                "len" => {
                    self.check_arity("List.len", 0, args.len(), call_span);
                    Some(Ty::Int)
                }
                "is_empty" => {
                    self.check_arity("List.is_empty", 0, args.len(), call_span);
                    Some(Ty::Bool)
                }
                "get" => {
                    let params = [("i".to_string(), Ty::Int)];
                    self.check_call_args("List.get", &params, arg_tys, args, call_span);
                    Some(Ty::Option(elem_ty.clone()))
                }
                "push" => {
                    let params = [("v".to_string(), (**elem_ty).clone())];
                    self.check_call_args("List.push", &params, arg_tys, args, call_span);
                    let refined = if **elem_ty == Ty::Unknown {
                        arg_tys.first().cloned().unwrap_or(Ty::Unknown)
                    } else {
                        (**elem_ty).clone()
                    };
                    Some(Ty::List(Box::new(refined)))
                }
                _ => None,
            },
            Ty::Map(k_ty, v_ty) => match method {
                "get" => {
                    let params = [("k".to_string(), (**k_ty).clone())];
                    self.check_call_args("Map.get", &params, arg_tys, args, call_span);
                    Some(Ty::Option(v_ty.clone()))
                }
                "set" => {
                    let params = [
                        ("k".to_string(), (**k_ty).clone()),
                        ("v".to_string(), (**v_ty).clone()),
                    ];
                    self.check_call_args("Map.set", &params, arg_tys, args, call_span);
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
                    self.check_call_args("Map.remove", &params, arg_tys, args, call_span);
                    let refined_k = if **k_ty == Ty::Unknown {
                        arg_tys.first().cloned().unwrap_or(Ty::Unknown)
                    } else {
                        (**k_ty).clone()
                    };
                    Some(Ty::Map(Box::new(refined_k), v_ty.clone()))
                }
                "contains_key" => {
                    let params = [("k".to_string(), (**k_ty).clone())];
                    self.check_call_args("Map.contains_key", &params, arg_tys, args, call_span);
                    Some(Ty::Bool)
                }
                "len" => {
                    self.check_arity("Map.len", 0, args.len(), call_span);
                    Some(Ty::Int)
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
            if !actual.is_compatible(expected) {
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

    fn record_and_check_effects(
        &mut self,
        effects: &[String],
        span: Span,
        ctx: &mut FnCtx,
        in_contract: bool,
    ) {
        for eff in effects {
            ctx.used_effects.insert(eff.clone());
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
    declared_effects: HashSet<String>,
    used_effects: HashSet<String>,
    allow_all_effects: bool,
    loop_depth: usize,
    scopes: Vec<HashMap<String, Binding>>,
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
}

fn expr_diverges(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Break | ExprKind::Continue => true,
        ExprKind::Block(b) => block_diverges(b),
        ExprKind::If {
            then_branch,
            else_branch: Some(eb),
            ..
        } => {
            let else_div = match eb {
                ElseBranch::Block(b) => block_diverges(b),
                ElseBranch::If(elif) => expr_diverges(elif),
            };
            block_diverges(then_branch) && else_div
        }
        ExprKind::Match { arms, .. } => {
            !arms.is_empty() && arms.iter().all(|arm| expr_diverges(&arm.body))
        }
        _ => false,
    }
}

fn block_diverges(block: &Block) -> bool {
    if let Some(tail) = &block.tail {
        return expr_diverges(tail);
    }
    match block.stmts.last() {
        Some(Stmt::Return { .. }) => true,
        Some(Stmt::Expr { expr, .. }) => expr_diverges(expr),
        _ => false,
    }
}
