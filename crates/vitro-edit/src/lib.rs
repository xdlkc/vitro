pub mod batch;
pub mod result;

pub use batch::{BatchOp, apply_batch_edits, parse_batch_ops_json};
pub use result::EditResult;
pub use vitro_check;
pub use vitro_check::{Diagnostic, Fix, Severity};
pub use vitro_syntax;
pub use vitro_syntax::SyntaxError;

use vitro_syntax::{EffectRef, EnumDecl, FnDecl, Item, Module};

type EditStepError = (String, Vec<Diagnostic>);

/// Parses `source` and returns its canonically formatted Vitro representation.
pub fn format_source(source: &str) -> Result<String, Vec<SyntaxError>> {
    let module = vitro_syntax::parse_module(source)?;
    Ok(vitro_syntax::format_module(&module))
}

/// Adds `effect` (e.g. `"io.write"`) to function `fn_name` if not already present,
/// formats canonically, and immediately re-runs `vitro_check::check_source`.
pub fn apply_add_effect(file: &str, source: &str, fn_name: &str, effect: &str) -> EditResult {
    const OP: &str = "add_effect";
    match add_effect_formatted(file, source, fn_name, effect) {
        Ok(formatted) => finish_checked_edit(file, OP, formatted),
        Err((msg, diags)) => failed_edit(file, OP, msg, diags),
    }
}

pub(crate) fn add_effect_formatted(
    file: &str,
    source: &str,
    fn_name: &str,
    effect: &str,
) -> Result<String, EditStepError> {
    let mut module = parse_module_step(file, source)?;
    let effect_ref = parse_effect_ref(effect).map_err(|msg| (msg, Vec::new()))?;

    let Some(func) = find_fn_mut(&mut module, fn_name) else {
        return Err((format!("function `{fn_name}` not found"), Vec::new()));
    };

    if !func
        .effects
        .iter()
        .any(|existing| existing.segments == effect_ref.segments)
    {
        func.effects.push(effect_ref);
    }

    Ok(vitro_syntax::format_module(&module))
}

/// Parses `new_body_src` (either `{ ... }` or statements/tail expression wrapped in a block),
/// replaces the body of `fn_name` while preserving surrounding comments, formats canonically,
/// and re-runs `vitro_check::check_source`.
pub fn replace_fn_body(
    file: &str,
    source: &str,
    fn_name: &str,
    new_body_src: &str,
) -> EditResult {
    const OP: &str = "replace_fn_body";
    match replace_fn_body_formatted(file, source, fn_name, new_body_src) {
        Ok(formatted) => finish_checked_edit(file, OP, formatted),
        Err((msg, diags)) => failed_edit(file, OP, msg, diags),
    }
}

pub(crate) fn replace_fn_body_formatted(
    file: &str,
    source: &str,
    fn_name: &str,
    new_body_src: &str,
) -> Result<String, EditStepError> {
    let mut module = parse_module_step(file, source)?;
    let new_body_block = parse_fn_body_block_src(new_body_src).map_err(|msg| (msg, Vec::new()))?;

    let Some(func) = find_fn_mut(&mut module, fn_name) else {
        return Err((format!("function `{fn_name}` not found"), Vec::new()));
    };

    let body_span = func.body.span;
    let mut updated = String::with_capacity(
        source.len().saturating_sub(body_span.end - body_span.start) + new_body_block.len(),
    );
    updated.push_str(&source[..body_span.start]);
    updated.push_str(&new_body_block);
    updated.push_str(&source[body_span.end..]);

    let updated_module = parse_module_step(file, &updated)?;
    Ok(vitro_syntax::format_module(&updated_module))
}

/// Parses `variant_src` (unit, tuple, or struct variant), appends it to `enum_name`
/// (erroring if the enum is missing or the variant name already exists) while preserving
/// comments, formats canonically, and re-runs `vitro_check::check_source`.
pub fn add_enum_variant(
    file: &str,
    source: &str,
    enum_name: &str,
    variant_src: &str,
) -> EditResult {
    const OP: &str = "add_enum_variant";
    match add_enum_variant_formatted(file, source, enum_name, variant_src) {
        Ok(formatted) => finish_checked_edit(file, OP, formatted),
        Err((msg, diags)) => failed_edit(file, OP, msg, diags),
    }
}

