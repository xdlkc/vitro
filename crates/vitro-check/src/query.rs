use std::collections::HashSet;
use std::fmt::Write as _;
use vitro_syntax::*;

use crate::diagnostic::json_escape;

#[derive(Debug, Clone)]
pub struct SymbolEntry {
    pub kind: &'static str,
    pub name: String,
    pub signature: String,
    pub effects: Vec<String>,
    pub contracts: usize,
    pub members: Vec<String>,
    pub impact: Vec<String>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct QueryReport {
    pub file: String,
    pub module: String,
    pub filter: Option<String>,
    pub symbols: Vec<SymbolEntry>,
}

#[derive(Debug, Clone)]
pub struct ImpactReport {
    pub file: String,
    pub module: String,
    pub symbol: String,
    pub callers: Vec<String>,
}

pub fn query_impact(file: &str, module: &Module, symbol: &str) -> ImpactReport {
    ImpactReport {
        file: file.to_string(),
        module: module.path.join("::"),
        symbol: symbol.to_string(),
        callers: collect_impact(module, symbol),
    }
}

pub fn query_module(file: &str, module: &Module, filter: Option<&str>) -> QueryReport {
    let mut symbols = Vec::new();

    for item in &module.items {
        match item {
            Item::Import(_) => {}
            Item::Capability(c) => {
                if matches_filter(&c.name, filter) {
                    let members = c
                        .methods
                        .iter()
                        .map(|m| {
                            let eff = if m.effects.is_empty() {
                                String::new()
                            } else {
                                format!(" effects [{}]", format_effects(&m.effects))
                            };
                            format!(
                                "fn {}({}){}{}",
                                m.name,
                                format_params(&m.params),
                                format_ret(m.return_type.as_ref()),
                                eff
                            )
                        })
                        .collect();
                    symbols.push(SymbolEntry {
                        kind: "capability",
                        name: c.name.clone(),
                        signature: format!("capability {}", c.name),
                        effects: Vec::new(),
                        contracts: 0,
                        members,
                        impact: collect_impact(module, &c.name),
                        line: c.span.line,
                    });
                }
            }
            Item::TypeAlias(t) => {
                if matches_filter(&t.name, filter) {
                    let refined = if t.constraint.is_some() {
                        " (refined)"
                    } else {
                        ""
                    };
                    symbols.push(SymbolEntry {
                        kind: "type",
                        name: t.name.clone(),
                        signature: format!(
                            "type {} = {}{}",
                            t.name,
                            format_type(&t.base),
                            refined
                        ),
                        effects: Vec::new(),
                        contracts: usize::from(t.constraint.is_some()),
                        members: Vec::new(),
                        impact: collect_impact(module, &t.name),
                        line: t.span.line,
                    });
                }
            }
            Item::Struct(s) => {
                if matches_filter(&s.name, filter) {
                    let members = s
                        .fields
                        .iter()
                        .map(|f| format!("{}: {}", f.name, format_type(&f.ty)))
                        .collect();
                    let tp = format_type_params(&s.type_params);
                    symbols.push(SymbolEntry {
                        kind: "struct",
                        name: s.name.clone(),
                        signature: format!("struct {}{}", s.name, tp),
                        effects: Vec::new(),
                        contracts: 0,
                        members,
                        impact: collect_impact(module, &s.name),
                        line: s.span.line,
                    });
                }
            }
            Item::Enum(e) => {
                if matches_filter(&e.name, filter) {
                    let members = e
                        .variants
                        .iter()
                        .map(|v| match &v.kind {
                            VariantKind::Unit => v.name.clone(),
                            VariantKind::Tuple(tys) => {
                                let inner: Vec<String> = tys.iter().map(format_type).collect();
                                format!("{}({})", v.name, inner.join(", "))
                            }
                            VariantKind::Struct(fields) => {
                                let inner: Vec<String> = fields
                                    .iter()
                                    .map(|f| format!("{}: {}", f.name, format_type(&f.ty)))
                                    .collect();
                                format!("{} {{ {} }}", v.name, inner.join(", "))
                            }
                        })
                        .collect();
                    let tp = format_type_params(&e.type_params);
                    symbols.push(SymbolEntry {
                        kind: "enum",
                        name: e.name.clone(),
                        signature: format!("enum {}{}", e.name, tp),
                        effects: Vec::new(),
                        contracts: 0,
                        members,
                        impact: collect_impact(module, &e.name),
                        line: e.span.line,
                    });
                }
            }
            Item::Trait(tr) => {
                if matches_filter(&tr.name, filter) {
                    let mut members: Vec<String> = tr
                        .assoc_types
                        .iter()
                        .map(|a| format!("type {}", a.name))
                        .collect();
                    members.extend(tr.methods.iter().map(|m| {
                        let async_kw = if m.is_async { "async " } else { "" };
                        let eff = if m.effects.is_empty() {
                            String::new()
                        } else {
                            format!(" effects [{}]", format_effects(&m.effects))
                        };
                        format!(
                            "{async_kw}fn {}({}){}{}",
                            m.name,
                            format_params_with_self(m.has_self, &m.params),
                            format_ret(m.return_type.as_ref()),
                            eff
                        )
                    }));
                    symbols.push(SymbolEntry {
                        kind: "trait",
                        name: tr.name.clone(),
                        signature: format!("trait {}", tr.name),
                        effects: Vec::new(),
                        contracts: 0,
                        members,
                        impact: collect_impact(module, &tr.name),
                        line: tr.span.line,
                    });
                }
            }
            Item::Impl(im) => {
                let target_str = format_type(&im.target_type);
                let header = match &im.trait_name {
                    Some(tr) => format!("impl {} for {target_str}", tr.join("::")),
                    None => format!("impl {target_str}"),
                };
                let trait_match = im
                    .trait_name
                    .as_ref()
                    .is_some_and(|tr| tr.join("::") == filter.unwrap_or(""));
                if filter.is_none()
                    || matches_filter(&target_str, filter)
                    || trait_match
                    || matches_filter(&header, filter)
                {
                    let members = im
                        .methods
                        .iter()
                        .map(|m| {
                            let async_kw = if m.is_async { "async " } else { "" };
                            let eff = if m.effects.is_empty() {
                                String::new()
                            } else {
                                format!(" effects [{}]", format_effects(&m.effects))
                            };
                            format!(
                                "{async_kw}fn {}({}){}{}",
                                m.name,
                                format_params_with_self(m.has_self, &m.params),
                                format_ret(m.return_type.as_ref()),
                                eff
                            )
                        })
                        .collect();
                    symbols.push(SymbolEntry {
                        kind: "impl",
                        name: header.clone(),
                        signature: header,
                        effects: Vec::new(),
                        contracts: im
                            .methods
                            .iter()
                            .map(|m| m.requires.len() + m.ensures.len())
                            .sum(),
                        members,
                        impact: Vec::new(),
                        line: im.span.line,
                    });
                }
            }
            Item::Function(f) => {
                if matches_filter(&f.name, filter) {
                    let effects: Vec<String> = f.effects.iter().map(EffectRef::as_dotted).collect();
                    let eff_str = if effects.is_empty() {
                        String::new()
                    } else {
                        format!(" effects [{}]", effects.join(", "))
                    };
                    let async_kw = if f.is_async { "async " } else { "" };
                    let tp = format_type_params_with_bounds(&f.type_params, &f.type_bounds);
                    symbols.push(SymbolEntry {
                        kind: "fn",
                        name: f.name.clone(),
                        signature: format!(
                            "{async_kw}fn {}{}({}){}{}",
                            f.name,
                            tp,
                            format_params(&f.params),
                            format_ret(f.return_type.as_ref()),
                            eff_str
                        ),
                        effects,
                        contracts: f.requires.len() + f.ensures.len(),
                        members: Vec::new(),
                        impact: collect_impact(module, &f.name),
                        line: f.span.line,
                    });
                }
            }
            Item::Test(t) => {
                if matches_filter(&t.name, filter) {
                    symbols.push(SymbolEntry {
                        kind: "test",
                        name: t.name.clone(),
                        signature: format!("test \"{}\"", t.name),
                        effects: Vec::new(),
                        contracts: 0,
                        members: Vec::new(),
                        impact: Vec::new(),
                        line: t.span.line,
                    });
                }
            }
            Item::Mock(m) => {
                if matches_filter(&m.capability, filter) {
                    let members = m
                        .methods
                        .iter()
                        .map(|fn_d| {
                            format!(
                                "fn {}({}){}",
                                fn_d.name,
                                format_params(&fn_d.params),
                                format_ret(fn_d.return_type.as_ref())
                            )
                        })
                        .collect();
                    symbols.push(SymbolEntry {
                        kind: "mock",
                        name: m.capability.clone(),
                        signature: format!("mock {}", m.capability),
                        effects: Vec::new(),
                        contracts: 0,
                        members,
                        impact: Vec::new(),
                        line: m.span.line,
                    });
                }
            }
        }
    }

    QueryReport {
        file: file.to_string(),
        module: module.path.join("::"),
        filter: filter.map(str::to_string),
        symbols,
    }
}

impl QueryReport {
    pub fn to_human(&self) -> String {
        if self.symbols.is_empty() {
            return match &self.filter {
                Some(f) => format!("No symbol matching `{f}` in `{}`", self.file),
                None => format!("No symbols found in `{}`", self.file),
            };
        }
        let mut out = String::new();
        let _ = writeln!(out, "module {} ({})", self.module, self.file);
        for sym in &self.symbols {
            let _ = writeln!(out, "  [{}] {} (line {})", sym.kind, sym.signature, sym.line);
            if sym.contracts > 0 {
                let _ = writeln!(out, "    contracts: {}", sym.contracts);
            }
            for m in &sym.members {
                let _ = writeln!(out, "    - {m}");
            }
            if !sym.impact.is_empty() {
                let _ = writeln!(out, "    impact: {}", sym.impact.join(", "));
            }
        }
        out.trim_end().to_string()
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"schema_version\": \"0.1\",\n");
        let _ = writeln!(out, "  \"file\": \"{}\",", json_escape(&self.file));
        let _ = writeln!(out, "  \"module\": \"{}\",", json_escape(&self.module));
        match &self.filter {
            Some(f) => {
                let _ = writeln!(out, "  \"filter\": \"{}\",", json_escape(f));
            }
            None => out.push_str("  \"filter\": null,\n"),
        }
        out.push_str("  \"symbols\": [");
        if !self.symbols.is_empty() {
            out.push('\n');
            for (idx, s) in self.symbols.iter().enumerate() {
                out.push_str("    {\n");
                let _ = writeln!(out, "      \"kind\": \"{}\",", json_escape(s.kind));
                let _ = writeln!(out, "      \"name\": \"{}\",", json_escape(&s.name));
                let _ = writeln!(
                    out,
                    "      \"signature\": \"{}\",",
                    json_escape(&s.signature)
                );
                let _ = writeln!(out, "      \"line\": {},", s.line);
                let _ = writeln!(out, "      \"contracts\": {},", s.contracts);
                let effs: Vec<String> = s
                    .effects
                    .iter()
                    .map(|e| format!("\"{}\"", json_escape(e)))
                    .collect();
                let _ = writeln!(out, "      \"effects\": [{}],", effs.join(", "));
                let mems: Vec<String> = s
                    .members
                    .iter()
                    .map(|m| format!("\"{}\"", json_escape(m)))
                    .collect();
                let _ = writeln!(out, "      \"members\": [{}],", mems.join(", "));
                let imps: Vec<String> = s
                    .impact
                    .iter()
                    .map(|i| format!("\"{}\"", json_escape(i)))
                    .collect();
                let _ = writeln!(out, "      \"impact\": [{}]", imps.join(", "));
                if idx + 1 < self.symbols.len() {
                    out.push_str("    },\n");
                } else {
                    out.push_str("    }\n");
                }
            }
            out.push_str("  ]\n");
        } else {
            out.push_str("]\n");
        }
        out.push('}');
        out
    }
}

