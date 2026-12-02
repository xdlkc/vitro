use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vitro_syntax::parse_module;
use vitro_vm::json::parse_json;
use vitro_vm::{
    RuntimeErrorKind, TestKind, Value, replay_trace, run_function, run_main, run_tests,
};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "vitro_vm_test_{label}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn executes_main_loops_match_closures_and_builtins() {
    let src = r#"
module app::comprehensive

struct Pair {
  a: Int,
  b: Int,
}

enum Action {
  Noop,
  Add(Int),
  Scale { factor: Int, offset: Int },
}

fn apply_action(x: Int, act: Action) -> Int {
  match act {
    Action::Noop => x,
    Action::Add(delta) => x + delta,
    Action::Scale { factor, .. } => x * factor,
  }
}

fn main() -> Int {
  let mut acc = 0
  for i in 0..5 {
    if i == 2 {
      continue
    }
    acc = acc + i
  }
  let mut k = 0
  while k < 10 {
    k = k + 1
    if k == 3 {
      break
    }
  }
  let xs = [10, 20].push(30)
  let m = Map::new().set("k", 7).set("drop", 99).remove("drop")
  let mv = match m["k"] {
    Some(v) => v,
    None => 0,
  }
  let double = |n| n * 2
  let p = Pair { a: apply_action(5, Action::Scale { factor: 4, offset: 99 }), b: xs[2] }
  let total = acc + k + p.a + p.b + mv + double(3) + min(4, 9) + max(1, 2)
  let s = "  hello vitro  ".trim().to_upper()
  assert(s.starts_with("HELLO") && s.contains("VITRO"), "string methods work")
  assert(xs.len() == 3 && !xs.is_empty() && m.contains_key("k") && m.len() == 1, "collections work")
  io.println("total=" + to_string(total))
  log.info("done", "computed")
  total
}
"#;
    let module = parse_module(src).expect("should parse");
    let report = run_main("comprehensive.vt", &module).expect("main should run");
    // acc: 0+1+3+4=8, k: 3, p.a: 20, p.b: 30, mv: 7, double(3): 6, min: 4, max: 2 => 80
    assert_eq!(report.return_value, Value::Int(80));
    assert_eq!(report.stdout, vec!["total=80".to_string()]);
    assert_eq!(report.logs.len(), 1);
    assert_eq!(report.logs[0].level, "info");
    assert_eq!(report.logs[0].event, "done");
    assert!(parse_json(&report.to_json()).is_ok());
    assert!(report.to_human().contains("total=80"));
}

