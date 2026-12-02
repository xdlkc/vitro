use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use vitro_check::query::{query_impact, query_module};
use vitro_check::{
    DependencySpec, Fix, LockedPackage, Lockfile, Manifest, Severity, check_files, check_program,
    check_source, compute_package_checksum, load_program,
};
use vitro_syntax::parse_module;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "vitro_check_test_{prefix}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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

#[test]
fn generics_and_type_inference_check_cleanly() {
    let valid_src = r#"
module test::generics

struct Page<T> {
  items: List<T>,
  total: Int,
}

enum Either<L, R> {
  Left(L),
  Right(R),
}

type PairList<A, B> = List<Either<A, B>>

fn identity<T>(x: T) -> T {
  x
}

fn first_or<T>(xs: List<T>, fallback: T) -> T {
  match xs.get(0) {
    Some(v) => v,
    None => fallback,
  }
}

fn run() -> Int {
  let a = identity(42)
  let s = identity("ok")
  let p = Page { items: [a, 10], total: 2 }
  let empty_p: Page<Int> = Page { items: [], total: 0 }
  let e1: Either<Int, String> = Either::Left(p.total + empty_p.total)
  let e2 = Either::Right(s)
  let _pair_list: PairList<Int, String> = [e1, e2]
  let chosen = match e1 {
    Either::Left(n) => n,
    Either::Right(msg) => msg.len(),
  }
  first_or(p.items, chosen)
}
"#;
    let diags = check_source("generics.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let invalid_src = r#"
module test::generics_bad

struct Box<T> {
  val: T,
}

fn identity<T>(x: T) -> T {
  x
}

fn bad() -> Int {
  let b: Box<Int> = Box { val: "wrong" }
  let _bad_arity: Box<Int, String> = Box { val: 1 }
  let s: String = identity(123)
  b.val + s.len()
}
"#;
    let bad_diags = check_source("generics_bad.vt", invalid_src);
    let e2003_count = bad_diags.iter().filter(|d| d.code == "E2003").count();
    assert!(
        e2003_count >= 3,
        "expected >= 3 E2003 errors, got: {bad_diags:?}"
    );
}

#[test]
fn first_class_functions_and_closures_check_types_and_effects() {
    let valid_src = r#"
module test::closures

fn apply_twice(x: Int, f: Fn(Int) -> Int) -> Int {
  f(f(x))
}

fn double(n: Int) -> Int {
  n * 2
}

fn test_closures() -> Int effects [io.write] {
  let add_one: Fn(Int) -> Int = |x| x + 1
  let sum = |a: Int, b: Int| a + b
  let zero: Fn() -> Int = || 0
  let xs = [1, 2, 3]
  let mapped = xs.map(|n| n * 10).map(double)
  let filtered = mapped.filter(|n| {
    io.println(to_string(n))
    n > 10
  })
  let total = filtered.fold(zero(), |acc, item| acc + item)
  apply_twice(sum(add_one(1), total), |v| v + 2)
}
"#;
    let diags = check_source("closures.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let invalid_src = r#"
module test::closures_bad

fn apply(x: Int, f: Fn(Int) -> Int) -> Int {
  f(x)
}

fn bad(xs: List<Int>) -> Int {
  let _a = xs.map(|x: String| x.len())
  let _b = xs.filter(|x| x + 1)
  let _c = apply(1, |x| "not_int")
  let n = 5
  n(1)
}
"#;
    let bad_diags = check_source("closures_bad.vt", invalid_src);
    let e2003_count = bad_diags.iter().filter(|d| d.code == "E2003").count();
    assert!(
        e2003_count >= 4,
        "expected >= 4 E2003 errors, got: {bad_diags:?}"
    );
}

#[test]
fn control_flow_definite_return_and_unreachable_w3002() {
    let valid_src = r#"
module test::cfa_ok

fn abs_if(x: Int) -> Int {
  if x < 0 {
    return -x
  } else {
    return x
  }
}

fn unwrap_match(opt: Option<Int>) -> Int {
  match opt {
    Some(v) => { return v },
    None => { return 0 },
  }
}

fn mixed_diverge(b: Bool) -> Int {
  if b {
    10
  } else {
    return 20
  }
}
"#;
    let diags = check_source("cfa_ok.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let bad_src = r#"
module test::cfa_bad

fn missing_else(b: Bool) -> Int {
  if b {
    return 1
  }
}

fn partial_else(b: Bool) -> Int {
  if b {
    return 1
  } else {
    let _x = 2
  }
}

fn loop_not_guaranteed(cond: Bool) -> Int {
  while cond {
    return 1
  }
}

fn dead_after_return() -> Int {
  return 1
  let _dead = 2
  3
}

fn dead_after_if_return(b: Bool) -> Int {
  if b {
    return 1
  } else {
    return 2
  }
  42
}

fn dead_in_loop(xs: List<Int>) -> Int {
  let mut acc = 0
  for x in xs {
    if x == 0 {
      continue
      acc = acc + 1
    }
    break
    acc = acc + x
  }
  acc
}
"#;
    let bad_diags = check_source("cfa_bad.vt", bad_src);
    let e2003_count = bad_diags.iter().filter(|d| d.code == "E2003").count();
    let w3002_count = bad_diags.iter().filter(|d| d.code == "W3002").count();
    assert_eq!(e2003_count, 3, "expected 3 definite-return E2003s: {bad_diags:?}");
    assert_eq!(w3002_count, 4, "expected 4 unreachable W3002 warnings: {bad_diags:?}");
}

#[test]
fn wave2_builtins_and_capabilities_type_and_effect_check() {
    let valid_src = r#"
module test::wave2_builtins

fn pure_pipeline(raw: String) -> Result<Int, String> {
  let parts = raw.replace(";", ",").split(",")
  let joined = parts.join("|")
  let digest = hash.sha256(joined)
  let _obj = json.parse_object(raw)?
  let _s = json.get_str(raw, "name")
  let n_opt = json.get_int(raw, "count")
  let parsed = parse_int("42")?
  match n_opt {
    Some(n) => Ok(n + parsed + digest.len()),
    None => Ok(parsed),
  }
}

fn impure_pipeline() -> Result<Int, String>
  effects [env.read, clock.sleep, net.http]
{
  let args = env.args()
  let _port_str = env.get("PORT")
  task.sleep_ms(10)
  let _n = args.len()
  http.serve(8080, 1, |method, path| method + ":" + path)
}
"#;
    let diags = check_source("wave2_builtins.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let invalid_src = r#"
module test::wave2_builtins_bad

fn bad_calls() -> Unit {
  let _ = env.args()
  task.sleep_ms(5)
  let _ = http.serve(8080, 1, |m, p| m + p)
  let _ = [1, 2].join(",")
  ()
}
"#;
    let bad_diags = check_source("wave2_builtins_bad.vt", invalid_src);
    let effects: Vec<_> = bad_diags
        .iter()
        .filter(|d| d.code == "E2001")
        .filter_map(|d| d.fix.as_ref().map(|Fix::AddEffect { effect, .. }| effect.as_str()))
        .collect();
    assert_eq!(effects, vec!["env.read", "clock.sleep", "net.http"]);
    assert!(bad_diags
        .iter()
        .any(|d| d.code == "E2003" && d.message.contains("List.join")));
}

#[test]
fn manifest_parser_handles_defaults_and_errors() {
    let m = Manifest::parse(
        "[package]\nname = \"task_hub\"\nversion = \"0.2.0\"\n",
        "vitro.toml",
    )
    .expect("valid manifest");
    assert_eq!(m.name, "task_hub");
    assert_eq!(m.version, "0.2.0");
    assert_eq!(m.entry, "src/main.vt");

    let err = Manifest::parse("name = \"orphan\"\n", "vitro.toml")
        .expect_err("missing [package] should error");
    assert_eq!(err[0].code, "E0001");
}

#[test]
fn multi_file_project_loads_checks_and_enforces_pub_and_cycles() {
    // 1. Valid multi-file project with vitro.toml + diamond imports + all import forms
    let tmp = TempDir::new("valid_proj");
    fs::create_dir_all(tmp.path().join("src")).unwrap();
    fs::write(
        tmp.path().join("vitro.toml"),
        "[package]\nname = \"task_hub\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        tmp.path().join("src/models.vt"),
        r#"module models

pub type NonEmpty = String(len >= 1)

pub struct Task<T> {
  id: Int,
  title: NonEmpty,
  meta: T,
}

pub enum State {
  Todo,
  Done(Int),
}

fn secret_helper() -> Int {
  99
}
"#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("src/store.vt"),
        r#"module store

import models::{Task, State}

pub capability repo {
  fn save(t: Task<String>) -> State effects [repo.write]
}

pub fn make_task(id: Int, title: String) -> Task<String> {
  Task { id: id, title: title, meta: "ok" }
}
"#,
    )
    .unwrap();
    fs::write(
        tmp.path().join("src/main.vt"),
        r#"module main

import models
import store::*

fn main() -> Int effects [repo.write] {
  let t: models::Task<String> = make_task(1, "ship v2")
  match repo.save(t) {
    models::State::Todo => t.id,
    models::State::Done(n) => n,
  }
}
"#,
    )
    .unwrap();

    let prog = load_program(tmp.path()).expect("project should load cleanly");
    assert_eq!(prog.modules.len(), 3);
    assert_eq!(prog.entry_module, vec!["main"]);
    let report = check_program(&prog);
    assert!(
        report.is_ok() && report.diagnostics.is_empty(),
        "expected 0 diagnostics, got:\n{}",
        report.to_human()
    );

    // 2. Sibling-dir multi-file project without vitro.toml
    let sib = TempDir::new("sibling_proj");
    fs::write(
        sib.path().join("util.vt"),
        "module util\npub fn inc(x: Int) -> Int { x + 1 }\nfn priv_fn() -> Int { 0 }\n",
    )
    .unwrap();
    fs::write(
        sib.path().join("app.vt"),
        r#"module app
import util
import util::{priv_fn}

fn main() -> Int {
  let _a = util::priv_fn()
  let _b = priv_fn()
  util::inc(1)
}
"#,
    )
    .unwrap();
    let sib_prog = load_program(&sib.path().join("app.vt")).expect("sibling project loads");
    let sib_report = check_program(&sib_prog);
    let e1004_count = sib_report
        .diagnostics
        .iter()
        .filter(|d| d.code == "E1004")
        .count();
    assert_eq!(
        e1004_count, 2,
        "expected 2 E1004 private access errors, got:\n{}",
        sib_report.to_human()
    );

    // 3. Cyclic import detection -> E1003
    let cyc = TempDir::new("cyclic_proj");
    fs::write(cyc.path().join("a.vt"), "module a\nimport b\nfn fa() -> Int { 1 }\n").unwrap();
    fs::write(cyc.path().join("b.vt"), "module b\nimport a\nfn fb() -> Int { 2 }\n").unwrap();
    let cyc_errs = load_program(&cyc.path().join("a.vt")).expect_err("cycle must fail");
    assert!(
        cyc_errs.iter().any(|d| d.code == "E1003"),
        "expected E1003 cyclic import diagnostic, got: {cyc_errs:?}"
    );
}

#[test]
fn manifest_version_defaults_to_001_and_dependencies_roundtrip_toml() {
    let min = Manifest::parse("[package]\nname = \"app\"\n", "vitro.toml")
        .expect("minimal manifest parses");
    assert_eq!(min.version, "0.0.1");
    assert_eq!(min.entry, "src/main.vt");
    assert!(min.dependencies.is_empty());

    let src = r#"
[package]
name = "web_app"

[dependencies]
auth = { path = "../auth" }
math = "../math"
"#;
    let parsed = Manifest::parse(src, "vitro.toml").expect("manifest with deps parses");
    assert_eq!(parsed.version, "0.0.1");
    assert_eq!(
        parsed.dependencies.get("auth"),
        Some(&DependencySpec {
            path: "../auth".to_string()
        })
    );
    assert_eq!(
        parsed.dependencies.get("math"),
        Some(&DependencySpec {
            path: "../math".to_string()
        })
    );

    let serialized = parsed.to_toml();
    let reparsed = Manifest::parse(&serialized, "vitro.toml").expect("serialized manifest parses");
    assert_eq!(reparsed, parsed);

    let bad = Manifest::parse(
        "[package]\nname = \"bad\"\n[dependencies]\nfoo = { version = \"0.0.1\" }\n",
        "vitro.toml",
    )
    .expect_err("missing path must error");
    assert_eq!(bad[0].code, "E0001");
}

#[test]
fn lockfile_roundtrip_and_package_checksum_determinism() {
    let tmp = TempDir::new("lock_pkg");
    fs::create_dir_all(tmp.path().join("src")).unwrap();
    fs::write(
        tmp.path().join("src/lib.vt"),
        "module pkg\npub fn one() -> Int { 1 }\n",
    )
    .unwrap();

    let h1 = compute_package_checksum(tmp.path()).expect("checksum 1");
    let h2 = compute_package_checksum(tmp.path()).expect("checksum 2");
    assert!(h1.starts_with("sha256:"));
    assert_eq!(h1.len(), "sha256:".len() + 64);
    assert_eq!(h1, h2);

    fs::write(
        tmp.path().join("src/lib.vt"),
        "module pkg\npub fn one() -> Int { 2 }\n",
    )
    .unwrap();
    let h3 = compute_package_checksum(tmp.path()).expect("checksum 3");
    assert_ne!(h1, h3);

    let lock = Lockfile {
        packages: vec![
            LockedPackage {
                name: "alpha".to_string(),
                version: "0.0.1".to_string(),
                path: "../alpha".to_string(),
                checksum: h1,
            },
            LockedPackage {
                name: "beta".to_string(),
                version: "0.0.2".to_string(),
                path: "../beta".to_string(),
                checksum: h3,
            },
        ],
    };
    let toml = lock.to_toml();
    let parsed = Lockfile::parse(&toml, "vitro.lock").expect("lockfile roundtrips");
    assert_eq!(parsed, lock);

    let err = Lockfile::parse("[[package]]\nname = \"broken\"\n", "vitro.lock")
        .expect_err("incomplete lockfile entry must error");
    assert_eq!(err[0].code, "E0001");
}

#[test]
fn path_dependencies_resolve_transitively_and_enforce_pub_and_cycles() {
    let ws = TempDir::new("path_deps_ws");
    let leaf_dir = ws.path().join("leaf");
    let mid_dir = ws.path().join("mid");
    let app_dir = ws.path().join("app");

    fs::create_dir_all(leaf_dir.join("src")).unwrap();
    fs::write(
        leaf_dir.join("vitro.toml"),
        "[package]\nname = \"leaf\"\nversion = \"0.0.1\"\nentry = \"src/lib.vt\"\n",
    )
    .unwrap();
    fs::write(
        leaf_dir.join("src/lib.vt"),
        "module leaf\npub fn base() -> Int { 10 }\nfn hidden_leaf() -> Int { 99 }\n",
    )
    .unwrap();
    fs::write(
        leaf_dir.join("src/sub.vt"),
        "module sub\npub fn extra() -> Int { 5 }\n",
    )
    .unwrap();

    fs::create_dir_all(mid_dir.join("src")).unwrap();
    fs::write(
        mid_dir.join("vitro.toml"),
        "[package]\nname = \"mid\"\nversion = \"0.0.1\"\nentry = \"src/lib.vt\"\n\n[dependencies]\nleaf = { path = \"../leaf\" }\n",
    )
    .unwrap();
    fs::write(
        mid_dir.join("src/helpers.vt"),
        "module helpers\npub fn mid_bonus() -> Int { 3 }\n",
    )
    .unwrap();
    fs::write(
        mid_dir.join("src/lib.vt"),
        "module mid\nimport helpers\nimport leaf::{base}\nimport leaf::sub\npub fn compute() -> Int { base() + sub::extra() + helpers::mid_bonus() }\n",
    )
    .unwrap();

    fs::create_dir_all(app_dir.join("src")).unwrap();
    fs::write(
        app_dir.join("vitro.toml"),
        "[package]\nname = \"app\"\n\n[dependencies]\nmid = { path = \"../mid\" }\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/helpers.vt"),
        "module helpers\npub fn app_bonus() -> Int { 2 }\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.vt"),
        "module main\nimport helpers\nimport mid\nfn main() -> Int { mid::compute() + helpers::app_bonus() }\n",
    )
    .unwrap();

    let prog = load_program(&app_dir).expect("app with transitive path deps loads");
    assert_eq!(prog.modules.len(), 6);
    assert_eq!(prog.dependencies.len(), 2);
    assert!(prog.dependencies.iter().any(|d| d.name == "mid" && d.modules.len() == 2));
    assert!(prog.dependencies.iter().any(|d| d.name == "leaf" && d.modules.len() == 2));

    let rep = check_program(&prog);
    assert!(
        rep.is_ok() && rep.diagnostics.is_empty(),
        "expected 0 diagnostics, got:\n{}",
        rep.to_human()
    );

    // Private item in dependency must trigger E1004
    let priv_dir = TempDir::new("priv_dep");
    let p_app = priv_dir.path().join("app");
    let p_dep = priv_dir.path().join("dep");
    fs::create_dir_all(p_app.join("src")).unwrap();
    fs::create_dir_all(p_dep.join("src")).unwrap();
    fs::write(
        p_dep.join("vitro.toml"),
        "[package]\nname = \"dep\"\nentry = \"src/lib.vt\"\n",
    )
    .unwrap();
    fs::write(p_dep.join("src/lib.vt"), "module dep\nfn secret() -> Int { 1 }\n").unwrap();
    fs::write(
        p_app.join("vitro.toml"),
        "[package]\nname = \"app\"\n[dependencies]\ndep = \"../dep\"\n",
    )
    .unwrap();
    fs::write(
        p_app.join("src/main.vt"),
        "module main\nimport dep::{secret}\nfn main() -> Int { secret() }\n",
    )
    .unwrap();
    let priv_prog = load_program(&p_app).expect("loads before visibility check");
    let priv_rep = check_program(&priv_prog);
    assert!(
        priv_rep.diagnostics.iter().any(|d| d.code == "E1004"),
        "expected E1004 for private dependency import, got:\n{}",
        priv_rep.to_human()
    );

    // Cyclic path dependency must trigger E1003
    let cyc_ws = TempDir::new("cyc_dep");
    let c_a = cyc_ws.path().join("a");
    let c_b = cyc_ws.path().join("b");
    fs::create_dir_all(c_a.join("src")).unwrap();
    fs::create_dir_all(c_b.join("src")).unwrap();
    fs::write(
        c_a.join("vitro.toml"),
        "[package]\nname = \"a\"\n[dependencies]\nb = { path = \"../b\" }\n",
    )
    .unwrap();
    fs::write(
        c_b.join("vitro.toml"),
        "[package]\nname = \"b\"\n[dependencies]\na = { path = \"../a\" }\n",
    )
    .unwrap();
    fs::write(
        c_a.join("src/main.vt"),
        "module a\nimport b\nfn main() -> Int { 1 }\n",
    )
    .unwrap();
    fs::write(
        c_b.join("src/lib.vt"),
        "module b\nimport a\npub fn f() -> Int { 2 }\n",
    )
    .unwrap();
    let cyc_errs = load_program(&c_a).expect_err("cyclic path dependency must fail");
    assert!(
        cyc_errs.iter().any(|d| d.code == "E1003"),
        "expected E1003 for cyclic dependency, got: {cyc_errs:?}"
    );
}

#[test]
fn structured_concurrency_task_spawn_parallel_map_and_channel_work() {
    let valid_src = r#"
module test::concurrency

fn compute_answer() -> Int {
  42
}

fn triple(n: Int) -> Int {
  n * 3
}

fn run_tasks(xs: List<Int>) -> Result<Int, String>
  effects [task.spawn, clock.sleep]
{
  let t1: Task<Int> = task.spawn(|| {
    task.sleep_ms(5)
    10
  })
  let t2 = task.spawn(compute_answer)
  let a = t1.join()?
  let b = t2.join()?

  let mapped: List<Int> = task.parallel_map(xs, |n| n + 1)
  let tripled = task.parallel_map(mapped, triple)
  let strs: List<String> = task.parallel_map(tripled, |v| to_string(v))

  let ch: Channel<Int> = Channel::new()
  ch.send(a + b)?
  let first: Option<Int> = ch.recv()
  let second: Option<Int> = ch.try_recv()
  ch.close()

  let ch_inferred = Channel::new()
  ch_inferred.send("done")?
  let msg: Option<String> = ch_inferred.try_recv()
  ch_inferred.close()

  let head = match first {
    Some(v) => v,
    None => 0,
  }
  let extra = match second {
    Some(v) => v,
    None => 0,
  }
  let _m = match msg {
    Some(s) => s,
    None => "",
  }
  Ok(head + extra + strs.len())
}
"#;
    let diags = check_source("concurrency_valid.vt", valid_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");
}

#[test]
fn task_spawn_and_parallel_map_require_task_spawn_effect() {
    let missing_spawn_eff = r#"
module test::missing_task_spawn

fn bad_spawn() -> Result<Int, String> {
  let t = task.spawn(|| { 7 })
  t.join()
}

fn bad_pmap(xs: List<Int>) -> List<Int> {
  task.parallel_map(xs, |x| x * 2)
}
"#;
    let diags = check_source("missing_task_spawn.vt", missing_spawn_eff);
    assert_eq!(diags.len(), 2, "expected 2 E2001 errors, got: {diags:?}");
    assert_eq!(diags[0].code, "E2001");
    assert_eq!(
        diags[0].fix,
        Some(Fix::AddEffect {
            target_fn: "bad_spawn".into(),
            effect: "task.spawn".into(),
        })
    );
    assert_eq!(diags[1].code, "E2001");
    assert_eq!(
        diags[1].fix,
        Some(Fix::AddEffect {
            target_fn: "bad_pmap".into(),
            effect: "task.spawn".into(),
        })
    );

    let missing_sleep_eff = r#"
module test::missing_clock_sleep

fn bad_sleep() -> Unit effects [task.spawn] {
  let t = task.spawn(|| {
    task.sleep_ms(10)
    1
  })
  let _r = t.join()
}
"#;
    let sleep_diags = check_source("missing_clock_sleep.vt", missing_sleep_eff);
    assert_eq!(
        sleep_diags.len(),
        1,
        "expected 1 E2001 clock.sleep error, got: {sleep_diags:?}"
    );
    assert_eq!(sleep_diags[0].code, "E2001");
    assert_eq!(
        sleep_diags[0].fix,
        Some(Fix::AddEffect {
            target_fn: "bad_sleep".into(),
            effect: "clock.sleep".into(),
        })
    );
}

#[test]
fn structured_concurrency_type_errors_are_caught() {
    let bad_src = r#"
module test::concurrency_bad

fn takes_one(x: Int) -> Int {
  x
}

fn bad_types(
  t_bad: Task<Int, String>,
  c_bad: Channel<Int, String>,
  xs: List<Int>
) -> Unit effects [task.spawn] {
  let ch: Channel<Int> = Channel::new()
  let _r1 = ch.send("not an int")
  let _r2 = ch.recv(1)
  let _r3 = ch.try_recv(1)
  ch.close(1)

  let ch_inf = Channel::new()
  let _ok = ch_inf.send(10)
  let _bad = ch_inf.send("mismatch")

  let _t1 = task.spawn(takes_one)
  let _t2 = task.spawn(42)
  let t3 = task.spawn(|| { 5 })
  let _j: Result<String, String> = t3.join()

  let _p1 = task.parallel_map(123, |x| x)
  let _p2 = task.parallel_map(xs, |s: String| s.len())
  let _p3: List<Int> = task.parallel_map(xs, |x| to_string(x))
}
"#;
    let diags = check_source("concurrency_bad.vt", bad_src);
    let e2003: Vec<_> = diags.iter().filter(|d| d.code == "E2003").collect();
    assert!(
        e2003.iter().any(|d| d.message.contains("`Task` expects 1 type argument")),
        "missing Task arity error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`Channel` expects 1 type argument")),
        "missing Channel arity error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("Channel.send") && d.message.contains("expects `Int`, found `String`")),
        "missing Channel.send mismatch error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`Channel.recv` expects 0 argument(s)")),
        "missing Channel.recv arity error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`Channel.try_recv` expects 0 argument(s)")),
        "missing Channel.try_recv arity error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`Channel.close` expects 0 argument(s)")),
        "missing Channel.close arity error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`task.spawn` expects `Fn() -> _`")),
        "missing task.spawn fn arity error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`task.spawn` expects a function")),
        "missing task.spawn non-fn error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`let _j`") && d.message.contains("Result<String, String>") && d.message.contains("Result<Int, String>")),
        "missing Task.join return type mismatch error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`task.parallel_map` expects `List<_>`")),
        "missing task.parallel_map items type error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`task.parallel_map` callback expects `Fn(Int) -> _`")),
        "missing task.parallel_map callback param mismatch error in {diags:?}"
    );
    assert!(
        e2003.iter().any(|d| d.message.contains("`let _p3`") && d.message.contains("List<Int>")),
        "missing task.parallel_map return type mismatch error in {diags:?}"
    );
}