pub(crate) fn add_enum_variant_formatted(
    file: &str,
    source: &str,
    enum_name: &str,
    variant_src: &str,
) -> Result<String, EditStepError> {
    let mut module = parse_module_step(file, source)?;
    let (variant_name, variant_snippet) =
        parse_single_enum_variant_snippet(variant_src).map_err(|msg| (msg, Vec::new()))?;

    let Some(enum_decl) = find_enum_mut(&mut module, enum_name) else {
        return Err((format!("enum `{enum_name}` not found"), Vec::new()));
    };

    if enum_decl
        .variants
        .iter()
        .any(|existing| existing.name == variant_name)
    {
        return Err((
            format!("variant `{variant_name}` already exists in enum `{enum_name}`"),
            Vec::new(),
        ));
    }

    let rbrace_pos = enum_decl.span.end.saturating_sub(1);
    if source.as_bytes().get(rbrace_pos) != Some(&b'}') {
        return Err((
            format!("internal error locating closing brace of enum `{enum_name}`"),
            Vec::new(),
        ));
    }

    let comma_insert_pos = enum_decl.variants.last().and_then(|last| {
        if has_comma_between(source, last.span.end, rbrace_pos) {
            None
        } else {
            Some(last.span.end)
        }
    });

    let mut updated = String::with_capacity(source.len() + variant_snippet.len() + 4);
    if let Some(comma_pos) = comma_insert_pos {
        updated.push_str(&source[..comma_pos]);
        updated.push(',');
        updated.push_str(&source[comma_pos..rbrace_pos]);
    } else {
        updated.push_str(&source[..rbrace_pos]);
    }
    if !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(&variant_snippet);
    updated.push('\n');
    updated.push_str(&source[rbrace_pos..]);

    let updated_module = parse_module_step(file, &updated)?;
    Ok(vitro_syntax::format_module(&updated_module))
}

fn has_comma_between(source: &str, start: usize, end: usize) -> bool {
    let bytes = source.as_bytes();
    let limit = end.min(bytes.len());
    let mut i = start;
    while i < limit {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i..limit].starts_with(b"//") {
            i += 2;
            while i < limit && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        return b == b',';
    }
    false
}

pub(crate) fn parse_module_step(file: &str, source: &str) -> Result<Module, EditStepError> {
    vitro_syntax::parse_module(source).map_err(|errs| {
        let diagnostics = syntax_errors_to_diagnostics(file, &errs);
        let msg = format!("failed to parse `{file}`: {}", format_syntax_errors(&errs));
        (msg, diagnostics)
    })
}

fn finish_checked_edit(file: &str, operation: &str, formatted: String) -> EditResult {
    let diagnostics = vitro_check::check_source(file, &formatted);
    let ok = diagnostics.iter().all(|d| d.severity != Severity::Error);
    EditResult {
        ok,
        applied: true,
        file: file.to_string(),
        operation: operation.to_string(),
        formatted_source: Some(formatted),
        diagnostics,
        error: None,
    }
}

pub(crate) fn failed_edit(
    file: &str,
    operation: &str,
    error: String,
    diagnostics: Vec<Diagnostic>,
) -> EditResult {
    EditResult {
        ok: false,
        applied: false,
        file: file.to_string(),
        operation: operation.to_string(),
        formatted_source: None,
        diagnostics,
        error: Some(error),
    }
}

fn find_fn_mut<'a>(module: &'a mut Module, fn_name: &str) -> Option<&'a mut FnDecl> {
    module.items.iter_mut().find_map(|item| match item {
        Item::Function(func) if func.name == fn_name => Some(func),
        _ => None,
    })
}

fn find_enum_mut<'a>(module: &'a mut Module, enum_name: &str) -> Option<&'a mut EnumDecl> {
    module.items.iter_mut().find_map(|item| match item {
        Item::Enum(en) if en.name == enum_name => Some(en),
        _ => None,
    })
}

fn parse_effect_ref(effect: &str) -> Result<EffectRef, String> {
    let trimmed = effect.trim();
    if trimmed.is_empty() || trimmed.contains(',') || trimmed.chars().any(char::is_whitespace) {
        return Err(format!("invalid effect `{effect}`"));
    }
    let wrapper = format!("module __tmp\nfn __tmp() effects [{trimmed}] {{}}");
    let mut module = vitro_syntax::parse_module(&wrapper)
        .map_err(|errs| format!("invalid effect `{effect}`: {}", format_syntax_errors(&errs)))?;
    if module.items.len() != 1 {
        return Err(format!("invalid effect `{effect}`"));
    }
    match module.items.pop() {
        Some(Item::Function(mut f)) if f.effects.len() == 1 => Ok(f.effects.remove(0)),
        _ => Err(format!("invalid effect `{effect}`")),
    }
}

fn parse_fn_body_block_src(new_body_src: &str) -> Result<String, String> {
    let trimmed = new_body_src.trim();
    let wrapper = if trimmed.starts_with('{') && trimmed.ends_with('}') {
        format!("module __tmp\nfn __tmp() {trimmed}")
    } else {
        format!("module __tmp\nfn __tmp() {{\n{new_body_src}\n}}")
    };
    let mut module = vitro_syntax::parse_module(&wrapper).map_err(|errs| {
        format!(
            "failed to parse function body: {}",
            format_syntax_errors(&errs)
        )
    })?;
    if module.items.len() != 1 {
        return Err("function body must contain a single block".to_string());
    }
    match module.items.pop() {
        Some(Item::Function(f)) => Ok(wrapper[f.body.span.start..f.body.span.end].to_string()),
        _ => Err("failed to parse function body".to_string()),
    }
}

