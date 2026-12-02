use std::fmt::Write as _;

use crate::ast::*;

/// Formats a parsed Vitro [`Module`] into canonical, idempotent `.vt` source code.
pub fn format_module(module: &Module) -> String {
    let mut f = Formatter::new(&module.comments);
    f.format_module(module);
    f.out
}

struct Formatter<'a> {
    out: String,
    comments: &'a [Comment],
    next_comment: usize,
}

impl<'a> Formatter<'a> {
    fn new(comments: &'a [Comment]) -> Self {
        Self {
            out: String::new(),
            comments,
            next_comment: 0,
        }
    }

    fn push_indent(&mut self, indent: usize) {
        for _ in 0..indent {
            self.out.push_str("  ");
        }
    }

    fn has_comments_before(&self, byte_offset: usize) -> bool {
        self.comments
            .get(self.next_comment)
            .is_some_and(|c| c.span.start < byte_offset)
    }

    fn has_comments_in_range(&self, start: usize, end: usize) -> bool {
        self.comments
            .get(self.next_comment)
            .is_some_and(|c| c.span.start >= start && c.span.start < end)
    }

    fn emit_comments_before(&mut self, byte_offset: usize, indent: usize) -> bool {
        let mut emitted = false;
        while let Some(c) = self.comments.get(self.next_comment) {
            if c.span.start >= byte_offset {
                break;
            }
            self.push_indent(indent);
            self.out.push_str(&c.text);
            self.out.push('\n');
            self.next_comment += 1;
            emitted = true;
        }
        emitted
    }

    fn emit_trailing_comment(&mut self, line: usize, min_start: usize) {
        if let Some(c) = self.comments.get(self.next_comment)
            && c.span.line == line
            && c.span.start >= min_start
        {
            self.out.push(' ');
            self.out.push_str(&c.text);
            self.next_comment += 1;
        }
    }

    fn emit_remaining_comments(&mut self, indent: usize) {
        while let Some(c) = self.comments.get(self.next_comment) {
            self.push_indent(indent);
            self.out.push_str(&c.text);
            self.out.push('\n');
            self.next_comment += 1;
        }
    }

    fn format_module(&mut self, module: &Module) {
        self.emit_comments_before(module.span.start, 0);
        let _ = write!(self.out, "module {}", module.path.join("::"));
        self.emit_trailing_comment(module.span.line, module.span.start);
        self.out.push('\n');

        let mut prev_was_import = false;
        for item in &module.items {
            let item_span = item.span();
            let is_import = matches!(item, Item::Import(_));
            let has_comment_before = self.has_comments_before(item_span.start);
            if !prev_was_import || !is_import || has_comment_before {
                self.out.push('\n');
            }
            self.emit_comments_before(item_span.start, 0);
            self.format_item(item, 0);
            self.emit_trailing_comment(item_span.end_line, item_span.end);
            self.out.push('\n');
            prev_was_import = is_import;
        }

        if self.next_comment < self.comments.len() {
            self.out.push('\n');
            self.emit_remaining_comments(0);
        }
    }

    fn format_item(&mut self, item: &Item, indent: usize) {
        match item {
            Item::Import(imp) => self.format_import(imp, indent),
            Item::Capability(cap) => self.format_capability(cap, indent),
            Item::TypeAlias(ta) => self.format_type_alias(ta, indent),
            Item::Struct(st) => self.format_struct(st, indent),
            Item::Enum(en) => self.format_enum(en, indent),
            Item::Trait(tr) => self.format_trait(tr, indent),
            Item::Impl(im) => self.format_impl(im, indent),
            Item::Function(func) => self.format_fn(func, indent),
            Item::Test(test) => self.format_test(test, indent),
            Item::Mock(mock) => self.format_mock(mock, indent),
        }
    }

    fn format_import(&mut self, imp: &ImportDecl, indent: usize) {
        self.push_indent(indent);
        let _ = write!(self.out, "import {}", imp.path.join("::"));
        match &imp.items {
            ImportItems::Module => {}
            ImportItems::All => self.out.push_str("::*"),
            ImportItems::Named(names) => {
                let _ = write!(self.out, "::{{{}}}", names.join(", "));
            }
        }
    }