#[test]
fn executes_golden_examples_with_mocks_and_contracts() {
    let ledger = format!(
        "{}\n{}",
        include_str!("../../../examples/ledger.vt"),
        r#"
mock db {
  fn load_account(id: AccountId) -> Result<Account, TransferErr> {
    if id == "acct_frozen_0001" {
      Ok(Account { id: id, balance: 1000, frozen: true })
    } else {
      Ok(Account { id: id, balance: 500, frozen: false })
    }
  }
  fn commit_transfer(from: AccountId, to: AccountId, amount: Money, at: Timestamp) -> Result<Receipt, TransferErr> {
    Ok(Receipt { id: "rcpt-1", from: from, to: to, amount: amount, settled_at: at })
  }
}

mock clock {
  fn now() -> Timestamp {
    1700000000
  }
}

mock audit {
  fn log(event: String, detail: String) -> Unit {
    ()
  }
}

test "ledger transfer ok and err" {
  let ok_res = transfer("acct_alice_00001", "acct_bob_0000001", 250)
  match ok_res {
    Ok(r) => assert(r.amount == 250 && r.settled_at == 1700000000, "receipt valid"),
    Err(_) => assert(false, "expected ok"),
  }
  let frozen_res = transfer("acct_frozen_0001", "acct_bob_0000001", 100)
  match frozen_res {
    Ok(_) => assert(false, "expected frozen error"),
    Err(e) => assert(format_err(e) == "acct_frozen_0001", "format_err returns id"),
  }
  let ins_res = transfer("acct_alice_00001", "acct_bob_0000001", 900)
  match ins_res {
    Ok(_) => assert(false, "expected insufficient funds"),
    Err(e) => assert(format_err(e) == "insufficient funds", "format_err returns msg"),
  }
}
"#
    );
    let m1 = parse_module(&ledger).expect("ledger + tests parse");
    let rep1 = run_tests("ledger_test.vt", &ledger, &m1, None);
    assert!(rep1.all_passed(), "{}", rep1.to_human());

    let rate_limit = format!(
        "{}\n{}",
        include_str!("../../../examples/rate_limit.vt"),
        r#"
mock clock {
  fn now_ms() -> TimestampMs {
    5000
  }
}

mock kv {
  fn get_bucket(key: ClientKey) -> Result<Option<Bucket>, LimitErr> {
    Ok(Some(Bucket { window_start_ms: 4500, count: 2 }))
  }
  fn put_bucket(key: ClientKey, bucket: Bucket) -> Result<Unit, LimitErr> {
    Ok(())
  }
}

test "rate limit allows then denies" {
  let d1 = check_limit("client-a", 5, 1000)
  match d1 {
    Ok(Decision::Allow { remaining }) => assert(remaining == 2, "remaining should be 2"),
    _ => assert(false, "expected allow"),
  }
  let d2 = check_limit("client-a", 2, 1000)
  match d2 {
    Ok(Decision::Deny { retry_after_ms }) => assert(retry_after_ms == 500, "retry_after should be 500"),
    _ => assert(false, "expected deny"),
  }
}
"#
    );
    let m2 = parse_module(&rate_limit).expect("rate_limit + tests parse");
    let rep2 = run_tests("rate_limit_test.vt", &rate_limit, &m2, None);
    assert!(rep2.all_passed(), "{}", rep2.to_human());

    let kv_store = format!(
        "{}\n{}",
        include_str!("../../../examples/kv_store.vt"),
        r#"
mock wal {
  fn append(op: String, key: Key) -> Result<Int, KvErr> {
    Ok(1)
  }
}

mock mem {
  fn get(key: Key) -> Option<Value> { Some("val") }
  fn set(key: Key, value: Value) -> Unit { () }
  fn remove(key: Key) -> Bool { true }
}

test "kv_store commands" {
  match apply_command(Command::Put { key: "k1", value: "v1" }) {
    Ok(KvResult::Stored) => assert(true, "stored"),
    _ => assert(false, "expected stored"),
  }
  match apply_command(Command::Delete("k1")) {
    Ok(KvResult::Deleted(b)) => assert(b, "deleted"),
    _ => assert(false, "expected deleted"),
  }
  match apply_command(Command::Get("k1")) {
    Ok(KvResult::Found(Some(v))) => assert(v == "val", "found"),
    _ => assert(false, "expected found"),
  }
}
"#
    );
    let m3 = parse_module(&kv_store).expect("kv_store + tests parse");
    let rep3 = run_tests("kv_store_test.vt", &kv_store, &m3, None);
    assert!(rep3.all_passed(), "{}", rep3.to_human());
}

#[test]
fn inline_mock_overrides_module_mock_and_last_wins() {
    let src = r#"
module test::mocks

capability svc {
  fn value() -> Int effects [svc.read]
}

mock svc {
  fn value() -> Int { 1 }
}

mock svc {
  fn value() -> Int { 2 }
}

fn read_svc() -> Int effects [svc.read] {
  svc.value()
}

test "module last mock wins then inline overrides" {
  assert(read_svc() == 2, "second module mock wins")
  mock svc {
    fn value() -> Int { 42 }
  }
  assert(read_svc() == 42, "inline mock overrides module mock")
  mock svc {
    fn value() -> Int { 99 }
  }
  assert(read_svc() == 99, "second inline mock overrides first")
}

test "module mock restored in next test" {
  assert(read_svc() == 2, "inline mock must not leak across tests")
}
"#;
    let module = parse_module(src).unwrap();
    let report = run_tests("mocks.vt", src, &module, None);
    assert!(report.all_passed(), "{}", report.to_human());
    assert_eq!(report.passed_count(), 2);
}

#[test]
fn enforces_refinement_types_and_contracts_at_runtime() {
    let src = r#"
module app::contracts

type Percent = Int(0..=100)
type ShortCode = String(len == 4)
type NonNeg = Int(value >= 0)

fn apply_discount(price: NonNeg, pct: Percent, code: ShortCode) -> NonNeg
  requires price >= 10
  ensures |res| res <= price
{
  price - (price * pct) / 100
}
"#;
    let module = parse_module(src).unwrap();

    // Valid call passes
    let ok = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(200), Value::Int(25), Value::String("SAVE".into())],
    )
    .expect("valid call succeeds");
    assert_eq!(ok.return_value, Value::Int(150));

    // Refinement violation on Percent
    let err_pct = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(200), Value::Int(120), Value::String("SAVE".into())],
    )
    .unwrap_err();
    assert_eq!(err_pct.kind, RuntimeErrorKind::RefinementViolation);

    // Refinement violation on ShortCode len
    let err_code = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(200), Value::Int(10), Value::String("BAD".into())],
    )
    .unwrap_err();
    assert_eq!(err_code.kind, RuntimeErrorKind::RefinementViolation);

    // Precondition violation (`requires price >= 10`)
    let err_req = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(5), Value::Int(10), Value::String("SAVE".into())],
    )
    .unwrap_err();
    assert_eq!(err_req.kind, RuntimeErrorKind::ContractViolation);
}