fn parse_single_enum_variant_snippet(variant_src: &str) -> Result<(String, String), String> {
    let trimmed = variant_src.trim();
    if trimmed.is_empty() {
        return Err("enum variant source cannot be empty".to_string());
    }
    let wrapper = format!("module __tmp\nenum __Tmp {{\n  {trimmed}\n}}");
    let module = vitro_syntax::parse_module(&wrapper).map_err(|errs| {
        format!(
            "failed to parse enum variant `{trimmed}`: {}",
            format_syntax_errors(&errs)
        )
    })?;
    if module.items.len() != 1 {
        return Err(format!("invalid enum variant `{trimmed}`"));
    }
    let variant_name = match module.items.first() {
        Some(Item::Enum(en)) => {
            if en.variants.len() != 1 {
                return Err(format!(
                    "expected a single enum variant, found {}",
                    en.variants.len()
                ));
            }
            en.variants[0].name.clone()
        }
        _ => return Err(format!("invalid enum variant `{trimmed}`")),
    };
    let formatted_wrapper = vitro_syntax::format_module(&module);
    let snippet = formatted_wrapper
        .strip_prefix("module __tmp\n\nenum __Tmp {\n")
        .and_then(|s| s.strip_suffix("\n}\n"))
        .ok_or_else(|| format!("invalid enum variant `{trimmed}`"))?;
    Ok((variant_name, snippet.to_string()))
}

fn format_syntax_errors(errs: &[SyntaxError]) -> String {
    errs.iter()
        .map(|e| format!("{} ({}:{})", e.message, e.span.line, e.span.col))
        .collect::<Vec<_>>()
        .join("; ")
}

