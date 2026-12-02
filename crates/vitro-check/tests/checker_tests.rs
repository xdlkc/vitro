use vitro_check::query::{query_impact, query_module};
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
    assert!(json.contains("\"impact\""));
}

#[test]
fn loops_break_continue_and_indexing_type_check() {
    let valid_src = r#"
module test::loops

fn sum_list(xs: List<Int>) -> Int {
  let mut total = 0
  for x in xs {
    if x < 0 {
      continue
    }
    total = total + x
  }
  for i in 0..5 {
    total = total + i
  }
  let mut k = 0
  while k < 3 {
    if k == 2 {
      break
    }
    k = k + 1
  }
  let first = xs[0]
  total + first
}

fn map_lookup(m: Map<String, Int>) -> Option<Int> {
  m["key"]
}
"#;
    let diags = check_source("loops.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let invalid_src = r#"
module test::loops_bad

capability c {
  fn ping() -> Unit
}

fn bad_loops(xs: List<Int>, m: Map<String, Int>) -> Unit {
  break
  continue
  while 42 {
    ()
  }
  for x in 42 {
    ()
  }
  while true {
    mock c {
      fn ping() -> Unit {
        break
      }
    }
    break
  }
  let _a = xs["bad"]
  let _b = m[123]
  let _c = 42[0]
  ()
}
"#;
    let bad_diags = check_source("loops_bad.vt", invalid_src);
    let e2003_msgs: Vec<&str> = bad_diags
        .iter()
        .filter(|d| d.code == "E2003")
        .map(|d| d.message.as_str())
        .collect();
    assert!(e2003_msgs.iter().any(|m| m.contains("`break`")));
    assert!(e2003_msgs.iter().any(|m| m.contains("`continue`")));
    assert!(e2003_msgs.iter().any(|m| m.contains("`while`")));
    assert!(e2003_msgs.iter().any(|m| m.contains("`for`")));
    assert!(e2003_msgs.iter().any(|m| m.contains("list index")));
    assert!(e2003_msgs.iter().any(|m| m.contains("map index")));
    assert!(e2003_msgs.iter().any(|m| m.contains("cannot index")));
    // Verify the `break` inside mock triggered E2003 too (3 break/continue outside loop errors)
    let loop_ctrl_errs = e2003_msgs
        .iter()
        .filter(|m| m.contains("outside of a loop"))
        .count();
    assert_eq!(loop_ctrl_errs, 3);
}

#[test]
fn tests_and_mocks_validate_capabilities_and_effects() {
    let valid_src = r#"
module test::tests_and_mocks

capability store {
  fn read_val(k: String) -> Option<Int> effects [store.read]
}

fn read_or_default(k: String) -> Int effects [store.read] {
  match store.read_val(k) {
    Some(v) => v,
    None => 0,
  }
}

mock sys_clock {
  fn now_ms() -> Int {
    12345
  }
}

test "allows effects and nested mocks" {
  mock store {
    fn read_val(k: String) -> Option<Int> {
      Some(42)
    }
  }
  let v = read_or_default("abc")
  let t = sys_clock.now_ms()
  io.println(to_string(v + t))
  assert(v == 42, "expected 42")
}
"#;
    let diags = check_source("tm.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let invalid_src = r#"
module test::mocks_bad

capability store {
  fn read_val(k: String) -> Option<Int> effects [store.read]
}

mock nonexistent {
  fn f() -> Unit { () }
}

mock store {
  fn missing_method() -> Unit { () }
  fn read_val(k: Int) -> String { "bad" }
  fn read_val(k: String) -> Option<Int> { None }
}
"#;
    let bad_diags = check_source("mocks_bad.vt", invalid_src);
    assert!(bad_diags.iter().any(|d| d.code == "E1001" && d.message.contains("nonexistent")));
    assert!(bad_diags.iter().any(|d| d.code == "E1001" && d.message.contains("missing_method")));
    assert!(bad_diags.iter().any(|d| d.code == "E1002" && d.message.contains("duplicate mock")));
    assert!(bad_diags.iter().any(|d| d.code == "E2003" && d.message.contains("expects `String`")));
    assert!(bad_diags.iter().any(|d| d.code == "E2003" && d.message.contains("return type")));
}

#[test]
fn builtins_and_standard_capabilities_work_and_check_effects() {
    let valid_src = r#"
module test::builtins

fn pure_helpers(items: List<Int>) -> String {
  let s = ("  hello " + "world  ").trim().to_upper().to_lower()
  let ok = s.contains("hello") && s.starts_with("hello")
  assert(ok, "string check")
  let n = min(max(s.len(), 5), 20)

  let xs = items.push(n)
  let _empty = xs.is_empty()
  let _elem = xs.get(0)

  let m0: Map<String, Int> = Map::new()
  let m1 = m0.set("count", xs.len())
  let m2 = m1.remove("other")
  let _has = m2.contains_key("count")
  let _len = m2.len()

  let payload = json.object([
    json.pair("msg", json.stringify_str(s)),
    json.pair("n", json.stringify_int(n)),
  ])
  payload + to_string(3.14) + to_string(true)
}

fn use_std_caps() -> Result<String, String>
  effects [io.write, clock.now, fs.read, fs.write, log.write, net.http]
{
  io.println("starting")
  let _ts = sys_clock.now_ms()
  if !fs.exists("/tmp/a.txt") {
    fs.write_text("/tmp/a.txt", "hello")?
  }
  let content = fs.read_text("/tmp/a.txt")?
  log.info("read", content)
  log.warn("done", "ok")
  let _resp = http.respond_once(8080, 200, "ok")?
  http.get("http://example.com")
}
"#;
    let diags = check_source("builtins.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let shadow_src = r#"
module test::shadow_cap

capability io {
  fn eprintln(msg: String) -> Unit effects [io.err]
}

fn log_both(m: String) -> Unit effects [io.write, io.err] {
  io.println(m)
  io.eprintln(m)
}
"#;
    let shadow_diags = check_source("shadow.vt", shadow_src);
    assert!(
        shadow_diags.is_empty(),
        "explicit capability should extend/shadow built-in without E1002: {shadow_diags:?}"
    );

    let missing_eff_src = r#"
module test::missing_io_eff

fn speak() -> Unit {
  io.println("hi")
}
"#;
    let eff_diags = check_source("missing_eff.vt", missing_eff_src);
    assert_eq!(eff_diags.len(), 1);
    assert_eq!(eff_diags[0].code, "E2001");
    assert_eq!(
        eff_diags[0].fix,
        Some(Fix::AddEffect {
            target_fn: "speak".into(),
            effect: "io.write".into(),
        })
    );
}

#[test]
fn query_impact_tracks_callers_types_capabilities_and_effects() {
    let ledger = include_str!("../../../examples/ledger.vt");
    let module = parse_module(ledger).unwrap();

    let db_write_impact = query_impact("examples/ledger.vt", &module, "db.write");
    assert_eq!(db_write_impact.callers, vec!["db", "transfer"]);

    let acct_id_impact = query_impact("examples/ledger.vt", &module, "AccountId");
    assert_eq!(
        acct_id_impact.callers,
        vec![
            "Account",
            "Receipt",
            "TransferErr",
            "db",
            "transfer",
            "mock db"
        ]
    );

    let err_impact = query_impact("examples/ledger.vt", &module, "TransferErr");
    assert_eq!(err_impact.callers, vec!["db", "transfer", "format_err", "mock db"]);
    assert!(err_impact.to_json().contains("\"callers\""));

    let q = query_module("examples/ledger.vt", &module, Some("AccountId"));
    assert_eq!(
        q.symbols[0].impact,
        vec![
            "Account",
            "Receipt",
            "TransferErr",
            "db",
            "transfer",
            "mock db"
        ]
    );
}
