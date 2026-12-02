use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use vitro_check::{LoadedModule, LoadedProgram};
use vitro_syntax::{
    CapabilityDecl, Comment, EffectRef, EnumDecl, Expr, FnDecl, Item, Param, StructDecl,
    TraitDecl, TypeAliasDecl, TypeBound, TypeExpr, VariantKind,
};

use crate::load_program_for_cmd;

pub fn run_cmd_doc(args: &[String]) -> ExitCode {
    let mut out_dir_override: Option<PathBuf> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--output=") {
            out_dir_override = Some(PathBuf::from(val));
        } else {
            match arg {
                "-o" | "--output" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `-o` requires an output directory");
                        return ExitCode::from(2);
                    }
                    out_dir_override = Some(PathBuf::from(&args[i]));
                }
                "-h" | "--help" => {
                    println!("USAGE: vitro doc [-o <dir>] [path]");
                    return ExitCode::SUCCESS;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown flag `{flag}` for `vitro doc`");
                    return ExitCode::from(2);
                }
                val => positional.push(val.to_string()),
            }
        }
        i += 1;
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro doc` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional.first().map(String::as_str).unwrap_or(".");
    let program = match load_program_for_cmd(target_path, false) {
        Ok(p) => p,
        Err(code) => return code,
    };

    let doc_dir = out_dir_override.unwrap_or_else(|| {
        if program.manifest.is_some() {
            program.root_dir.join("target").join("doc")
        } else {
            PathBuf::from("target").join("doc")
        }
    });

    if let Err(err) = fs::create_dir_all(&doc_dir) {
        eprintln!("error: failed to create `{}`: {err}", doc_dir.display());
        return ExitCode::from(1);
    }

    let mut used_names = HashSet::new();
    let mut module_entries = Vec::new();
    let mut files_written = 0usize;

    for (idx, lm) in program.modules.iter().enumerate() {
        let base_slug = if lm.path.is_empty() {
            format!("module_{idx}")
        } else {
            lm.path.join("_")
        };
        let mut file_stem = sanitize_doc_slug(&base_slug);
        if !used_names.insert(file_stem.clone()) {
            file_stem = format!("{file_stem}_{idx}");
            used_names.insert(file_stem.clone());
        }
        let file_name = format!("{file_stem}.md");
        let file_path = doc_dir.join(&file_name);

        let (markdown, pub_count) = render_module_doc(lm);
        if let Err(err) = fs::write(&file_path, markdown) {
            eprintln!("error: failed to write `{}`: {err}", file_path.display());
            return ExitCode::from(1);
        }
        files_written += 1;

        let mod_name = if lm.path.is_empty() {
            format!("module_{idx}")
        } else {
            lm.path.join("::")
        };
        module_entries.push((mod_name, file_name, lm.file.clone(), pub_count));
    }

    let index_md = render_index_doc(&program, &module_entries);
    let index_path = doc_dir.join("index.md");
    if let Err(err) = fs::write(&index_path, index_md) {
        eprintln!("error: failed to write `{}`: {err}", index_path.display());
        return ExitCode::from(1);
    }
    files_written += 1;

    println!(
        "Generated API docs in `{}` ({files_written} file(s))",
        doc_dir.display()
    );
    ExitCode::SUCCESS
}

fn sanitize_doc_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "module".to_string()
    } else {
        out
    }
}

fn render_index_doc(
    program: &LoadedProgram,
    modules: &[(String, String, String, usize)],
) -> String {
    let mut out = String::new();
    let (pkg_name, pkg_ver) = match &program.manifest {
        Some(m) => (m.name.as_str(), m.version.as_str()),
        None => (
            program
                .root_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("vitro"),
            "0.0.1",
        ),
    };

    let _ = writeln!(out, "# `{pkg_name}` v{pkg_ver} API Reference\n");
    if !program.entry_module.is_empty() {
        let _ = writeln!(out, "- Entry module: `{}`", program.entry_module.join("::"));
    }
    let _ = writeln!(out, "- Modules: {}\n", modules.len());

    if !program.dependencies.is_empty() {
        out.push_str("## Dependencies\n\n");
        for dep in &program.dependencies {
            let _ = writeln!(out, "- `{}` v{}", dep.name, dep.version);
        }
        out.push('\n');
    }

    out.push_str("## Modules\n\n");
    for (mod_name, file_name, src_file, pub_count) in modules {
        let _ = writeln!(
            out,
            "- [`{mod_name}`](./{file_name}) (`{src_file}`, {pub_count} public item(s))"
        );
    }
    out
}

fn render_module_doc(lm: &LoadedModule) -> (String, usize) {
    let mod_name = if lm.path.is_empty() {
        "<root>".to_string()
    } else {
        lm.path.join("::")
    };

    let mut out = String::new();
    let _ = writeln!(out, "# Module `{mod_name}`\n");
    let _ = writeln!(out, "Source: `{}`\n", lm.file);

    let mod_docs = leading_comments(&lm.module.comments, lm.module.span.line, 0);
    if !mod_docs.is_empty() {
        out.push_str(&mod_docs);
        out.push_str("\n\n");
    }

    let mut caps = Vec::new();
    let mut types = Vec::new();
    let mut structs = Vec::new();
    let mut enums = Vec::new();
    let mut traits = Vec::new();
    let mut fns = Vec::new();

    let mut prev_end_line = lm.module.span.line;
    for item in &lm.module.items {
        let item_span = item.span();
        let docs = leading_comments(&lm.module.comments, item_span.line, prev_end_line);
        match item {
            Item::Capability(c) if c.is_pub => caps.push((c, docs)),
            Item::TypeAlias(t) if t.is_pub => types.push((t, docs)),
            Item::Struct(s) if s.is_pub => structs.push((s, docs)),
            Item::Enum(e) if e.is_pub => enums.push((e, docs)),
            Item::Trait(tr) if tr.is_pub => traits.push((tr, docs)),
            Item::Function(f) if f.is_pub => fns.push((f, docs)),
            _ => {}
        }
        prev_end_line = item_span.end_line;
    }

    let total_pub =
        caps.len() + types.len() + structs.len() + enums.len() + traits.len() + fns.len();
    if total_pub == 0 {
        out.push_str("_No public items exported._\n");
        return (out, 0);
    }

    if !caps.is_empty() {
        out.push_str("## Capabilities\n\n");
        for (cap, docs) in caps {
            render_capability_doc(&mut out, cap, &docs);
        }
    }
    if !types.is_empty() {
        out.push_str("## Types\n\n");
        for (ta, docs) in types {
            render_type_alias_doc(&mut out, &lm.source, ta, &docs);
        }
    }
    if !structs.is_empty() {
        out.push_str("## Structs\n\n");
        for (st, docs) in structs {
            render_struct_doc(&mut out, st, &docs);
        }
    }
    if !enums.is_empty() {
        out.push_str("## Enums\n\n");
        for (en, docs) in enums {
            render_enum_doc(&mut out, en, &docs);
        }
    }
    if !traits.is_empty() {
        out.push_str("## Traits\n\n");
        for (tr, docs) in traits {
            render_trait_doc(&mut out, tr, &docs);
        }
    }
    if !fns.is_empty() {
        out.push_str("## Functions\n\n");
        for (func, docs) in fns {
            render_fn_doc(&mut out, &lm.source, func, &docs);
        }
    }

    (out, total_pub)
}

fn leading_comments(comments: &[Comment], target_line: usize, min_after_line: usize) -> String {
    if target_line <= 1 {
        return String::new();
    }
    let mut lines = Vec::new();
    let mut expected_line = target_line - 1;
    for comment in comments.iter().rev() {
        if comment.span.end_line <= min_after_line {
            break;
        }
        if comment.span.end_line == expected_line {
            lines.push(clean_comment_line(&comment.text));
            if comment.span.line <= 1 {
                break;
            }
            expected_line = comment.span.line - 1;
        } else if comment.span.end_line < expected_line {
            break;
        }
    }
    lines.reverse();
    lines.join("\n")
}

fn clean_comment_line(raw: &str) -> String {
    let trimmed = raw.trim_start();
    let stripped = trimmed
        .strip_prefix("///")
        .or_else(|| trimmed.strip_prefix("//"))
        .unwrap_or(trimmed);
    stripped
        .strip_prefix(' ')
        .unwrap_or(stripped)
        .trim_end()
        .to_string()
}

fn render_capability_doc(out: &mut String, cap: &CapabilityDecl, docs: &str) {
    let _ = writeln!(out, "### `capability {}`\n", cap.name);
    if !docs.is_empty() {
        let _ = writeln!(out, "{docs}\n");
    }
    out.push_str("```vitro\n");
    let _ = writeln!(out, "pub capability {} {{", cap.name);
    for m in &cap.methods {
        let eff = format_effects_clause(&m.effects);
        let _ = writeln!(
            out,
            "  fn {}({}){}{}",
            m.name,
            format_params(&m.params),
            format_ret(m.return_type.as_ref()),
            eff
        );
    }
    out.push_str("}\n```\n\n");
}