#[test]
fn traits_impls_bounded_generics_and_cross_module_work() {
    let single = r#"
module test::traits_ok

pub trait Summarizable {
  fn label(self) -> String
  fn priority(self, base: Int) -> Int
}

struct Event {
  name: String,
  weight: Int,
}

impl Summarizable for Event {
  fn label(self) -> String {
    self.name
  }

  fn priority(self, base: Int) -> Int {
    base + self.weight
  }
}

impl Summarizable for Int {
  fn label(self) -> String {
    to_string(self)
  }

  fn priority(self, base: Int) -> Int {
    base + self
  }
}

fn format_item<T: Summarizable>(item: T, base: Int) -> String {
  item.label() + ":" + to_string(item.priority(base))
}

fn pass_through<U: Summarizable>(v: U) -> String {
  format_item(v, 5)
}

fn demo() -> String {
  let ev = Event { name: "deploy", weight: 3 }
  format_item(ev, 10) + "|" + pass_through(7)
}
"#;
    let diags = check_source("traits_ok.vt", single);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    // Multi-module trait & impl
    let rep = vitro_check::check_files([]);
    let _ = rep;
    let ws = TempDir::new("trait_mod");
    fs::write(
        ws.path().join("models.vt"),
        r#"module app::models

pub trait Tag {
  fn tag(self) -> String
}

pub struct Order {
  id: Int,
}

impl Tag for Order {
  fn tag(self) -> String {
    "order#" + to_string(self.id)
  }
}
"#,
    )
    .unwrap();
    fs::write(
        ws.path().join("main.vt"),
        r#"module app::main

import app::models::{Tag, Order}

fn show<T: Tag>(x: T) -> String {
  x.tag()
}

fn main() -> String {
  show(Order { id: 9 })
}
"#,
    )
    .unwrap();
    let loaded = vitro_check::load_program(&ws.path().join("main.vt")).expect("load trait program");
    let prog_rep = vitro_check::check_program(&loaded);
    assert!(
        prog_rep.is_ok() && prog_rep.diagnostics.is_empty(),
        "expected 0 diagnostics in multi-module trait check, got:\n{}",
        prog_rep.to_human()
    );
}