impl ImpactReport {
    pub fn to_human(&self) -> String {
        if self.callers.is_empty() {
            return format!(
                "No references to `{}` in module {} ({})",
                self.symbol, self.module, self.file
            );
        }
        let mut out = String::new();
        let _ = writeln!(
            out,
            "impact of `{}` in {} ({}):",
            self.symbol, self.module, self.file
        );
        for caller in &self.callers {
            let _ = writeln!(out, "  - {caller}");
        }
        out.trim_end().to_string()
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"schema_version\": \"0.1\",\n");
        let _ = writeln!(out, "  \"file\": \"{}\",", json_escape(&self.file));
        let _ = writeln!(out, "  \"module\": \"{}\",", json_escape(&self.module));
        let _ = writeln!(out, "  \"symbol\": \"{}\",", json_escape(&self.symbol));
        let callers: Vec<String> = self
            .callers
            .iter()
            .map(|c| format!("\"{}\"", json_escape(c)))
            .collect();
        let _ = writeln!(out, "  \"callers\": [{}]", callers.join(", "));
        out.push('}');
        out
    }
}

fn collect_impact(module: &Module, symbol: &str) -> Vec<String> {
    let mut callers = Vec::new();
    let mut seen = HashSet::new();

    for item in &module.items {
        let label = match item {
            Item::Capability(c) if c.name != symbol && capability_references(c, symbol) => {
                Some(c.name.clone())
            }
            Item::TypeAlias(t) if t.name != symbol && type_alias_references(t, symbol) => {
                Some(t.name.clone())
            }
            Item::Struct(s) if s.name != symbol && struct_references(s, symbol) => {
                Some(s.name.clone())
            }
            Item::Enum(e) if e.name != symbol && enum_references(e, symbol) => {
                Some(e.name.clone())
            }
            Item::Trait(tr) if tr.name != symbol && trait_references(tr, symbol) => {
                Some(tr.name.clone())
            }
            Item::Impl(im) if impl_references(im, symbol) => Some(match &im.trait_name {
                Some(tr) => format!("impl {} for {}", tr.join("::"), format_type(&im.target_type)),
                None => format!("impl {}", format_type(&im.target_type)),
            }),
            Item::Function(f) if fn_references(f, symbol) => Some(f.name.clone()),
            Item::Test(t) if block_references(&t.body, symbol) => {
                Some(format!("test \"{}\"", t.name))
            }
            Item::Mock(m) if mock_references(m, symbol) => Some(format!("mock {}", m.capability)),
            _ => None,
        };

        if let Some(name) = label
            && seen.insert(name.clone())
        {
            callers.push(name);
        }
    }

    callers
}