fn syntax_errors_to_diagnostics(file: &str, errs: &[SyntaxError]) -> Vec<Diagnostic> {
    errs.iter()
        .map(|e| Diagnostic {
            code: "E0001",
            severity: Severity::Error,
            file: file.to_string(),
            span: e.span,
            message: e.message.clone(),
            hint: e.hint.clone(),
            fix: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_source_is_idempotent_on_golden_examples() {
        let examples = [
            include_str!("../../../examples/ledger.vt"),
            include_str!("../../../examples/rate_limit.vt"),
            include_str!("../../../examples/kv_store.vt"),
        ];
        for src in examples {
            let f1 = format_source(src).expect("should format golden example");
            let f2 = format_source(&f1).expect("formatted output should re-parse and format");
            assert_eq!(f1, f2, "format_source must be idempotent");
            let diags = vitro_check::check_source("example.vt", &f1);
            assert!(
                diags.iter().all(|d| d.severity != Severity::Error),
                "formatted golden example should typecheck cleanly: {diags:?}"
            );
        }
    }

    #[test]
    fn format_source_reports_syntax_errors() {
        let errs = format_source("module bad\nfn f( { }").expect_err("must fail");
        assert!(!errs.is_empty());
    }

    #[test]
    fn apply_add_effect_resolves_e2001_and_avoids_duplicates() {
        let src = r#"
module app::greeter

fn greet(name: String) -> Unit {
  io.println("hi " + name)
}
"#;
        let initial = vitro_check::check_source("effects.vt", src);
        assert!(
            initial.iter().any(|d| d.code == "E2001"),
            "expected E2001 before edit, got {initial:?}"
        );

        let res = apply_add_effect("effects.vt", src, "greet", "io.write");
        assert!(res.applied);
        assert!(res.ok, "expected ok after adding io.write: {:?}", res.diagnostics);
        assert!(res.error.is_none());
        assert!(res.diagnostics.is_empty());
        let formatted = res.formatted_source.as_ref().expect("formatted source");
        assert!(formatted.contains("effects [io.write]"));

        // Re-applying the same effect does not duplicate it.
        let res2 = apply_add_effect("effects.vt", formatted, "greet", "io.write");
        assert!(res2.applied);
        assert!(res2.ok);
        let formatted2 = res2.formatted_source.as_ref().expect("formatted source");
        assert_eq!(formatted, formatted2);
        assert_eq!(formatted2.matches("io.write").count(), 1);
    }

    #[test]
    fn apply_add_effect_errors_on_missing_fn_or_invalid_effect() {
        let src = "module app::t\nfn ok() -> Int { 1 }\n";
        let missing = apply_add_effect("t.vt", src, "missing_fn", "io.write");
        assert!(!missing.applied);
        assert!(!missing.ok);
        assert!(missing.formatted_source.is_none());
        assert!(missing.error.as_deref().unwrap().contains("missing_fn"));

        for bad_eff in ["", "io.", ".write", "io.write, fs.read", "fn", "io . write"] {
            let bad = apply_add_effect("t.vt", src, "ok", bad_eff);
            assert!(!bad.applied, "effect `{bad_eff}` should be rejected");
            assert!(!bad.ok);
            assert!(bad.error.is_some());
        }
    }

    #[test]
    fn replace_fn_body_accepts_braced_and_unbraced_bodies_and_rechecks() {
        let src = r#"
module app::math

fn compute(x: Int) -> Int {
  x + 1
}
"#;
        let r1 = replace_fn_body("math.vt", src, "compute", "{ let y = x * 2\n y + 10 }");
        assert!(r1.applied);
        assert!(r1.ok);
        let f1 = r1.formatted_source.as_ref().unwrap();
        assert!(f1.contains("let y = x * 2"));

        let r2 = replace_fn_body("math.vt", src, "compute", "let y = x * 2\ny + 10");
        assert!(r2.applied);
        assert!(r2.ok);
        assert_eq!(r1.formatted_source, r2.formatted_source);

        // Replacing with an ill-typed body applies the edit and surfaces type error.
        let r3 = replace_fn_body("math.vt", src, "compute", "\"not an int\"");
        assert!(r3.applied);
        assert!(!r3.ok);
        assert!(r3.formatted_source.is_some());
        assert!(r3.diagnostics.iter().any(|d| d.severity == Severity::Error));

        // Multi-item injection in new_body_src is rejected.
        let inject = replace_fn_body("math.vt", src, "compute", "{ 1 }\nfn injected() -> Int { 2 }");
        assert!(!inject.applied);
        assert!(!inject.ok);
        assert!(inject.error.is_some());
    }

    #[test]
    fn add_enum_variant_supports_unit_tuple_struct_and_surfaces_e2002() {
        let src = r#"
module app::jobs

enum Status {
  Pending,
  Done(Int),
}

fn describe(s: Status) -> Int {
  match s {
    Status::Pending => 0,
    Status::Done(code) => code,
  }
}

fn is_terminal(s: Status) -> Bool {
  match s {
    Status::Pending => false,
    Status::Done(_) => true,
  }
}
"#;
        // Unit variant surfaces E2002 on both exhaustive matches.
        let r1 = add_enum_variant("jobs.vt", src, "Status", "Cancelled");
        assert!(r1.applied);
        assert!(!r1.ok, "should surface E2002 errors");
        assert!(r1.error.is_none());
        let e2002_count = r1.diagnostics.iter().filter(|d| d.code == "E2002").count();
        assert_eq!(e2002_count, 2, "expected E2002 for both match expressions");
        let f1 = r1.formatted_source.as_ref().unwrap();
        assert!(f1.contains("Cancelled,"));

        // Tuple variant
        let r2 = add_enum_variant("jobs.vt", f1, "Status", "Timeout(Int)");
        assert!(r2.applied);
        assert!(!r2.ok);
        let f2 = r2.formatted_source.as_ref().unwrap();
        assert!(f2.contains("Timeout(Int),"));

        // Struct variant (with trailing comma also accepted)
        let r3 = add_enum_variant(
            "jobs.vt",
            f2,
            "Status",
            "RateLimited { retry_ms: Int },",
        );
        assert!(r3.applied);
        assert!(!r3.ok);
        let f3 = r3.formatted_source.as_ref().unwrap();
        assert!(f3.contains("RateLimited { retry_ms: Int },"));

        // Duplicate variant rejected cleanly
        let dup = add_enum_variant("jobs.vt", f3, "Status", "Cancelled");
        assert!(!dup.applied);
        assert!(!dup.ok);
        assert!(dup.error.as_deref().unwrap().contains("already exists"));

        // Missing enum rejected cleanly
        let missing = add_enum_variant("jobs.vt", src, "Missing", "Foo");
        assert!(!missing.applied);
        assert!(!missing.ok);
        assert!(missing.error.as_deref().unwrap().contains("Missing"));

        // Multiple variants in one call rejected
        let multi = add_enum_variant("jobs.vt", src, "Status", "A, B");
        assert!(!multi.applied);
        assert!(!multi.ok);

        // Invalid variant syntax rejected cleanly
        let invalid = add_enum_variant("jobs.vt", src, "Status", "Bad(Int");
        assert!(!invalid.applied);
        assert!(!invalid.ok);
        assert!(invalid.error.is_some());
    }

    #[test]
    fn add_enum_variant_with_wildcard_match_stays_ok() {
        let src = r#"
module app::wild

enum Color {
  Red,
  Blue,
}

fn code(c: Color) -> Int {
  match c {
    Color::Red => 1,
    _ => 0,
  }
}
"#;
        let res = add_enum_variant("wild.vt", src, "Color", "Green");
        assert!(res.applied);
        assert!(res.ok, "wildcard match should remain exhaustive: {:?}", res.diagnostics);
        assert!(res.diagnostics.is_empty());
        assert!(res.formatted_source.unwrap().contains("Green,"));
    }

    #[test]
    fn apply_add_effect_appends_multiple_distinct_effects() {
        let src = r#"
module app::multi_eff

fn run() -> Int effects [io.write] {
  io.println("tick")
  sys_clock.now_ms()
}
"#;
        let res = apply_add_effect("multi.vt", src, "run", "clock.now");
        assert!(res.applied);
        assert!(res.ok, "expected ok after adding clock.now: {:?}", res.diagnostics);
        let formatted = res.formatted_source.unwrap();
        assert!(formatted.contains("effects [io.write, clock.now]"));
    }

    #[test]
    fn replace_fn_body_handles_missing_fn_and_empty_unit_body() {
        let src = r#"
module app::unit_fn

fn noop() -> Unit {
  io.println("hi")
}
"#;
        let missing = replace_fn_body("u.vt", src, "unknown", "()");
        assert!(!missing.applied);
        assert!(!missing.ok);
        assert!(missing.error.as_deref().unwrap().contains("unknown"));

        let empty = replace_fn_body("u.vt", src, "noop", "{}");
        assert!(empty.applied);
        assert!(empty.ok, "empty block returns Unit cleanly: {:?}", empty.diagnostics);
        assert!(empty.formatted_source.unwrap().contains("fn noop() -> Unit {}"));
    }

    #[test]
    fn edit_result_json_is_valid_and_properly_escaped() {
        let src = r#"
module app::json_test

fn say() -> Unit {
  io.println("hello \"world\"\nline2")
}
"#;
        // 1) Result with E2001 diagnostic (contains fix, hint, quotes, newlines in formatted_source)
        let res_err = replace_fn_body(
            "dir\\test\"file.vt",
            src,
            "say",
            "io.println(\"hello \\\"world\\\"\\n\\tline2\")",
        );
        assert!(res_err.applied);
        assert!(!res_err.ok);
        let json1 = res_err.to_json();
        validate_json(&json1).expect("JSON with diagnostics and escapes must be valid");
        assert!(json1.contains("\"applied\": true"));
        assert!(json1.contains("\"ok\": false"));
        assert!(json1.contains("\"code\": \"E2001\""));
        assert!(json1.contains("\"kind\": \"add_effect\""));

        // 2) Result when edit is applied and ok == true
        let res_ok = apply_add_effect("dir\\test\"file.vt", src, "say", "io.write");
        assert!(res_ok.applied);
        assert!(res_ok.ok);
        let json2 = res_ok.to_json();
        validate_json(&json2).expect("JSON on success must be valid");
        assert!(json2.contains("\"ok\": true"));
        assert!(json2.contains("\"error\": null"));

        // 3) Result when edit fails (applied == false)
        let res_fail = apply_add_effect("a.vt", "bad syntax {", "say", "io.write");
        assert!(!res_fail.applied);
        assert!(!res_fail.ok);
        let json3 = res_fail.to_json();
        validate_json(&json3).expect("JSON on failure must be valid");
        assert!(json3.contains("\"formatted_source\": null"));
        assert!(json3.contains("\"code\": \"E0001\""));

        // Human output smoke check
        assert!(res_ok.to_human().contains("OK: applied `add_effect`"));
        assert!(res_err.to_human().contains("error[E2001]"));
        assert!(res_fail.to_human().contains("error[edit]"));
    }

    #[test]
    fn format_source_preserves_wave_a_syntax_and_comments_idempotently() {
        let src = r#"// File banner
module app::wave_a // module trailing

// Imports section
import app::models // import models
import app::store::{Repo, save}
import app::prelude::*

pub capability cache { // cap open
  // lookup key
  fn get(key: String) -> Option<String> effects [cache.read] // cap method
}

pub type Mapper<T, U> = Fn(T) -> U

// Public generic struct
pub struct Boxed<T> {
  // stored value
  inner: T, // inline field
}

// Public generic enum
pub enum BoxedErr<T> {
  Empty, // nothing
  // holds T
  Value(T),
}

// Public generic function with Fn type and closure
pub fn apply<T, U>(x: T, f: Fn(T) -> U) -> U { // fn open
  // invoke callback
  let zero: Fn() -> Int = || 42
  let _unused = zero()
  f(x) // return result
} // fn close

// EOF comment
"#;
        let f1 = format_source(src).expect("should format wave A source");
        let f2 = format_source(&f1).expect("should re-format cleanly");
        assert_eq!(f1, f2, "format_source must be idempotent:\n{f1}");

        for expected in [
            "// File banner",
            "// module trailing",
            "// Imports section",
            "// import models",
            "import app::store::{Repo, save}",
            "import app::prelude::*",
            "pub capability cache {",
            "// cap open",
            "// lookup key",
            "// cap method",
            "pub type Mapper<T, U> = Fn(T) -> U",
            "// Public generic struct",
            "pub struct Boxed<T>",
            "// stored value",
            "// inline field",
            "// Public generic enum",
            "pub enum BoxedErr<T>",
            "// nothing",
            "// holds T",
            "// Public generic function with Fn type and closure",
            "pub fn apply<T, U>(x: T, f: Fn(T) -> U) -> U",
            "// fn open",
            "// invoke callback",
            "let zero: Fn() -> Int = || 42",
            "// return result",
            "// fn close",
            "// EOF comment",
        ] {
            assert!(
                f1.contains(expected),
                "formatted output missing `{expected}`:\n{f1}"
            );
        }
    }

    #[test]
    fn apply_add_effect_preserves_pub_generics_and_comments_idempotently() {
        let src = r#"// Module doc
module app::pub_eff

// Generic public printer
pub fn log_value<T>(label: String, value: T, show: Fn(T) -> String) -> Unit
  requires label != "" // non-empty label
{ // body open
  // print formatted value
  io.println(label + ": " + show(value))
} // end log_value

// trailing comment
"#;
        let res = apply_add_effect("pub_eff.vt", src, "log_value", "io.write");
        assert!(res.applied);
        assert!(res.ok, "expected ok after adding io.write: {:?}", res.diagnostics);
        let formatted = res.formatted_source.as_ref().expect("formatted source");
        assert!(formatted.contains("pub fn log_value<T>("));
        assert!(formatted.contains("show: Fn(T) -> String,"));
        assert!(formatted.contains("effects [io.write]"));
        for comment in [
            "// Module doc",
            "// Generic public printer",
            "// non-empty label",
            "// body open",
            "// print formatted value",
            "// end log_value",
            "// trailing comment",
        ] {
            assert!(
                formatted.contains(comment),
                "missing comment `{comment}` after apply_add_effect:\n{formatted}"
            );
        }
        assert_eq!(
            format_source(formatted).expect("reformat"),
            *formatted,
            "apply_add_effect output must be format-idempotent"
        );
    }

    #[test]
    fn replace_fn_body_preserves_surrounding_comments_and_pub_generics() {
        let src = r#"// Header comment
module app::body_comments

// Doc for target
pub fn transform<T, U>(x: T, f: Fn(T) -> U) -> U
  requires true // keep contract comment
  // comment before body
{ // old open comment
  // old inner comment should disappear
  f(x)
} // after target

// Doc for sibling
fn sibling(n: Int) -> Int {
  // sibling comment must stay in sibling
  n + 1
}

// Footer comment
"#;
        let res = replace_fn_body(
            "body_comments.vt",
            src,
            "transform",
            "{\n  // new inner comment\n  let out = f(x)\n  out\n}",
        );
        assert!(res.applied);
        assert!(res.ok, "expected ok: {:?}", res.diagnostics);
        let formatted = res.formatted_source.as_ref().expect("formatted source");

        assert!(!formatted.contains("old open comment"));
        assert!(!formatted.contains("old inner comment should disappear"));

        for expected in [
            "// Header comment",
            "// Doc for target",
            "pub fn transform<T, U>(x: T, f: Fn(T) -> U) -> U",
            "requires true // keep contract comment",
            "// comment before body",
            "// new inner comment",
            "let out = f(x)",
            "} // after target",
            "// Doc for sibling",
            "// sibling comment must stay in sibling",
            "// Footer comment",
        ] {
            assert!(
                formatted.contains(expected),
                "missing `{expected}` in formatted output:\n{formatted}"
            );
        }

        // Verify sibling comment stayed inside sibling, not shifted elsewhere.
        let sibling_pos = formatted.find("fn sibling").unwrap();
        let sibling_comment_pos = formatted.find("// sibling comment must stay in sibling").unwrap();
        assert!(sibling_comment_pos > sibling_pos);

        assert_eq!(
            format_source(formatted).expect("reformat"),
            *formatted,
            "replace_fn_body output must be format-idempotent"
        );
    }

    #[test]
    fn add_enum_variant_supports_generic_enums_and_preserves_comments_idempotently() {
        let src = r#"// Errors module
module app::errors

// Boxed error container
pub enum BoxedErr<T> { // enum open
  Empty, // empty case
  // value case
  Value(T) // deliberately no trailing comma
} // enum close

fn code<T>(e: BoxedErr<T>) -> Int {
  match e {
    BoxedErr::Empty => 0,
    BoxedErr::Value(_) => 1,
  }
}

// Empty generic enum
enum Bag<T> {}
"#;
        let r1 = add_enum_variant(
            "errors.vt",
            src,
            "BoxedErr",
            "// newly added variant\nWrapped(T, Fn(T) -> Int) // tuple with fn",
        );
        assert!(r1.applied);
        assert!(!r1.ok, "exhaustive match should surface E2002");
        assert!(r1.diagnostics.iter().any(|d| d.code == "E2002"));
        let f1 = r1.formatted_source.as_ref().unwrap();
        assert!(f1.contains("pub enum BoxedErr<T>"));
        assert!(f1.contains("Value(T), // deliberately no trailing comma"));
        assert!(f1.contains("Wrapped(T, Fn(T) -> Int), // tuple with fn"));

        for comment in [
            "// Errors module",
            "// Boxed error container",
            "// enum open",
            "// empty case",
            "// value case",
            "// deliberately no trailing comma",
            "// newly added variant",
            "// tuple with fn",
            "// enum close",
            "// Empty generic enum",
        ] {
            assert!(f1.contains(comment), "missing comment `{comment}`:\n{f1}");
        }
        assert_eq!(
            format_source(f1).expect("reformat f1"),
            *f1,
            "add_enum_variant output must be format-idempotent"
        );

        // Add struct variant using type param T to BoxedErr<T>
        let r2 = add_enum_variant(
            "errors.vt",
            f1,
            "BoxedErr",
            "Annotated { item: T, note: String }",
        );
        assert!(r2.applied);
        let f2 = r2.formatted_source.as_ref().unwrap();
        assert!(f2.contains("Annotated { item: T, note: String },"));
        assert_eq!(format_source(f2).expect("reformat f2"), *f2);

        // Add variant to initially empty generic enum `enum Bag<T> {}`
        let r3 = add_enum_variant("errors.vt", f2, "Bag", "Item(T)");
        assert!(r3.applied);
        let f3 = r3.formatted_source.as_ref().unwrap();
        assert!(f3.contains("enum Bag<T> {\n  Item(T),\n}"));
        assert_eq!(format_source(f3).expect("reformat f3"), *f3);
    }

    #[test]
    fn edits_preserve_import_declarations_and_comments() {
        let src = r#"// Top comment
module app::consumer

import app::models
import app::store::{Repo, save}

pub fn run(x: Int) -> Int {
  // old body
  x
}
"#;
        let res = replace_fn_body("consumer.vt", src, "run", "// updated\nx + 1");
        assert!(res.applied);
        // Single-file check_source reports E1001 for unresolved import, while edit still applies cleanly.
        assert!(res.diagnostics.iter().any(|d| d.code == "E1001"));
        let formatted = res.formatted_source.as_ref().unwrap();
        assert!(formatted.contains("import app::models\nimport app::store::{Repo, save}"));
        assert!(formatted.contains("// Top comment"));
        assert!(formatted.contains("// updated"));
        assert!(!formatted.contains("// old body"));
        assert_eq!(format_source(formatted).expect("reformat"), *formatted);
    }

    #[test]
    fn formats_and_edits_traits_impls_bounds_and_async_await() {
        let src = r#"// Traits & Async
module app::traits_edit

pub trait Printable {
  fn show(self) -> String
}

struct Job {
  id: Int,
}

impl Printable for Job {
  fn show(self) -> String {
    "job#" + to_string(self.id)
  }
}

fn render<T: Printable>(x: T) -> String {
  x.show()
}

async fn run(j: Job) -> String {
  let _ = async_io.sleep_ms(1).await
  render(j)
}
"#;
        let res = apply_add_effect("traits_edit.vt", src, "run", "async.io");
        assert!(res.applied);
        assert!(res.ok, "expected ok after add_effect: {:?}", res.diagnostics);
        let formatted = res.formatted_source.as_ref().expect("formatted source");
        assert!(formatted.contains("async fn run(j: Job) -> String effects [async.io]"));
        assert!(formatted.contains("fn render<T: Printable>(x: T) -> String"));
        assert!(formatted.contains("impl Printable for Job"));
        assert_eq!(format_source(formatted).expect("reformat"), *formatted);

        let body_res = replace_fn_body(
            "traits_edit.vt",
            formatted,
            "run",
            "{\n  let u = async_io.yield_now().await\n  let _ = u\n  render(j)\n}",
        );
        assert!(body_res.applied);
        assert!(body_res.ok, "expected ok after replace_fn_body: {:?}", body_res.diagnostics);
    }

    #[test]
    fn edit_result_json_compact_omits_formatted_source() {
        let src = r#"
module app::compact

fn greet() -> Unit {
  io.println("hi")
}
"#;
        let res = apply_add_effect("compact.vt", src, "greet", "io.write");
        assert!(res.applied && res.ok);
        let full = res.to_json();
        let compact = res.to_json_compact();
        validate_json(&full).expect("full json valid");
        validate_json(&compact).expect("compact json valid");
        assert!(full.contains("\"formatted_source\":"));
        assert!(!compact.contains("\"formatted_source\""));
        assert!(compact.contains("\"ok\": true"));
        assert!(compact.contains("\"applied\": true"));
        assert!(compact.contains("\"operation\": \"add_effect\""));
    }

    #[test]
    fn parse_batch_ops_json_handles_valid_and_invalid_inputs() {
        let raw = r#"[
          {"op": "add-variant", "target": "OrderState", "value": "Refunded"},
          {"op": "add_effect", "target": "notify", "value": "io.write"},
          {"op": "replace-fn", "target": "code", "value": "{\n  \"ok\"\n}"}
        ]"#;
        let ops = parse_batch_ops_json(raw).expect("valid batch json");
        assert_eq!(ops.len(), 3);
        assert_eq!(
            ops[0],
            BatchOp::AddVariant {
                target: "OrderState".to_string(),
                value: "Refunded".to_string()
            }
        );
        assert_eq!(
            ops[1],
            BatchOp::AddEffect {
                target: "notify".to_string(),
                value: "io.write".to_string()
            }
        );
        assert_eq!(
            ops[2],
            BatchOp::ReplaceFn {
                target: "code".to_string(),
                value: "{\n  \"ok\"\n}".to_string()
            }
        );

        assert!(parse_batch_ops_json("[]").is_err());
        assert!(parse_batch_ops_json("{}").is_err());
        assert!(parse_batch_ops_json(r#"[{"op":"nope","target":"a","value":"b"}]"#).is_err());
        assert!(parse_batch_ops_json(r#"[{"op":"add-effect","target":"a"}]"#).is_err());
        assert!(parse_batch_ops_json(r#"[{"op":"add-effect","target":"a","value":"b"}] trailing"#).is_err());
    }

    #[test]
    fn apply_batch_edits_is_atomic_and_preserves_comments() {
        let src = r#"module app::order

// Order lifecycle
enum OrderState {
  Pending,
  Paid,
}

fn state_code(s: OrderState) -> String {
  match s {
    OrderState::Pending => "PENDING",
    OrderState::Paid => "PAID",
  }
}

// Notify operator
fn log_refund(id: Int) -> Unit {
  io.println("refund " + to_string(id))
}
"#;
        let ops = vec![
            BatchOp::AddVariant {
                target: "OrderState".to_string(),
                value: "Refunded".to_string(),
            },
            BatchOp::AddEffect {
                target: "log_refund".to_string(),
                value: "io.write".to_string(),
            },
            BatchOp::ReplaceFn {
                target: "state_code".to_string(),
                value: r#"{
  match s {
    OrderState::Pending => "PENDING",
    OrderState::Paid => "PAID",
    OrderState::Refunded => "REFUNDED",
  }
}"#
                .to_string(),
            },
        ];
        let res = apply_batch_edits("order.vt", src, &ops);
        assert!(res.applied, "batch should apply: {:?}", res.error);
        assert!(res.ok, "expected 0 check errors: {:?}", res.diagnostics);
        assert_eq!(res.operation, "batch(3)");
        let out = res.formatted_source.as_ref().expect("formatted source");
        assert!(out.contains("Refunded"));
        assert!(out.contains("effects [io.write]"));
        assert!(out.contains("OrderState::Refunded => \"REFUNDED\""));
        assert!(out.contains("// Order lifecycle"));
        assert!(out.contains("// Notify operator"));

        // Step 2 fails -> atomic rollback (`applied: false`, `formatted_source: None`)
        let bad_ops = vec![
            BatchOp::AddVariant {
                target: "OrderState".to_string(),
                value: "Refunded".to_string(),
            },
            BatchOp::ReplaceFn {
                target: "missing_fn".to_string(),
                value: "{ 1 }".to_string(),
            },
        ];
        let fail_res = apply_batch_edits("order.vt", src, &bad_ops);
        assert!(!fail_res.applied);
        assert!(!fail_res.ok);
        assert!(fail_res.formatted_source.is_none());
        let err = fail_res.error.as_deref().unwrap_or("");
        assert!(err.contains("step 2/2"), "unexpected error: {err}");
    }

    /// Minimal strict RFC 8259 JSON validator so tests verify `to_json()` without external deps.
    fn validate_json(input: &str) -> Result<(), String> {
        let mut p = JsonParser {
            bytes: input.as_bytes(),
            pos: 0,
        };
        p.skip_ws();
        p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            return Err(format!("trailing bytes at offset {}", p.pos));
        }
        Ok(())
    }

    struct JsonParser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> JsonParser<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len()
                && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
            {
                self.pos += 1;
            }
        }

        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.pos).copied()
        }

        fn expect(&mut self, expected: u8) -> Result<(), String> {
            match self.peek() {
                Some(b) if b == expected => {
                    self.pos += 1;
                    Ok(())
                }
                other => Err(format!(
                    "expected {:?} at {}, found {:?}",
                    expected as char, self.pos, other
                )),
            }
        }

        fn parse_value(&mut self) -> Result<(), String> {
            self.skip_ws();
            match self.peek() {
                Some(b'{') => self.parse_object(),
                Some(b'[') => self.parse_array(),
                Some(b'"') => self.parse_string(),
                Some(b't') => self.parse_lit(b"true"),
                Some(b'f') => self.parse_lit(b"false"),
                Some(b'n') => self.parse_lit(b"null"),
                Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
                other => Err(format!("unexpected byte {:?} at {}", other, self.pos)),
            }
        }

        fn parse_lit(&mut self, lit: &[u8]) -> Result<(), String> {
            if self.bytes[self.pos..].starts_with(lit) {
                self.pos += lit.len();
                Ok(())
            } else {
                Err(format!("invalid literal at {}", self.pos))
            }
        }

        fn parse_string(&mut self) -> Result<(), String> {
            self.expect(b'"')?;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                self.pos += 1;
                match b {
                    b'"' => return Ok(()),
                    b'\\' => {
                        if self.pos >= self.bytes.len() {
                            return Err("unterminated escape".into());
                        }
                        let esc = self.bytes[self.pos];
                        self.pos += 1;
                        match esc {
                            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                            b'u' => {
                                if self.pos + 4 > self.bytes.len() {
                                    return Err("short \\u escape".into());
                                }
                                for &h in &self.bytes[self.pos..self.pos + 4] {
                                    if !h.is_ascii_hexdigit() {
                                        return Err("invalid hex in \\u escape".into());
                                    }
                                }
                                self.pos += 4;
                            }
                            other => return Err(format!("invalid escape \\{}", other as char)),
                        }
                    }
                    0x00..=0x1F => return Err(format!("unescaped control byte 0x{b:02x}")),
                    _ => {}
                }
            }
            Err("unterminated string".into())
        }

        fn parse_number(&mut self) -> Result<(), String> {
            if self.peek() == Some(b'-') {
                self.pos += 1;
            }
            match self.peek() {
                Some(b'0') => self.pos += 1,
                Some(b'1'..=b'9') => {
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.pos += 1;
                    }
                }
                _ => return Err(format!("invalid number at {}", self.pos)),
            }
            if self.peek() == Some(b'.') {
                self.pos += 1;
                if !matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err("expected digit after '.'".into());
                }
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            if matches!(self.peek(), Some(b'e' | b'E')) {
                self.pos += 1;
                if matches!(self.peek(), Some(b'+' | b'-')) {
                    self.pos += 1;
                }
                if !matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err("expected digit in exponent".into());
                }
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            Ok(())
        }

        fn parse_array(&mut self) -> Result<(), String> {
            self.expect(b'[')?;
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.parse_value()?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
                }
            }
        }

        fn parse_object(&mut self) -> Result<(), String> {
            self.expect(b'{')?;
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.skip_ws();
                self.parse_string()?;
                self.skip_ws();
                self.expect(b':')?;
                self.parse_value()?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
                }
            }
        }
    }
}