#[test]
fn trait_impl_and_bound_errors_are_detected() {
    let bad = r#"
module test::traits_bad

trait Showable {
  fn show(self) -> String
  fn code(self) -> Int
}

struct Good {
  v: Int,
}

struct MissingImpl {
  v: Int,
}

impl Showable for Good {
  fn show(self) -> String {
    to_string(self.v)
  }
}

fn render<T: Showable>(x: T) -> String {
  x.show()
}

fn caller() -> String {
  let g = Good { v: 1 }
  let m = MissingImpl { v: 2 }
  render(g) + render(m)
}
"#;
    let diags = check_source("traits_bad.vt", bad);
    assert!(
        diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("missing method `code`")),
        "expected missing method diagnostic, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("does not satisfy trait bound `Showable`")),
        "expected unsatisfied bound diagnostic, got: {diags:?}"
    );
}

#[test]
fn async_await_and_async_io_checking_work() {
    let ok = r#"
module test::async_ok

trait AsyncSource {
  async fn fetch(self, path: String) -> Result<String, String> effects [async.io]
}

struct DiskSource {
  prefix: String,
}

impl AsyncSource for DiskSource {
  async fn fetch(self, path: String) -> Result<String, String> effects [async.io] {
    async_io.sleep_ms(1).await
    async_io.read_text(self.prefix + path).await
  }
}

async fn run_all(src: DiskSource) -> Result<Int, String> effects [async.io] {
  let f1: Future<Result<String, String>> = src.fetch("a.txt")
  let f2 = src.fetch("b.txt")
  let all: List<Result<String, String>> = async_io.join_all([f1, f2]).await
  let first_fut = async_io.sleep_ms(1)
  let _r: Result<Unit, String> = async_io.race([first_fut]).await
  let ready: Bool = async_io.yield_now().is_ready()
  if ready {
    Ok(all.len())
  } else {
    Ok(all.len())
  }
}

fn sync_entry(src: DiskSource) -> Result<Int, String> effects [async.io] {
  async_io.block_on(run_all(src))
}

test "await in test works" {
  let res = async_io.sleep_ms(1).await
  assert(res == (), "sleep returns unit")
}
"#;
    let ok_diags = check_source("async_ok.vt", ok);
    assert!(ok_diags.is_empty(), "expected 0 diagnostics, got: {ok_diags:?}");

    let bad = r#"
module test::async_bad

async fn delayed() -> Int {
  10
}

fn bad_sync() -> Int {
  let x = delayed().await
  let y = async_io.sleep_ms(5)
  let _u = 42.await
  x
}
"#;
    let bad_diags = check_source("async_bad.vt", bad);
    assert!(
        bad_diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("`.await` is only allowed inside `async fn`")),
        "expected E2003 for await outside async fn, got: {bad_diags:?}"
    );
    assert!(
        bad_diags
            .iter()
            .any(|d| d.code == "E2001" && d.message.contains("async.io")),
        "expected E2001 for missing async.io effect, got: {bad_diags:?}"
    );
    assert!(
        bad_diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("`.await` requires `Future<_>`")),
        "expected E2003 for awaiting Int, got: {bad_diags:?}"
    );
}