fn capability_references(cap: &CapabilityDecl, symbol: &str) -> bool {
    cap.methods.iter().any(|m| {
        m.params
            .iter()
            .any(|p| type_expr_references(&p.ty, symbol))
            || m.return_type
                .as_ref()
                .is_some_and(|r| type_expr_references(r, symbol))
            || m.effects.iter().any(|e| e.as_dotted() == symbol)
    })
}

fn type_alias_references(ta: &TypeAliasDecl, symbol: &str) -> bool {
    type_expr_references(&ta.base, symbol)
        || ta
            .constraint
            .as_ref()
            .is_some_and(|e| expr_references(e, symbol))
}

fn struct_references(st: &StructDecl, symbol: &str) -> bool {
    st.fields.iter().any(|f| type_expr_references(&f.ty, symbol))
}

fn enum_references(en: &EnumDecl, symbol: &str) -> bool {
    en.variants.iter().any(|v| match &v.kind {
        VariantKind::Unit => false,
        VariantKind::Tuple(tys) => tys.iter().any(|t| type_expr_references(t, symbol)),
        VariantKind::Struct(fields) => fields.iter().any(|f| type_expr_references(&f.ty, symbol)),
    })
}

fn trait_references(tr: &TraitDecl, symbol: &str) -> bool {
    tr.methods.iter().any(|m| {
        m.params
            .iter()
            .any(|p| type_expr_references(&p.ty, symbol))
            || m.return_type
                .as_ref()
                .is_some_and(|r| type_expr_references(r, symbol))
            || m.effects.iter().any(|e| e.as_dotted() == symbol)
    })
}

