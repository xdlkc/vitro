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
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct QueryReport {
    pub file: String,
    pub module: String,
    pub filter: Option<String>,
    pub symbols: Vec<SymbolEntry>,
}

pub fn query_module(file: &str, module: &Module, filter: Option<&str>) -> QueryReport {
    let mut symbols = Vec::new();

    for item in &module.items {
        match item {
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
                        line: c.span.line,
                    });
                }
            }
            Item::TypeAlias(t) => {
                if matches_filter(&t.name, filter) {
                    let refined = if t.constraint.is_some() { " (refined)" } else { "" };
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
                    symbols.push(SymbolEntry {
                        kind: "struct",
                        name: s.name.clone(),
                        signature: format!("struct {}", s.name),
                        effects: Vec::new(),
                        contracts: 0,
                        members,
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
                    symbols.push(SymbolEntry {
                        kind: "enum",
                        name: e.name.clone(),
                        signature: format!("enum {}", e.name),
                        effects: Vec::new(),
                        contracts: 0,
                        members,
                        line: e.span.line,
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
                    symbols.push(SymbolEntry {
                        kind: "fn",
                        name: f.name.clone(),
                        signature: format!(
                            "fn {}({}){}{}",
                            f.name,
                            format_params(&f.params),
                            format_ret(f.return_type.as_ref()),
                            eff_str
                        ),
                        effects,
                        contracts: f.requires.len() + f.ensures.len(),
                        members: Vec::new(),
                        line: f.span.line,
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
                let _ = writeln!(out, "      \"signature\": \"{}\",", json_escape(&s.signature));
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
                let _ = writeln!(out, "      \"members\": [{}]", mems.join(", "));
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

fn matches_filter(name: &str, filter: Option<&str>) -> bool {
    match filter {
        Some(f) => name == f,
        None => true,
    }
}

fn format_type(ty: &TypeExpr) -> String {
    if ty.args.is_empty() {
        ty.name.clone()
    } else {
        let args: Vec<String> = ty.args.iter().map(format_type).collect();
        format!("{}<{}>", ty.name, args.join(", "))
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

fn format_effects(effects: &[EffectRef]) -> String {
    effects
        .iter()
        .map(EffectRef::as_dotted)
        .collect::<Vec<_>>()
        .join(", ")
}
