use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use vitro_syntax::{
    Block, CapabilityDecl, ElseBranch, EnumDecl, Expr, ExprKind, FnDecl, Item, Module, Param,
    Pattern, PatternKind, Stmt, StructDecl, TypeAliasDecl, TypeExpr, UnaryOp, VariantKind,
};

use crate::CodegenError;
use crate::prelude::{
    BUILTIN_CAP_FS_BODY, BUILTIN_CAP_HTTP_BODY, BUILTIN_CAP_IO_BODY, BUILTIN_CAP_JSON_BODY,
    BUILTIN_CAP_LOG_BODY, BUILTIN_CAP_SYS_CLOCK_BODY, PRELUDE_HEADER, builtin_capability_methods,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum InferredTy {
    Int,
    Float,
    Bool,
    String,
    Unit,
    List(Box<InferredTy>),
    Map(Box<InferredTy>, Box<InferredTy>),
    Option(Box<InferredTy>),
    Result(Box<InferredTy>, Box<InferredTy>),
    Named(String),
    Unknown,
}

pub fn emit_rust(module: &Module) -> Result<String, CodegenError> {
    let mut emitter = Emitter::new(module);
    emitter.emit_module(module)?;
    Ok(emitter.out)
}

struct Emitter {
    out: String,
    aliases: HashMap<String, TypeAliasDecl>,
    capabilities: HashMap<String, CapabilityDecl>,
    structs: HashMap<String, StructDecl>,
    enums: HashMap<String, EnumDecl>,
    functions: HashMap<String, FnDecl>,
    scopes: Vec<HashMap<String, InferredTy>>,
    tmp_counter: usize,
}

impl Emitter {
    fn new(module: &Module) -> Self {
        let mut aliases = HashMap::new();
        let mut capabilities = HashMap::new();
        let mut structs = HashMap::new();
        let mut enums = HashMap::new();
        let mut functions = HashMap::new();

        for item in &module.items {
            match item {
                Item::TypeAlias(t) => {
                    aliases.insert(t.name.clone(), t.clone());
                }
                Item::Capability(c) => {
                    capabilities.insert(c.name.clone(), c.clone());
                }
                Item::Struct(s) => {
                    structs.insert(s.name.clone(), s.clone());
                }
                Item::Enum(e) => {
                    enums.insert(e.name.clone(), e.clone());
                }
                Item::Function(f) => {
                    functions.insert(f.name.clone(), f.clone());
                }
                Item::Test(_) | Item::Mock(_) => {}
            }
        }

        Self {
            out: String::new(),
            aliases,
            capabilities,
            structs,
            enums,
            functions,
            scopes: Vec::new(),
            tmp_counter: 0,
        }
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

    fn emit_module(&mut self, module: &Module) -> Result<(), CodegenError> {
        let _ = writeln!(self.out, "// Vitro module: {}", module.path.join("::"));
        self.out.push_str(PRELUDE_HEADER);
        self.out.push('\n');

        self.emit_capability_modules(module);

        for item in &module.items {
            match item {
                Item::Capability(_) => {}
                Item::TypeAlias(t) => self.emit_type_alias(t)?,
                Item::Struct(s) => self.emit_struct(s),
                Item::Enum(e) => self.emit_enum(e),
                Item::Function(f) => self.emit_function(f)?,
                Item::Test(t) => {
                    let _ = writeln!(self.out, "// test \"{}\" skipped in AOT build\n", t.name);
                }
                Item::Mock(m) => {
                    let _ = writeln!(self.out, "// mock `{}` skipped in AOT build\n", m.capability);
                }
            }
        }

        Ok(())
    }

    fn emit_capability_modules(&mut self, module: &Module) {
        let builtins: [(&str, &str); 6] = [
            ("io", BUILTIN_CAP_IO_BODY),
            ("sys_clock", BUILTIN_CAP_SYS_CLOCK_BODY),
            ("fs", BUILTIN_CAP_FS_BODY),
            ("log", BUILTIN_CAP_LOG_BODY),
            ("json", BUILTIN_CAP_JSON_BODY),
            ("http", BUILTIN_CAP_HTTP_BODY),
        ];

        let mut custom_caps_for_builtin: HashMap<&str, Vec<&CapabilityDecl>> = HashMap::new();
        for item in &module.items {
            if let Item::Capability(c) = item
                && let Some((key, _)) = builtins.iter().find(|(name, _)| *name == c.name)
            {
                custom_caps_for_builtin.entry(*key).or_default().push(c);
            }
        }

        for (cap_name, body) in builtins {
            let _ = writeln!(self.out, "pub mod {} {{", safe_ident(cap_name));
            let _ = writeln!(self.out, "    use super::*;");
            self.out.push_str(body);
            self.out.push('\n');
            if let Some(decls) = custom_caps_for_builtin.get(cap_name) {
                let builtin_methods = builtin_capability_methods(cap_name).unwrap_or(&[]);
                for decl in decls {
                    for method in &decl.methods {
                        if !builtin_methods.contains(&method.name.as_str()) {
                            self.emit_cap_stub_method(&decl.name, method);
                        }
                    }
                }
            }
            self.out.push_str("}\n\n");
        }

        let mut emitted_custom = HashSet::new();
        for item in &module.items {
            if let Item::Capability(c) = item
                && builtin_capability_methods(&c.name).is_none()
                && emitted_custom.insert(c.name.clone())
            {
                let _ = writeln!(self.out, "pub mod {} {{", safe_ident(&c.name));
                let _ = writeln!(self.out, "    use super::*;");
                for method in &c.methods {
                    self.emit_cap_stub_method(&c.name, method);
                }
                self.out.push_str("}\n\n");
            }
        }
    }

    fn emit_cap_stub_method(&mut self, cap_name: &str, method: &vitro_syntax::CapMethod) {
        let params: Vec<String> = method
            .params
            .iter()
            .map(|p| format!("{}: {}", safe_ident(&p.name), self.emit_type_expr(&p.ty)))
            .collect();
        let ret = method
            .return_type
            .as_ref()
            .map(|t| self.emit_type_expr(t))
            .unwrap_or_else(|| "()".to_string());
        let _ = writeln!(
            self.out,
            "    pub fn {}({}) -> {} {{",
            safe_ident(&method.name),
            params.join(", "),
            ret
        );
        let _ = writeln!(
            self.out,
            "        panic!(\"unimplemented capability `{}.{}`\");",
            cap_name, method.name
        );
        self.out.push_str("    }\n");
    }

    fn emit_type_alias(&mut self, decl: &TypeAliasDecl) -> Result<(), CodegenError> {
        let base_ty = self.emit_type_expr(&decl.base);
        let name = safe_ident(&decl.name);
        let _ = writeln!(self.out, "pub type {name} = {base_ty};");
        let _ = writeln!(
            self.out,
            "pub fn __vitro_refine_{}(v: &{base_ty}) -> bool {{",
            decl.name
        );

        let mut checks = Vec::new();
        if self.aliases.contains_key(&decl.base.name) {
            checks.push(format!("__vitro_refine_{}(v)", decl.base.name));
        }
        if let Some(constraint) = &decl.constraint {
            let expr_str = self.emit_constraint_expr(constraint)?;
            checks.push(expr_str);
        }
        if checks.is_empty() {
            self.out.push_str("    true\n");
        } else {
            let _ = writeln!(self.out, "    {}", checks.join(" && "));
        }
        self.out.push_str("}\n\n");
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
            } => {
                let r = self.emit_constraint_expr(receiver)?;
                let mut a_strs = Vec::with_capacity(args.len());
                for a in args {
                    a_strs.push(self.emit_constraint_expr(a)?);
                }
                Ok(emit_value_method_call(&r, method, &a_strs))
            }
            _ => self.emit_expr(expr),
        }
    }

    fn emit_struct(&mut self, decl: &StructDecl) {
        self.out.push_str("#[derive(Clone, Debug, PartialEq)]\n");
        let _ = writeln!(self.out, "pub struct {} {{", safe_ident(&decl.name));
        for f in &decl.fields {
            let _ = writeln!(
                self.out,
                "    pub {}: {},",
                safe_ident(&f.name),
                self.emit_type_expr(&f.ty)
            );
        }
        self.out.push_str("}\n\n");
    }

    fn emit_enum(&mut self, decl: &EnumDecl) {
        self.out.push_str("#[derive(Clone, Debug, PartialEq)]\n");
        let _ = writeln!(self.out, "pub enum {} {{", safe_ident(&decl.name));
        for v in &decl.variants {
            let v_name = safe_ident(&v.name);
            match &v.kind {
                VariantKind::Unit => {
                    let _ = writeln!(self.out, "    {v_name},");
                }
                VariantKind::Tuple(tys) => {
                    let ts: Vec<String> = tys.iter().map(|t| self.emit_type_expr(t)).collect();
                    let _ = writeln!(self.out, "    {v_name}({}),", ts.join(", "));
                }
                VariantKind::Struct(fields) => {
                    let _ = writeln!(self.out, "    {v_name} {{");
                    for f in fields {
                        let _ = writeln!(
                            self.out,
                            "        {}: {},",
                            safe_ident(&f.name),
                            self.emit_type_expr(&f.ty)
                        );
                    }
                    self.out.push_str("    },\n");
                }
            }
        }
        self.out.push_str("}\n\n");
    }

    fn emit_function(&mut self, func: &FnDecl) -> Result<(), CodegenError> {
        let is_main = func.name == "main";
        let ret_ty = func
            .return_type
            .as_ref()
            .map(|t| self.emit_type_expr(t))
            .unwrap_or_else(|| "()".to_string());
        let inferred_ret = func
            .return_type
            .as_ref()
            .map(|t| self.infer_type_expr(t))
            .unwrap_or(InferredTy::Unit);

        let is_main_result_or_unit = if is_main {
            match &func.return_type {
                None => true,
                Some(t) if t.name == "Unit" => true,
                Some(t) if t.name == "Result" && t.args.len() == 2 && t.args[0].name == "Unit" => {
                    true
                }
                Some(_) => false,
            }
        } else {
            false
        };

        let rust_fn_name = if is_main && !is_main_result_or_unit {
            "__vitro_user_main".to_string()
        } else {
            safe_ident(&func.name)
        };

        let params_str: Vec<String> = func
            .params
            .iter()
            .map(|p| format!("{}: {}", safe_ident(&p.name), self.emit_type_expr(&p.ty)))
            .collect();

        let vis = if is_main && is_main_result_or_unit {
            ""
        } else {
            "pub "
        };
        if ret_ty == "()" {
            let _ = writeln!(
                self.out,
                "{vis}fn {rust_fn_name}({}) {{",
                params_str.join(", ")
            );
        } else {
            let _ = writeln!(
                self.out,
                "{vis}fn {rust_fn_name}({}) -> {ret_ty} {{",
                params_str.join(", ")
            );
        }

        self.push_scope();
        for p in &func.params {
            let ty = self.infer_type_expr(&p.ty);
            self.insert_local(&p.name, ty);
        }

        // Parameter refinement assertions
        for p in &func.params {
            self.emit_param_refinement_assert(p, 1);
        }

        // Preconditions (`requires`)
        for req in &func.requires {
            let req_str = self.emit_expr(req)?;
            let _ = writeln!(
                self.out,
                "    assert!({req_str}, \"requires contract failed in `{}`\");",
                escape_for_rust_fmt(&func.name)
            );
        }

        let ret_alias_name = func
            .return_type
            .as_ref()
            .filter(|t| self.aliases.contains_key(&t.name))
            .map(|t| t.name.clone());

        let needs_post_check = !func.ensures.is_empty() || ret_alias_name.is_some();
        if needs_post_check {
            let _ = writeln!(self.out, "    let __res: {ret_ty} = (|| -> {ret_ty} {{");
            self.emit_block_inner(&func.body, 2)?;
            self.out.push_str("    })();\n");

            for ens in &func.ensures {
                match &ens.kind {
                    ExprKind::Closure { params, body } if params.len() == 1 => {
                        let p_name = &params[0];
                        self.push_scope();
                        self.insert_local(p_name, inferred_ret.clone());
                        let body_str = self.emit_expr(body)?;
                        self.pop_scope();
                        let _ = writeln!(
                            self.out,
                            "    assert!((|{}: {ret_ty}| {body_str})(__res.clone()), \"ensures contract failed in `{}`\");",
                            safe_ident(p_name),
                            escape_for_rust_fmt(&func.name)
                        );
                    }
                    _ => {
                        let ens_str = self.emit_expr(ens)?;
                        let _ = writeln!(
                            self.out,
                            "    assert!({ens_str}, \"ensures contract failed in `{}`\");",
                            escape_for_rust_fmt(&func.name)
                        );
                    }
                }
            }

            if let Some(alias_name) = ret_alias_name {
                let _ = writeln!(
                    self.out,
                    "    assert!(__vitro_refine_{alias_name}(&__res), \"refinement failed for return value of type `{alias_name}`\");"
                );
            }

            self.out.push_str("    __res\n");
        } else {
            self.emit_block_inner(&func.body, 1)?;
        }

        self.pop_scope();
        self.out.push_str("}\n\n");

        if is_main && !is_main_result_or_unit {
            self.out.push_str("fn main() {\n    let _ = __vitro_user_main();\n}\n\n");
        }

        Ok(())
    }

    fn emit_param_refinement_assert(&mut self, param: &Param, indent: usize) {
        if self.aliases.contains_key(&param.ty.name) {
            let pad = "    ".repeat(indent);
            let _ = writeln!(
                self.out,
                "{pad}assert!(__vitro_refine_{}(&{}), \"refinement failed for parameter `{}` of type `{}`\");",
                param.ty.name,
                safe_ident(&param.name),
                escape_for_rust_fmt(&param.name),
                escape_for_rust_fmt(&param.ty.name),
            );
        }
    }

    fn emit_block_str(&mut self, block: &Block, indent: usize) -> Result<String, CodegenError> {
        let mut buf = String::new();
        buf.push_str("{\n");
        let saved = std::mem::take(&mut self.out);
        self.emit_block_inner(block, indent + 1)?;
        buf.push_str(&self.out);
        self.out = saved;
        let pad = "    ".repeat(indent);
        let _ = write!(buf, "{pad}}}");
        Ok(buf)
    }

    fn emit_block_inner(&mut self, block: &Block, indent: usize) -> Result<(), CodegenError> {
        let pad = "    ".repeat(indent);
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
                    let val_str = self.emit_expr(value)?;
                    let inferred = if let Some(t) = ty {
                        self.infer_type_expr(t)
                    } else {
                        self.infer_expr_ty(value)
                    };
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
                    let val_str = self.emit_expr(value)?;
                    let _ = writeln!(self.out, "{pad}{} = {val_str};", safe_ident(target));
                }
                Stmt::Return { value, .. } => {
                    if let Some(expr) = value {
                        let v = self.emit_expr(expr)?;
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
            let t = self.emit_expr_with_indent(tail, indent)?;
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
        match &expr.kind {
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
                if name == "None" && !self.has_local("None") {
                    Ok("None".to_string())
                } else {
                    let ident = safe_ident(name);
                    if matches!(self.lookup_local(name), Some(InferredTy::Unknown) | None) {
                        Ok(format!("Clone::clone(&{ident})"))
                    } else {
                        Ok(format!("{ident}.clone()"))
                    }
                }
            }
            ExprKind::Path(segments) => Ok(segments
                .iter()
                .map(|s| safe_ident(s))
                .collect::<Vec<_>>()
                .join("::")),
            ExprKind::Binary { op, left, right } => {
                let l = self.emit_expr_with_indent(left, indent)?;
                let r = self.emit_expr_with_indent(right, indent)?;
                if *op == vitro_syntax::BinOp::Add {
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
                let mut arg_strs = Vec::with_capacity(args.len());
                for a in args {
                    arg_strs.push(self.emit_expr_with_indent(a, indent)?);
                }
                match &callee.kind {
                    ExprKind::Ident(name) => {
                        let callee_name = if !self.has_local(name)
                            && !self.functions.contains_key(name)
                        {
                            match name.as_str() {
                                "Ok" => "Ok".to_string(),
                                "Err" => "Err".to_string(),
                                "Some" => "Some".to_string(),
                                "assert" => "__vitro_assert".to_string(),
                                "to_string" => "__vitro_to_string".to_string(),
                                "min" => "__vitro_min".to_string(),
                                "max" => "__vitro_max".to_string(),
                                _ => safe_ident(name),
                            }
                        } else {
                            safe_ident(name)
                        };
                        Ok(format!("{callee_name}({})", arg_strs.join(", ")))
                    }
                    ExprKind::Path(segments) => {
                        if segments.len() == 2 && segments[0] == "Map" && segments[1] == "new" {
                            Ok("BTreeMap::new()".to_string())
                        } else {
                            let path = segments
                                .iter()
                                .map(|s| safe_ident(s))
                                .collect::<Vec<_>>()
                                .join("::");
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
                args,
            } => {
                let mut arg_strs = Vec::with_capacity(args.len());
                for a in args {
                    arg_strs.push(self.emit_expr_with_indent(a, indent)?);
                }
                if let ExprKind::Ident(cap_name) = &receiver.kind
                    && !self.has_local(cap_name)
                    && self.is_capability(cap_name)
                {
                    return Ok(format!(
                        "{}::{}({})",
                        safe_ident(cap_name),
                        safe_ident(method),
                        arg_strs.join(", ")
                    ));
                }
                let recv_str = self.emit_borrow_target(receiver, indent)?;
                Ok(emit_value_method_call(&recv_str, method, &arg_strs))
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
                let p = path
                    .iter()
                    .map(|s| safe_ident(s))
                    .collect::<Vec<_>>()
                    .join("::");
                let mut fs = Vec::with_capacity(fields.len());
                for f in fields {
                    let v = self.emit_expr_with_indent(&f.value, indent)?;
                    fs.push(format!("{}: {v}", safe_ident(&f.name)));
                }
                Ok(format!("{p} {{ {} }}", fs.join(", ")))
            }
            ExprKind::ListLit(items) => {
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    parts.push(self.emit_expr_with_indent(item, indent)?);
                }
                Ok(format!("vec![{}]", parts.join(", ")))
            }
            ExprKind::Try(inner) => {
                let s = self.emit_expr_with_indent(inner, indent)?;
                Ok(format!("({s})?"))
            }
            ExprKind::Closure { params, body } => {
                self.push_scope();
                for p in params {
                    self.insert_local(p, InferredTy::Unknown);
                }
                let b = self.emit_expr_with_indent(body, indent)?;
                self.pop_scope();
                let ps: Vec<String> = params.iter().map(|p| safe_ident(p)).collect();
                Ok(format!("|{}| {b}", ps.join(", ")))
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.emit_if(cond, then_branch, else_branch.as_ref(), indent),
            ExprKind::Match { scrutinee, arms } => self.emit_match(scrutinee, arms, indent),
            ExprKind::While { cond, body } => {
                let c = self.emit_expr_with_indent(cond, indent)?;
                let b = self.emit_block_str(body, indent)?;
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
                let b = self.emit_block_str(body, indent)?;
                self.pop_scope();
                Ok(format!("for {} in {iter_str} {b}", safe_ident(var)))
            }
            ExprKind::Break => Ok("break".to_string()),
            ExprKind::Continue => Ok("continue".to_string()),
            ExprKind::Block(blk) => self.emit_block_str(blk, indent),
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

    fn emit_if(
        &mut self,
        cond: &Expr,
        then_branch: &Block,
        else_branch: Option<&ElseBranch>,
        indent: usize,
    ) -> Result<String, CodegenError> {
        let c = self.emit_expr_with_indent(cond, indent)?;
        let then_s = self.emit_block_str(then_branch, indent)?;
        match else_branch {
            None => Ok(format!("if {c} {then_s}")),
            Some(ElseBranch::Block(blk)) => {
                let else_s = self.emit_block_str(blk, indent)?;
                Ok(format!("if {c} {then_s} else {else_s}"))
            }
            Some(ElseBranch::If(elif)) => {
                let elif_s = self.emit_expr_with_indent(elif, indent)?;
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
        let pad = "    ".repeat(indent);
        let arm_pad = "    ".repeat(indent + 1);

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
                let p = path
                    .iter()
                    .map(|s| safe_ident(s))
                    .collect::<Vec<_>>()
                    .join("::");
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
                let p = path
                    .iter()
                    .map(|s| safe_ident(s))
                    .collect::<Vec<_>>()
                    .join("::");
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
        match ty.name.as_str() {
            "Int" => "i64".to_string(),
            "Float" => "f64".to_string(),
            "Bool" => "bool".to_string(),
            "String" => "String".to_string(),
            "Unit" => "()".to_string(),
            "Option" => {
                let inner = ty
                    .args
                    .first()
                    .map(|t| self.emit_type_expr(t))
                    .unwrap_or_else(|| "()".to_string());
                format!("Option<{inner}>")
            }
            "Result" => {
                let ok = ty
                    .args
                    .first()
                    .map(|t| self.emit_type_expr(t))
                    .unwrap_or_else(|| "()".to_string());
                let err = ty
                    .args
                    .get(1)
                    .map(|t| self.emit_type_expr(t))
                    .unwrap_or_else(|| "String".to_string());
                format!("Result<{ok}, {err}>")
            }
            "List" => {
                let item = ty
                    .args
                    .first()
                    .map(|t| self.emit_type_expr(t))
                    .unwrap_or_else(|| "()".to_string());
                format!("Vec<{item}>")
            }
            "Map" => {
                let k = ty
                    .args
                    .first()
                    .map(|t| self.emit_type_expr(t))
                    .unwrap_or_else(|| "String".to_string());
                let v = ty
                    .args
                    .get(1)
                    .map(|t| self.emit_type_expr(t))
                    .unwrap_or_else(|| "()".to_string());
                format!("BTreeMap<{k}, {v}>")
            }
            other => {
                if ty.args.is_empty() {
                    safe_ident(other)
                } else {
                    let args: Vec<String> = ty.args.iter().map(|t| self.emit_type_expr(t)).collect();
                    format!("{}<{}>", safe_ident(other), args.join(", "))
                }
            }
        }
    }

    fn infer_type_expr(&self, ty: &TypeExpr) -> InferredTy {
        self.infer_type_expr_inner(ty, &mut HashSet::new())
    }

    fn infer_type_expr_inner(&self, ty: &TypeExpr, visiting: &mut HashSet<String>) -> InferredTy {
        match ty.name.as_str() {
            "Int" => InferredTy::Int,
            "Float" => InferredTy::Float,
            "Bool" => InferredTy::Bool,
            "String" => InferredTy::String,
            "Unit" => InferredTy::Unit,
            "Option" => {
                let inner = ty
                    .args
                    .first()
                    .map(|t| self.infer_type_expr_inner(t, visiting))
                    .unwrap_or(InferredTy::Unknown);
                InferredTy::Option(Box::new(inner))
            }
            "Result" => {
                let ok = ty
                    .args
                    .first()
                    .map(|t| self.infer_type_expr_inner(t, visiting))
                    .unwrap_or(InferredTy::Unknown);
                let err = ty
                    .args
                    .get(1)
                    .map(|t| self.infer_type_expr_inner(t, visiting))
                    .unwrap_or(InferredTy::Unknown);
                InferredTy::Result(Box::new(ok), Box::new(err))
            }
            "List" => {
                let item = ty
                    .args
                    .first()
                    .map(|t| self.infer_type_expr_inner(t, visiting))
                    .unwrap_or(InferredTy::Unknown);
                InferredTy::List(Box::new(item))
            }
            "Map" => {
                let k = ty
                    .args
                    .first()
                    .map(|t| self.infer_type_expr_inner(t, visiting))
                    .unwrap_or(InferredTy::Unknown);
                let v = ty
                    .args
                    .get(1)
                    .map(|t| self.infer_type_expr_inner(t, visiting))
                    .unwrap_or(InferredTy::Unknown);
                InferredTy::Map(Box::new(k), Box::new(v))
            }
            other => {
                if let Some(alias) = self.aliases.get(other)
                    && visiting.insert(other.to_string())
                {
                    let res = self.infer_type_expr_inner(&alias.base, visiting);
                    visiting.remove(other);
                    res
                } else {
                    InferredTy::Named(other.to_string())
                }
            }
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
                vitro_syntax::BinOp::Add => {
                    let l = self.infer_expr_ty(left);
                    if l != InferredTy::Unknown {
                        l
                    } else {
                        self.infer_expr_ty(right)
                    }
                }
                vitro_syntax::BinOp::Eq
                | vitro_syntax::BinOp::NotEq
                | vitro_syntax::BinOp::Lt
                | vitro_syntax::BinOp::LtEq
                | vitro_syntax::BinOp::Gt
                | vitro_syntax::BinOp::GtEq
                | vitro_syntax::BinOp::And
                | vitro_syntax::BinOp::Or => InferredTy::Bool,
                _ => self.infer_expr_ty(left),
            },
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Ident(name) => {
                    if name == "to_string" && !self.has_local(name) && !self.functions.contains_key(name)
                    {
                        InferredTy::String
                    } else if let Some(f) = self.functions.get(name) {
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
                ..
            } => {
                if let ExprKind::Ident(cap) = &receiver.kind
                    && !self.has_local(cap)
                {
                    if cap == "json"
                        && matches!(
                            method.as_str(),
                            "stringify_str" | "stringify_int" | "pair" | "object"
                        )
                    {
                        return InferredTy::String;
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
                    "trim" | "to_upper" | "to_lower" => InferredTy::String,
                    "len" => InferredTy::Int,
                    "is_empty" | "contains" | "starts_with" | "contains_key" => InferredTy::Bool,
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
            ExprKind::StructLit { path, .. } if path.len() == 1 => {
                InferredTy::Named(path[0].clone())
            }
            _ => InferredTy::Unknown,
        }
    }
}

fn emit_binary_op(op: vitro_syntax::BinOp, l: &str, r: &str) -> String {
    use vitro_syntax::BinOp;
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

fn emit_value_method_call(recv: &str, method: &str, args: &[String]) -> String {
    match method {
        "len" => format!("VitroLen::__vt_len(&({recv}))"),
        "get" if args.len() == 1 => format!("VitroGet::__vt_get(&({recv}), {})", args[0]),
        "is_empty" if args.is_empty() => format!("({recv}).is_empty()"),
        "push" if args.len() == 1 => format!("__vt_list_push(&({recv}), {})", args[0]),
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
        "starts_with" if args.len() == 1 => {
            format!("({recv}).starts_with(({}).as_str())", args[0])
        }
        "trim" if args.is_empty() => format!("({recv}).trim().to_string()"),
        "to_upper" if args.is_empty() => format!("({recv}).to_uppercase()"),
        "to_lower" if args.is_empty() => format!("({recv}).to_lowercase()"),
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