fn impl_references(im: &ImplDecl, symbol: &str) -> bool {
    im.trait_name
        .as_ref()
        .is_some_and(|segs| segs.last().map(String::as_str) == Some(symbol) || segs.join("::") == symbol)
        || type_expr_references(&im.target_type, symbol)
        || im.methods.iter().any(|m| fn_references(m, symbol))
}

fn fn_references(func: &FnDecl, symbol: &str) -> bool {
    func.type_bounds
        .iter()
        .any(|b| b.traits.iter().any(|t| t.join("::") == symbol || t.last().map(String::as_str) == Some(symbol)))
        || func
            .params
            .iter()
            .any(|p| type_expr_references(&p.ty, symbol))
        || func
            .return_type
            .as_ref()
            .is_some_and(|r| type_expr_references(r, symbol))
        || func.effects.iter().any(|e| e.as_dotted() == symbol)
        || func.requires.iter().any(|e| expr_references(e, symbol))
        || func.ensures.iter().any(|e| expr_references(e, symbol))
        || block_references(&func.body, symbol)
}

fn mock_references(mock: &MockDecl, symbol: &str) -> bool {
    mock.capability == symbol || mock.methods.iter().any(|m| fn_references(m, symbol))
}

fn type_expr_references(ty: &TypeExpr, symbol: &str) -> bool {
    match ty {
        TypeExpr::Named { name, args, .. } => {
            name == symbol || args.iter().any(|a| type_expr_references(a, symbol))
        }
        TypeExpr::Fn {
            params,
            return_type,
            ..
        } => {
            params.iter().any(|p| type_expr_references(p, symbol))
                || type_expr_references(return_type, symbol)
        }
        TypeExpr::DynTrait { path, .. } => {
            path.last().map(String::as_str) == Some(symbol) || path.join("::") == symbol
        }
    }
}