fn render_type_alias_doc(out: &mut String, source: &str, ta: &TypeAliasDecl, docs: &str) {
    let tp = format_type_params(&ta.type_params);
    let _ = writeln!(out, "### `type {}{tp}`\n", ta.name);
    if !docs.is_empty() {
        let _ = writeln!(out, "{docs}\n");
    }
    let constraint = ta
        .constraint
        .as_ref()
        .map(|expr| format!("({})", expr_snippet(source, expr)))
        .unwrap_or_default();
    out.push_str("```vitro\n");
    let _ = writeln!(
        out,
        "pub type {}{tp} = {}{constraint}",
        ta.name,
        format_type(&ta.base)
    );
    out.push_str("```\n\n");
}

fn render_struct_doc(out: &mut String, st: &StructDecl, docs: &str) {
    let tp = format_type_params(&st.type_params);
    let _ = writeln!(out, "### `struct {}{tp}`\n", st.name);
    if !docs.is_empty() {
        let _ = writeln!(out, "{docs}\n");
    }
    out.push_str("```vitro\n");
    let _ = writeln!(out, "pub struct {}{tp} {{", st.name);
    for field in &st.fields {
        let _ = writeln!(out, "  {}: {},", field.name, format_type(&field.ty));
    }
    out.push_str("}\n```\n\n");
    if !st.fields.is_empty() {
        out.push_str("**Fields:**\n\n");
        for field in &st.fields {
            let _ = writeln!(out, "- `{}: {}`", field.name, format_type(&field.ty));
        }
        out.push('\n');
    }
}