#[test]
fn p0_json_codec_http_sqlite_and_pg_checking() {
    let ok_src = r#"
module test::p0_ok

enum Role {
  Admin,
  Member(Int),
}

struct Account {
  id: Int,
  name: String,
  active: Bool,
  role: Role,
}

fn pipeline(raw: String, db: String, pg_url: String) -> Result<Int, String>
  effects [net.http, db.read, db.write]
{
  let acc = json.decode::<Account>(raw)?
  let encoded = json.encode(acc)
  let pretty = json.encode_pretty(acc)
  let _b = json.get_bool(encoded, "active")
  let _f = json.get_float(pretty, "id")
  let _p = json.get_path("{\"user\":{\"tags\":[\"ops\"]}}", "user.tags.0")
  let _ls = json.parse_list("[\"a\",\"b\"]")?

  let headers = Map::new().set("X-Test", "1")
  let _resp = http.request("POST", "http://127.0.0.1:8080/items", headers, encoded)?
  let _post = http.post("http://127.0.0.1:8080/items", "{}", "application/json")?

  let n1 = sqlite.exec(db, "CREATE TABLE t(id INTEGER, name TEXT)")?
  let n2 = sqlite.exec_params(db, "INSERT INTO t VALUES(?, ?)", ["1", "alice"])?
  let rows = sqlite.query_params(db, "SELECT name FROM t WHERE id = ?", ["1"])?

  let pn = pg.exec_params(pg_url, "INSERT INTO t VALUES(?, ?)", ["2", "bob"])?
  let prows = pg.query_params(pg_url, "SELECT name FROM t WHERE id = ?", ["2"])?
  Ok(n1 + n2 + rows.len() + pn + prows.len())
}

async fn async_fetch(url: String) -> Result<String, String> effects [async.io] {
  let _resp = async_io.http_request("GET", url, Map::new(), "").await?
  async_io.http_post(url, "{\"ok\":true}", "application/json").await
}
"#;
    let ok_diags = check_source("p0_ok.vt", ok_src);
    assert!(
        ok_diags.is_empty(),
        "expected 0 diagnostics for P0 capabilities, got: {ok_diags:?}"
    );

    let bad_src = r#"
module test::p0_bad

struct Item {
  id: Int,
}

fn missing_effects_and_turbo(raw: String, db: String, pg_url: String) -> Int {
  let _d = json.decode(raw)
  let _r1 = sqlite.query(db, "SELECT 1")
  let _r2 = pg.exec(pg_url, "DELETE FROM t")
  0
}
"#;
    let bad_diags = check_source("p0_bad.vt", bad_src);
    assert!(
        bad_diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("requires 1 type argument")),
        "expected missing turbofish E2003, got: {bad_diags:?}"
    );
    assert!(
        bad_diags
            .iter()
            .any(|d| d.code == "E2001" && d.message.contains("db.read")),
        "expected missing db.read E2001, got: {bad_diags:?}"
    );
    assert!(
        bad_diags
            .iter()
            .any(|d| d.code == "E2001" && d.message.contains("db.write")),
        "expected missing db.write E2001, got: {bad_diags:?}"
    );
}