fn block_references(block: &Block, symbol: &str) -> bool {
    block.stmts.iter().any(|s| stmt_references(s, symbol))
        || block
            .tail
            .as_ref()
            .is_some_and(|t| expr_references(t, symbol))
}

fn stmt_references(stmt: &Stmt, symbol: &str) -> bool {
    match stmt {
        Stmt::Let { ty, value, .. } => {
            ty.as_ref().is_some_and(|t| type_expr_references(t, symbol))
                || expr_references(value, symbol)
        }
        Stmt::Assign { target, value, .. } => target == symbol || expr_references(value, symbol),
        Stmt::Return { value, .. } => value.as_ref().is_some_and(|v| expr_references(v, symbol)),
        Stmt::Mock(m) => mock_references(m, symbol),
        Stmt::Expr { expr, .. } => expr_references(expr, symbol),
    }
}

fn expr_references(expr: &Expr, symbol: &str) -> bool {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Break
        | ExprKind::Continue => false,
        ExprKind::Ident(name) => name == symbol,
        ExprKind::Path(segs) => {
            segs.first().map(String::as_str) == Some(symbol) || segs.join("::") == symbol
        }
        ExprKind::Binary { left, right, .. } => {
            expr_references(left, symbol) || expr_references(right, symbol)
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Try(inner)
        | ExprKind::Await(inner) => expr_references(inner, symbol),
        ExprKind::Call { callee, args } => {
            expr_references(callee, symbol) || args.iter().any(|a| expr_references(a, symbol))
        }
        ExprKind::MethodCall {
            receiver,
            method,
            args,
            ..
        } => {
            let cap_match = matches!(
                &receiver.kind,
                ExprKind::Ident(cap) if format!("{cap}.{method}") == symbol
            );
            cap_match
                || method == symbol
                || expr_references(receiver, symbol)
                || args.iter().any(|a| expr_references(a, symbol))
        }
        ExprKind::Field { object, .. } => expr_references(object, symbol),
        ExprKind::Index { target, index } => {
            expr_references(target, symbol) || expr_references(index, symbol)
        }
        ExprKind::StructLit { path, fields } => {
            path.first().map(String::as_str) == Some(symbol)
                || path.join("::") == symbol
                || fields.iter().any(|f| expr_references(&f.value, symbol))
        }
        ExprKind::ListLit(items) => items.iter().any(|i| expr_references(i, symbol)),
        ExprKind::Closure { params, body } => {
            params
                .iter()
                .any(|p| p.ty.as_ref().is_some_and(|t| type_expr_references(t, symbol)))
                || expr_references(body, symbol)
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            expr_references(cond, symbol)
                || block_references(then_branch, symbol)
                || else_branch.as_ref().is_some_and(|eb| match eb {
                    ElseBranch::Block(b) => block_references(b, symbol),
                    ElseBranch::If(e) => expr_references(e, symbol),
                })
        }
        ExprKind::Match { scrutinee, arms } => {
            expr_references(scrutinee, symbol)
                || arms.iter().any(|arm| {
                    pattern_references(&arm.pattern, symbol) || expr_references(&arm.body, symbol)
                })
        }
        ExprKind::While { cond, body } => {
            expr_references(cond, symbol) || block_references(body, symbol)
        }
        ExprKind::For { iter, body, .. } => {
            expr_references(iter, symbol) || block_references(body, symbol)
        }
        ExprKind::Block(b) => block_references(b, symbol),
        ExprKind::Range { start, end, .. } => {
            start.as_ref().is_some_and(|s| expr_references(s, symbol))
                || end.as_ref().is_some_and(|e| expr_references(e, symbol))
        }
    }
}