    fn format_capability(&mut self, cap: &CapabilityDecl, indent: usize) {
        self.push_indent(indent);
        let vis = if cap.is_pub { "pub " } else { "" };
        let has_inside = self.has_comments_in_range(cap.span.start, cap.span.end);
        if cap.methods.is_empty() && !has_inside {
            let _ = write!(self.out, "{vis}capability {} {{}}", cap.name);
            return;
        }
        let _ = write!(self.out, "{vis}capability {} {{", cap.name);
        self.emit_trailing_comment(cap.span.line, cap.span.start);
        self.out.push('\n');
        for m in &cap.methods {
            self.emit_comments_before(m.span.start, indent + 1);
            self.format_cap_method(m, indent + 1);
            self.emit_trailing_comment(m.span.end_line, m.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(cap.span.end, indent + 1);
        self.push_indent(indent);
        self.out.push('}');
    }

    fn format_cap_method(&mut self, m: &CapMethod, indent: usize) {
        let params_inline = format_params_inline(&m.params);
        let ret = format_ret_opt(m.return_type.as_ref());
        let eff = format_effects_opt(&m.effects);
        let single_line = format!("fn {}({}){}{}", m.name, params_inline, ret, eff);
        self.push_indent(indent);
        if indent * 2 + single_line.len() <= 80 || m.params.is_empty() {
            self.out.push_str(&single_line);
        } else {
            let _ = writeln!(self.out, "fn {}(", m.name);
            for p in &m.params {
                self.push_indent(indent + 1);
                let _ = writeln!(self.out, "{}: {},", p.name, format_type_expr(&p.ty));
            }
            self.push_indent(indent);
            let _ = write!(self.out, "){}{}", ret, eff);
        }
    }

    fn format_type_alias(&mut self, ta: &TypeAliasDecl, indent: usize) {
        self.push_indent(indent);
        let vis = if ta.is_pub { "pub " } else { "" };
        let tp = format_type_params(&ta.type_params);
        let _ = write!(
            self.out,
            "{vis}type {}{} = {}",
            ta.name,
            tp,
            format_type_expr(&ta.base)
        );
        if let Some(constraint) = &ta.constraint {
            self.out.push('(');
            self.format_expr(constraint, indent, true);
            self.out.push(')');
        }
    }

    fn format_struct(&mut self, st: &StructDecl, indent: usize) {
        self.push_indent(indent);
        let vis = if st.is_pub { "pub " } else { "" };
        let tp = format_type_params(&st.type_params);
        let has_inside = self.has_comments_in_range(st.span.start, st.span.end);
        if st.fields.is_empty() && !has_inside {
            let _ = write!(self.out, "{vis}struct {}{} {{}}", st.name, tp);
            return;
        }
        let _ = write!(self.out, "{vis}struct {}{} {{", st.name, tp);
        self.emit_trailing_comment(st.span.line, st.span.start);
        self.out.push('\n');
        for field in &st.fields {
            self.emit_comments_before(field.span.start, indent + 1);
            self.push_indent(indent + 1);
            let _ = write!(self.out, "{}: {},", field.name, format_type_expr(&field.ty));
            self.emit_trailing_comment(field.span.end_line, field.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(st.span.end, indent + 1);
        self.push_indent(indent);
        self.out.push('}');
    }

    fn format_enum(&mut self, en: &EnumDecl, indent: usize) {
        self.push_indent(indent);
        let vis = if en.is_pub { "pub " } else { "" };
        let tp = format_type_params(&en.type_params);
        let has_inside = self.has_comments_in_range(en.span.start, en.span.end);
        if en.variants.is_empty() && !has_inside {
            let _ = write!(self.out, "{vis}enum {}{} {{}}", en.name, tp);
            return;
        }
        let _ = write!(self.out, "{vis}enum {}{} {{", en.name, tp);
        self.emit_trailing_comment(en.span.line, en.span.start);
        self.out.push('\n');
        for variant in &en.variants {
            self.emit_comments_before(variant.span.start, indent + 1);
            self.push_indent(indent + 1);
            match &variant.kind {
                VariantKind::Unit => {
                    let _ = write!(self.out, "{},", variant.name);
                }
                VariantKind::Tuple(tys) => {
                    let inner: Vec<String> = tys.iter().map(format_type_expr).collect();
                    let _ = write!(self.out, "{}({}),", variant.name, inner.join(", "));
                }
                VariantKind::Struct(fields) => {
                    let inner: Vec<String> = fields
                        .iter()
                        .map(|f| format!("{}: {}", f.name, format_type_expr(&f.ty)))
                        .collect();
                    let _ = write!(self.out, "{} {{ {} }},", variant.name, inner.join(", "));
                }
            }
            self.emit_trailing_comment(variant.span.end_line, variant.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(en.span.end, indent + 1);
        self.push_indent(indent);
        self.out.push('}');
    }

    fn format_trait(&mut self, tr: &TraitDecl, indent: usize) {
        self.push_indent(indent);
        let vis = if tr.is_pub { "pub " } else { "" };
        let has_inside = self.has_comments_in_range(tr.span.start, tr.span.end);
        if tr.assoc_types.is_empty() && tr.methods.is_empty() && !has_inside {
            let _ = write!(self.out, "{vis}trait {} {{}}", tr.name);
            return;
        }
        let _ = write!(self.out, "{vis}trait {} {{", tr.name);
        self.emit_trailing_comment(tr.span.line, tr.span.start);
        self.out.push('\n');
        for assoc in &tr.assoc_types {
            self.emit_comments_before(assoc.span.start, indent + 1);
            self.push_indent(indent + 1);
            let _ = write!(self.out, "type {}", assoc.name);
            self.emit_trailing_comment(assoc.span.end_line, assoc.span.end);
            self.out.push('\n');
        }
        for m in &tr.methods {
            self.emit_comments_before(m.span.start, indent + 1);
            self.format_trait_method(m, indent + 1);
            self.emit_trailing_comment(m.span.end_line, m.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(tr.span.end, indent + 1);
        self.push_indent(indent);
        self.out.push('}');
    }

    fn format_trait_method(&mut self, m: &TraitMethod, indent: usize) {
        let async_kw = if m.is_async { "async " } else { "" };
        let params_inline = format_params_inline_with_self(m.has_self, &m.params);
        let ret = format_ret_opt(m.return_type.as_ref());
        let eff = format_effects_opt(&m.effects);
        let single_line = format!("{async_kw}fn {}({params_inline}){ret}{eff}", m.name);
        self.push_indent(indent);
        if indent * 2 + single_line.len() <= 80 || m.params.is_empty() {
            self.out.push_str(&single_line);
        } else {
            let _ = writeln!(self.out, "{async_kw}fn {}(", m.name);
            if m.has_self {
                self.push_indent(indent + 1);
                self.out.push_str("self,\n");
            }
            for p in &m.params {
                self.push_indent(indent + 1);
                let _ = writeln!(self.out, "{}: {},", p.name, format_type_expr(&p.ty));
            }
            self.push_indent(indent);
            let _ = write!(self.out, "){}{}", ret, eff);
        }
        if let Some(body) = &m.default_body {
            self.out.push(' ');
            self.format_block(body, indent);
        }
    }

    fn format_impl(&mut self, im: &ImplDecl, indent: usize) {
        self.push_indent(indent);
        let header = match &im.trait_name {
            Some(tr) => format!(
                "impl {} for {}",
                tr.join("::"),
                format_type_expr(&im.target_type)
            ),
            None => format!("impl {}", format_type_expr(&im.target_type)),
        };
        let has_inside = self.has_comments_in_range(im.span.start, im.span.end);
        if im.assoc_types.is_empty() && im.methods.is_empty() && !has_inside {
            let _ = write!(self.out, "{header} {{}}");
            return;
        }
        let _ = write!(self.out, "{header} {{");
        self.emit_trailing_comment(im.span.line, im.span.start);
        self.out.push('\n');
        for assoc in &im.assoc_types {
            self.emit_comments_before(assoc.span.start, indent + 1);
            self.push_indent(indent + 1);
            let _ = write!(self.out, "type {} = {}", assoc.name, format_type_expr(&assoc.ty));
            self.emit_trailing_comment(assoc.span.end_line, assoc.span.end);
            self.out.push('\n');
        }
        for m in &im.methods {
            self.emit_comments_before(m.span.start, indent + 1);
            self.format_fn(m, indent + 1);
            self.emit_trailing_comment(m.span.end_line, m.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(im.span.end, indent + 1);
        self.push_indent(indent);
        self.out.push('}');
    }

    fn format_fn(&mut self, func: &FnDecl, indent: usize) {
        self.push_indent(indent);
        let vis = if func.is_pub { "pub " } else { "" };
        let async_kw = if func.is_async { "async " } else { "" };
        let tp = format_type_params_with_bounds(&func.type_params, &func.type_bounds);
        let params_inline = format_params_inline_with_self(func.has_self, &func.params);
        let ret = format_ret_opt(func.return_type.as_ref());
        let eff = format_effects_opt(&func.effects);
        let has_contracts = !func.requires.is_empty() || !func.ensures.is_empty();

        let header_single = format!(
            "{vis}{async_kw}fn {}{}({}){}",
            func.name, tp, params_inline, ret
        );
        let multiline_params = !func.params.is_empty()
            && (indent * 2 + header_single.len() + eff.len() > 80);

        if multiline_params {
            let _ = writeln!(self.out, "{vis}{async_kw}fn {}{}(", func.name, tp);
            if func.has_self {
                self.push_indent(indent + 1);
                self.out.push_str("self,\n");
            }
            for p in &func.params {
                self.push_indent(indent + 1);
                let _ = writeln!(self.out, "{}: {},", p.name, format_type_expr(&p.ty));
            }
            self.push_indent(indent);
            let _ = write!(self.out, "){}", ret);
        } else {
            self.out.push_str(&header_single);
        }

        if !func.effects.is_empty() {
            if multiline_params
                || has_contracts
                || indent * 2 + header_single.len() + eff.len() + 2 > 80
            {
                self.out.push('\n');
                self.push_indent(indent + 1);
                self.out.push_str(eff.trim_start());
            } else {
                self.out.push_str(&eff);
            }
        }

        for req in &func.requires {
            self.out.push('\n');
            self.emit_comments_before(req.span.start, indent + 1);
            self.push_indent(indent + 1);
            self.out.push_str("requires ");
            self.format_expr(req, indent + 1, false);
            self.emit_trailing_comment(req.span.end_line, req.span.end);
        }

        for ens in &func.ensures {
            self.out.push('\n');
            self.emit_comments_before(ens.span.start, indent + 1);
            self.push_indent(indent + 1);
            self.out.push_str("ensures ");
            self.format_expr(ens, indent + 1, false);
            self.emit_trailing_comment(ens.span.end_line, ens.span.end);
        }

        if self.has_comments_before(func.body.span.start) {
            self.out.push('\n');
            self.emit_comments_before(func.body.span.start, indent);
            self.push_indent(indent);
        } else if has_contracts || (multiline_params && !func.effects.is_empty()) {
            self.out.push('\n');
            self.push_indent(indent);
        } else {
            self.out.push(' ');
        }
        self.format_block(&func.body, indent);
    }

    fn format_test(&mut self, test: &TestDecl, indent: usize) {
        self.push_indent(indent);
        let _ = write!(self.out, "test \"{}\" ", escape_string(&test.name));
        self.format_block(&test.body, indent);
    }

    fn format_mock(&mut self, mock: &MockDecl, indent: usize) {
        self.push_indent(indent);
        let has_inside = self.has_comments_in_range(mock.span.start, mock.span.end);
        if mock.methods.is_empty() && !has_inside {
            let _ = write!(self.out, "mock {} {{}}", mock.capability);
            return;
        }
        let _ = write!(self.out, "mock {} {{", mock.capability);
        self.emit_trailing_comment(mock.span.line, mock.span.start);
        self.out.push('\n');
        for m in &mock.methods {
            self.emit_comments_before(m.span.start, indent + 1);
            self.format_fn(m, indent + 1);
            self.emit_trailing_comment(m.span.end_line, m.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(mock.span.end, indent + 1);
        self.push_indent(indent);
        self.out.push('}');
    }

    fn format_block(&mut self, block: &Block, indent: usize) {
        let has_inside = self.has_comments_in_range(block.span.start, block.span.end);
        if block.stmts.is_empty() && block.tail.is_none() && !has_inside {
            self.out.push_str("{}");
            return;
        }
        self.out.push('{');
        self.emit_trailing_comment(block.span.line, block.span.start);
        self.out.push('\n');
        for stmt in &block.stmts {
            let s_span = stmt.span();
            self.emit_comments_before(s_span.start, indent + 1);
            self.format_stmt(stmt, indent + 1);
            self.emit_trailing_comment(s_span.end_line, s_span.end);
            self.out.push('\n');
        }
        if let Some(tail) = &block.tail {
            self.emit_comments_before(tail.span.start, indent + 1);
            self.push_indent(indent + 1);
            self.format_expr(tail, indent + 1, true);
            self.emit_trailing_comment(tail.span.end_line, tail.span.end);
            self.out.push('\n');
        }
        self.emit_comments_before(block.span.end, indent + 1);
        self.push_indent(indent);
        self.out.push('}');
    }

    fn format_stmt(&mut self, stmt: &Stmt, indent: usize) {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                ty,
                value,
                ..
            } => {
                self.push_indent(indent);
                self.out.push_str("let ");
                if *mutable {
                    self.out.push_str("mut ");
                }
                self.out.push_str(name);
                if let Some(ty_expr) = ty {
                    let _ = write!(self.out, ": {}", format_type_expr(ty_expr));
                }
                self.out.push_str(" = ");
                self.format_expr(value, indent, true);
            }
            Stmt::Assign { target, value, .. } => {
                self.push_indent(indent);
                let _ = write!(self.out, "{target} = ");
                self.format_expr(value, indent, true);
            }
            Stmt::Return { value, .. } => {
                self.push_indent(indent);
                self.out.push_str("return");
                if let Some(expr) = value {
                    self.out.push(' ');
                    self.format_expr(expr, indent, true);
                }
            }
            Stmt::Mock(mock) => {
                self.format_mock(mock, indent);
            }
            Stmt::Expr { expr, has_semi, .. } => {
                self.push_indent(indent);
                self.format_expr(expr, indent, true);
                if *has_semi {
                    self.out.push(';');
                }
            }
        }
    }

    fn format_expr(&mut self, expr: &Expr, indent: usize, allow_struct_lit: bool) {
        match &expr.kind {
            ExprKind::Int(v) => {
                let _ = write!(self.out, "{v}");
            }
            ExprKind::Float(v) => {
                let s = v.to_string();
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    self.out.push_str(&s);
                } else {
                    let _ = write!(self.out, "{s}.0");
                }
            }
            ExprKind::String(s) => {
                let _ = write!(self.out, "\"{}\"", escape_string(s));
            }
            ExprKind::Bool(b) => {
                self.out.push_str(if *b { "true" } else { "false" });
            }
            ExprKind::Unit => {
                self.out.push_str("()");
            }
            ExprKind::Ident(name) => {
                self.out.push_str(name);
            }
            ExprKind::Path(segments) => {
                self.out.push_str(&segments.join("::"));
            }
            ExprKind::Binary { op, left, right } => {
                let p = binop_prec(*op);
                let wrap_left = expr_prec(&left.kind) < p;
                if wrap_left {
                    self.out.push('(');
                    self.format_expr(left, indent, true);
                    self.out.push(')');
                } else {
                    self.format_expr(left, indent, allow_struct_lit);
                }
                let _ = write!(self.out, " {} ", binop_str(*op));
                let wrap_right = expr_prec(&right.kind) <= p;
                if wrap_right {
                    self.out.push('(');
                    self.format_expr(right, indent, true);
                    self.out.push(')');
                } else {
                    self.format_expr(right, indent, allow_struct_lit);
                }
            }
            ExprKind::Unary { op, expr: inner } => {
                self.out.push_str(match op {
                    UnaryOp::Neg => "-",
                    UnaryOp::Not => "!",
                });
                let wrap = expr_prec(&inner.kind) < 9;
                if wrap {
                    self.out.push('(');
                    self.format_expr(inner, indent, true);
                    self.out.push(')');
                } else {
                    self.format_expr(inner, indent, allow_struct_lit);
                }
            }
            ExprKind::Call { callee, args } => {
                self.format_postfix_target(callee, indent, allow_struct_lit);
                self.out.push('(');
                for (idx, arg) in args.iter().enumerate() {
                    if idx > 0 {
                        self.out.push_str(", ");
                    }
                    self.format_expr(arg, indent, true);
                }
                self.out.push(')');
            }
            ExprKind::MethodCall {
                receiver,
                method,
                type_args,
                args,
            } => {
                self.format_postfix_target(receiver, indent, allow_struct_lit);
                let _ = write!(self.out, ".{method}");
                if !type_args.is_empty() {
                    self.out.push_str("::<");
                    for (idx, ty) in type_args.iter().enumerate() {
                        if idx > 0 {
                            self.out.push_str(", ");
                        }
                        self.out.push_str(&format_type_expr(ty));
                    }
                    self.out.push('>');
                }
                self.out.push('(');
                for (idx, arg) in args.iter().enumerate() {
                    if idx > 0 {
                        self.out.push_str(", ");
                    }
                    self.format_expr(arg, indent, true);
                }
                self.out.push(')');
            }
            ExprKind::Field { object, field } => {
                self.format_postfix_target(object, indent, allow_struct_lit);
                let _ = write!(self.out, ".{field}");
            }
            ExprKind::Index { target, index } => {
                self.format_postfix_target(target, indent, allow_struct_lit);
                self.out.push('[');
                self.format_expr(index, indent, true);
                self.out.push(']');
            }
            ExprKind::StructLit { path, fields } => {
                if !allow_struct_lit {
                    self.out.push('(');
                }
                self.out.push_str(&path.join("::"));
                if fields.is_empty() {
                    self.out.push_str(" {}");
                } else if self.can_format_struct_lit_inline(path, fields, indent) {
                    self.out.push_str(" { ");
                    for (idx, f) in fields.iter().enumerate() {
                        if idx > 0 {
                            self.out.push_str(", ");
                        }
                        let _ = write!(self.out, "{}: ", f.name);
                        self.format_expr(&f.value, indent, true);
                    }
                    self.out.push_str(" }");
                } else {
                    self.out.push_str(" {\n");
                    for f in fields {
                        self.push_indent(indent + 1);
                        let _ = write!(self.out, "{}: ", f.name);
                        self.format_expr(&f.value, indent + 1, true);
                        self.out.push_str(",\n");
                    }
                    self.push_indent(indent);
                    self.out.push('}');
                }
                if !allow_struct_lit {
                    self.out.push(')');
                }
            }
            ExprKind::ListLit(items) => {
                self.out.push('[');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        self.out.push_str(", ");
                    }
                    self.format_expr(item, indent, true);
                }
                self.out.push(']');
            }
            ExprKind::Try(inner) => {
                self.format_postfix_target(inner, indent, allow_struct_lit);
                self.out.push('?');
            }
            ExprKind::Await(inner) => {
                self.format_postfix_target(inner, indent, allow_struct_lit);
                self.out.push_str(".await");
            }
            ExprKind::Closure { params, body } => {
                if params.is_empty() {
                    self.out.push_str("|| ");
                } else {
                    let rendered: Vec<String> = params
                        .iter()
                        .map(|p| match &p.ty {
                            Some(ty) => format!("{}: {}", p.name, format_type_expr(ty)),
                            None => p.name.clone(),
                        })
                        .collect();
                    let _ = write!(self.out, "|{}| ", rendered.join(", "));
                }
                self.format_expr(body, indent, allow_struct_lit);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.out.push_str("if ");
                self.format_expr(cond, indent, false);
                self.out.push(' ');
                self.format_block(then_branch, indent);
                if let Some(eb) = else_branch {
                    self.out.push_str(" else ");
                    match eb {
                        ElseBranch::Block(blk) => self.format_block(blk, indent),
                        ElseBranch::If(elif) => self.format_expr(elif, indent, true),
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.out.push_str("match ");
                self.format_expr(scrutinee, indent, false);
                let has_inside = self.has_comments_in_range(scrutinee.span.end, expr.span.end);
                if arms.is_empty() && !has_inside {
                    self.out.push_str(" {}");
                    return;
                }
                self.out.push_str(" {\n");
                for arm in arms {
                    self.emit_comments_before(arm.span.start, indent + 1);
                    self.push_indent(indent + 1);
                    self.format_pattern(&arm.pattern);
                    self.out.push_str(" => ");
                    self.format_expr(&arm.body, indent + 1, true);
                    self.out.push(',');
                    self.emit_trailing_comment(arm.span.end_line, arm.span.end);
                    self.out.push('\n');
                }
                self.emit_comments_before(expr.span.end, indent + 1);
                self.push_indent(indent);
                self.out.push('}');
            }
            ExprKind::While { cond, body } => {
                self.out.push_str("while ");
                self.format_expr(cond, indent, false);
                self.out.push(' ');
                self.format_block(body, indent);
            }
            ExprKind::For { var, iter, body } => {
                let _ = write!(self.out, "for {var} in ");
                self.format_expr(iter, indent, false);
                self.out.push(' ');
                self.format_block(body, indent);
            }
            ExprKind::Break => {
                self.out.push_str("break");
            }
            ExprKind::Continue => {
                self.out.push_str("continue");
            }
            ExprKind::Block(blk) => {
                self.format_block(blk, indent);
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                if let Some(s) = start {
                    if expr_prec(&s.kind) <= 1 {
                        self.out.push('(');
                        self.format_expr(s, indent, true);
                        self.out.push(')');
                    } else {
                        self.format_expr(s, indent, allow_struct_lit);
                    }
                }
                self.out.push_str(if *inclusive { "..=" } else { ".." });
                if let Some(e) = end {
                    if expr_prec(&e.kind) <= 1 || (!allow_struct_lit && matches!(e.kind, ExprKind::Block(_))) {
                        self.out.push('(');
                        self.format_expr(e, indent, true);
                        self.out.push(')');
                    } else {
                        self.format_expr(e, indent, allow_struct_lit);
                    }
                }
            }
        }
    }

    fn format_postfix_target(&mut self, expr: &Expr, indent: usize, allow_struct_lit: bool) {
        if expr_prec(&expr.kind) < 9 {
            self.out.push('(');
            self.format_expr(expr, indent, true);
            self.out.push(')');
        } else {
            self.format_expr(expr, indent, allow_struct_lit);
        }
    }

    fn can_format_struct_lit_inline(
        &self,
        path: &[String],
        fields: &[StructFieldInit],
        indent: usize,
    ) -> bool {
        if fields.len() > 3 {
            return false;
        }
        let has_complex = fields.iter().any(|f| {
            matches!(
                f.value.kind,
                ExprKind::StructLit { .. }
                    | ExprKind::Block(_)
                    | ExprKind::If { .. }
                    | ExprKind::Match { .. }
                    | ExprKind::While { .. }
                    | ExprKind::For { .. }
            )
        });
        if has_complex {
            return false;
        }
        let mut probe = Formatter::new(&[]);
        probe.out.push_str(&path.join("::"));
        probe.out.push_str(" { ");
        for (idx, f) in fields.iter().enumerate() {
            if idx > 0 {
                probe.out.push_str(", ");
            }
            let _ = write!(probe.out, "{}: ", f.name);
            probe.format_expr(&f.value, indent, true);
        }
        probe.out.push_str(" }");
        !probe.out.contains('\n') && indent * 2 + probe.out.len() <= 64
    }

    fn format_pattern(&mut self, pat: &Pattern) {
        match &pat.kind {
            PatternKind::Wildcard => self.out.push('_'),
            PatternKind::Ident(name) => self.out.push_str(name),
            PatternKind::Int(v) => {
                let _ = write!(self.out, "{v}");
            }
            PatternKind::Bool(b) => {
                self.out.push_str(if *b { "true" } else { "false" });
            }
            PatternKind::String(s) => {
                let _ = write!(self.out, "\"{}\"", escape_string(s));
            }
            PatternKind::Variant { path, args } => {
                self.out.push_str(&path.join("::"));
                if !args.is_empty() {
                    self.out.push('(');
                    for (idx, a) in args.iter().enumerate() {
                        if idx > 0 {
                            self.out.push_str(", ");
                        }
                        self.format_pattern(a);
                    }
                    self.out.push(')');
                }
            }
            PatternKind::StructVariant {
                path,
                fields,
                has_rest,
            } => {
                let _ = write!(self.out, "{} {{ ", path.join("::"));
                for (idx, f) in fields.iter().enumerate() {
                    if idx > 0 {
                        self.out.push_str(", ");
                    }
                    self.out.push_str(&f.name);
                    if let Some(sub) = &f.pattern {
                        self.out.push_str(": ");
                        self.format_pattern(sub);
                    }
                }
                if *has_rest {
                    if !fields.is_empty() {
                        self.out.push_str(", ");
                    }
                    self.out.push_str("..");
                }
                self.out.push_str(" }");
            }
        }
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

fn format_type_expr(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { name, args, .. } => {
            if args.is_empty() {
                name.clone()
            } else {
                let args: Vec<String> = args.iter().map(format_type_expr).collect();
                format!("{name}<{}>", args.join(", "))
            }
        }
        TypeExpr::Fn {
            params,
            return_type,
            ..
        } => {
            let params: Vec<String> = params.iter().map(format_type_expr).collect();
            format!("Fn({}) -> {}", params.join(", "), format_type_expr(return_type))
        }
        TypeExpr::DynTrait { path, .. } => format!("dyn {}", path.join("::")),
    }
}

fn format_params_inline(params: &[Param]) -> String {
    params
        .iter()
        .map(|p| format!("{}: {}", p.name, format_type_expr(&p.ty)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_params_inline_with_self(has_self: bool, params: &[Param]) -> String {
    let mut parts = Vec::new();
    if has_self {
        parts.push("self".to_string());
    }
    for p in params {
        parts.push(format!("{}: {}", p.name, format_type_expr(&p.ty)));
    }
    parts.join(", ")
}

fn format_ret_opt(ret: Option<&TypeExpr>) -> String {
    match ret {
        Some(t) => format!(" -> {}", format_type_expr(t)),
        None => String::new(),
    }
}

fn format_effects_opt(effects: &[EffectRef]) -> String {
    if effects.is_empty() {
        String::new()
    } else {
        let items: Vec<String> = effects.iter().map(EffectRef::as_dotted).collect();
        format!(" effects [{}]", items.join(", "))
    }
}

fn binop_prec(op: BinOp) -> u8 {
    match op {
        BinOp::Or => 2,
        BinOp::And => 3,
        BinOp::Eq | BinOp::NotEq => 4,
        BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => 5,
        BinOp::Add | BinOp::Sub => 6,
        BinOp::Mul | BinOp::Div | BinOp::Rem => 7,
    }
}

fn binop_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::Eq => "==",
        BinOp::NotEq => "!=",
        BinOp::Lt => "<",
        BinOp::LtEq => "<=",
        BinOp::Gt => ">",
        BinOp::GtEq => ">=",
        BinOp::And => "&&",
        BinOp::Or => "||",
    }
}

fn expr_prec(kind: &ExprKind) -> u8 {
    match kind {
        ExprKind::Closure { .. } | ExprKind::Range { .. } => 1,
        ExprKind::Binary { op, .. } => binop_prec(*op),
        ExprKind::Unary { .. } => 8,
        ExprKind::Try(_)
        | ExprKind::Await(_)
        | ExprKind::Call { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::Field { .. }
        | ExprKind::Index { .. } => 9,
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Ident(_)
        | ExprKind::Path(_)
        | ExprKind::StructLit { .. }
        | ExprKind::ListLit(_)
        | ExprKind::If { .. }
        | ExprKind::Match { .. }
        | ExprKind::While { .. }
        | ExprKind::For { .. }
        | ExprKind::Break
        | ExprKind::Continue
        | ExprKind::Block(_) => 10,
    }
}

fn escape_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}
