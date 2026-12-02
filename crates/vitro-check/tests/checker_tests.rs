use vitro_check::query::query_module;
use vitro_check::{Fix, Severity, check_files, check_source};
use vitro_syntax::parse_module;

#[test]
fn golden_examples_pass_with_zero_diagnostics() {
    let inputs = [
        (
            "examples/ledger.vt",
            include_str!("../../../examples/ledger.vt"),
        ),
        (
            "examples/rate_limit.vt",
            include_str!("../../../examples/rate_limit.vt"),
        ),
        (
            "examples/kv_store.vt",
            include_str!("../../../examples/kv_store.vt"),
        ),
    ];
    let report = check_files(inputs);
    assert!(
        report.diagnostics.is_empty(),
        "expected 0 diagnostics, got:\n{}",
        report.to_human()
    );
    assert!(report.is_ok());
    assert_eq!(report.files_checked, 3);
}

#[test]
fn missing_effect_triggers_e2001_with_fix() {
    let src = r#"
module test::effect_check

capability db {
  fn write(key: String) -> Unit effects [db.write]
}

fn save(k: String) -> Unit {
  db.write(k)
}
"#;
    let diags = check_source("test.vt", src);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].code, "E2001");
    assert_eq!(diags[0].severity, Severity::Error);
    assert_eq!(
        diags[0].fix,
        Some(Fix::AddEffect {
            target_fn: "save".into(),
            effect: "db.write".into(),
        })
    );

    let report = check_files([("test.vt", src)]);
    let json = report.to_json();
    assert!(json.contains("\"code\": \"E2001\""));
    assert!(json.contains("\"kind\": \"add_effect\""));
}

#[test]
fn unused_effect_triggers_w3001() {
    let src = r#"
module test::unused

fn pure_add(a: Int, b: Int) -> Int
  effects [db.read]
{
  a + b
}
"#;
    let diags = check_source("unused.vt", src);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].code, "W3001");
    assert_eq!(diags[0].severity, Severity::Warning);
}

#[test]
fn non_exhaustive_match_on_enum_and_result_triggers_e2002() {
    let src = r#"
module test::exhaust

enum State {
  Open,
  Closed,
  Paused,
}

fn label(s: State) -> String {
  match s {
    State::Open => "open",
    State::Closed => "closed",
  }
}

fn unwrap_or_zero(r: Result<Int, String>) -> Int {
  match r {
    Ok(v) => v,
  }
}
"#;
    let diags = check_source("exhaust.vt", src);
    let e2002: Vec<_> = diags.iter().filter(|d| d.code == "E2002").collect();
    assert_eq!(e2002.len(), 2);
    assert!(e2002[0].message.contains("State::Paused"));
    assert!(e2002[1].message.contains("Err(_)"));
}

#[test]
fn type_mismatch_and_bad_try_trigger_e2003() {
    let src = r#"
module test::types

fn add(a: Int, b: String) -> Int {
  a + b
}

fn bad_try(x: Result<Int, String>) -> Int {
  x?
}
"#;
    let diags = check_source("types.vt", src);
    assert!(diags.iter().any(|d| d.code == "E2003" && d.message.contains("numeric")));
    assert!(diags.iter().any(|d| d.code == "E2003" && d.message.contains("Result")));
}

#[test]
fn assign_to_immutable_triggers_e2004() {
    let src = r#"
module test::mutability

fn bump() -> Int {
  let x = 1
  x = 2
  x
}
"#;
    let diags = check_source("mut.vt", src);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].code, "E2004");
}

#[test]
fn undefined_and_duplicate_symbols_and_syntax_errors() {
    let dup_src = r#"
module test::dup
fn foo() -> Int { 1 }
fn foo() -> Int { 2 }
fn bar() -> Int { unknown_var }
"#;
    let diags = check_source("dup.vt", dup_src);
    assert!(diags.iter().any(|d| d.code == "E1002"));
    assert!(diags.iter().any(|d| d.code == "E1001"));

    let syntax_src = "fn missing_module() -> Int { 1 }";
    let syn_diags = check_source("syn.vt", syntax_src);
    assert!(syn_diags.iter().any(|d| d.code == "E0001"));
}

#[test]
fn query_returns_function_signature_and_effects() {
    let src = include_str!("../../../examples/ledger.vt");
    let module = parse_module(src).unwrap();
    let report = query_module("examples/ledger.vt", &module, Some("transfer"));
    assert_eq!(report.symbols.len(), 1);
    assert_eq!(report.symbols[0].name, "transfer");
    assert_eq!(
        report.symbols[0].effects,
        vec!["db.read", "db.write", "clock.now", "audit.log"]
    );
    assert_eq!(report.symbols[0].contracts, 2);
    let json = report.to_json();
    assert!(json.contains("\"name\": \"transfer\""));
    assert!(json.contains("\"db.write\""));
}