fn pattern_references(pat: &Pattern, symbol: &str) -> bool {
    match &pat.kind {
        PatternKind::Wildcard
        | PatternKind::Ident(_)
        | PatternKind::Int(_)
        | PatternKind::Bool(_)
        | PatternKind::String(_) => false,
        PatternKind::Variant { path, args } => {
            path.first().map(String::as_str) == Some(symbol)
                || path.join("::") == symbol
                || args.iter().any(|a| pattern_references(a, symbol))
        }
        PatternKind::StructVariant { path, fields, .. } => {
            path.first().map(String::as_str) == Some(symbol)
                || path.join("::") == symbol
                || fields.iter().any(|f| {
                    f.pattern
                        .as_ref()
                        .is_some_and(|p| pattern_references(p, symbol))
                })
        }
    }
}

fn matches_filter(name: &str, filter: Option<&str>) -> bool {
    match filter {
        Some(f) => name == f,
        None => true,
    }
}

fn format_type_params(params: &[String]) -> String {
    if params.is_empty() {
        String::new()
    } else {
        format!("<{}>", params.join(", "))
    }
}

fn format_type_params_with_bounds(params: &[String], bounds: &[TypeBound]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let rendered: Vec<String> = params
        .iter()
        .map(|tp| {
            if let Some(b) = bounds.iter().find(|b| &b.param == tp)
                && !b.traits.is_empty()
            {
                let trs: Vec<String> = b.traits.iter().map(|segs| segs.join("::")).collect();
                format!("{tp}: {}", trs.join(" + "))
            } else {
                tp.clone()
            }
        })
        .collect();
    format!("<{}>", rendered.join(", "))
}

fn format_type(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { name, args, .. } => {
            if args.is_empty() {
                name.clone()
            } else {
                let args: Vec<String> = args.iter().map(format_type).collect();
                format!("{name}<{}>", args.join(", "))
            }
        }
        TypeExpr::Fn {
            params,
            return_type,
            ..
        } => {
            let params: Vec<String> = params.iter().map(format_type).collect();
            format!("Fn({}) -> {}", params.join(", "), format_type(return_type))
        }
        TypeExpr::DynTrait { path, .. } => format!("dyn {}", path.join("::")),
    }
}

fn format_params(params: &[Param]) -> String {
    params
        .iter()
        .map(|p| format!("{}: {}", p.name, format_type(&p.ty)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_params_with_self(has_self: bool, params: &[Param]) -> String {
    let mut parts = Vec::new();
    if has_self {
        parts.push("self".to_string());
    }
    for p in params {
        parts.push(format!("{}: {}", p.name, format_type(&p.ty)));
    }
    parts.join(", ")
}

fn format_ret(ret: Option<&TypeExpr>) -> String {
    match ret {
        Some(t) => format!(" -> {}", format_type(t)),
        None => String::new(),
    }
}

fn format_effects(effects: &[EffectRef]) -> String {
    effects
        .iter()
        .map(EffectRef::as_dotted)
        .collect::<Vec<_>>()
        .join(", ")
}