fn render_enum_doc(out: &mut String, en: &EnumDecl, docs: &str) {
    let tp = format_type_params(&en.type_params);
    let _ = writeln!(out, "### `enum {}{tp}`\n", en.name);
    if !docs.is_empty() {
        let _ = writeln!(out, "{docs}\n");
    }
    out.push_str("```vitro\n");
    let _ = writeln!(out, "pub enum {}{tp} {{", en.name);
    for v in &en.variants {
        let line = match &v.kind {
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
        };
        let _ = writeln!(out, "  {line},");
    }
    out.push_str("}\n```\n\n");
}

fn render_trait_doc(out: &mut String, tr: &TraitDecl, docs: &str) {
    let _ = writeln!(out, "### `trait {}`\n", tr.name);
    if !docs.is_empty() {
        let _ = writeln!(out, "{docs}\n");
    }
    out.push_str("```vitro\n");
    let _ = writeln!(out, "pub trait {} {{", tr.name);
    for assoc in &tr.assoc_types {
        let _ = writeln!(out, "  type {}", assoc.name);
    }
    for m in &tr.methods {
        let async_kw = if m.is_async { "async " } else { "" };
        let eff = format_effects_clause(&m.effects);
        let mut param_parts = Vec::new();
        if m.has_self {
            param_parts.push("self".to_string());
        }
        for p in &m.params {
            param_parts.push(format!("{}: {}", p.name, format_type(&p.ty)));
        }
        let _ = writeln!(
            out,
            "  {async_kw}fn {}({}){}{}",
            m.name,
            param_parts.join(", "),
            format_ret(m.return_type.as_ref()),
            eff
        );
    }
    out.push_str("}\n```\n\n");
}

fn render_fn_doc(out: &mut String, source: &str, func: &FnDecl, docs: &str) {
    let async_kw = if func.is_async { "async " } else { "" };
    let tp = format_type_params_with_bounds(&func.type_params, &func.type_bounds);
    let _ = writeln!(out, "### `{async_kw}fn {}{tp}`\n", func.name);
    if !docs.is_empty() {
        let _ = writeln!(out, "{docs}\n");
    }
    let eff = format_effects_clause(&func.effects);
    out.push_str("```vitro\n");
    let _ = writeln!(
        out,
        "pub {async_kw}fn {}{}({}){}{}",
        func.name,
        tp,
        format_params(&func.params),
        format_ret(func.return_type.as_ref()),
        eff
    );
    for req in &func.requires {
        let _ = writeln!(out, "  requires {}", expr_snippet(source, req));
    }
    for ens in &func.ensures {
        let _ = writeln!(out, "  ensures {}", expr_snippet(source, ens));
    }
    out.push_str("```\n\n");

    if !func.effects.is_empty() {
        let effs: Vec<String> = func
            .effects
            .iter()
            .map(|e| format!("`{}`", e.as_dotted()))
            .collect();
        let _ = writeln!(out, "- **Effects:** {}", effs.join(", "));
    }
    for req in &func.requires {
        let _ = writeln!(out, "- **Requires:** `{}`", expr_snippet(source, req));
    }
    for ens in &func.ensures {
        let _ = writeln!(out, "- **Ensures:** `{}`", expr_snippet(source, ens));
    }
    if !func.effects.is_empty() || !func.requires.is_empty() || !func.ensures.is_empty() {
        out.push('\n');
    }
}

fn expr_snippet(source: &str, expr: &Expr) -> String {
    source
        .get(expr.span.start..expr.span.end)
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|| "<expr>".to_string())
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

fn format_ret(ret: Option<&TypeExpr>) -> String {
    match ret {
        Some(t) => format!(" -> {}", format_type(t)),
        None => String::new(),
    }
}

fn format_effects_clause(effects: &[EffectRef]) -> String {
    if effects.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = effects.iter().map(EffectRef::as_dotted).collect();
        format!(" effects [{}]", list.join(", "))
    }
}