#[test]
fn p2_default_trait_methods_assoc_types_and_dyn_trait_checking() {
    let ok_src = r#"
module test::p2_traits_ok

pub trait Drawable {
  fn area(self) -> Int
  fn label(self) -> String {
    "area=" + to_string(self.area())
  }
}

pub trait Container {
  type Item
  fn get(self) -> Self::Item
  fn summary(self) -> String {
    "container"
  }
}

struct Rect { w: Int, h: Int }
struct Circle { r: Int }
struct Boxed { val: Int }

impl Drawable for Rect {
  fn area(self) -> Int { self.w * self.h }
}

impl Drawable for Circle {
  fn area(self) -> Int { 3 * self.r * self.r }
  fn label(self) -> String { "circle:" + to_string(self.area()) }
}

impl Container for Boxed {
  type Item = Int
  fn get(self) -> Self::Item { self.val }
}

fn first_item<T: Container>(c: T) -> T::Item {
  c.get()
}

fn sum_areas(items: List<dyn Drawable>) -> Int {
  let mut total = 0
  for item in items {
    total = total + item.area()
  }
  total
}

fn main() -> Int {
  let r = Rect { w: 3, h: 4 }
  let c = Circle { r: 2 }
  let d1: dyn Drawable = r
  let mut shapes: List<dyn Drawable> = [r, c]
  shapes = shapes.push(d1)
  let b = Boxed { val: 7 }
  let x: Int = first_item(b)
  let _s = r.label() + "|" + b.summary()
  sum_areas(shapes) + x
}
"#;
    let diags = check_source("p2_traits_ok.vt", ok_src);
    assert!(diags.is_empty(), "expected 0 diagnostics, got: {diags:?}");

    let err_src = r#"
module test::p2_traits_err

trait HasAssoc {
  type Item
  fn get(self) -> Self::Item
}

trait UsesSelf {
  fn clone_it(self) -> Self
}

struct Holder { v: Int }

impl HasAssoc for Holder {
  fn get(self) -> Int { self.v }
}

fn bad_dyn_assoc(x: dyn HasAssoc) -> Int { 0 }
fn bad_dyn_self(x: dyn UsesSelf) -> Int { 0 }
"#;
    let err_diags = check_source("p2_traits_err.vt", err_src);
    assert!(
        err_diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("missing associated type `Item`")),
        "expected missing assoc type E2003, got: {err_diags:?}"
    );
    assert!(
        err_diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("associated types")),
        "expected dyn assoc object-safety E2003, got: {err_diags:?}"
    );
    assert!(
        err_diags
            .iter()
            .any(|d| d.code == "E2003" && d.message.contains("references `Self`")),
        "expected dyn Self object-safety E2003, got: {err_diags:?}"
    );
}