#[test]
fn fuzzer_passes_valid_contracts_and_detects_counterexample() {
    let src = r#"
module app::fuzz

type PosInt = Int(1..=100)
type Tag = String(len == 4)

fn safe_add(a: PosInt, b: PosInt, tag: Tag) -> Int
  requires a >= b
  ensures |res| res >= 2 && tag.len() == 4
{
  a + b
}

fn buggy_abs(x: Int) -> Int
  ensures |res| res >= 0
{
  if x > 0 { x } else { x }
}
"#;
    let dir = unique_temp_dir("fuzz");
    let module = parse_module(src).unwrap();
    let report = run_tests("fuzz.vt", src, &module, Some(&dir));

    assert!(!report.all_passed());
    assert_eq!(report.results.len(), 2);

    let safe_res = report
        .results
        .iter()
        .find(|r| r.name == "contract_fuzz::safe_add")
        .unwrap();
    assert_eq!(safe_res.kind, TestKind::PropertyTest);
    assert!(safe_res.passed);
    assert_eq!(safe_res.iterations, 24);

    let buggy_res = report
        .results
        .iter()
        .find(|r| r.name == "contract_fuzz::buggy_abs")
        .unwrap();
    assert_eq!(buggy_res.kind, TestKind::PropertyTest);
    assert!(!buggy_res.passed);
    assert!(buggy_res.counterexample.is_some());
    assert!(buggy_res.trace_json.is_some());
    assert!(buggy_res.trace_file.is_some());

    // Deterministic check: running again produces the exact same counterexample
    let report2 = run_tests("fuzz.vt", src, &module, None);
    let buggy_res2 = report2
        .results
        .iter()
        .find(|r| r.name == "contract_fuzz::buggy_abs")
        .unwrap();
    assert_eq!(buggy_res.counterexample, buggy_res2.counterexample);

    // Replay the counterexample trace
    let replay = replay_trace(buggy_res.trace_json.as_ref().unwrap(), src).unwrap();
    assert!(replay.matched);
    assert!(!replay.recorded_passed);
    assert!(!replay.replayed_passed);

    let json_str = report.to_json();
    assert!(parse_json(&json_str).is_ok());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn trace_recording_and_deterministic_replay_without_real_io() {
    let dir = unique_temp_dir("replay");
    let data_file = dir.join("input.txt");
    fs::write(&data_file, "secret-payload").unwrap();
    let data_path = data_file.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
module app::io_trace

fn build_payload(msg: String, t: Int) -> String {{
  json.object([
    json.pair("msg", json.stringify_str(msg)),
    json.pair("ts", json.stringify_int(t))
  ])
}}

test "clock and fs trace" {{
  assert(fs.exists("{data_path}"), "file should exist")
  let content = match fs.read_text("{data_path}") {{
    Ok(s) => s,
    Err(_) => "missing",
  }}
  let now = sys_clock.now_ms()
  let out = build_payload(content, now)
  io.println(out)
  log.warn("trace.done", out)
  assert(out.contains("secret-payload"), "payload contains file content")
}}
"#
    );

    let module = parse_module(&src).unwrap();
    let report = run_tests("io_trace.vt", &src, &module, Some(&dir));
    assert!(report.all_passed(), "{}", report.to_human());

    let trace_path = dir.join("trace_clock_and_fs_trace.json");
    assert!(trace_path.exists(), "trace file should be written");
    let trace_json = fs::read_to_string(&trace_path).unwrap();

    // Delete the real file on disk! Replay must NOT touch fs or sys_clock.
    fs::remove_file(&data_file).unwrap();
    assert!(!data_file.exists());

    let replay = replay_trace(&trace_json, &src).expect("replay should succeed");
    assert!(replay.matched, "{}", replay.to_human());
    assert!(replay.recorded_passed);
    assert!(replay.replayed_passed);
    assert!(replay.events_replayed >= 4);
    assert_eq!(replay.stdout.len(), 1);
    assert!(replay.stdout[0].contains("secret-payload"));
    assert!(parse_json(&replay.to_json()).is_ok());

    // Now test divergence detection when source changes
    let modified_src = src.replace("log.warn(\"trace.done\", out)", "log.info(\"trace.changed\", out)");
    let replay_diff = replay_trace(&trace_json, &modified_src).unwrap();
    assert!(!replay_diff.matched);
    assert!(replay_diff.mismatch_reason.is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn builtin_http_respond_once_and_http_get_work_together() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let server_src = format!(
        r#"
module app::srv
fn main() -> Result<String, String> effects [net.http] {{
  http.respond_once({port}, 200, "hello-from-vitro")
}}
"#
    );
    let client_src = format!(
        r#"
module app::cli
fn main() -> Result<String, String> effects [net.http] {{
  http.get("http://127.0.0.1:{port}/ping")
}}
"#
    );

    let srv_mod = parse_module(&server_src).unwrap();
    let cli_mod = parse_module(&client_src).unwrap();

    let handle = thread::spawn(move || run_main("srv.vt", &srv_mod));
    // Give the server thread a moment to bind the socket before connecting.
    thread::sleep(Duration::from_millis(40));
    let cli_rep = run_main("cli.vt", &cli_mod).expect("http.get should run");
    let srv_rep = handle.join().unwrap().expect("http.respond_once should run");

    assert_eq!(
        cli_rep.return_value,
        Value::Result(Ok(Box::new(Value::String("hello-from-vitro".into()))))
    );
    match srv_rep.return_value {
        Value::Result(Ok(inner)) => match *inner {
            Value::String(line) => assert!(line.contains("GET /ping")),
            other => panic!("unexpected inner value: {other}"),
        },
        other => panic!("unexpected server return value: {other}"),
    }
}

#[test]
fn failed_test_stores_trace_json_even_without_trace_dir() {
    let src = r#"
module app::fail_trace

capability kv {
  fn get(k: String) -> Option<String> effects [kv.read]
}

mock kv {
  fn get(k: String) -> Option<String> {
    Some("unexpected")
  }
}

test "failing test captures trace" {
  let v = kv.get("alpha")
  assert(v == None, "expected None")
}
"#;
    let module = parse_module(src).unwrap();
    let report = run_tests("fail_trace.vt", src, &module, None);
    assert!(!report.all_passed());
    assert_eq!(report.results.len(), 1);
    let case = &report.results[0];
    assert!(!case.passed);
    assert!(case.trace_file.is_none());
    let tj = case.trace_json.as_ref().expect("failed test stores trace_json");
    let replay = replay_trace(tj, src).expect("failed trace replays cleanly");
    assert!(replay.matched);
    assert!(!replay.recorded_passed);
    assert!(!replay.replayed_passed);
}

#[test]
fn fs_read_write_roundtrip() {
    let dir = unique_temp_dir("fs_rw");
    let target = dir.join("note.txt").to_string_lossy().replace('\\', "/");
    let src = format!(
        r#"
module app::fs_rw
fn main() -> Result<String, String> effects [fs.write, fs.read] {{
  fs.write_text("{target}", "vitro-fs-ok")?
  fs.read_text("{target}")
}}
"#
    );
    let module = parse_module(&src).unwrap();
    let rep = run_main("fs_rw.vt", &module).unwrap();
    assert_eq!(
        rep.return_value,
        Value::Result(Ok(Box::new(Value::String("vitro-fs-ok".into()))))
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handles_option_try_inclusive_range_and_runtime_errors() {
    let src = r#"
module app::edge_cases

capability unmocked {
  fn ping() -> Int effects [unmocked.ping]
}

fn sum_inclusive() -> Int {
  let mut s = 0
  for i in 1..=5 {
    s = s + i
  }
  s
}

fn opt_chain(flag: Bool) -> Option<Int> {
  let x = if flag { Some(21) } else { None }?
  Some(x * 2)
}

fn div_zero() -> Int {
  10 / 0
}

fn bad_index() -> Int {
  let xs = [1, 2]
  xs[5]
}

fn call_unmocked() -> Int effects [unmocked.ping] {
  unmocked.ping()
}
"#;
    let module = parse_module(src).unwrap();

    assert_eq!(
        run_main("edge.vt", &module).unwrap_err().kind,
        RuntimeErrorKind::MissingMain
    );
    assert_eq!(
        run_function("edge.vt", &module, "sum_inclusive", vec![])
            .unwrap()
            .return_value,
        Value::Int(15)
    );
    assert_eq!(
        run_function("edge.vt", &module, "opt_chain", vec![Value::Bool(true)])
            .unwrap()
            .return_value,
        Value::Option(Some(Box::new(Value::Int(42))))
    );
    assert_eq!(
        run_function("edge.vt", &module, "opt_chain", vec![Value::Bool(false)])
            .unwrap()
            .return_value,
        Value::Option(None)
    );
    assert_eq!(
        run_function("edge.vt", &module, "div_zero", vec![])
            .unwrap_err()
            .kind,
        RuntimeErrorKind::DivisionByZero
    );
    assert_eq!(
        run_function("edge.vt", &module, "bad_index", vec![])
            .unwrap_err()
            .kind,
        RuntimeErrorKind::IndexOutOfBounds
    );
    assert_eq!(
        run_function("edge.vt", &module, "call_unmocked", vec![])
            .unwrap_err()
            .kind,
        RuntimeErrorKind::UnmockedCapability
    );
}
